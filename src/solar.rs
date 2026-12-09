//! Subsolar point and solar zenith angle (azMapGTK `solar.c`).

use chrono::{DateTime, Datelike, Timelike, Utc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subsolar {
    pub lat: f64,
    pub lon: f64,
}

pub fn subsolar(t: DateTime<Utc>) -> Subsolar {
    let hours = t.hour() as f64 + t.minute() as f64 / 60.0 + t.second() as f64 / 3600.0;
    let day = t.ordinal0() as f64 + hours / 24.0;
    let lat = -23.44 * (2.0 * std::f64::consts::PI * (day + 10.0) / 365.25).cos();
    let mut lon = -(hours - 12.0) * 15.0;
    while lon > 180.0 {
        lon -= 360.0;
    }
    while lon < -180.0 {
        lon += 360.0;
    }
    Subsolar { lat, lon }
}

/// Angular distance from the subsolar point, degrees (>90 = night).
pub fn zenith_deg(sun: Subsolar, lat: f64, lon: f64) -> f64 {
    let (a, b) = (lat.to_radians(), sun.lat.to_radians());
    let c = a.sin() * b.sin() + a.cos() * b.cos() * (lon - sun.lon).to_radians().cos();
    c.clamp(-1.0, 1.0).acos().to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn noon_utc_equinox() {
        let s = subsolar(Utc.with_ymd_and_hms(2026, 3, 20, 12, 0, 0).unwrap());
        assert!(s.lon.abs() < 1e-9);
        assert!(s.lat.abs() < 1.5, "{}", s.lat);
        assert!(zenith_deg(s, 0.0, 180.0) > 178.0);
    }
}
