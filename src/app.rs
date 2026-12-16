//! The map window: state, input, rendering and the sidebar.

use crate::beacon;
use crate::config::{self, Config, SessionState, View};
use crate::geom::{self, AlphaMesh, Fill, Line, RawLayer};
use crate::ipc::{self, TargetMsg};
use crate::net::{Feed, Fetcher, Qrz, QrzResult};
use crate::overlay::{self, Aurora, ChHss, Contours, Drap, Scales, Stamped};
use crate::proj::{self, EARTH_R, Mode, Projection};
use crate::solar;
use crate::theme::{self, *};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Shape, Stroke, pos2,
    vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

pub const SIDEBAR_W: f32 = 260.0;
const MIN_ZOOM: f32 = 10.0;
const MAX_ZOOM: f32 = 40030.0;
const NIGHT_UPDATE_SECS: i64 = 60;
/// Vertical gap between the sidebar's framed sections.
const SECTION_GAP: f32 = 6.0;

// Map palette: the azMapGTK layering, recoloured toward the sdroxide theme.
const DISC: Color32 = Color32::from_rgb(0x14, 0x24, 0x42);
const LAND: Color32 = Color32::from_rgb(0x2b, 0x3a, 0x52);
const LIMB: Color32 = Color32::from_rgb(0x2a, 0x4a, 0x66);
const GRID: Color32 = Color32::from_rgb(0x22, 0x33, 0x52);
const DIST: Color32 = Color32::from_rgb(0x2e, 0x44, 0x66);
const BORDER: Color32 = Color32::from_rgb(0x48, 0x5a, 0x78);
const COAST: Color32 = Color32::from_rgb(0x4f, 0x86, 0xa8);
const NIGHT_RGB: [u8; 3] = [2, 4, 10];
const AURORA_RGB: [u8; 3] = [0, 204, 51];
const DRAP_RGB: [u8; 3] = [217, 51, 13];

/// Everything needed to open the window.
pub struct Options {
    pub config_path: PathBuf,
    pub config: Config,
    pub qth: (f64, f64),
    pub qth_name: String,
    pub target: (f64, f64),
    pub target_name: String,
    /// Projection centre to start from (may differ from the QTH).
    pub center: (f64, f64),
    pub view: Option<View>,
    pub detail: Option<String>,
    pub coast: RawLayer,
    pub borders: RawLayer,
    pub land: RawLayer,
    /// Off in headless tests: no FIFO, no network.
    pub live: bool,
}

#[derive(Default)]
struct Geo {
    coast: Vec<Line>,
    borders: Vec<Line>,
    land: Fill,
    outline: Line,
    grid: Vec<Line>,
    dist: Vec<Line>,
    dist_labels: Vec<([f32; 2], u32)>,
    gc: Vec<Line>,
    qth: Option<[f32; 2]>,
    target: Option<[f32; 2]>,
    pole: Option<[f32; 2]>,
    night: AlphaMesh,
    aurora: AlphaMesh,
    drap: AlphaMesh,
    muf: Vec<(Line, Color32)>,
    spore: Vec<(Line, Color32)>,
}

#[derive(Default)]
struct Data {
    muf: Option<Contours>,
    muf_ts: Option<i64>,
    spore: Option<Contours>,
    aurora: Option<Aurora>,
    drap: Option<Drap>,
    kp: Option<Stamped<f64>>,
    bz: Option<Stamped<f64>>,
    sfu: Option<Stamped<f64>>,
    ssn: Option<Stamped<i64>>,
    scales: Option<Stamped<Scales>>,
    xray: Option<Stamped<String>>,
    wind: Option<Stamped<f64>>,
    chhss: Option<Stamped<ChHss>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawer {
    None,
    Qrz,
    Target,
}

#[derive(Default, Clone, Copy)]
pub struct Layers {
    pub aurora: bool,
    pub spore: bool,
    pub muf: bool,
    pub drap: bool,
    pub beacons: bool,
}

pub struct App {
    config_path: PathBuf,
    proj: Projection,
    /// Where R / HOME / AZEQ return the projection centre.
    home: (f64, f64),
    pub qth: (f64, f64),
    pub qth_name: String,
    pub target: (f64, f64),
    pub target_name: String,
    info_lines: Vec<String>,
    zoom_km: f32,
    pan: (f32, f32),
    coast: RawLayer,
    borders: RawLayer,
    land: RawLayer,
    geo: Geo,
    dirty_all: bool,
    dirty_target: bool,
    last_sun: i64,
    pub layers: Layers,
    data: Data,
    last_fetch: std::collections::HashMap<Feed, i64>,
    fetcher: Option<Fetcher>,
    qrz: Option<Qrz>,
    qrz_status: String,
    fifo: Option<Receiver<TargetMsg>>,
    drawer: Drawer,
    qrz_call: String,
    tgt_name: String,
    tgt_lat: String,
    tgt_lon: String,
    tgt_error: bool,
    help_open: bool,
    data_open: bool,
    window_size: (f32, f32),
}

impl App {
    pub fn new(ctx: Option<&egui::Context>, o: Options) -> Self {
        let (mode, zoom, pan) = match o.view {
            Some(v) => (v.mode, v.zoom_km, v.pan),
            None => (
                Mode::Azeq,
                2.0 * std::f32::consts::PI * EARTH_R as f32,
                (0.0, 0.0),
            ),
        };
        let proj = Projection::new(mode, o.center.0, o.center.1);
        let max_d = 2.0 * proj.radius() as f32;
        let live_ctx = if o.live { ctx.cloned() } else { None };
        let qrz = (!o.config.qrz_user.is_empty() && !o.config.qrz_pass.is_empty()).then(|| {
            Qrz::new(
                o.config.qrz_user.clone(),
                o.config.qrz_pass.clone(),
                live_ctx.clone(),
            )
        });
        let mut app = Self {
            config_path: o.config_path,
            proj,
            home: o.qth,
            qth: o.qth,
            qth_name: o.qth_name,
            target: o.target,
            target_name: o.target_name,
            info_lines: o
                .detail
                .as_deref()
                .map(ipc::detail_lines)
                .unwrap_or_default(),
            zoom_km: zoom.clamp(MIN_ZOOM, max_d.max(MAX_ZOOM)),
            pan,
            coast: o.coast,
            borders: o.borders,
            land: o.land,
            geo: Geo::default(),
            dirty_all: true,
            dirty_target: true,
            last_sun: 0,
            layers: Layers {
                beacons: true,
                ..Default::default()
            },
            data: Data::default(),
            last_fetch: Default::default(),
            fetcher: o.live.then(|| Fetcher::new(live_ctx.clone())),
            qrz,
            qrz_status: String::new(),
            fifo: if o.live { ipc::listen(live_ctx) } else { None },
            drawer: Drawer::None,
            qrz_call: String::new(),
            tgt_name: String::new(),
            tgt_lat: String::new(),
            tgt_lon: String::new(),
            tgt_error: false,
            help_open: false,
            data_open: false,
            window_size: (800.0 + SIDEBAR_W, 800.0),
        };
        app.rebuild(now());
        app
    }

    // ── Geometry ────────────────────────────────────────────────────

    fn rebuild(&mut self, now: i64) {
        let p = self.proj;
        if self.dirty_all {
            self.geo.coast = geom::project_lines(&p, &self.coast.parts);
            self.geo.borders = geom::project_lines(&p, &self.borders.parts);
            self.geo.land = geom::project_land(&p, &self.land.parts);
            self.geo.outline = geom::earth_outline(&p);
            self.geo.grid = geom::graticule(&p);
            self.geo.pole = p
                .forward(90.0, 0.0)
                .filter(|_| p.mode != Mode::Mercator)
                .map(f32x2);
            self.rebuild_night(now);
            self.rebuild_overlays();
            self.dirty_target = true;
        }
        if self.dirty_target || self.dirty_all {
            self.geo.qth = p.forward(self.qth.0, self.qth.1).map(f32x2);
            self.geo.target = p.forward(self.target.0, self.target.1).map(f32x2);
            self.geo.gc = geom::gc_path(&p, self.qth, self.target);
            self.geo.dist = geom::distance_circles(&p, self.qth.0, self.qth.1);
            self.geo.dist_labels = (1..=geom::DIST_RINGS)
                .filter_map(|i| {
                    let km = i as f64 * geom::DIST_STEP_KM;
                    let (la, lo) = proj::destination(self.qth.0, self.qth.1, 0.0, km);
                    // Near the ORTHO limb the rings bunch up; skip those labels.
                    p.forward(la, lo)
                        .filter(|&(x, y)| p.mode != Mode::Ortho || x.hypot(y) < 0.9 * EARTH_R)
                        .map(|xy| (f32x2(xy), km as u32))
                })
                .collect();
        }
        self.dirty_all = false;
        self.dirty_target = false;
    }

    fn rebuild_night(&mut self, now: i64) {
        self.last_sun = now;
        let t = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default();
        self.geo.night = geom::night_mesh(&self.proj, solar::subsolar(t));
    }

    fn rebuild_overlays(&mut self) {
        let p = self.proj;
        self.geo.aurora = match (&self.data.aurora, self.layers.aurora) {
            (Some(a), true) => {
                geom::alpha_mesh(&p, 60, 180, (180, 180), 0.0, |la, lo| a.alpha(la, lo))
            }
            _ => AlphaMesh::default(),
        };
        self.geo.drap = match (&self.data.drap, self.layers.drap) {
            (Some(d), true) => {
                geom::alpha_mesh(&p, 60, 180, (180, 180), 0.0, |la, lo| d.alpha(la, lo))
            }
            _ => AlphaMesh::default(),
        };
        let lines = |c: &Option<Contours>, on: bool| -> Vec<(Line, Color32)> {
            let Some(c) = c.as_ref().filter(|_| on) else {
                return Vec::new();
            };
            c.lines
                .iter()
                .flat_map(|(pts, col)| {
                    geom::project_lines(&p, std::slice::from_ref(pts))
                        .into_iter()
                        .map(move |l| (l, *col))
                })
                .collect()
        };
        self.geo.muf = lines(&self.data.muf, self.layers.muf);
        self.geo.spore = lines(&self.data.spore, self.layers.spore);
    }

    fn set_center(&mut self, lat: f64, lon: f64) {
        self.proj.clat = lat.clamp(-90.0, 90.0);
        self.proj.clon = wrap_lon(lon);
        self.dirty_all = true;
    }

    fn fill_view(&mut self) {
        self.zoom_km = 2.0 * self.proj.radius() as f32;
        self.pan = (0.0, 0.0);
    }

    pub fn cycle_projection(&mut self) {
        self.proj.mode = self.proj.mode.next();
        if self.proj.mode == Mode::Azeq {
            self.set_center(self.home.0, self.home.1);
        }
        self.fill_view();
        self.dirty_all = true;
    }

    pub fn go_home(&mut self) {
        self.set_center(self.home.0, self.home.1);
        self.fill_view();
    }

    pub fn swap(&mut self) {
        std::mem::swap(&mut self.qth, &mut self.target);
        std::mem::swap(&mut self.qth_name, &mut self.target_name);
        self.home = self.qth;
        self.set_center(self.qth.0, self.qth.1);
        self.fill_view();
    }

    pub fn set_target(&mut self, lat: f64, lon: f64, name: &str, info: Vec<String>) {
        self.target = (lat, lon);
        self.target_name = name.to_string();
        self.info_lines = info;
        self.dirty_target = true;
    }

    // ── Data ────────────────────────────────────────────────────────

    /// Feed a downloaded body into the parsers (public for tests).
    pub fn ingest(&mut self, f: Feed, body: &str, now: i64) {
        let d = &mut self.data;
        match f {
            Feed::Muf => {
                if let Some(c) = overlay::parse_muf(body) {
                    d.muf = Some(c);
                    d.muf_ts = Some(now);
                }
            }
            Feed::Spore => d.spore = overlay::parse_spore(body, now).or(d.spore.take()),
            Feed::Aurora => d.aurora = overlay::parse_aurora(body).or(d.aurora.take()),
            Feed::Drap => d.drap = overlay::parse_drap(body).or(d.drap.take()),
            Feed::Kp => d.kp = overlay::parse_kp(body).or(d.kp),
            Feed::Bz => d.bz = overlay::parse_bz(body).or(d.bz),
            Feed::Solar => d.ssn = overlay::parse_ssn(body).or(d.ssn),
            Feed::Sfu => d.sfu = overlay::parse_sfu(body).or(d.sfu),
            Feed::Scales => d.scales = overlay::parse_scales(body).or(d.scales),
            Feed::Xray => d.xray = overlay::parse_xray(body).or(d.xray.take()),
            Feed::Wind => d.wind = overlay::parse_wind(body).or(d.wind),
            Feed::Discuss => d.chhss = Some(overlay::parse_chhss(body)),
        }
        if matches!(f, Feed::Muf | Feed::Spore | Feed::Aurora | Feed::Drap) {
            self.rebuild_overlays();
        }
    }

    fn want(&mut self, f: Feed, now: i64, force: bool) {
        let Some(fe) = self.fetcher.as_mut() else {
            return;
        };
        if fe.busy(f) {
            return;
        }
        let last = self.last_fetch.get(&f).copied().unwrap_or(i64::MIN / 2);
        if force || now - last >= overlay::UPDATE_SECS {
            fe.start(f);
            self.last_fetch.insert(f, now);
        }
    }

    fn poll(&mut self, now: i64) {
        let done = self.fetcher.as_mut().map(|f| f.poll()).unwrap_or_default();
        for (f, r) in done {
            match r {
                Ok(body) => self.ingest(f, &body, now),
                Err(e) => eprintln!("fetch {f:?}: {e}"),
            }
        }
        let l = self.layers;
        if l.muf {
            self.want(Feed::Muf, now, false);
        }
        if l.spore {
            self.want(Feed::Spore, now, false);
        }
        if l.aurora {
            self.want(Feed::Aurora, now, false);
        }
        for f in [
            Feed::Drap,
            Feed::Kp,
            Feed::Bz,
            Feed::Solar,
            Feed::Sfu,
            Feed::Scales,
            Feed::Xray,
            Feed::Wind,
            Feed::Discuss,
        ] {
            self.want(f, now, false);
        }

        let msgs: Vec<TargetMsg> = self
            .fifo
            .as_ref()
            .map(|r| r.try_iter().collect())
            .unwrap_or_default();
        if let Some(m) = msgs.into_iter().last() {
            let info = m
                .detail
                .as_deref()
                .map(ipc::detail_lines)
                .unwrap_or_default();
            self.set_target(m.lat, m.lon, &m.name, info);
            if self.drawer == Drawer::Qrz {
                self.drawer = Drawer::None;
            }
        }

        if let Some(r) = self.qrz.as_mut().and_then(|q| q.poll()) {
            match r {
                Ok(QrzResult {
                    pos: Some((la, lo)),
                    call,
                    name,
                    grid,
                    ..
                }) => {
                    let mut info = vec![format!("CALL: {call}")];
                    if !name.is_empty() {
                        info.push(format!(
                            "NAME: {}",
                            name.chars().take(41).collect::<String>()
                        ));
                    }
                    if !grid.is_empty() {
                        info.push(format!("GRID: {grid}"));
                    }
                    self.set_target(la, lo, &call, info);
                    self.qrz_status.clear();
                    self.drawer = Drawer::None;
                }
                Ok(r) => self.qrz_status = format!("{}: NO COORDINATES", r.call),
                Err(e) => self.qrz_status = e.to_uppercase(),
            }
        }

        if now - self.last_sun >= NIGHT_UPDATE_SECS {
            self.rebuild_night(now);
        }
    }

    pub fn toggle_layer(&mut self, which: &str) {
        let now = now();
        let l = &mut self.layers;
        let (flag, feed) = match which {
            "aurora" => (&mut l.aurora, Some(Feed::Aurora)),
            "spore" => (&mut l.spore, Some(Feed::Spore)),
            "muf" => (&mut l.muf, Some(Feed::Muf)),
            "drap" => (&mut l.drap, Some(Feed::Drap)),
            _ => (&mut l.beacons, None),
        };
        *flag = !*flag;
        let on = *flag;
        if let (true, Some(f)) = (on, feed) {
            let have = match f {
                Feed::Aurora => self.data.aurora.is_some(),
                Feed::Spore => self.data.spore.is_some(),
                Feed::Muf => self.data.muf.is_some(),
                _ => self.data.drap.is_some(),
            };
            if !have {
                self.want(f, now, true);
            }
            if f == Feed::Aurora {
                self.want(Feed::Kp, now, false);
                self.want(Feed::Bz, now, false);
            }
        }
        self.rebuild_overlays();
    }

    pub fn session(&self) -> SessionState {
        SessionState {
            target: self.target,
            target_name: self.target_name.clone(),
            view: View {
                zoom_km: self.zoom_km,
                pan: self.pan,
                mode: self.proj.mode,
                center: (self.proj.clat, self.proj.clon),
            },
            window: self.window_size,
        }
    }

    // ── Frame ───────────────────────────────────────────────────────

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let now = now();
        self.poll(now);
        let ctx = ui.ctx().clone();
        if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
            self.window_size = (r.width(), r.height());
        }
        self.keys(&ctx);

        egui::Panel::right("sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG_DEEP)
                    .inner_margin(egui::Margin::symmetric(12, 10)),
            )
            .show(ui, |ui| self.sidebar(ui, now));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_DEEP)
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ui, |ui| self.map(ui, now));

        self.help_window(&ctx);
        self.data_window(&ctx, now);

        let dt = if self.layers.beacons { 0.1 } else { 1.0 };
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(dt));
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                ctx.memory_mut(|m| m.stop_text_input());
                self.drawer = Drawer::None;
            }
            return;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        let step_deg = self.zoom_km as f64 / (EARTH_R * 2.0 * std::f64::consts::PI) * 30.0;
        let step_km = (step_deg * EARTH_R).to_radians() as f32;
        let mode = self.proj.mode;
        for (k, dx, dy) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, 1.0),
            (Key::ArrowDown, 0.0, -1.0),
        ] {
            if !pressed(k) {
                continue;
            }
            if mode == Mode::Azeq || (mode == Mode::Mercator && dy != 0.0) {
                self.pan.0 += dx as f32 * step_km;
                self.pan.1 += dy as f32 * step_km;
            } else {
                self.set_center(
                    self.proj.clat + dy * step_deg,
                    self.proj.clon + dx * step_deg,
                );
            }
        }
        if pressed(Key::R) {
            self.go_home();
        }
        if pressed(Key::X) {
            self.swap();
        }
        if pressed(Key::H) {
            self.help_open = !self.help_open;
        }
        if pressed(Key::Escape) {
            if self.help_open || self.data_open || self.drawer != Drawer::None {
                self.help_open = false;
                self.data_open = false;
                self.drawer = Drawer::None;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if pressed(Key::Q) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    // ── Map ─────────────────────────────────────────────────────────

    fn map(&mut self, ui: &mut egui::Ui, now: i64) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        self.map_input(ui, &resp, rect);
        if self.dirty_all || self.dirty_target {
            self.rebuild(now);
        }

        let painter = ui.painter_at(rect);
        let s = rect.height() / self.zoom_km;
        let c = rect.center();
        let (px, py) = self.pan;
        let to = move |p: [f32; 2]| pos2(c.x + (p[0] - px) * s, c.y - (p[1] - py) * s);
        let g = &self.geo;
        let merc = self.proj.mode == Mode::Mercator;

        // Earth background; in MERC everything is clipped to the map rectangle.
        let earth_painter = if merc {
            let hw = (std::f64::consts::PI * EARTH_R) as f32;
            let hh = proj::mercator_ymax() as f32;
            let r = Rect::from_two_pos(to([-hw, hh]), to([hw, -hh]));
            painter.rect_filled(r, 0.0, DISC);
            painter.with_clip_rect(r.intersect(rect))
        } else {
            painter.circle_filled(to([0.0, 0.0]), self.proj.radius() as f32 * s, DISC);
            painter.clone()
        };
        let ep = &earth_painter;

        ep.add(fill_mesh(&g.land, LAND, &to));
        ep.add(Shape::line(
            g.outline.iter().map(|&p| to(p)).collect(),
            Stroke::new(1.2, LIMB),
        ));
        ep.add(alpha_mesh(&g.night, NIGHT_RGB, &to));
        ep.add(alpha_mesh(&g.aurora, AURORA_RGB, &to));
        ep.add(alpha_mesh(&g.drap, DRAP_RGB, &to));
        lines(ep, &g.grid, Stroke::new(1.0, GRID), &to);
        lines(ep, &g.dist, Stroke::new(1.0, DIST), &to);
        lines(ep, &g.borders, Stroke::new(1.0, BORDER), &to);
        lines(ep, &g.coast, Stroke::new(1.2, COAST), &to);
        for (l, col) in &g.muf {
            ep.add(Shape::line(
                l.iter().map(|&p| to(p)).collect(),
                Stroke::new(1.6, *col),
            ));
        }
        for (l, col) in &g.spore {
            let pts: Vec<Pos2> = l.iter().map(|&p| to(p)).collect();
            ep.extend(Shape::dashed_line(
                &pts,
                Stroke::new(6.0, col.gamma_multiply(0.35)),
                4.0,
                3.0,
            ));
            ep.extend(Shape::dashed_line(&pts, Stroke::new(2.0, *col), 4.0, 3.0));
        }
        if self.target != self.qth {
            lines(ep, &g.gc, Stroke::new(2.0, YELLOW), &to);
        }

        // Distance ring labels at the due-north point of each ring.
        let small = FontId::new(11.0, egui::FontFamily::Monospace);
        for &(p, km) in &g.dist_labels {
            let q = to(p);
            if rect.contains(q) {
                ep.text(
                    q - vec2(0.0, 2.0),
                    Align2::CENTER_BOTTOM,
                    format!("{km} km"),
                    small.clone(),
                    TEXT_DIM,
                );
            }
        }

        if self.layers.beacons {
            self.paint_beacons(ep, &to, s, now);
        }

        if let Some(p) = g.pole {
            let q = to(p);
            ep.add(Shape::convex_polygon(
                vec![q + vec2(0.0, -6.0), q + vec2(5.0, 4.0), q + vec2(-5.0, 4.0)],
                Color32::WHITE,
                Stroke::NONE,
            ));
        }
        let show_target = self.target != self.qth;
        if let (true, Some(p)) = (show_target, g.target) {
            ep.circle_stroke(to(p), 6.0, Stroke::new(2.0, PINK));
        }
        if let Some(p) = g.qth {
            ep.circle_filled(to(p), 5.0, CYAN);
            ep.circle_stroke(to(p), 5.0, Stroke::new(1.0, INK_ON_CYAN));
        }
        let label_font = FontId::new(13.0, theme::bold());
        if let Some(p) = g.qth {
            label(
                &painter,
                to(p),
                &build_label(&self.qth_name, self.qth),
                CYAN,
                &label_font,
                rect,
            );
        }
        if let (true, Some(p)) = (show_target, g.target) {
            label(
                &painter,
                to(p),
                &build_label(&self.target_name, self.target),
                PINK,
                &label_font,
                rect,
            );
        }

        // Mode tag, top-left.
        let tag = format!("{}  ·  {:.0} KM", self.proj.mode.label(), self.zoom_km);
        painter.text(
            rect.left_top() + vec2(8.0, 6.0),
            Align2::LEFT_TOP,
            tag,
            FontId::new(12.0, egui::FontFamily::Monospace),
            TEXT_DIM,
        );
    }

    fn paint_beacons(&self, p: &egui::Painter, to: &impl Fn([f32; 2]) -> Pos2, s: f32, now: i64) {
        let t = ui_time() % 2.0;
        let phase = 0.5 + 0.5 * (t * std::f64::consts::PI).sin() as f32;
        let anim_km = 40.0 + 60.0 * phase;
        let mut active = Vec::new();
        for (i, b) in beacon::BEACONS.iter().enumerate() {
            let Some(xy) = self.proj.forward(b.lat, b.lon) else {
                continue;
            };
            let q = to(f32x2(xy));
            match beacon::band_of(i, now) {
                Some(band) => active.push((q, band)),
                None => {
                    p.circle_filled(q, (40.0 * s).max(2.5), beacon::SILENT);
                }
            }
        }
        for (q, band) in active {
            let r = (anim_km * s).max(3.0 + 3.0 * phase);
            p.circle_filled(q, r, beacon::band_color(band));
        }
    }

    fn map_input(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: Rect) {
        let km_per_px = self.zoom_km / rect.height();
        if resp.dragged() {
            let d = resp.drag_delta();
            let (dx_km, dy_km) = (-d.x * km_per_px, d.y * km_per_px);
            match self.proj.mode {
                Mode::Azeq => {
                    self.pan.0 += dx_km;
                    self.pan.1 += dy_km;
                }
                Mode::Mercator => {
                    let dlon = (dx_km as f64 / EARTH_R).to_degrees();
                    self.set_center(self.proj.clat, self.proj.clon + dlon);
                    self.pan.1 += dy_km;
                }
                Mode::Ortho => {
                    let dlat = (dy_km as f64 / EARTH_R).to_degrees();
                    let cl = self.proj.clat.to_radians().cos().max(1e-10);
                    let dlon = (dx_km as f64 / EARTH_R / cl).to_degrees();
                    self.set_center(self.proj.clat + dlat, self.proj.clon + dlon);
                }
            }
        }
        if resp.hovered() {
            // One 10 % step per wheel event, as in azMapGTK; pinch is continuous.
            let (steps, pinch) = ui.input(|i| {
                let steps: i32 = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel {
                            delta, modifiers, ..
                        } if !modifiers.ctrl => Some(-(delta.y.signum() as i32)),
                        _ => None,
                    })
                    .sum();
                (steps, i.zoom_delta())
            });
            let f = if steps < 0 {
                0.9f32.powi(-steps)
            } else {
                1.1f32.powi(steps)
            } / pinch;
            if f != 1.0 {
                let new = (self.zoom_km * f).clamp(MIN_ZOOM, MAX_ZOOM);
                // Keep the point under the cursor fixed.
                if let Some(m) = resp.hover_pos() {
                    let (ox, oy) = (m.x - rect.center().x, rect.center().y - m.y);
                    let (s0, s1) = (rect.height() / self.zoom_km, rect.height() / new);
                    self.pan.0 += ox / s0 - ox / s1;
                    self.pan.1 += oy / s0 - oy / s1;
                }
                self.zoom_km = new;
            }
        }
    }

    // ── Sidebar ─────────────────────────────────────────────────────

    fn sidebar(&mut self, ui: &mut egui::Ui, now: i64) {
        let inner_w = ui.available_width();
        egui::Panel::bottom("controls")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BG_DEEP))
            .show(ui, |ui| self.controls(ui, now));

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let t = chrono::Utc::now();
                let lt = chrono::Local::now();
                let clock = |s: String| {
                    RichText::new(s)
                        .font(FontId::new(19.0, egui::FontFamily::Monospace))
                        .color(TEXT_STRONG)
                };
                theme::angled_frame(ui, PINK, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(theme::caption("UTC"));
                        ui.label(clock(t.format("%H:%M:%S").to_string()));
                    });
                    ui.horizontal(|ui| {
                        ui.label(theme::caption("LOC"));
                        ui.label(clock(lt.format("%H:%M:%S").to_string()));
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(build_label(&self.qth_name, self.qth).to_uppercase())
                            .color(CYAN)
                            .size(13.0),
                    );
                });

                let mono = |s: String| RichText::new(s).font(theme::mono(13.5)).color(TEXT);
                if !self.info_lines.is_empty() || self.target != self.qth {
                    ui.add_space(SECTION_GAP);
                    theme::angled_frame(ui, PINK, |ui| {
                        for l in &self.info_lines {
                            ui.label(mono(l.clone()).color(TEXT_STRONG));
                        }
                        if self.target != self.qth {
                            let (q, tg) = (self.qth, self.target);
                            let d = proj::distance(q.0, q.1, tg.0, tg.1);
                            let az = proj::azimuth(q.0, q.1, tg.0, tg.1);
                            let back = proj::azimuth(tg.0, tg.1, q.0, q.1);
                            ui.label(mono(format!("DIST     {d:.1} KM")).color(YELLOW));
                            ui.label(mono(format!("AZ TO    {az:.1}°")));
                            ui.label(mono(format!("AZ FROM  {back:.1}°")));
                        }
                    });
                }
                ui.add_space(SECTION_GAP);
                theme::angled_frame(ui, PINK, |ui| {
                    self.indices(ui);
                    ui.add_space(2.0);
                    ui.vertical_centered(|ui| {
                        if theme::chip_sized(ui, self.data_open, "DATA", CYAN, inner_w / 2.0)
                            .clicked()
                        {
                            self.data_open = !self.data_open;
                        }
                    });
                });
                self.legends(ui);
            });
    }

    fn indices(&self, ui: &mut egui::Ui) {
        let d = &self.data;
        let mono = |s: String, c: Color32| RichText::new(s).font(theme::mono(13.5)).color(c);
        let kp_c = match d.kp.map(|k| k.v) {
            Some(k) if k >= 7.0 => PINK,
            Some(k) if k >= 5.0 => YELLOW,
            _ => TEXT,
        };
        let opt = |v: Option<f64>, prec: usize| v.map_or("--".into(), |v| format!("{v:.prec$}"));
        ui.label(mono(
            format!(
                "Kp {}  Bz {} nT",
                opt(d.kp.map(|k| k.v), 1),
                opt(d.bz.map(|b| b.v), 1)
            ),
            kp_c,
        ));
        let xr = d.xray.as_ref().map_or("--".to_string(), |x| x.v.clone());
        let xr_c = match xr.chars().next() {
            Some('X') => PINK,
            Some('M') => YELLOW,
            _ => TEXT,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(mono(
                format!(
                    "SFU {}  SSN {}  ",
                    opt(d.sfu.map(|s| s.v), 0),
                    d.ssn.map_or("--".into(), |s| s.v.to_string())
                ),
                TEXT,
            ));
            ui.label(mono(xr, xr_c));
        });
        let rsg = d.scales.map_or("R- S- G-".into(), |s| {
            format!("R{} S{} G{}", s.v.r, s.v.s, s.v.g)
        });
        let rsg_c = match d.scales.map(|s| s.v.r.max(s.v.s).max(s.v.g)) {
            Some(n) if n >= 3 => PINK,
            Some(n) if n >= 1 => YELLOW,
            _ => TEXT,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(mono(
                format!(
                    "DRAP {} MHz  ",
                    d.drap
                        .as_ref()
                        .map_or("--".into(), |g| format!("{:.1}", g.peak_mhz))
                ),
                TEXT,
            ));
            ui.label(mono(rsg, rsg_c));
        });
        let hss = match d.chhss.map(|h| h.v) {
            Some(ChHss { active: true, .. }) => "  CH HSS",
            Some(ChHss { forecast: true, .. }) => "  CH HSS exp",
            _ => "",
        };
        ui.label(mono(
            format!("SW {} km/s{hss}", opt(d.wind.map(|w| w.v), 0)),
            if hss.is_empty() { TEXT } else { YELLOW },
        ));
    }

    fn legends(&self, ui: &mut egui::Ui) {
        let first = std::cell::Cell::new(true);
        let row = |ui: &mut egui::Ui, title: &str, items: Vec<(String, Color32)>| {
            if !first.replace(false) {
                ui.add_space(4.0);
            }
            ui.label(theme::caption(title));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (t, c) in items {
                    ui.label(RichText::new(t).font(theme::mono(12.0)).color(c));
                }
            });
        };
        let any = (self.layers.spore
            && self
                .data
                .spore
                .as_ref()
                .is_some_and(|c| !c.legend.is_empty()))
            || (self.layers.muf && self.data.muf.is_some())
            || self.layers.drap;
        if !any {
            return;
        }
        ui.add_space(SECTION_GAP);
        theme::angled_frame(ui, PINK, |ui| self.legend_rows(ui, row));
    }

    fn legend_rows(
        &self,
        ui: &mut egui::Ui,
        row: impl Fn(&mut egui::Ui, &str, Vec<(String, Color32)>),
    ) {
        if self.layers.spore
            && let Some(c) = self.data.spore.as_ref().filter(|c| !c.legend.is_empty())
        {
            row(
                ui,
                "E's  foEs MHz",
                c.legend
                    .iter()
                    .map(|(m, col)| (format!("{m:.0}"), *col))
                    .collect(),
            );
        }
        if self.layers.muf
            && let Some(c) = &self.data.muf
        {
            row(
                ui,
                "MUF  MHz",
                c.legend
                    .iter()
                    .map(|(m, col)| (format!("{m:.0}"), *col))
                    .collect(),
            );
        }
        if self.layers.drap {
            let base = Color32::from_rgb(DRAP_RGB[0], DRAP_RGB[1], DRAP_RGB[2]);
            row(
                ui,
                "DRAP absorption",
                vec![
                    ("LOW".into(), base.gamma_multiply(0.5)),
                    ("MED".into(), base.gamma_multiply(0.8)),
                    ("HIGH".into(), base),
                ],
            );
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, now: i64) {
        ui.add_space(SECTION_GAP);
        match self.drawer {
            Drawer::Qrz => self.qrz_drawer(ui),
            Drawer::Target => self.target_drawer(ui),
            Drawer::None => {}
        }
        theme::angled_frame(ui, PINK, |ui| self.source_section(ui));
        ui.add_space(SECTION_GAP);
        theme::angled_frame(ui, PINK, |ui| self.layers_section(ui, now));
        ui.add_space(SECTION_GAP);
        theme::angled_frame(ui, PINK, |ui| self.map_section(ui));
        ui.add_space(4.0);
    }

    /// Width of a chip in a two-column row of the current frame.
    fn half(ui: &egui::Ui) -> f32 {
        (ui.available_width() - 8.0) / 2.0
    }

    fn source_section(&mut self, ui: &mut egui::Ui) {
        let half = Self::half(ui);
        ui.label(theme::caption("Source"));
        ui.horizontal(|ui| {
            if theme::chip_sized(ui, self.drawer == Drawer::Qrz, "QRZ", CYAN, half).clicked() {
                self.drawer = if self.drawer == Drawer::Qrz {
                    Drawer::None
                } else {
                    Drawer::Qrz
                };
            }
            if theme::chip_sized(ui, self.drawer == Drawer::Target, "TARGET", CYAN, half).clicked()
            {
                if self.drawer != Drawer::Target {
                    self.tgt_name = self.target_name.clone();
                    self.tgt_lat = format!("{:.4}", self.target.0);
                    self.tgt_lon = format!("{:.4}", self.target.1);
                    self.tgt_error = false;
                }
                self.drawer = if self.drawer == Drawer::Target {
                    Drawer::None
                } else {
                    Drawer::Target
                };
            }
        });
    }

    fn layers_section(&mut self, ui: &mut egui::Ui, now: i64) {
        let half = Self::half(ui);
        ui.label(theme::caption("Layers"));
        let l = self.layers;
        let mut toggle = None;
        egui::Grid::new("layers")
            .num_columns(2)
            .spacing(vec2(8.0, 6.0))
            .show(ui, |ui| {
                for (i, (key, name, on, accent)) in [
                    ("aurora", "AURORA", l.aurora, GREEN),
                    ("spore", "E's", l.spore, CYAN),
                    ("muf", "MUF", l.muf, YELLOW),
                    ("drap", "DRAP", l.drap, PINK),
                    ("beacons", "BEACONS", l.beacons, CYAN),
                ]
                .into_iter()
                .enumerate()
                {
                    if theme::chip_sized(ui, on, name, accent, half).clicked() {
                        toggle = Some(key);
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
                // Beacon on 20 m + countdown next to the BEACONS chip.
                let txt = if !l.beacons {
                    "BCN off".to_string()
                } else {
                    beacon::on_band(0, now).map_or("BCN --".into(), |b| {
                        format!("{} {}s", b.call, beacon::seconds_to_next(now))
                    })
                };
                let r = ui.label(RichText::new(txt).font(theme::mono(12.5)).color(TEXT));
                if let (true, Some(b)) = (l.beacons, beacon::on_band(0, now)) {
                    r.on_hover_text(format!("On 20 m: {} — {}", b.call, b.qth));
                }
                ui.end_row();
            });
        if let Some(k) = toggle {
            self.toggle_layer(k);
        }
        if self.layers.beacons {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (b, lbl) in beacon::BAND_LABELS.iter().enumerate() {
                    ui.label(
                        RichText::new(*lbl)
                            .font(theme::mono(12.0))
                            .color(beacon::band_color(b)),
                    )
                    .on_hover_text(format!("{:.3} MHz", beacon::BAND_MHZ[b]));
                }
            });
        }
    }

    fn map_section(&mut self, ui: &mut egui::Ui) {
        let half = Self::half(ui);
        ui.label(theme::caption("Map"));
        ui.horizontal(|ui| {
            let r = theme::chip_sized(
                ui,
                false,
                format!("PROJ  {}", self.proj.mode.label()),
                CYAN,
                half,
            );
            if r.on_hover_text("Cycle AZEQ → ORTHO → MERC").clicked() {
                self.cycle_projection();
            }
            if theme::chip_sized(ui, false, "HOME", CYAN, half)
                .on_hover_text("Recentre on the QTH")
                .clicked()
            {
                self.go_home();
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("H").font(theme::mono(12.0)).color(CYAN));
            ui.label(RichText::new("shortcuts").size(12.0).color(TEXT_DIM));
        });
    }

    fn qrz_drawer(&mut self, ui: &mut egui::Ui) {
        theme::angled_frame(ui, CYAN_DIM, |ui| {
            ui.label(theme::caption("QRZ.com lookup"));
            if self.qrz.is_none() {
                ui.label(
                    RichText::new("Set qrz_user / qrz_pass in swlmap.conf")
                        .size(12.0)
                        .color(TEXT_DIM),
                );
                return;
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.qrz_call)
                    .hint_text("Callsign…")
                    .desired_width(f32::INFINITY)
                    .font(theme::mono(14.0)),
            );
            if !r.has_focus() && self.qrz_call.is_empty() {
                r.request_focus();
            }
            if r.lost_focus()
                && ui.input(|i| i.key_pressed(Key::Enter))
                && !self.qrz_call.trim().is_empty()
            {
                self.qrz_status = "LOOKING UP…".into();
                if let Some(q) = self.qrz.as_mut() {
                    q.lookup(&self.qrz_call);
                }
            }
            if !self.qrz_status.is_empty() {
                ui.label(RichText::new(&self.qrz_status).size(12.0).color(YELLOW));
            }
        });
        ui.add_space(SECTION_GAP);
    }

    fn target_drawer(&mut self, ui: &mut egui::Ui) {
        let mut submit = false;
        theme::angled_frame(ui, CYAN_DIM, |ui| {
            ui.label(theme::caption("Target"));
            let w = ui.available_width();
            let field = |ui: &mut egui::Ui, v: &mut String, hint: &str, width: f32| {
                let r = ui.add(
                    egui::TextEdit::singleline(v)
                        .hint_text(hint)
                        .desired_width(width)
                        .font(theme::mono(14.0)),
                );
                r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            };
            submit |= field(ui, &mut self.tgt_name, "Name", w);
            for (cap, v, hint) in [
                ("Lat", &mut self.tgt_lat, "-90..90"),
                ("Lon", &mut self.tgt_lon, "-180..180"),
            ] {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 20.0), Sense::hover());
                    ui.painter().text(
                        r.left_center(),
                        Align2::LEFT_CENTER,
                        cap.to_uppercase(),
                        FontId::new(11.0, theme::bold()),
                        CYAN_DIM,
                    );
                    submit |= field(ui, v, hint, ui.available_width());
                });
            }
            ui.horizontal(|ui| {
                if self.tgt_error {
                    ui.label(RichText::new("OUT OF RANGE").size(12.0).color(ALERT));
                }
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 24.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        submit |= theme::chip(ui, false, "SET").clicked();
                    },
                );
            });
        });
        ui.add_space(SECTION_GAP);
        if submit {
            match (
                config::parse_num(&self.tgt_lat),
                config::parse_num(&self.tgt_lon),
            ) {
                (Some(la), Some(lo))
                    if (-90.0..=90.0).contains(&la) && (-180.0..=180.0).contains(&lo) =>
                {
                    let name = self.tgt_name.trim().to_string();
                    self.set_target(la, lo, &name, Vec::new());
                    self.drawer = Drawer::None;
                }
                _ => self.tgt_error = true,
            }
        }
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let mut open = true;
        let r = egui::Window::new(
            RichText::new("SHORTCUTS")
                .family(theme::bold())
                .color(TEXT_STRONG),
        )
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .frame(theme::window_frame())
        .anchor(Align2::LEFT_TOP, vec2(24.0, 24.0))
        .show(ctx, |ui| {
            let rows: &[(Option<&str>, &str)] = &[
                (None, "Mouse"),
                (Some("Scroll"), "Zoom in / out (at the cursor)"),
                (Some("Drag"), "Pan — rotates the globe in ORTHO"),
                (None, "Keyboard"),
                (
                    Some("← →"),
                    "Pan (AZEQ) · rotate (ORTHO) · centre lon (MERC)",
                ),
                (Some("↑ ↓"), "Pan (AZEQ, MERC) · rotate (ORTHO)"),
                (Some("R"), "Reset view — centre and zoom"),
                (Some("X"), "Swap source (QTH) ↔ target"),
                (Some("H"), "Show or hide this window"),
                (Some("Q  Esc"), "Quit"),
            ];
            egui::Grid::new("help")
                .num_columns(2)
                .spacing(vec2(14.0, 4.0))
                .show(ui, |ui| {
                    for (k, d) in rows {
                        match k {
                            None => {
                                ui.label(theme::caption(d));
                                ui.end_row();
                            }
                            Some(k) => {
                                ui.label(RichText::new(*k).font(theme::mono(14.0)).color(CYAN));
                                ui.label(RichText::new(*d).color(TEXT));
                                ui.end_row();
                            }
                        }
                    }
                });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Esc or H closes this window")
                    .size(11.5)
                    .color(TEXT_DIM),
            );
        });
        if let Some(r) = r {
            theme::paint_window_border(ctx, &r.response);
        }
        if !open {
            self.help_open = false;
        }
    }

    fn data_window(&mut self, ctx: &egui::Context, now: i64) {
        if !self.data_open {
            return;
        }
        let d = &self.data;
        let rows: Vec<(&str, Option<i64>)> = vec![
            ("Kp", d.kp.and_then(|v| v.ts)),
            ("Bz", d.bz.and_then(|v| v.ts)),
            ("SFU", d.sfu.and_then(|v| v.ts)),
            ("SSN", d.ssn.and_then(|v| v.ts)),
            ("X-ray", d.xray.as_ref().and_then(|v| v.ts)),
            ("R/S/G", d.scales.and_then(|v| v.ts)),
            ("SW speed", d.wind.and_then(|v| v.ts)),
            ("CH HSS", d.chhss.and_then(|v| v.ts)),
            ("DRAP", d.drap.as_ref().and_then(|v| v.ts)),
            ("MUF", d.muf_ts),
            ("E's", d.spore.as_ref().and_then(|v| v.ts)),
            ("Aurora", d.aurora.as_ref().and_then(|v| v.ts)),
        ];
        let mut open = true;
        let r = egui::Window::new(
            RichText::new("FEED AGE")
                .family(theme::bold())
                .color(TEXT_STRONG),
        )
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .frame(theme::window_frame())
        .anchor(Align2::RIGHT_TOP, vec2(-SIDEBAR_W - 16.0, 120.0))
        .show(ctx, |ui| {
            egui::Grid::new("ages")
                .num_columns(3)
                .spacing(vec2(18.0, 3.0))
                .show(ui, |ui| {
                    for h in ["DATA", "AGE", "RATE"] {
                        ui.label(theme::caption(h));
                    }
                    ui.end_row();
                    for (name, ts) in rows {
                        ui.label(RichText::new(name).font(theme::mono(13.5)).color(TEXT));
                        ui.label(
                            RichText::new(format_age(ts, now))
                                .font(theme::mono(13.5))
                                .color(TEXT_STRONG),
                        );
                        ui.label(RichText::new("15m").font(theme::mono(13.5)).color(TEXT_DIM));
                        ui.end_row();
                    }
                });
        });
        if let Some(r) = r {
            theme::paint_window_border(ctx, &r.response);
        }
        if !open {
            self.data_open = false;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        config::save_state(&self.config_path, &self.session());
        if self.fifo.is_some() {
            ipc::remove_fifo();
        }
    }
}

// ── helpers ─────────────────────────────────────────────────────────

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn ui_time() -> f64 {
    let n = chrono::Utc::now();
    (n.timestamp() % 1000) as f64 + n.timestamp_subsec_millis() as f64 / 1000.0
}

fn f32x2((x, y): (f64, f64)) -> [f32; 2] {
    [x as f32, y as f32]
}

fn wrap_lon(mut lon: f64) -> f64 {
    while lon > 180.0 {
        lon -= 360.0;
    }
    while lon < -180.0 {
        lon += 360.0;
    }
    lon
}

pub fn format_coord((lat, lon): (f64, f64)) -> String {
    format!(
        "{:.2}{}, {:.2}{}",
        lat.abs(),
        if lat >= 0.0 { 'N' } else { 'S' },
        lon.abs(),
        if lon >= 0.0 { 'E' } else { 'W' }
    )
}

pub fn build_label(name: &str, pos: (f64, f64)) -> String {
    if name.is_empty() {
        format_coord(pos)
    } else {
        format!("{name} ({})", format_coord(pos))
    }
}

pub fn format_age(ts: Option<i64>, now: i64) -> String {
    let Some(ts) = ts else { return "--".into() };
    let a = (now - ts).max(0);
    if a < 60 {
        format!("{a}s")
    } else if a < 3600 {
        format!("{}m{}s", a / 60, a % 60)
    } else {
        format!("{}h{}m", a / 3600, (a % 3600) / 60)
    }
}

fn lines(p: &egui::Painter, ls: &[Line], stroke: Stroke, to: &impl Fn([f32; 2]) -> Pos2) {
    for l in ls {
        p.add(Shape::line(l.iter().map(|&q| to(q)).collect(), stroke));
    }
}

fn fill_mesh(f: &Fill, color: Color32, to: &impl Fn([f32; 2]) -> Pos2) -> Shape {
    Shape::mesh(Mesh {
        indices: f.idx.clone(),
        vertices: f
            .pos
            .iter()
            .map(|&p| Vertex {
                pos: to(p),
                uv: WHITE_UV,
                color,
            })
            .collect(),
        ..Default::default()
    })
}

fn alpha_mesh(a: &AlphaMesh, rgb: [u8; 3], to: &impl Fn([f32; 2]) -> Pos2) -> Shape {
    if a.idx.is_empty() {
        return Shape::Noop;
    }
    Shape::mesh(Mesh {
        indices: a.idx.clone(),
        vertices: a
            .pos
            .iter()
            .zip(&a.alpha)
            .map(|(&p, &al)| Vertex {
                pos: to(p),
                uv: WHITE_UV,
                color: Color32::from_rgba_unmultiplied(
                    rgb[0],
                    rgb[1],
                    rgb[2],
                    (al.clamp(0.0, 1.0) * 255.0) as u8,
                ),
            })
            .collect(),
        ..Default::default()
    })
}

/// Uppercase tag under a marker, on a translucent dark plate.
fn label(p: &egui::Painter, at: Pos2, text: &str, color: Color32, font: &FontId, clip: Rect) {
    if !clip.expand(200.0).contains(at) {
        return;
    }
    let galley = p.layout_no_wrap(text.to_uppercase(), font.clone(), color);
    let pos = at + vec2(-galley.size().x / 2.0, 10.0);
    let r = Rect::from_min_size(pos, galley.size()).expand2(vec2(5.0, 2.0));
    p.rect_filled(r, 0.0, Color32::from_black_alpha(170));
    p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(2.0, color));
    p.galley(pos, galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let l = |b: &[u8]| RawLayer::from_shp(b).unwrap();
        App::new(
            None,
            Options {
                config_path: "/nonexistent".into(),
                config: Config::default(),
                qth: (45.5, -73.6),
                qth_name: "HOME".into(),
                target: (52.4, 5.6),
                target_name: "TGT".into(),
                center: (10.0, 10.0),
                view: Some(View {
                    zoom_km: 5000.0,
                    pan: (100.0, -50.0),
                    mode: Mode::Ortho,
                    center: (10.0, 10.0),
                }),
                detail: Some("Stn|6020 kHz".into()),
                coast: l(crate::COAST_SHP),
                borders: l(crate::BORDER_SHP),
                land: l(crate::LAND_SHP),
                live: false,
            },
        )
    }

    #[test]
    fn restores_view_and_session() {
        let a = app();
        assert_eq!(a.info_lines, vec!["STN: STN", "FREQ: 6020 KHZ"]);
        let s = a.session();
        assert_eq!(s.view.mode, Mode::Ortho);
        assert_eq!(s.view.center, (10.0, 10.0));
        assert_eq!(s.view.zoom_km, 5000.0);
        assert_eq!(s.target_name, "TGT");
        assert!(!a.geo.land.idx.is_empty() && !a.geo.coast.is_empty());
    }

    #[test]
    fn projection_cycle_and_home() {
        let mut a = app();
        a.cycle_projection(); // ORTHO → MERC
        assert_eq!(a.proj.mode, Mode::Mercator);
        assert_eq!((a.proj.clat, a.proj.clon), (10.0, 10.0));
        a.cycle_projection(); // → AZEQ recentres on the QTH
        assert_eq!(a.proj.mode, Mode::Azeq);
        assert_eq!((a.proj.clat, a.proj.clon), (45.5, -73.6));
        assert_eq!(a.pan, (0.0, 0.0));
        assert!((a.zoom_km - 2.0 * std::f32::consts::PI * EARTH_R as f32).abs() < 1.0);
        a.rebuild(0);
        assert_eq!(a.geo.qth, Some([0.0, 0.0]));
    }

    #[test]
    fn swap_moves_home() {
        let mut a = app();
        a.swap();
        assert_eq!(a.qth, (52.4, 5.6));
        assert_eq!(a.target, (45.5, -73.6));
        assert_eq!(
            (a.qth_name.as_str(), a.target_name.as_str()),
            ("TGT", "HOME")
        );
        a.set_center(0.0, 0.0);
        a.go_home();
        assert_eq!((a.proj.clat, a.proj.clon), (52.4, 5.6));
    }

    #[test]
    fn layers_without_data_are_empty() {
        let mut a = app();
        a.toggle_layer("aurora");
        assert!(a.layers.aurora && a.geo.aurora.idx.is_empty());
        let body = r#"{"coordinates":[[10,65,90],[11,65,90],[10,66,90],[11,66,90]]}"#;
        a.ingest(Feed::Aurora, body, 0);
        assert!(!a.geo.aurora.idx.is_empty());
        a.toggle_layer("aurora");
        assert!(a.geo.aurora.idx.is_empty());
    }

    #[test]
    fn labels_and_ages() {
        assert_eq!(format_coord((45.5, -73.567)), "45.50N, 73.57W");
        assert_eq!(build_label("", (-1.0, 2.0)), "1.00S, 2.00E");
        assert_eq!(build_label("VE2", (0.0, 0.0)), "VE2 (0.00N, 0.00E)");
        assert_eq!(format_age(None, 0), "--");
        assert_eq!(format_age(Some(0), 59), "59s");
        assert_eq!(format_age(Some(0), 125), "2m5s");
        assert_eq!(format_age(Some(0), 7380), "2h3m");
    }
}
