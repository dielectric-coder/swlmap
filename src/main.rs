//! swlmap — great-circle map with space-weather overlays.
//!
//! Command line is compatible with azMapGTK's `azmap-gtk`:
//!   swlmap <center_lat> <center_lon> <target_lat> <target_lon> [options]
//!   swlmap <target_lat> <target_lon> [options]     (centre from config)
//!   swlmap [options]                                (centre from config)

mod app;
mod beacon;
mod config;
mod geom;
mod ipc;
mod net;
mod overlay;
mod proj;
mod solar;
mod theme;

use geom::RawLayer;
use std::path::{Path, PathBuf};

const COAST_SHP: &[u8] = include_bytes!("../data/ne_110m_coastline.shp");
const BORDER_SHP: &[u8] = include_bytes!("../data/ne_110m_admin_0_boundary_lines_land.shp");
const LAND_SHP: &[u8] = include_bytes!("../data/ne_110m_land.shp");

fn usage(prog: &str) -> String {
    format!(
        "Usage: {prog} <center_lat> <center_lon> <target_lat> <target_lon> [options]
       {prog} <target_lat> <target_lon> [options]  (center from config)
       {prog} [options]                             (center from config)

Options:
  -c NAME    Center location name
  -t NAME    Target location name
  -d DETAIL  Station detail string (station|freq|country|site|lang|target)
  -s PATH    Shapefile directory or .shp file (repeatable)
  -h, --help Show this help message
  -V, --version

Config: $XDG_CONFIG_HOME/swlmap/swlmap.conf (seeded from ~/.config/azmap.conf)
Target FIFO: $XDG_RUNTIME_DIR/azmap-target.fifo"
    )
}

fn is_option(a: &str) -> bool {
    let mut c = a.chars();
    c.next() == Some('-') && c.next().is_some_and(|ch| !ch.is_ascii_digit() && ch != '.')
}

fn num(s: &str) -> Result<f64, String> {
    config::parse_num(s).ok_or_else(|| format!("coordinate arguments must be finite numbers: {s}"))
}

/// Find the first `.shp` in `dir` (or one level down) whose file name
/// matches `pred`.
fn find_shp(dir: &Path, pred: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    let mut subdirs = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            subdirs.push(p);
        } else if let Some(n) = p.file_name().and_then(|n| n.to_str())
            && n.ends_with(".shp")
            && pred(n)
        {
            return Some(p);
        }
    }
    subdirs.into_iter().find_map(|d| find_shp(&d, pred))
}

fn load_shp(path: &Path, into: &mut Option<RawLayer>) {
    match std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|b| RawLayer::from_shp(&b))
    {
        Ok(l) => match into {
            Some(x) => x.append(l),
            None => *into = Some(l),
        },
        Err(e) => eprintln!("Warning: {}: {e}", path.display()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let prog = Path::new(&args[0])
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("swlmap")
        .to_string();
    match run(&prog, &args[1..]) {
        Ok(()) => {}
        Err(e) => {
            if !e.is_empty() {
                eprintln!("Error: {e}");
            }
            eprintln!("{}", usage(&prog));
            std::process::exit(1);
        }
    }
}

fn run(prog: &str, args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", usage(prog));
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("swlmap {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let config_path = config::ensure_file();
    let cfg = config::load(&config_path);
    let qth_cfg = cfg.qth.unwrap_or((0.0, 90.0));

    let npos = args.iter().take_while(|a| !is_option(a)).count().min(4);
    let (mut qth_name, mut target_name) = (cfg.name.clone(), String::new());
    let mut cli_center = false;
    let (qth, target, rest) = match npos {
        4 => {
            cli_center = true;
            qth_name.clear();
            (
                (num(&args[0])?, num(&args[1])?),
                (num(&args[2])?, num(&args[3])?),
                &args[4..],
            )
        }
        2 | 3 => (qth_cfg, (num(&args[0])?, num(&args[1])?), &args[2..]),
        _ => {
            let t = match cfg.target {
                Some(t) => {
                    target_name = cfg.target_name.clone();
                    t
                }
                None => qth_cfg,
            };
            (qth_cfg, t, args)
        }
    };

    let mut detail = None;
    let mut shp_paths: Vec<PathBuf> = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" => qth_name = it.next().ok_or("-c needs a value")?.clone(),
            "-t" => target_name = it.next().ok_or("-t needs a value")?.clone(),
            "-d" => detail = Some(it.next().ok_or("-d needs a value")?.clone()),
            "-s" => shp_paths.push(it.next().ok_or("-s needs a value")?.into()),
            s if !s.starts_with('-') => shp_paths.push(s.into()),
            s => return Err(format!("Unknown option: {s}")),
        }
    }

    // Map layers: -s overrides (merged), else the copies compiled in.
    let (mut coast, mut borders, mut land) = (None, None, None);
    for p in &shp_paths {
        if p.is_dir() {
            if let Some(f) = find_shp(p, &|n| n.contains("coastline")) {
                load_shp(&f, &mut coast);
            }
            if let Some(f) = find_shp(p, &|n| n.contains("boundary") && n.contains("land")) {
                load_shp(&f, &mut borders);
            }
            if let Some(f) = find_shp(p, &|n| n.ends_with("_land.shp") && !n.contains("boundary")) {
                load_shp(&f, &mut land);
            }
        } else {
            load_shp(p, &mut coast);
        }
    }
    let embedded = |b: &[u8]| RawLayer::from_shp(b).expect("embedded shapefile");
    let coast = coast.unwrap_or_else(|| embedded(COAST_SHP));
    let borders = borders.unwrap_or_else(|| embedded(BORDER_SHP));
    let land = land.unwrap_or_else(|| embedded(LAND_SHP));

    let center = match (cli_center, cfg.view) {
        (false, Some(v)) => v.center,
        _ => qth,
    };
    println!("Center:   {:.4}, {:.4}", qth.0, qth.1);
    println!("Target:   {:.4}, {:.4}", target.0, target.1);
    println!(
        "Distance: {:.1} km",
        proj::distance(qth.0, qth.1, target.0, target.1)
    );

    let size = cfg.window.unwrap_or((800.0 + app::SIDEBAR_W, 800.0));
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("swlmap")
            .with_app_id("swlmap")
            .with_inner_size(size)
            .with_min_inner_size((640.0, 560.0)),
        ..Default::default()
    };
    let view = cfg.view;
    let opts = app::Options {
        config_path,
        config: cfg,
        qth,
        qth_name,
        target,
        target_name,
        center,
        view,
        detail,
        coast,
        borders,
        land,
        live: true,
    };
    eframe::run_native(
        "swlmap",
        native,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(Some(&cc.egui_ctx), opts)))
        }),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_detection() {
        assert!(!is_option("-45.5"));
        assert!(!is_option("-.5"));
        assert!(!is_option("12"));
        assert!(is_option("-c"));
        assert!(is_option("--help"));
    }
}
