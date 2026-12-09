//! Projected geometry in km space: shapefile layers, land fill, graticule,
//! distance rings, and alpha meshes (night, aurora, DRAP).
//!
//! Ported from azMapGTK `map_data.c`, `grid.c` and `nightmesh.c`.

use crate::proj::{self, EARTH_R, Mode, Projection};
use std::f64::consts::PI;

pub type Line = Vec<[f32; 2]>;

/// One shapefile's parts as raw lat/lon polylines.
#[derive(Default, Clone)]
pub struct RawLayer {
    pub parts: Vec<Vec<(f64, f64)>>, // (lat, lon)
}

impl RawLayer {
    /// Parse an ESRI `.shp` (PolyLine = 3 or Polygon = 5) from bytes.
    pub fn from_shp(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 100 || be_i32(bytes, 0) != 9994 {
            return Err("not a shapefile".into());
        }
        let mut parts = Vec::new();
        let mut off = 100;
        while off + 8 <= bytes.len() {
            let len = be_i32(bytes, off + 4) as usize * 2;
            let rec = off + 8;
            off = rec + len;
            if off > bytes.len() || len < 44 {
                break;
            }
            let ty = le_i32(bytes, rec);
            if ty != 3 && ty != 5 {
                continue;
            }
            let np = le_i32(bytes, rec + 36) as usize;
            let npts = le_i32(bytes, rec + 40) as usize;
            let pstart = rec + 44;
            let ptstart = pstart + 4 * np;
            if ptstart + 16 * npts > off {
                return Err("truncated record".into());
            }
            let starts: Vec<usize> = (0..np)
                .map(|i| le_i32(bytes, pstart + 4 * i) as usize)
                .collect();
            for p in 0..np {
                let s = starts[p];
                let e = if p + 1 < np { starts[p + 1] } else { npts };
                if e <= s + 1 || e > npts {
                    continue;
                }
                parts.push(
                    (s..e)
                        .map(|i| {
                            let q = ptstart + 16 * i;
                            (le_f64(bytes, q + 8), le_f64(bytes, q))
                        })
                        .collect(),
                );
            }
        }
        Ok(Self { parts })
    }

    pub fn append(&mut self, other: RawLayer) {
        self.parts.extend(other.parts);
    }
}

fn be_i32(b: &[u8], o: usize) -> i32 {
    i32::from_be_bytes(b[o..o + 4].try_into().unwrap())
}
fn le_i32(b: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn le_f64(b: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

const SPLIT_KM: f32 = 5000.0;

/// Project polylines, breaking them wherever consecutive points jump more
/// than 5000 km (antimeridian / antipode wrap) or fall off the globe.
pub fn project_lines(p: &Projection, parts: &[Vec<(f64, f64)>]) -> Vec<Line> {
    let mut out = Vec::new();
    for part in parts {
        let mut cur: Line = Vec::new();
        for &(lat, lon) in part {
            match p.forward(lat, lon) {
                Some((x, y)) => {
                    let pt = [x as f32, y as f32];
                    if let Some(last) = cur.last() {
                        let (dx, dy) = (pt[0] - last[0], pt[1] - last[1]);
                        if dx * dx + dy * dy > SPLIT_KM * SPLIT_KM {
                            flush(&mut out, &mut cur);
                        }
                    }
                    cur.push(pt);
                }
                None => flush(&mut out, &mut cur),
            }
        }
        flush(&mut out, &mut cur);
    }
    out
}

fn flush(out: &mut Vec<Line>, cur: &mut Line) {
    if cur.len() >= 2 {
        out.push(std::mem::take(cur));
    } else {
        cur.clear();
    }
}

/// Filled triangles in km space.
#[derive(Default, Clone)]
pub struct Fill {
    pub pos: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
}

/// Project land polygons to closed rings (clipped to the visible hemisphere
/// for ORTHO, to 175° for AZEQ, longitude-wrapped per ring for MERC) and
/// tessellate them with the even-odd rule.
pub fn project_land(p: &Projection, parts: &[Vec<(f64, f64)>]) -> Fill {
    let rings = land_rings(p, parts);
    tessellate_even_odd(&rings)
}

pub fn land_rings(p: &Projection, parts: &[Vec<(f64, f64)>]) -> Vec<Line> {
    if p.mode == Mode::Mercator {
        return land_rings_merc(p, parts);
    }
    let is_azeq = p.mode == Mode::Azeq;
    let clip_max = 175.0 / 180.0 * PI * EARTH_R;
    let is_back = |lat: f64, lon: f64| -> bool {
        if is_azeq {
            proj::distance(p.clat, p.clon, lat, lon) > clip_max
        } else {
            p.forward(lat, lon).is_none()
        }
    };
    let rf = if is_azeq { clip_max } else { p.radius() } as f32;
    let min_r = rf * 0.85;
    let max_edge_sq = rf * rf * 0.25;
    const ARC_PTS: usize = 12;

    let mut out = Vec::new();
    for ring in parts {
        let back: Vec<bool> = ring.iter().map(|&(la, lo)| is_back(la, lo)).collect();
        if back.iter().all(|&b| b) {
            continue;
        }
        let mut clipped: Vec<(f64, f64)> = Vec::with_capacity(ring.len());
        if !back.iter().any(|&b| b) {
            clipped.extend_from_slice(ring);
        } else {
            let n = ring.len();
            for v in 0..n {
                let w = (v + 1) % n;
                if !back[v] {
                    clipped.push(ring[v]);
                }
                if back[v] != back[w] {
                    // Bisect along the straight lat/lon segment.
                    let (a, b) = (ring[v], ring[w]);
                    let (mut lo, mut hi) = (0.0, 1.0);
                    for _ in 0..14 {
                        let t = (lo + hi) * 0.5;
                        let m = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                        if is_back(m.0, m.1) == back[v] {
                            lo = t;
                        } else {
                            hi = t;
                        }
                    }
                    let t = (lo + hi) * 0.5;
                    clipped.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
                }
            }
        }
        if clipped.len() < 3 {
            continue;
        }
        let pts: Vec<[f32; 2]> = clipped
            .iter()
            .map(|&(la, lo)| {
                let (x, y) = p.forward_clamped(la, lo);
                [x as f32, y as f32]
            })
            .collect();
        // Replace long chords between boundary points with arcs along the
        // clip circle so the fill hugs the limb instead of cutting across.
        let n = pts.len();
        let mut ring_out = Vec::with_capacity(n);
        for v in 0..n {
            let (a, b) = (pts[v], pts[(v + 1) % n]);
            ring_out.push(a);
            let (ra, rb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            if ra > min_r && rb > min_r && dx * dx + dy * dy > max_edge_sq {
                let a0 = a[1].atan2(a[0]);
                let mut da = b[1].atan2(b[0]) - a0;
                if da > std::f32::consts::PI {
                    da -= std::f32::consts::TAU;
                }
                if da < -std::f32::consts::PI {
                    da += std::f32::consts::TAU;
                }
                for k in 1..=ARC_PTS {
                    let t = a0 + da * k as f32 / (ARC_PTS + 1) as f32;
                    ring_out.push([rf * t.cos(), rf * t.sin()]);
                }
            }
        }
        out.push(ring_out);
    }
    out
}

fn land_rings_merc(p: &Projection, parts: &[Vec<(f64, f64)>]) -> Vec<Line> {
    let hw = PI * EARTH_R;
    let d2r = PI / 180.0;
    let mut out = Vec::new();
    for ring in parts {
        let n = ring.len() as f64;
        let avg = ring.iter().map(|&(_, lo)| lo - p.clon).sum::<f64>() / n;
        let wrap = if avg > 180.0 {
            -360.0
        } else if avg < -180.0 {
            360.0
        } else {
            0.0
        };
        let xs: Vec<f64> = ring
            .iter()
            .map(|&(_, lo)| EARTH_R * (lo - p.clon + wrap) * d2r)
            .collect();
        let (xmin, xmax) = xs
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        if xmin > hw || xmax < -hw {
            continue;
        }
        let bad = (0..ring.len()).any(|v| {
            let mut dl = ring[(v + 1) % ring.len()].1 - ring[v].1;
            if dl > 180.0 {
                dl -= 360.0;
            }
            if dl < -180.0 {
                dl += 360.0;
            }
            dl.abs() > 90.0
        });
        if bad {
            continue;
        }
        out.push(
            ring.iter()
                .zip(&xs)
                .map(|(&(la, _), &x)| {
                    let lat = la.clamp(-proj::MERC_MAX_LAT, proj::MERC_MAX_LAT) * d2r;
                    [
                        x as f32,
                        (EARTH_R * (PI / 4.0 + lat / 2.0).tan().ln()) as f32,
                    ]
                })
                .collect(),
        );
    }
    out
}

pub fn tessellate_even_odd(rings: &[Line]) -> Fill {
    use lyon_tessellation::geom::point;
    use lyon_tessellation::path::Path;
    use lyon_tessellation::{
        BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
    };

    let mut b = Path::builder();
    for r in rings {
        if r.len() < 3 {
            continue;
        }
        b.begin(point(r[0][0], r[0][1]));
        for q in &r[1..] {
            b.line_to(point(q[0], q[1]));
        }
        b.end(true);
    }
    let path = b.build();
    let mut buf: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    let opts = FillOptions::tolerance(1.0).with_fill_rule(FillRule::EvenOdd);
    let res = FillTessellator::new().tessellate_path(
        &path,
        &opts,
        &mut BuffersBuilder::new(&mut buf, |v: FillVertex| v.position().to_array()),
    );
    if res.is_err() {
        return Fill::default();
    }
    Fill {
        pos: buf.vertices,
        idx: buf.indices,
    }
}

/// Boundary outline of the map: a circle (AZEQ/ORTHO) or a rectangle (MERC).
pub fn earth_outline(p: &Projection) -> Line {
    if p.mode == Mode::Mercator {
        let hw = (PI * EARTH_R) as f32;
        let hh = proj::mercator_ymax() as f32;
        return vec![[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh], [-hw, -hh]];
    }
    let r = p.radius();
    (0..=360)
        .map(|i| {
            let a = (i as f64).to_radians();
            [(r * a.cos()) as f32, (r * a.sin()) as f32]
        })
        .collect()
}

/// Graticule: range rings + radials for AZEQ, lat/lon lines otherwise.
pub fn graticule(p: &Projection) -> Vec<Line> {
    if p.mode == Mode::Azeq {
        let mut out = Vec::new();
        let max_r = PI * EARTH_R;
        let mut r = 5000.0;
        while r <= max_r {
            out.push(
                (0..=72)
                    .map(|i| {
                        let a = i as f64 / 72.0 * 2.0 * PI;
                        [(r * a.cos()) as f32, (r * a.sin()) as f32]
                    })
                    .collect(),
            );
            r += 5000.0;
        }
        for k in 0..12 {
            let a = (k as f64 * 30.0).to_radians();
            out.push(vec![
                [0.0, 0.0],
                [(max_r * a.cos()) as f32, (max_r * a.sin()) as f32],
            ]);
        }
        return out;
    }
    let mut parts: Vec<Vec<(f64, f64)>> = Vec::new();
    for lat in [-60.0, -30.0, 0.0, 30.0, 60.0] {
        parts.push((0..=72).map(|i| (lat, -180.0 + i as f64 * 5.0)).collect());
    }
    for k in 0..12 {
        let lon = -180.0 + k as f64 * 30.0;
        parts.push((0..=36).map(|i| (-90.0 + i as f64 * 5.0, lon)).collect());
    }
    project_lines_merc_aware(p, &parts)
}

/// Like `project_lines`, but for MERC split where x jumps more than πR
/// (the seam) rather than on the generic 5000 km threshold.
fn project_lines_merc_aware(p: &Projection, parts: &[Vec<(f64, f64)>]) -> Vec<Line> {
    if p.mode != Mode::Mercator {
        return project_lines(p, parts);
    }
    let seam = (PI * EARTH_R) as f32;
    let mut out = Vec::new();
    for part in parts {
        let mut cur: Line = Vec::new();
        for &(lat, lon) in part {
            let (x, y) = p.forward(lat, lon).unwrap();
            let pt = [x as f32, y as f32];
            if let Some(last) = cur.last()
                && (pt[0] - last[0]).abs() > seam
            {
                flush(&mut out, &mut cur);
            }
            cur.push(pt);
        }
        flush(&mut out, &mut cur);
    }
    out
}

pub const DIST_STEP_KM: f64 = 2000.0;
pub const DIST_RINGS: usize = 10;

/// Distance rings every 2000 km around the QTH.
pub fn distance_circles(p: &Projection, lat: f64, lon: f64) -> Vec<Line> {
    let parts: Vec<Vec<(f64, f64)>> = (1..=DIST_RINGS)
        .map(|i| {
            let d = i as f64 * DIST_STEP_KM;
            (0..=90)
                .map(|k| proj::destination(lat, lon, k as f64 * 4.0, d))
                .collect()
        })
        .collect();
    project_lines_merc_aware(p, &parts)
}

/// Great-circle path QTH → target, projected.
pub fn gc_path(p: &Projection, a: (f64, f64), b: (f64, f64)) -> Vec<Line> {
    let pts = proj::great_circle(a.0, a.1, b.0, b.1, 100);
    if p.mode == Mode::Mercator {
        return project_lines_merc_aware(p, &[pts]);
    }
    vec![
        pts.iter()
            .map(|&(la, lo)| {
                let (x, y) = p.forward_clamped(la, lo);
                [x as f32, y as f32]
            })
            .collect(),
    ]
}

/// A triangle mesh with a per-vertex alpha; drawn in one colour.
#[derive(Default, Clone)]
pub struct AlphaMesh {
    pub pos: Vec<[f32; 2]>,
    pub alpha: Vec<f32>,
    pub idx: Vec<u32>,
}

/// Sample `f(lat, lon)` (or `outside` off the globe) over a polar grid
/// (AZEQ/ORTHO) or rectangular grid (MERC) and emit triangles for every
/// cell with any non-zero corner.
pub fn alpha_mesh(
    p: &Projection,
    radial: usize,
    angular: usize,
    merc_n: (usize, usize),
    outside: f32,
    f: impl Fn(f64, f64) -> f32,
) -> AlphaMesh {
    let mut m = AlphaMesh::default();
    let sample = |x: f64, y: f64| p.inverse(x, y).map_or(outside, |(la, lo)| f(la, lo));
    if p.mode == Mode::Mercator {
        let (nx, ny) = merc_n;
        let hw = PI * EARTH_R;
        let hh = proj::mercator_ymax();
        let (dx, dy) = (2.0 * hw / nx as f64, 2.0 * hh / ny as f64);
        for yi in 0..=ny {
            for xi in 0..=nx {
                let (x, y) = (-hw + xi as f64 * dx, -hh + yi as f64 * dy);
                m.pos.push([x as f32, y as f32]);
                m.alpha.push(sample(x, y));
            }
        }
        let cols = nx + 1;
        for yi in 0..ny {
            for xi in 0..nx {
                let i00 = yi * cols + xi;
                quad(&mut m, i00, i00 + 1, i00 + cols + 1, i00 + cols);
            }
        }
        return m;
    }
    let max_r = p.radius() - 0.5;
    let dr = max_r / radial as f64;
    let da = 2.0 * PI / angular as f64;
    m.pos.push([0.0, 0.0]);
    m.alpha.push(sample(0.0, 0.0));
    for ri in 1..=radial {
        let r = ri as f64 * dr;
        for ai in 0..angular {
            let a = ai as f64 * da;
            let (x, y) = (r * a.cos(), r * a.sin());
            m.pos.push([x as f32, y as f32]);
            m.alpha.push(sample(x, y));
        }
    }
    let at = |ri: usize, ai: usize| 1 + (ri - 1) * angular + ai % angular;
    for ai in 0..angular {
        let (a, b) = (at(1, ai), at(1, ai + 1));
        if m.alpha[0] > 0.0 || m.alpha[a] > 0.0 || m.alpha[b] > 0.0 {
            m.idx.extend([0, a as u32, b as u32]);
        }
        for ri in 1..radial {
            quad(
                &mut m,
                at(ri, ai),
                at(ri + 1, ai),
                at(ri + 1, ai + 1),
                at(ri, ai + 1),
            );
        }
    }
    m
}

fn quad(m: &mut AlphaMesh, a: usize, b: usize, c: usize, d: usize) {
    if m.alpha[a] == 0.0 && m.alpha[b] == 0.0 && m.alpha[c] == 0.0 && m.alpha[d] == 0.0 {
        return;
    }
    m.idx
        .extend([a as u32, b as u32, c as u32, a as u32, c as u32, d as u32]);
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub const NIGHT_MAX_ALPHA: f32 = 0.75;

/// Day/night terminator shading for the given subsolar point.
pub fn night_mesh(p: &Projection, sun: crate::solar::Subsolar) -> AlphaMesh {
    let (lo, hi, radial) = match p.mode {
        Mode::Ortho => (80.0, 108.0, 60),
        _ => (70.0, 115.0, 120),
    };
    alpha_mesh(p, radial, 180, (180, 180), NIGHT_MAX_ALPHA, |lat, lon| {
        let z = crate::solar::zenith_deg(sun, lat, lon);
        (smoothstep(lo, hi, z) * NIGHT_MAX_ALPHA as f64) as f32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_shapefiles_parse() {
        let c = RawLayer::from_shp(include_bytes!("../data/ne_110m_coastline.shp")).unwrap();
        let l = RawLayer::from_shp(include_bytes!("../data/ne_110m_land.shp")).unwrap();
        assert!(c.parts.len() > 100, "{}", c.parts.len());
        assert!(l.parts.len() > 100, "{}", l.parts.len());
        assert!(
            c.parts
                .iter()
                .flatten()
                .all(|&(la, lo)| la.abs() <= 90.0 && lo.abs() <= 180.001)
        );
    }

    #[test]
    fn land_tessellates_all_modes() {
        let l = RawLayer::from_shp(include_bytes!("../data/ne_110m_land.shp")).unwrap();
        for mode in [Mode::Azeq, Mode::Ortho, Mode::Mercator] {
            let f = project_land(&Projection::new(mode, 45.5, -73.6), &l.parts);
            assert!(f.idx.len() > 1000, "{mode:?}: {}", f.idx.len());
        }
    }
}
