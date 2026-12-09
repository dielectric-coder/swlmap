//! Map projections in kilometre space, ported from azMapGTK `projection.c`.
//!
//! All three projections share one centre (lat/lon). Output is in km with
//! +x east and +y north, the origin at the projection centre.

use std::f64::consts::PI;

pub const EARTH_R: f64 = 6371.0;
pub const MERC_MAX_LAT: f64 = 85.05;
const D2R: f64 = PI / 180.0;
const R2D: f64 = 180.0 / PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Azeq,
    Ortho,
    Mercator,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Azeq => "AZEQ",
            Mode::Ortho => "ORTHO",
            Mode::Mercator => "MERC",
        }
    }
    pub fn next(self) -> Mode {
        match self {
            Mode::Azeq => Mode::Ortho,
            Mode::Ortho => Mode::Mercator,
            Mode::Mercator => Mode::Azeq,
        }
    }
    pub fn conf_name(self) -> &'static str {
        match self {
            Mode::Azeq => "azeq",
            Mode::Ortho => "ortho",
            Mode::Mercator => "mercator",
        }
    }
    pub fn from_conf(s: &str) -> Mode {
        match s {
            "ortho" => Mode::Ortho,
            "mercator" => Mode::Mercator,
            _ => Mode::Azeq,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub mode: Mode,
    pub clat: f64,
    pub clon: f64,
}

impl Projection {
    pub fn new(mode: Mode, clat: f64, clon: f64) -> Self {
        Self { mode, clat, clon }
    }

    /// Radius of the projected earth disc (ORTHO: R, AZEQ/MERC: πR).
    pub fn radius(&self) -> f64 {
        match self.mode {
            Mode::Ortho => EARTH_R,
            _ => PI * EARTH_R,
        }
    }

    /// Forward projection. `None` for ORTHO back-hemisphere points.
    pub fn forward(&self, lat: f64, lon: f64) -> Option<(f64, f64)> {
        let (lat_r, clat_r) = (lat * D2R, self.clat * D2R);
        let mut dlon = (lon - self.clon) * D2R;
        if self.mode == Mode::Mercator {
            let lat_c = lat.clamp(-MERC_MAX_LAT, MERC_MAX_LAT) * D2R;
            while dlon > PI {
                dlon -= 2.0 * PI;
            }
            while dlon < -PI {
                dlon += 2.0 * PI;
            }
            return Some((
                EARTH_R * dlon,
                EARTH_R * (PI / 4.0 + lat_c / 2.0).tan().ln(),
            ));
        }
        let (sl, cl) = lat_r.sin_cos();
        let (scl, ccl) = clat_r.sin_cos();
        let (sd, cd) = dlon.sin_cos();
        let cos_c = (scl * sl + ccl * cl * cd).clamp(-1.0, 1.0);
        let k = match self.mode {
            Mode::Ortho => {
                if cos_c <= 0.0 {
                    return None;
                }
                EARTH_R
            }
            _ => {
                let c = cos_c.acos();
                if c < 1e-10 {
                    return Some((0.0, 0.0));
                }
                c / c.sin() * EARTH_R
            }
        };
        Some((k * cl * sd, k * (ccl * sl - scl * cl * cd)))
    }

    /// Forward projection that never fails: ORTHO back-side points are
    /// pushed onto the limb along their bearing.
    pub fn forward_clamped(&self, lat: f64, lon: f64) -> (f64, f64) {
        if let Some(p) = self.forward(lat, lon) {
            return p;
        }
        let (lat_r, clat_r) = (lat * D2R, self.clat * D2R);
        let dlon = (lon - self.clon) * D2R;
        let x = lat_r.cos() * dlon.sin();
        let y = clat_r.cos() * lat_r.sin() - clat_r.sin() * lat_r.cos() * dlon.cos();
        let n = (x * x + y * y).sqrt();
        if n < 1e-12 {
            return (EARTH_R, 0.0);
        }
        (EARTH_R * x / n, EARTH_R * y / n)
    }

    /// Inverse projection (km → lat/lon). `None` outside the earth.
    pub fn inverse(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        if self.mode == Mode::Mercator {
            let mut lon = x / EARTH_R * R2D + self.clon;
            while lon > 180.0 {
                lon -= 360.0;
            }
            while lon < -180.0 {
                lon += 360.0;
            }
            let lat = (2.0 * (y / EARTH_R).exp().atan() - PI / 2.0) * R2D;
            return Some((lat, lon));
        }
        let rho = (x * x + y * y).sqrt();
        if rho < 1e-10 {
            return Some((self.clat, self.clon));
        }
        let c = match self.mode {
            Mode::Ortho => {
                if rho > EARTH_R {
                    return None;
                }
                (rho / EARTH_R).asin()
            }
            _ => {
                let c = rho / EARTH_R;
                if c > PI {
                    return None;
                }
                c
            }
        };
        let (sc, cc) = c.sin_cos();
        let clat_r = self.clat * D2R;
        let (scl, ccl) = clat_r.sin_cos();
        let lat = (cc * scl + y * sc * ccl / rho).clamp(-1.0, 1.0).asin();
        let lon = if (self.clat.abs() - 90.0).abs() < 1e-10 {
            self.clon * D2R + x.atan2(if self.clat > 0.0 { -y } else { y })
        } else {
            self.clon * D2R + (x * sc).atan2(rho * ccl * cc - y * scl * sc)
        };
        let mut lon = lon * R2D;
        while lon > 180.0 {
            lon -= 360.0;
        }
        while lon < -180.0 {
            lon += 360.0;
        }
        Some((lat * R2D, lon))
    }
}

/// Projected y of the Mercator latitude limit.
pub fn mercator_ymax() -> f64 {
    EARTH_R * (PI / 4.0 + MERC_MAX_LAT * D2R / 2.0).tan().ln()
}

/// Great-circle distance in km (haversine).
pub fn distance(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1 * D2R, lat2 * D2R);
    let dp = p2 - p1;
    let dl = (lon2 - lon1) * D2R;
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * EARTH_R * a.sqrt().min(1.0).asin()
}

/// Initial great-circle bearing in degrees, [0, 360).
pub fn azimuth(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1 * D2R, lat2 * D2R);
    let dl = (lon2 - lon1) * D2R;
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (y.atan2(x) * R2D).rem_euclid(360.0)
}

/// Point reached travelling `dist_km` from (lat, lon) on bearing `brg_deg`.
pub fn destination(lat: f64, lon: f64, brg_deg: f64, dist_km: f64) -> (f64, f64) {
    let (p1, l1) = (lat * D2R, lon * D2R);
    let d = dist_km / EARTH_R;
    let b = brg_deg * D2R;
    let p2 = (p1.sin() * d.cos() + p1.cos() * d.sin() * b.cos())
        .clamp(-1.0, 1.0)
        .asin();
    let l2 = l1 + (b.sin() * d.sin() * p1.cos()).atan2(d.cos() - p1.sin() * p2.sin());
    let mut lon2 = l2 * R2D;
    while lon2 > 180.0 {
        lon2 -= 360.0;
    }
    while lon2 < -180.0 {
        lon2 += 360.0;
    }
    (p2 * R2D, lon2)
}

/// Points along the great circle from 1 to 2, `n` segments.
pub fn great_circle(lat1: f64, lon1: f64, lat2: f64, lon2: f64, n: usize) -> Vec<(f64, f64)> {
    let (p1, l1, p2, l2) = (lat1 * D2R, lon1 * D2R, lat2 * D2R, lon2 * D2R);
    let cos_d = (p1.sin() * p2.sin() + p1.cos() * p2.cos() * (l2 - l1).cos()).clamp(-1.0, 1.0);
    let d = cos_d.acos();
    if d < 1e-10 {
        return vec![(lat1, lon1)];
    }
    let sd = d.sin();
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let a = ((1.0 - t) * d).sin() / sd;
            let b = (t * d).sin() / sd;
            let x = a * p1.cos() * l1.cos() + b * p2.cos() * l2.cos();
            let y = a * p1.cos() * l1.sin() + b * p2.cos() * l2.sin();
            let z = a * p1.sin() + b * p2.sin();
            (z.atan2((x * x + y * y).sqrt()) * R2D, y.atan2(x) * R2D)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_modes() {
        for mode in [Mode::Azeq, Mode::Ortho, Mode::Mercator] {
            let p = Projection::new(mode, 45.5, -73.6);
            for &(lat, lon) in &[(48.85, 2.35), (35.0, 139.0), (-33.9, 18.4), (45.5, -73.6)] {
                if let Some((x, y)) = p.forward(lat, lon) {
                    let (la, lo) = p.inverse(x, y).unwrap();
                    assert!(
                        (la - lat).abs() < 1e-6 && (lo - lon).abs() < 1e-6,
                        "{mode:?} {lat},{lon}"
                    );
                }
            }
        }
    }

    #[test]
    fn azeq_radius_is_distance() {
        let p = Projection::new(Mode::Azeq, 45.5, -73.6);
        let (x, y) = p.forward(48.85, 2.35).unwrap();
        let d = distance(45.5, -73.6, 48.85, 2.35);
        assert!(((x * x + y * y).sqrt() - d).abs() < 1.0);
    }

    #[test]
    fn ortho_backside_none() {
        let p = Projection::new(Mode::Ortho, 0.0, 0.0);
        assert!(p.forward(0.0, 180.0).is_none());
        let (x, y) = p.forward_clamped(0.0, 120.0);
        assert!(((x * x + y * y).sqrt() - EARTH_R).abs() < 1e-6);
    }

    #[test]
    fn bearing_and_destination() {
        let az = azimuth(45.5, -73.6, 48.85, 2.35);
        assert!((az - 57.04).abs() < 0.05, "{az}");
        let (la, lo) = destination(45.5, -73.6, az, distance(45.5, -73.6, 48.85, 2.35));
        assert!((la - 48.85).abs() < 0.01 && (lo - 2.35).abs() < 0.01);
    }
}
