//! Space-weather feeds: URLs, parsers and lookups (azMapGTK `overlay.c`).
//!
//! Every parser is pure (text in, struct out) so it can be unit-tested and
//! run on the fetch thread.

use chrono::{NaiveDate, NaiveDateTime, TimeZone, Utc};
use egui::Color32;
use serde_json::Value;

pub const MUF_URL: &str = "https://prop.kc2g.com/renders/current/mufd-normal-now.geojson";
pub const SPORE_URL: &str = "https://prop.kc2g.com/api/stations.json";
pub const AURORA_URL: &str = "https://services.swpc.noaa.gov/json/ovation_aurora_latest.json";
pub const KP_URL: &str = "https://services.swpc.noaa.gov/products/noaa-planetary-k-index.json";
pub const BZ_URL: &str =
    "https://services.swpc.noaa.gov/products/summary/solar-wind-mag-field.json";
pub const DRAP_URL: &str = "https://services.swpc.noaa.gov/text/drap_global_frequencies.txt";
pub const SOLAR_URL: &str = "https://services.swpc.noaa.gov/text/daily-solar-indices.txt";
pub const SFU_URL: &str = "https://services.swpc.noaa.gov/products/summary/10cm-flux.json";
pub const SCALES_URL: &str = "https://services.swpc.noaa.gov/products/noaa-scales.json";
pub const XRAY_URL: &str =
    "https://services.swpc.noaa.gov/json/goes/primary/xray-flares-latest.json";
pub const WIND_URL: &str = "https://services.swpc.noaa.gov/products/summary/solar-wind-speed.json";
pub const DISCUSS_URL: &str = "https://services.swpc.noaa.gov/text/discussion.txt";

/// Refresh interval for every feed.
pub const UPDATE_SECS: i64 = 900;

/// Unix time from the timestamp shapes SWPC and kc2g use:
/// `YYYY-MM-DD[ T]HH:MM[:SS]`, `YYYY Mon DD HHMM`, `YYYY MM DD`.
pub fn parse_ts(s: &str) -> Option<i64> {
    let s = s.trim();
    let head: String = s.chars().take(19).collect();
    let norm = head.replace('T', " ");
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        for cand in [norm.as_str(), norm.get(..16).unwrap_or("")] {
            if let Ok(dt) = NaiveDateTime::parse_from_str(cand, fmt) {
                return Some(Utc.from_utc_datetime(&dt).timestamp());
            }
        }
    }
    let toks: Vec<&str> = s.split_whitespace().collect();
    if toks.len() >= 4 && toks[1].chars().all(|c| c.is_ascii_alphabetic()) {
        let txt = format!("{} {} {} {}", toks[0], toks[1], toks[2], toks[3]);
        if let Ok(dt) = NaiveDateTime::parse_from_str(&txt, "%Y %b %d %H%M") {
            return Some(Utc.from_utc_datetime(&dt).timestamp());
        }
    }
    if toks.len() >= 3 {
        let (y, m, d) = (
            toks[0].parse::<i32>().ok()?,
            toks[1].parse::<u32>().ok()?,
            toks[2].parse::<u32>().ok()?,
        );
        if y > 2000 {
            let dt = NaiveDate::from_ymd_opt(y, m, d)?.and_hms_opt(0, 0, 0)?;
            return Some(Utc.from_utc_datetime(&dt).timestamp());
        }
    }
    None
}

/// The object itself, or the last element of an array of objects.
fn last_object(v: &Value) -> Option<&Value> {
    match v {
        Value::Object(_) => Some(v),
        Value::Array(a) => a.last().filter(|o| o.is_object()),
        _ => None,
    }
}

/// First present key, as a number or numeric string.
fn json_num(o: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| match o.get(*k)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

fn json_time(o: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|k| o.get(*k)?.as_str().and_then(parse_ts))
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

// ── MUF / E's contour lines ──────────────────────────────────────────

#[derive(Default, Clone)]
pub struct Contours {
    /// (lat, lon) polylines with a colour each.
    pub lines: Vec<(Vec<(f64, f64)>, Color32)>,
    /// (MHz, colour) sorted by MHz.
    pub legend: Vec<(f64, Color32)>,
    pub ts: Option<i64>,
}

fn hex_color(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// kc2g MUF GeoJSON: LineString features with `stroke` and `level-value`.
pub fn parse_muf(text: &str) -> Option<Contours> {
    let root: Value = serde_json::from_str(text).ok()?;
    let mut c = Contours::default();
    for f in root.get("features")?.as_array()? {
        let g = f.get("geometry")?;
        if g.get("type").and_then(Value::as_str) != Some("LineString") {
            continue;
        }
        let Some(coords) = g.get("coordinates").and_then(Value::as_array) else {
            continue;
        };
        let props = f.get("properties");
        let color = props
            .and_then(|p| p.get("stroke"))
            .and_then(Value::as_str)
            .and_then(hex_color)
            .unwrap_or(Color32::YELLOW);
        let pts: Vec<(f64, f64)> = coords
            .iter()
            .filter_map(|p| Some((as_f64(p.get(1)?)?, as_f64(p.get(0)?)?)))
            .collect();
        if pts.len() < 2 {
            continue;
        }
        if let Some(mhz) = props.and_then(|p| p.get("level-value")).and_then(as_f64)
            && !c.legend.iter().any(|(m, _)| (m - mhz).abs() < 1e-6)
        {
            c.legend.push((mhz, color));
        }
        c.lines.push((pts, color));
    }
    c.legend.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(c)
}

pub const SPORE_LEVELS: [(f32, u32); 5] = [
    (3.0, 0x4488ff),
    (5.0, 0x44cc44),
    (7.0, 0xcccc00),
    (10.0, 0xff8800),
    (14.0, 0xff2222),
];
const SPORE_MAX_AGE: i64 = 3 * 3600;
const SPORE_MAX_STATIONS: usize = 200;
const SPORE_RADIUS_KM: f64 = 2500.0;
const SG_ROWS: usize = 91; // -90..90 step 2
const SG_COLS: usize = 180; // -180..178 step 2

fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// kc2g ionosonde stations → foEs contours (IDW onto a 2° grid, then
/// marching squares at 3/5/7/10/14 MHz).
pub fn parse_spore(text: &str, now: i64) -> Option<Contours> {
    let root: Value = serde_json::from_str(text).ok()?;
    let items = root.as_array()?;
    let mut c = Contours {
        ts: items
            .iter()
            .filter_map(|i| i.get("time")?.as_str().and_then(parse_ts))
            .max(),
        ..Default::default()
    };
    let cutoff = now - SPORE_MAX_AGE;
    let mut sta: Vec<(f64, f64, f64)> = Vec::new();
    for it in items {
        if sta.len() >= SPORE_MAX_STATIONS {
            break;
        }
        let Some(foes) = it.get("foes").and_then(Value::as_f64) else {
            continue;
        };
        if foes <= 0.0 {
            continue;
        }
        match it.get("time").and_then(Value::as_str).and_then(parse_ts) {
            Some(t) if t >= cutoff => {}
            _ => continue,
        }
        let Some(st) = it.get("station") else {
            continue;
        };
        let (Some(lat), Some(mut lon)) = (
            st.get("latitude").and_then(as_f64),
            st.get("longitude").and_then(as_f64),
        ) else {
            continue;
        };
        if !(-90.0..=90.0).contains(&lat) || !(-360.0..=360.0).contains(&lon) {
            continue;
        }
        if lon > 180.0 {
            lon -= 360.0;
        }
        sta.push((lat, lon, foes));
    }
    if sta.len() < 3 {
        // Not enough soundings: keep the timestamp so DATA shows the age.
        return Some(c);
    }
    let mut grid = vec![f32::NAN; SG_ROWS * SG_COLS];
    for r in 0..SG_ROWS {
        let glat = -90.0 + r as f64 * 2.0;
        for col in 0..SG_COLS {
            let glon = -180.0 + col as f64 * 2.0;
            let (mut ws, mut vs) = (0.0, 0.0);
            for &(la, lo, f) in &sta {
                let d = crate::proj::distance(glat, glon, la, lo);
                if d > SPORE_RADIUS_KM {
                    continue;
                }
                let w = 1.0 / d.max(1.0).powi(2);
                ws += w;
                vs += w * f;
            }
            if ws > 0.0 {
                grid[r * SG_COLS + col] = (vs / ws) as f32;
            }
        }
    }
    for &(level, col) in &SPORE_LEVELS {
        let color = rgb(col);
        c.legend.push((level as f64, color));
        for line in contour(&grid, level) {
            c.lines.push((line, color));
        }
    }
    Some(c)
}

/// Edge point on a 2° cell: 0 bottom, 1 right, 2 top, 3 left.
fn edge_pt(e: u8, r: usize, c: usize, v: [f32; 4], level: f32) -> (f64, f64) {
    let [v00, v10, v01, v11] = v;
    let lat0 = -90.0 + r as f64 * 2.0;
    let lon0 = -180.0 + c as f64 * 2.0;
    let t = |a: f32, b: f32| {
        if a == b {
            0.5
        } else {
            ((level - a) / (b - a)) as f64
        }
    };
    match e {
        0 => (lat0, lon0 + t(v00, v10) * 2.0),
        1 => (lat0 + t(v10, v11) * 2.0, lon0 + 2.0),
        2 => (lat0 + 2.0, lon0 + t(v01, v11) * 2.0),
        _ => (lat0 + t(v00, v01) * 2.0, lon0),
    }
}

fn contour(grid: &[f32], level: f32) -> Vec<Vec<(f64, f64)>> {
    const EDGES: [Option<(u8, u8)>; 16] = [
        None,
        Some((3, 0)),
        Some((0, 1)),
        Some((3, 1)),
        Some((1, 2)),
        None,
        Some((0, 2)),
        Some((3, 2)),
        Some((2, 3)),
        Some((2, 0)),
        None,
        Some((2, 1)),
        Some((1, 3)),
        Some((1, 0)),
        Some((0, 3)),
        None,
    ];
    let mut frags: Vec<[(f64, f64); 2]> = Vec::new();
    for r in 0..SG_ROWS - 1 {
        for c in 0..SG_COLS - 1 {
            let g = |rr: usize, cc: usize| grid[rr * SG_COLS + cc];
            let v = [g(r, c), g(r, c + 1), g(r + 1, c), g(r + 1, c + 1)];
            if v.iter().any(|x| x.is_nan()) {
                continue;
            }
            let [v00, v10, v01, v11] = v;
            let ci = (v00 >= level) as usize
                | ((v10 >= level) as usize) << 1
                | ((v11 >= level) as usize) << 2
                | ((v01 >= level) as usize) << 3;
            let mut push =
                |a: u8, b: u8| frags.push([edge_pt(a, r, c, v, level), edge_pt(b, r, c, v, level)]);
            if ci == 5 || ci == 10 {
                let above = (v00 + v10 + v01 + v11) * 0.25 >= level;
                match (ci, above) {
                    (5, true) => {
                        push(3, 2);
                        push(0, 1);
                    }
                    (5, false) => {
                        push(3, 0);
                        push(2, 1);
                    }
                    (_, true) => {
                        push(0, 3);
                        push(1, 2);
                    }
                    (_, false) => {
                        push(0, 1);
                        push(2, 3);
                    }
                }
            } else if let Some((a, b)) = EDGES[ci] {
                push(a, b);
            }
        }
    }
    chain(frags)
}

fn chain(frags: Vec<[(f64, f64); 2]>) -> Vec<Vec<(f64, f64)>> {
    const EPS: f64 = 1.01;
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS;
    let mut used = vec![false; frags.len()];
    let mut out = Vec::new();
    for seed in 0..frags.len() {
        if used[seed] {
            continue;
        }
        used[seed] = true;
        let mut line = std::collections::VecDeque::from(frags[seed].to_vec());
        loop {
            let tail = *line.back().unwrap();
            let hit = (0..frags.len())
                .find(|&f| !used[f] && (near(frags[f][0], tail) || near(frags[f][1], tail)));
            let Some(f) = hit else { break };
            used[f] = true;
            line.push_back(if near(frags[f][0], tail) {
                frags[f][1]
            } else {
                frags[f][0]
            });
        }
        loop {
            let head = *line.front().unwrap();
            let hit = (0..frags.len())
                .find(|&f| !used[f] && (near(frags[f][1], head) || near(frags[f][0], head)));
            let Some(f) = hit else { break };
            used[f] = true;
            line.push_front(if near(frags[f][1], head) {
                frags[f][0]
            } else {
                frags[f][1]
            });
        }
        out.push(line.into_iter().collect());
    }
    out
}

// ── Aurora ───────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct Aurora {
    /// 360 lon × 181 lat, indexed `lon * 181 + lat + 90`.
    pub values: Vec<u8>,
    pub ts: Option<i64>,
}

pub fn parse_aurora(text: &str) -> Option<Aurora> {
    let root: Value = serde_json::from_str(text).ok()?;
    let mut values = vec![0u8; 360 * 181];
    for t in root.get("coordinates")?.as_array()? {
        let (Some(lon), Some(lat), Some(v)) = (
            t.get(0).and_then(Value::as_f64),
            t.get(1).and_then(Value::as_f64),
            t.get(2).and_then(Value::as_f64),
        ) else {
            continue;
        };
        let lon = (lon as i64).rem_euclid(360) as usize;
        let li = lat as i64 + 90;
        if !(0..=180).contains(&li) {
            continue;
        }
        values[lon * 181 + li as usize] = v.clamp(0.0, 255.0) as u8;
    }
    let ts = root
        .get("Observation Time")
        .and_then(Value::as_str)
        .and_then(parse_ts);
    Some(Aurora { values, ts })
}

impl Aurora {
    /// Probability → alpha (0–5 % hidden, ramps to 0.5 at 50 %, 0.75 at 100 %).
    pub fn alpha(&self, lat: f64, lon: f64) -> f32 {
        let lon = lon.rem_euclid(360.0);
        let mut ilon = (lon + 0.5) as usize;
        if ilon >= 360 {
            ilon = 0;
        }
        let ilat = ((lat + 90.0 + 0.5) as i64).clamp(0, 180) as usize;
        let v = self.values[ilon * 181 + ilat] as f32;
        if v <= 5.0 {
            0.0
        } else if v <= 50.0 {
            (v - 5.0) / 45.0 * 0.5
        } else {
            0.5 + (v - 50.0) / 50.0 * 0.25
        }
    }
}

// ── DRAP ─────────────────────────────────────────────────────────────

pub const DRAP_ROWS: usize = 90; // lat 89 .. -89 step -2
pub const DRAP_COLS: usize = 90; // lon -178 .. 178 step 4

#[derive(Clone)]
pub struct Drap {
    pub values: Vec<f32>,
    pub peak_mhz: f32,
    pub ts: Option<i64>,
}

pub fn parse_drap(text: &str) -> Option<Drap> {
    let ts = text.find("Product Valid At").and_then(|i| {
        let rest = &text[i..];
        rest.find(':')
            .and_then(|c| parse_ts(rest[c + 1..].lines().next()?))
    });
    let mut values = vec![0f32; DRAP_ROWS * DRAP_COLS];
    let mut row = 0;
    for line in text.lines() {
        if row >= DRAP_ROWS {
            break;
        }
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut toks = l
            .split(|c: char| c.is_whitespace() || c == '|')
            .filter(|t| !t.is_empty());
        let Some(first) = toks.next().and_then(|t| t.parse::<f64>().ok()) else {
            continue;
        };
        if row == 0 && first < -90.0 {
            continue; // longitude header
        }
        for (col, t) in toks.take(DRAP_COLS).enumerate() {
            let Ok(v) = t.parse::<f32>() else { break };
            values[row * DRAP_COLS + col] = v;
        }
        row += 1;
    }
    if row < DRAP_ROWS {
        return None;
    }
    let peak_mhz = values.iter().cloned().fold(0.0, f32::max);
    Some(Drap {
        values,
        peak_mhz,
        ts,
    })
}

impl Drap {
    /// Bilinear HAF lookup → alpha (0.5/3/10/30 MHz breakpoints).
    pub fn alpha(&self, lat: f64, mut lon: f64) -> f32 {
        if lon > 180.0 {
            lon -= 360.0;
        }
        if lon < -180.0 {
            lon += 360.0;
        }
        let cf = ((lon + 178.0) / 4.0).clamp(0.0, DRAP_COLS as f64 - 1.001);
        let rf = ((89.0 - lat) / 2.0).clamp(0.0, DRAP_ROWS as f64 - 1.001);
        let (c0, r0) = (cf as usize, rf as usize);
        let (c1, r1) = ((c0 + 1).min(DRAP_COLS - 1), (r0 + 1).min(DRAP_ROWS - 1));
        let (fc, fr) = ((cf - c0 as f64) as f32, (rf - r0 as f64) as f32);
        let g = |r: usize, c: usize| self.values[r * DRAP_COLS + c];
        let v = g(r0, c0) * (1.0 - fc) * (1.0 - fr)
            + g(r0, c1) * fc * (1.0 - fr)
            + g(r1, c0) * (1.0 - fc) * fr
            + g(r1, c1) * fc * fr;
        if v <= 0.5 {
            0.0
        } else if v <= 3.0 {
            (v - 0.5) / 2.5 * 0.2
        } else if v <= 10.0 {
            0.2 + (v - 3.0) / 7.0 * 0.25
        } else {
            (0.45 + (v - 10.0) / 20.0 * 0.25).min(0.7)
        }
    }
}

// ── Scalar indices ───────────────────────────────────────────────────

/// A value with the feed's own timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stamped<T> {
    pub v: T,
    pub ts: Option<i64>,
}

/// Planetary Kp: array of objects (new) or array of rows with a header (old).
pub fn parse_kp(text: &str) -> Option<Stamped<f64>> {
    let root: Value = serde_json::from_str(text).ok()?;
    let a = root.as_array()?;
    let last = a.last()?;
    if last.is_object() {
        return Some(Stamped {
            v: json_num(last, &["Kp", "kp_index", "kp"])?,
            ts: json_time(last, &["time_tag"]),
        });
    }
    let row = last.as_array()?;
    if a.len() < 2 || row.len() < 2 {
        return None;
    }
    Some(Stamped {
        v: as_f64(&row[1])?,
        ts: row[0].as_str().and_then(parse_ts),
    })
}

fn scalar(text: &str, keys: &[&str]) -> Option<Stamped<f64>> {
    let root: Value = serde_json::from_str(text).ok()?;
    let o = last_object(&root)?;
    Some(Stamped {
        v: json_num(o, keys)?,
        ts: json_time(o, &["time_tag", "TimeStamp"]),
    })
}

pub fn parse_bz(text: &str) -> Option<Stamped<f64>> {
    scalar(text, &["bz_gsm", "Bz"])
}

pub fn parse_sfu(text: &str) -> Option<Stamped<f64>> {
    scalar(text, &["flux", "Flux"])
}

pub fn parse_wind(text: &str) -> Option<Stamped<f64>> {
    scalar(text, &["proton_speed", "WindSpeed"]).filter(|s| s.v > 0.0)
}

/// Sunspot number from the last data row of daily-solar-indices.txt.
pub fn parse_ssn(text: &str) -> Option<Stamped<i64>> {
    let line = text
        .lines()
        .map(str::trim_start)
        .rfind(|l| {
            let b = l.as_bytes();
            b.len() >= 4 && (b'1'..=b'2').contains(&b[0]) && b[1..4].iter().all(u8::is_ascii_digit)
        })?;
    let n: Vec<i64> = line
        .split_whitespace()
        .take(5)
        .map_while(|t| t.parse().ok())
        .collect();
    (n.len() == 5).then(|| Stamped {
        v: n[4],
        ts: parse_ts(line),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scales {
    pub r: i32,
    pub s: i32,
    pub g: i32,
}

pub fn parse_scales(text: &str) -> Option<Stamped<Scales>> {
    let root: Value = serde_json::from_str(text).ok()?;
    let cur = root.get("0")?;
    let get = |k: &str| {
        cur.get(k)
            .and_then(|o| o.get("Scale"))
            .and_then(Value::as_str)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    };
    let ts = match (
        cur.get("DateStamp").and_then(Value::as_str),
        cur.get("TimeStamp").and_then(Value::as_str),
    ) {
        (Some(d), Some(t)) => parse_ts(&format!("{d} {t}")),
        _ => None,
    };
    Some(Stamped {
        v: Scales {
            r: get("R"),
            s: get("S"),
            g: get("G"),
        },
        ts,
    })
}

/// Latest GOES X-ray flare class (first element of the array).
pub fn parse_xray(text: &str) -> Option<Stamped<String>> {
    let root: Value = serde_json::from_str(text).ok()?;
    let it = if root.is_array() { root.get(0)? } else { &root };
    let class = it.get("max_class")?.as_str()?.to_string();
    Some(Stamped {
        v: class,
        ts: it
            .get("time_tag")
            .and_then(Value::as_str)
            .and_then(parse_ts),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChHss {
    pub active: bool,
    pub forecast: bool,
}

/// Coronal-hole high-speed stream mentions in the SWPC forecast discussion:
/// in the Solar Wind ".24 hr Summary" → active, in ".Forecast" → expected.
pub fn parse_chhss(text: &str) -> Stamped<ChHss> {
    let low = text.to_ascii_lowercase();
    let ts = low.find(":issued:").and_then(|i| parse_ts(&text[i + 8..]));
    let mut h = ChHss::default();
    if let Some(sw) = low.find("solar wind") {
        let next = low[sw + 10..]
            .find("\ngeospace")
            .map_or(low.len(), |i| sw + 10 + i);
        let find = |from: usize, pat: &str| low[from..].find(pat).map(|i| from + i);
        let summary = find(sw, ".24 hr summary");
        let forecast = find(sw, ".forecast");
        let mentions = |from: usize, end: usize| {
            [find(from, "ch hss"), find(from, "coronal hole")]
                .iter()
                .flatten()
                .any(|&m| m < end)
        };
        if let Some(s) = summary.filter(|&s| s < next) {
            h.active = mentions(s, forecast.unwrap_or(next));
        }
        if let Some(f) = forecast.filter(|&f| f < next) {
            h.forecast = mentions(f, next);
        }
    }
    Stamped { v: h, ts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(parse_ts("2026-03-14 18:29 UTC"), Some(1773512940));
        assert_eq!(parse_ts("2026-03-14T18:29:00Z"), Some(1773512940));
        assert_eq!(parse_ts("2026 Mar 14 1829 UTC"), Some(1773512940));
        assert_eq!(parse_ts("2026 03 14   140"), Some(1773446400));
        assert_eq!(parse_ts("garbage"), None);
    }

    #[test]
    fn kp_both_shapes() {
        let new = r#"[{"time_tag":"2026-03-14T18:00:00","Kp":2.33}]"#;
        assert_eq!(parse_kp(new).unwrap().v, 2.33);
        let old = r#"[["time_tag","Kp"],["2026-03-14 18:00:00.000","3.67"]]"#;
        let k = parse_kp(old).unwrap();
        assert_eq!(k.v, 3.67);
        assert!(k.ts.is_some());
        assert!(parse_kp(r#"[["time_tag","Kp"]]"#).is_none());
    }

    #[test]
    fn scalars_both_shapes() {
        assert_eq!(
            parse_bz(r#"[{"bt":5,"bz_gsm":-2.5,"time_tag":"2026-03-14T18:00:00"}]"#)
                .unwrap()
                .v,
            -2.5
        );
        assert_eq!(
            parse_bz(r#"{"Bt":"5","Bz":"-2","TimeStamp":"2026-03-14 18:00:00"}"#)
                .unwrap()
                .v,
            -2.0
        );
        assert_eq!(
            parse_sfu(r#"[{"flux":107,"time_tag":"x"}]"#).unwrap().v,
            107.0
        );
        assert!(parse_wind(r#"[{"proton_speed":0}]"#).is_none());
        assert_eq!(parse_wind(r#"{"WindSpeed":"675"}"#).unwrap().v, 675.0);
    }

    #[test]
    fn ssn_last_row() {
        let t = ":Product: x\n# comment\n2026 03 12   140    98   1230 x\n2026 03 13   145   102   1300 x\n";
        let s = parse_ssn(t).unwrap();
        assert_eq!(s.v, 102);
        assert_eq!(s.ts, parse_ts("2026 03 13"));
    }

    #[test]
    fn scales_and_xray() {
        let s = r#"{"0":{"DateStamp":"2026-03-14","TimeStamp":"18:31:00","R":{"Scale":"1"},"S":{"Scale":"0"},"G":{"Scale":"2"}}}"#;
        assert_eq!(parse_scales(s).unwrap().v, Scales { r: 1, s: 0, g: 2 });
        let x = r#"[{"time_tag":"2026-03-14T10:00:00Z","max_class":"M1.2"}]"#;
        assert_eq!(parse_xray(x).unwrap().v, "M1.2");
    }

    #[test]
    fn chhss_sections() {
        let t = ":Issued: 2026 Mar 14 1230 UTC\nSolar Wind\n.24 hr Summary...\nCH HSS influence continued.\n.Forecast...\nNominal.\nGeospace\n.Forecast...\ncoronal hole later.\n";
        let h = parse_chhss(t);
        assert!(h.v.active && !h.v.forecast);
        assert!(h.ts.is_some());
        let t2 = "Solar Wind\n.24 hr Summary...\nNominal.\n.Forecast...\nA coronal hole HSS is expected.\nGeospace\n";
        let h2 = parse_chhss(t2).v;
        assert!(!h2.active && h2.forecast);
    }

    #[test]
    fn drap_grid() {
        let mut t = String::from("# Product Valid At : 2026-03-14 18:29 UTC\n#\n");
        t.push_str("  -178 -174\n ---\n");
        for r in 0..DRAP_ROWS {
            let lat = 89 - 2 * r as i32;
            let vals: Vec<String> = (0..DRAP_COLS)
                .map(|c| {
                    if r == 10 && c == 5 {
                        "12.5".into()
                    } else {
                        "0".into()
                    }
                })
                .collect();
            t.push_str(&format!("{lat:4} | {}\n", vals.join(" ")));
        }
        let d = parse_drap(&t).unwrap();
        assert_eq!(d.peak_mhz, 12.5);
        assert_eq!(d.ts, Some(1773512940));
        assert!(d.alpha(69.0, -158.0) > 0.45);
        assert_eq!(d.alpha(0.0, 0.0), 0.0);
    }

    #[test]
    fn aurora_alpha() {
        let a = parse_aurora(r#"{"Observation Time":"2026-03-14T18:00:00Z","coordinates":[[10,65,80],[-20,-70,30]]}"#).unwrap();
        assert!((a.alpha(65.0, 10.0) - (0.5 + 30.0 / 50.0 * 0.25)).abs() < 1e-6);
        assert!(a.alpha(-70.0, 340.0) > 0.0);
        assert_eq!(a.alpha(0.0, 0.0), 0.0);
    }

    #[test]
    fn muf_features() {
        let j = r##"{"features":[
          {"geometry":{"type":"LineString","coordinates":[[0,10],[5,12],[10,14]]},"properties":{"stroke":"#ff0000","level-value":15}},
          {"geometry":{"type":"LineString","coordinates":[[0,20],[5,22]]},"properties":{"stroke":"#00ff00","level-value":9}},
          {"geometry":{"type":"Point","coordinates":[0,0]},"properties":{}}]}"##;
        let c = parse_muf(j).unwrap();
        assert_eq!(c.lines.len(), 2);
        assert_eq!(c.lines[0].0[0], (10.0, 0.0));
        assert_eq!(
            c.legend.iter().map(|l| l.0).collect::<Vec<_>>(),
            vec![9.0, 15.0]
        );
    }

    #[test]
    fn spore_contours_closed_blob() {
        let now = 1_773_500_000;
        let t = parse_ts_inv(now - 600);
        let mk = |lat: f64, lon: f64, f: f64| {
            format!(
                r#"{{"foes":{f},"time":"{t}","station":{{"latitude":"{lat}","longitude":"{lon}"}}}}"#
            )
        };
        let j = format!(
            "[{},{},{},{}]",
            mk(45.0, 10.0, 12.0),
            mk(50.0, 20.0, 2.0),
            mk(40.0, 0.0, 6.0),
            r#"{"foes":9,"time":"2015-01-01 00:00:00","station":{"latitude":"0","longitude":"0"}}"#
        );
        let c = parse_spore(&j, now).unwrap();
        assert_eq!(c.ts, Some(now - 600));
        assert_eq!(c.legend.len(), 5);
        // Values span 2..12 MHz → contours at 3, 5, 7 and 10 MHz, none at 14.
        let lv: std::collections::BTreeSet<_> = c.lines.iter().map(|l| l.1.to_array()).collect();
        assert_eq!(lv.len(), 4);
        assert!(!lv.contains(&rgb(0xff2222).to_array()));
        for (pts, _) in &c.lines {
            assert!(pts.iter().all(|&(la, _)| la > 15.0 && la < 75.0));
        }
    }

    fn parse_ts_inv(t: i64) -> String {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    }
}
