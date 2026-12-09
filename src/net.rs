//! Background HTTPS: feed fetches and QRZ.com callsign lookups.
//!
//! Each request runs on its own short-lived thread and reports back over a
//! channel, waking the UI with `request_repaint`.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    Muf,
    Spore,
    Aurora,
    Drap,
    Kp,
    Bz,
    Solar,
    Sfu,
    Scales,
    Xray,
    Wind,
    Discuss,
}

impl Feed {
    pub fn url(self) -> &'static str {
        use crate::overlay::*;
        match self {
            Feed::Muf => MUF_URL,
            Feed::Spore => SPORE_URL,
            Feed::Aurora => AURORA_URL,
            Feed::Drap => DRAP_URL,
            Feed::Kp => KP_URL,
            Feed::Bz => BZ_URL,
            Feed::Solar => SOLAR_URL,
            Feed::Sfu => SFU_URL,
            Feed::Scales => SCALES_URL,
            Feed::Xray => XRAY_URL,
            Feed::Wind => WIND_URL,
            Feed::Discuss => DISCUSS_URL,
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .https_only(true)
        .user_agent(concat!("swlmap/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn get(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())
}

pub struct Fetcher {
    tx: Sender<(Feed, Result<String, String>)>,
    pub rx: Receiver<(Feed, Result<String, String>)>,
    in_flight: std::collections::HashSet<Feed>,
    pub repaint: Option<egui::Context>,
}

impl Fetcher {
    pub fn new(repaint: Option<egui::Context>) -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            in_flight: Default::default(),
            repaint,
        }
    }

    pub fn busy(&self, f: Feed) -> bool {
        self.in_flight.contains(&f)
    }

    pub fn start(&mut self, f: Feed) {
        if !self.in_flight.insert(f) {
            return;
        }
        let tx = self.tx.clone();
        let ctx = self.repaint.clone();
        std::thread::spawn(move || {
            let _ = tx.send((f, get(f.url())));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Completed fetches since the last call.
    pub fn poll(&mut self) -> Vec<(Feed, Result<String, String>)> {
        let done: Vec<_> = self.rx.try_iter().collect();
        for (f, _) in &done {
            self.in_flight.remove(f);
        }
        done
    }
}

// ── QRZ.com XML API ──────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QrzResult {
    pub call: String,
    pub name: String,
    pub location: String,
    pub grid: String,
    pub pos: Option<(f64, f64)>,
}

pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = s + xml[s..].find(&format!("</{tag}>"))?;
    (e > s).then(|| xml[s..e].to_string())
}

pub fn parse_qrz(xml: &str, asked: &str) -> QrzResult {
    let t = |k| xml_tag(xml, k).unwrap_or_default();
    let (fname, name, addr2, country) = (t("fname"), t("name"), t("addr2"), t("country"));
    let join = |a: String, b: String, sep| match (a.is_empty(), b.is_empty()) {
        (false, false) => format!("{a}{sep}{b}"),
        (false, true) => a,
        _ => b,
    };
    let call = xml_tag(xml, "call").unwrap_or_else(|| asked.to_string());
    let lat = xml_tag(xml, "lat").and_then(|v| v.trim().parse().ok());
    let lon = xml_tag(xml, "lon").and_then(|v| v.trim().parse().ok());
    QrzResult {
        call,
        name: join(fname, name, " "),
        location: join(addr2, country, ", "),
        grid: t("grid"),
        pos: lat.zip(lon),
    }
}

const QRZ_BASE: &str = "https://xmldata.qrz.com/xml/current/";

pub struct Qrz {
    user: String,
    pass: String,
    key: Arc<Mutex<Option<String>>>,
    tx: Sender<Result<QrzResult, String>>,
    pub rx: Receiver<Result<QrzResult, String>>,
    pub busy: bool,
    pub repaint: Option<egui::Context>,
}

impl Qrz {
    pub fn new(user: String, pass: String, repaint: Option<egui::Context>) -> Self {
        let (tx, rx) = channel();
        Self {
            user,
            pass,
            key: Default::default(),
            tx,
            rx,
            busy: false,
            repaint,
        }
    }

    pub fn lookup(&mut self, callsign: &str) {
        if self.busy {
            return;
        }
        self.busy = true;
        let call = callsign.trim().to_uppercase();
        let (user, pass, key, tx, ctx) = (
            self.user.clone(),
            self.pass.clone(),
            self.key.clone(),
            self.tx.clone(),
            self.repaint.clone(),
        );
        std::thread::spawn(move || {
            let r = qrz_lookup(&user, &pass, &key, &call);
            let _ = tx.send(r);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub fn poll(&mut self) -> Option<Result<QrzResult, String>> {
        let r = self.rx.try_recv().ok();
        if r.is_some() {
            self.busy = false;
        }
        r
    }
}

fn qrz_login(user: &str, pass: &str) -> Result<String, String> {
    let xml = get(&format!(
        "{QRZ_BASE}?username={};password={};agent=swlmap{}",
        url_encode(user),
        url_encode(pass),
        env!("CARGO_PKG_VERSION")
    ))
    .map_err(|_| "HTTP REQUEST FAILED".to_string())?;
    if let Some(e) = xml_tag(&xml, "Error") {
        return Err(e);
    }
    xml_tag(&xml, "Key").ok_or_else(|| "NO SESSION KEY IN RESPONSE".into())
}

fn qrz_lookup(
    user: &str,
    pass: &str,
    key: &Mutex<Option<String>>,
    call: &str,
) -> Result<QrzResult, String> {
    for attempt in 0..2 {
        let k = {
            let mut g = key.lock().unwrap();
            if g.is_none() {
                *g = Some(qrz_login(user, pass)?);
            }
            g.clone().unwrap()
        };
        let xml = get(&format!(
            "{QRZ_BASE}?s={};callsign={}",
            url_encode(&k),
            url_encode(call)
        ))
        .map_err(|_| "HTTP REQUEST FAILED".to_string())?;
        match xml_tag(&xml, "Error") {
            Some(e) if attempt == 0 && e.to_lowercase().contains("session") => {
                *key.lock().unwrap() = None;
            }
            Some(e) => return Err(e),
            None => return Ok(parse_qrz(&xml, call)),
        }
    }
    Err("SESSION ERROR".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qrz_xml() {
        let x = "<QRZDatabase><Callsign><call>W1AW</call><fname>ARRL</fname><name>HQ</name>\
                 <addr2>Newington</addr2><country>USA</country><lat>41.714775</lat>\
                 <lon>-72.727260</lon><grid>FN31pr</grid></Callsign></QRZDatabase>";
        let r = parse_qrz(x, "w1aw");
        assert_eq!(r.call, "W1AW");
        assert_eq!(r.name, "ARRL HQ");
        assert_eq!(r.location, "Newington, USA");
        assert_eq!(r.grid, "FN31pr");
        assert_eq!(r.pos, Some((41.714775, -72.72726)));
        assert_eq!(url_encode("a b;c&"), "a%20b%3Bc%26");
    }

    #[test]
    #[ignore = "network"]
    fn live_feeds() {
        use crate::overlay::*;
        let now = chrono::Utc::now().timestamp();
        assert!(parse_kp(&get(KP_URL).unwrap()).is_some(), "kp");
        assert!(parse_bz(&get(BZ_URL).unwrap()).is_some(), "bz");
        assert!(parse_sfu(&get(SFU_URL).unwrap()).is_some(), "sfu");
        assert!(parse_ssn(&get(SOLAR_URL).unwrap()).is_some(), "ssn");
        assert!(parse_scales(&get(SCALES_URL).unwrap()).is_some(), "scales");
        assert!(parse_xray(&get(XRAY_URL).unwrap()).is_some(), "xray");
        assert!(parse_wind(&get(WIND_URL).unwrap()).is_some(), "wind");
        assert!(
            parse_chhss(&get(DISCUSS_URL).unwrap()).ts.is_some(),
            "discussion"
        );
        assert!(parse_drap(&get(DRAP_URL).unwrap()).is_some(), "drap");
        assert!(parse_aurora(&get(AURORA_URL).unwrap()).is_some(), "aurora");
        assert!(
            !parse_muf(&get(MUF_URL).unwrap()).unwrap().lines.is_empty(),
            "muf"
        );
        assert!(
            parse_spore(&get(SPORE_URL).unwrap(), now).is_some(),
            "spore"
        );
    }
}
