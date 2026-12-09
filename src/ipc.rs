//! Target FIFO, wire-compatible with azMapGTK:
//! `$XDG_RUNTIME_DIR/azmap-target.fifo`, one line per update:
//! `lat,lon,name|station|freq kHz|country|site|lang|target`
//! (swlsched's `m` and `t` keys write these).

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

#[derive(Clone, Debug, PartialEq)]
pub struct TargetMsg {
    pub lat: f64,
    pub lon: f64,
    pub name: String,
    pub detail: Option<String>,
}

pub fn parse_line(line: &str) -> Option<TargetMsg> {
    let mut it = line.splitn(3, ',');
    let lat: f64 = it.next()?.trim().parse().ok()?;
    let lon: f64 = it.next()?.trim().parse().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let rest = it.next().unwrap_or("");
    let (name, detail) = match rest.split_once('|') {
        Some((n, d)) => (n, Some(d.to_string())),
        None => (rest, None),
    };
    Some(TargetMsg {
        lat,
        lon,
        name: name.chars().take(63).collect(),
        detail,
    })
}

/// `STN: …` style lines from a `station|freq|country|site|lang|target` detail.
pub fn detail_lines(detail: &str) -> Vec<String> {
    const LABELS: [&str; 6] = ["STN", "FREQ", "CTRY", "SITE", "LANG", "TGT"];
    detail
        .split('|')
        .zip(LABELS)
        .filter(|(v, _)| !v.trim().is_empty())
        .map(|(v, l)| format!("{l}: {}", v.trim().to_uppercase()))
        .collect()
}

pub fn fifo_path() -> PathBuf {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })),
    };
    dir.join("azmap-target.fifo")
}

/// Create the FIFO and read it on a thread. The FIFO is opened read-write
/// so the reader never sees EOF when a writer closes.
pub fn listen(repaint: Option<egui::Context>) -> Option<Receiver<TargetMsg>> {
    listen_at(&fifo_path(), repaint)
}

pub fn listen_at(
    path: &std::path::Path,
    repaint: Option<egui::Context>,
) -> Option<Receiver<TargetMsg>> {
    let c = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    unsafe {
        libc::unlink(c.as_ptr());
        if libc::mkfifo(c.as_ptr(), 0o600) != 0 {
            eprintln!("Warning: cannot create {}", path.display());
            return None;
        }
        let fd = libc::open(
            c.as_ptr(),
            libc::O_RDWR | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        );
        if fd < 0 {
            return None;
        }
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd, &mut st) != 0 || st.st_mode & libc::S_IFMT != libc::S_IFIFO {
            libc::close(fd);
            return None;
        }
        let file = std::fs::File::from_raw_fd(fd);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(file);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if buf.len() > 512 {
                    continue;
                }
                let line = String::from_utf8_lossy(&buf);
                if let Some(m) = parse_line(line.trim_end()) {
                    if tx.send(m).is_err() {
                        break;
                    }
                    if let Some(c) = &repaint {
                        c.request_repaint();
                    }
                }
            }
        });
        Some(rx)
    }
}

pub fn remove_fifo() {
    let _ = std::fs::remove_file(fifo_path());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format() {
        let m = parse_line("52.3,5.1,R. Netherlands|R. Netherlands|6020 kHz|HOL|Flevoland|E|NAm")
            .unwrap();
        assert_eq!((m.lat, m.lon), (52.3, 5.1));
        assert_eq!(m.name, "R. Netherlands");
        let d = detail_lines(m.detail.as_deref().unwrap());
        assert_eq!(d[0], "STN: R. NETHERLANDS");
        assert_eq!(d[1], "FREQ: 6020 KHZ");
        assert_eq!(d.len(), 6);
        let p = parse_line("1.5,-2.5,Plain").unwrap();
        assert_eq!((p.name.as_str(), p.detail), ("Plain", None));
        assert!(parse_line("91,0,x").is_none());
        assert!(parse_line("garbage").is_none());
        assert_eq!(detail_lines("A||C").len(), 2);
    }

    #[test]
    fn fifo_roundtrip() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("swlmap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.fifo");
        let rx = listen_at(&path, None).unwrap();
        // Two writers, as swlsched opens, writes one line and closes each time.
        for line in ["10,20,First|S|1 kHz|C|Si|L|T\n", "-33.9,18.4,Second\n"] {
            let mut w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            w.write_all(line.as_bytes()).unwrap();
        }
        let t = std::time::Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(t).unwrap().name, "First");
        let m = rx.recv_timeout(t).unwrap();
        assert_eq!((m.lat, m.lon, m.name.as_str()), (-33.9, 18.4, "Second"));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
