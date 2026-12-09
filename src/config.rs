//! `key = value` config compatible with azMapGTK's `azmap.conf`.
//!
//! Lives at `$XDG_CONFIG_HOME/swlmap/swlmap.conf` (mode 0600, it may hold
//! QRZ credentials). On first run it is copied from `~/.config/azmap.conf`
//! when that exists, so QTH, credentials and the last session carry over.
//! Session state is merge-written on exit, keeping comments and order.

use crate::proj::Mode;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const DEFAULT_CONFIG: &str = "# swlmap configuration (same keys as azMap-GTK's azmap.conf)

# Your station: callsign and QTH coordinates in decimal degrees
# (positive lat = north, positive lon = east).
name = NOCALL
lat = 0.0
lon = 90.0

# QRZ.com XML API credentials; leave empty to disable callsign lookup.
qrz_user =
qrz_pass =

# Target and view state are written back here automatically on exit.
";

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub name: String,
    pub qth: Option<(f64, f64)>,
    pub qrz_user: String,
    pub qrz_pass: String,
    pub target: Option<(f64, f64)>,
    pub target_name: String,
    pub view: Option<View>,
    pub window: Option<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom_km: f32,
    pub pan: (f32, f32),
    pub mode: Mode,
    pub center: (f64, f64),
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_home() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(".config"),
    }
}

/// Path of the config file, created (from azmap.conf or defaults) if absent.
pub fn ensure_file() -> PathBuf {
    let dir = config_home().join("swlmap");
    let file = dir.join("swlmap.conf");
    if !file.exists() {
        let _ = fs::create_dir_all(&dir);
        let legacy = home().join(".config/azmap.conf");
        let text = fs::read_to_string(&legacy).unwrap_or_else(|_| DEFAULT_CONFIG.to_string());
        if write_private(&file, &text).is_ok() {
            eprintln!("Created configuration: {}", file.display());
        }
    }
    file
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

/// Decimal number accepting `.` or `,` as the separator.
pub fn parse_num(s: &str) -> Option<f64> {
    let s = s.trim();
    s.parse()
        .ok()
        .or_else(|| s.replacen(',', ".", 1).parse().ok())
        .filter(|v: &f64| v.is_finite())
}

fn split_kv(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
        return None;
    }
    let (k, v) = t.split_once('=')?;
    Some((k.trim(), v.trim()))
}

pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    let (mut lat, mut lon, mut tlat, mut tlon) = (None, None, None, None);
    let (mut zoom, mut px, mut py, mut mode, mut vlat, mut vlon) =
        (None, 0.0, 0.0, None, None, None);
    let (mut ww, mut wh) = (0.0, 0.0);
    for (k, v) in text.lines().filter_map(split_kv) {
        let num = parse_num(v);
        match k {
            "name" => c.name = v.to_string(),
            "lat" => lat = num,
            "lon" => lon = num,
            "qrz_user" => c.qrz_user = v.to_string(),
            "qrz_pass" => c.qrz_pass = v.to_string(),
            "target_lat" => tlat = num,
            "target_lon" => tlon = num,
            "target_name" => c.target_name = v.to_string(),
            "view_zoom_km" => zoom = num,
            "view_pan_x" => px = num.unwrap_or(0.0),
            "view_pan_y" => py = num.unwrap_or(0.0),
            "view_proj_mode" => mode = Some(Mode::from_conf(v)),
            "view_center_lat" => vlat = num,
            "view_center_lon" => vlon = num,
            "window_w" => ww = num.unwrap_or(0.0),
            "window_h" => wh = num.unwrap_or(0.0),
            _ => {}
        }
    }
    c.qth = lat.zip(lon);
    c.target = tlat.zip(tlon);
    if let (Some(z), Some(m), Some(la), Some(lo)) = (zoom, mode, vlat, vlon) {
        c.view = Some(View {
            zoom_km: z as f32,
            pan: (px as f32, py as f32),
            mode: m,
            center: (la, lo),
        });
    }
    if ww > 0.0 && wh > 0.0 {
        c.window = Some((ww as f32, wh as f32));
    }
    c
}

pub fn load(path: &Path) -> Config {
    if let Ok(meta) = fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o044 != 0 {
            eprintln!(
                "Warning: {} is readable by other users; consider: chmod 600 {}",
                path.display(),
                path.display()
            );
        }
    }
    fs::read_to_string(path)
        .map(|t| parse(&t))
        .unwrap_or_default()
}

pub struct SessionState {
    pub target: (f64, f64),
    pub target_name: String,
    pub view: View,
    pub window: (f32, f32),
}

/// Replace or append the session keys in `text`, leaving everything else.
pub fn merge_state(text: &str, s: &SessionState) -> String {
    let name = s.target_name.replace(['\n', '\r'], " ");
    let vals: Vec<(&str, String)> = vec![
        ("target_lat", format!("{:.6}", s.target.0)),
        ("target_lon", format!("{:.6}", s.target.1)),
        ("target_name", name),
        ("view_zoom_km", format!("{:.2}", s.view.zoom_km)),
        ("view_pan_x", format!("{:.2}", s.view.pan.0)),
        ("view_pan_y", format!("{:.2}", s.view.pan.1)),
        ("view_proj_mode", s.view.mode.conf_name().to_string()),
        ("view_center_lat", format!("{:.6}", s.view.center.0)),
        ("view_center_lon", format!("{:.6}", s.view.center.1)),
        ("window_w", format!("{}", s.window.0.round() as i64)),
        ("window_h", format!("{}", s.window.1.round() as i64)),
    ];
    let mut written = vec![false; vals.len()];
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| {
            if let Some((k, _)) = split_kv(l)
                && let Some(i) = vals.iter().position(|(vk, _)| *vk == k)
            {
                written[i] = true;
                return format!("{k} = {}", vals[i].1);
            }
            l.to_string()
        })
        .collect();
    if written.iter().any(|w| !w) && lines.last().is_some_and(|l| !l.is_empty()) {
        lines.push(String::new());
    }
    for (i, (k, v)) in vals.iter().enumerate() {
        if !written[i] {
            lines.push(format!("{k} = {v}"));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

pub fn save_state(path: &Path, s: &SessionState) {
    let text = fs::read_to_string(path).unwrap_or_default();
    if let Err(e) = write_private(path, &merge_state(&text, s)) {
        eprintln!("Warning: cannot save {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_merge() {
        let t = "# c\nname = VE2ABC\nlat = 45,5\nlon=-73.6\nqrz_user = x\nview_proj_mode = ortho\nview_zoom_km = 9000\nview_center_lat = 10\nview_center_lon = 20\n";
        let c = parse(t);
        assert_eq!(c.qth, Some((45.5, -73.6)));
        assert_eq!(c.name, "VE2ABC");
        let v = c.view.unwrap();
        assert_eq!(v.mode, Mode::Ortho);
        assert_eq!(v.zoom_km, 9000.0);
        let s = SessionState {
            target: (1.0, 2.0),
            target_name: "A\nB".into(),
            view: View {
                zoom_km: 100.0,
                pan: (0.0, 0.0),
                mode: Mode::Mercator,
                center: (3.0, 4.0),
            },
            window: (1060.0, 800.0),
        };
        let m = merge_state(t, &s);
        assert!(m.starts_with("# c\nname = VE2ABC\nlat = 45,5\n"));
        assert!(m.contains("view_proj_mode = mercator\n"));
        assert!(m.contains("target_name = A B\n"));
        assert_eq!(m.matches("view_zoom_km").count(), 1);
        let c2 = parse(&m);
        assert_eq!(c2.target, Some((1.0, 2.0)));
        assert_eq!(c2.window, Some((1060.0, 800.0)));
        assert_eq!(c2.view.unwrap().center, (3.0, 4.0));
        // Idempotent.
        assert_eq!(merge_state(&m, &s), m);
    }
}
