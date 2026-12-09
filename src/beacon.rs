//! NCDXF/IARU International Beacon Project schedule (azMapGTK `beacon.c`).
//!
//! 18 beacons rotate through 5 bands in 10-second slots; every 3 minutes
//! each beacon has transmitted once on each band.

use egui::Color32;

pub struct Beacon {
    pub call: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub qth: &'static str,
}

pub const BEACONS: [Beacon; 18] = [
    Beacon {
        call: "4U1UN",
        lat: 40.750,
        lon: -73.967,
        qth: "New York",
    },
    Beacon {
        call: "VE8AT",
        lat: 68.313,
        lon: -133.458,
        qth: "Inuvik",
    },
    Beacon {
        call: "W6WX",
        lat: 37.339,
        lon: -122.037,
        qth: "California",
    },
    Beacon {
        call: "KH6RS",
        lat: 21.307,
        lon: -157.858,
        qth: "Hawaii",
    },
    Beacon {
        call: "ZL6B",
        lat: -41.283,
        lon: 174.767,
        qth: "New Zealand",
    },
    Beacon {
        call: "VK6RBP",
        lat: -31.950,
        lon: 115.850,
        qth: "W. Australia",
    },
    Beacon {
        call: "JA2IGY",
        lat: 34.617,
        lon: 136.538,
        qth: "Japan",
    },
    Beacon {
        call: "RR9O",
        lat: 55.756,
        lon: 73.373,
        qth: "Novosibirsk",
    },
    Beacon {
        call: "VR2B",
        lat: 22.396,
        lon: 114.110,
        qth: "Hong Kong",
    },
    Beacon {
        call: "4S7B",
        lat: 7.288,
        lon: 80.636,
        qth: "Sri Lanka",
    },
    Beacon {
        call: "ZS6DN",
        lat: -26.204,
        lon: 28.047,
        qth: "South Africa",
    },
    Beacon {
        call: "5Z4B",
        lat: -1.283,
        lon: 36.817,
        qth: "Kenya",
    },
    Beacon {
        call: "4X6TU",
        lat: 32.085,
        lon: 34.782,
        qth: "Israel",
    },
    Beacon {
        call: "OH2B",
        lat: 60.170,
        lon: 24.938,
        qth: "Finland",
    },
    Beacon {
        call: "CS3B",
        lat: 32.637,
        lon: -16.900,
        qth: "Madeira",
    },
    Beacon {
        call: "LU4AA",
        lat: -34.604,
        lon: -58.382,
        qth: "Argentina",
    },
    Beacon {
        call: "OA4B",
        lat: -12.046,
        lon: -77.043,
        qth: "Peru",
    },
    Beacon {
        call: "YV5B",
        lat: 10.481,
        lon: -66.904,
        qth: "Venezuela",
    },
];

pub const SLOT_SECONDS: i64 = 10;
pub const BAND_LABELS: [&str; 5] = ["20m", "17m", "15m", "12m", "10m"];
/// Beacon frequencies (MHz), shown as hover text on the band legend.
pub const BAND_MHZ: [f64; 5] = [14.100, 18.110, 21.150, 24.930, 28.200];

pub fn band_color(b: usize) -> Color32 {
    const C: [[f32; 4]; 5] = [
        [0.25, 0.50, 1.00, 0.95],
        [0.10, 0.80, 0.80, 0.95],
        [0.20, 0.90, 0.20, 0.95],
        [1.00, 0.70, 0.15, 0.95],
        [1.00, 0.20, 0.20, 0.95],
    ];
    let c = C[b];
    Color32::from_rgba_unmultiplied(
        (c[0] * 255.0) as u8,
        (c[1] * 255.0) as u8,
        (c[2] * 255.0) as u8,
        (c[3] * 255.0) as u8,
    )
}

pub const SILENT: Color32 = Color32::from_rgba_premultiplied(99, 99, 99, 178);

pub fn slot(unix: i64) -> usize {
    (unix.div_euclid(SLOT_SECONDS) % 18) as usize
}

/// Band index (0..5) beacon `i` is transmitting on, or `None` if silent.
pub fn band_of(i: usize, unix: i64) -> Option<usize> {
    let b = (slot(unix) + 18 - i) % 18;
    (b < 5).then_some(b)
}

/// Beacon currently on band `b`.
pub fn on_band(b: usize, unix: i64) -> Option<&'static Beacon> {
    (0..18)
        .find(|&i| band_of(i, unix) == Some(b))
        .map(|i| &BEACONS[i])
}

pub fn seconds_to_next(unix: i64) -> i64 {
    SLOT_SECONDS - unix.rem_euclid(SLOT_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_active_one_per_band() {
        for t in [0, 10, 95, 1_765_000_000] {
            let bands: Vec<_> = (0..18).filter_map(|i| band_of(i, t)).collect();
            assert_eq!(bands.len(), 5);
            for b in 0..5 {
                assert!(on_band(b, t).is_some());
            }
        }
        // Slot 0: 4U1UN on 20 m.
        assert_eq!(on_band(0, 0).unwrap().call, "4U1UN");
        assert_eq!(on_band(0, 10).unwrap().call, "VE8AT");
        assert_eq!(on_band(1, 10).unwrap().call, "4U1UN");
    }
}
