# swlmap

Great-circle map for shortwave listeners and hams, with live space-weather
overlays. A Rust/egui port of [azMapGTK](https://github.com/dielectric-coder/azMapGTK) (C/GTK4/OpenGL), with a
theme borrowed from sdroxide.

![swlmap](docs/screenshot.png)

## Features

- **Three projections**, cycled with **PROJ**:
  - azimuthal equidistant centred on your QTH (AZEQ);
  - orthographic globe (ORTHO);
  - Mercator (MERC).
- **QTH → target** great-circle path, with distance, azimuth to the target and back-azimuth, plus 2000 km range rings.
- **Day/night terminator**, updated every minute.
- **Overlays**, each refreshed every 15 minutes:
  - **Aurora**: NOAA OVATION;
  - **DRAP**: D-region absorption;
  - **MUF**: contours from prop.kc2g.com;
  - **E's**: sporadic-E foEs contours interpolated from kc2g ionosonde soundings.
- **Space-weather indices** in the sidebar: Kp, Bz, SFU, SSN, latest X-ray flare, NOAA R/S/G scales, solar wind speed and CH HSS. **DATA** shows how old each feed is.
- **NCDXF/IARU beacons**: the 18 beacons are coloured by the band each is on right now, with the 20 m beacon and its countdown shown in the sidebar.
- **Set the target** three ways:
  - a QRZ.com callsign lookup;
  - typed coordinates;
  - the target FIFO, which swlsched writes to.
- The Natural Earth 110m coastline, land and border shapefiles are compiled into the binary, so there are no data files to install.

## Usage

```
swlmap <center_lat> <center_lon> <target_lat> <target_lon> [options]
swlmap <target_lat> <target_lon> [options]     # centre (QTH) from config
swlmap [options]                                # QTH + last target from config

  -c NAME    QTH name        -t NAME    target name
  -d DETAIL  station|freq|country|site|lang|target  (sidebar lines)
  -s PATH    shapefile directory or .shp (repeatable; replaces built-ins)
```

These are the same arguments `azmap-gtk` takes.

| Input | Action |
|---|---|
| Scroll | Zoom (at the cursor) |
| Drag | Pan; rotate the globe in ORTHO; shift the centre longitude in MERC |
| ← → ↑ ↓ | Pan / rotate |
| R | Reset the view |
| X | Swap QTH ↔ target |
| H | Shortcuts window |
| Q, Esc | Quit |

## Target FIFO

swlmap listens on `$XDG_RUNTIME_DIR/azmap-target.fifo`, the same path and wire
format as azmap-gtk, so swlsched's `m`/`t` keys update a running swlmap:

```
lat,lon,name|station|freq kHz|country|site|lang|target\n
```

```sh
echo '52.3,5.1,R. Netherlands|R. Netherlands|6020 kHz|HOL|Flevoland|E|NAm' \
  > "$XDG_RUNTIME_DIR/azmap-target.fifo"
```

## Configuration

`$XDG_CONFIG_HOME/swlmap/swlmap.conf` is created on first run (mode 0600). It
is copied from `~/.config/azmap.conf` when that file exists. The keys are:

```ini
name = VE2XYZ
lat = 45.5017
lon = -73.5673
qrz_user = VE2XYZ      # optional, enables QRZ lookup
qrz_pass = ...
```

On exit swlmap saves the target, view (zoom, pan, projection, centre) and
window size. It merges them into the file and leaves comments and other keys
untouched. Decimals may use `.` or `,`.

## Build

```sh
cargo build --release          # target/release/swlmap
cargo test                     # unit tests
cargo test -- --ignored        # also fetch and parse every live feed
cd packaging/archlinux && makepkg -si   # builds the tag v$pkgver from GitHub
```

## Credits and licence

GPL-3.0-or-later.

- **azMapGTK:** GPL-2.0-or-later.
- **sdroxide theme:** GPLv3.
- **Fonts:** Chakra Petch and Share Tech Mono, both SIL OFL 1.1.
- **Map data:** [Natural Earth](https://www.naturalearthdata.com/), public domain.
- **Live data sources:**
  - NOAA SWPC: aurora, DRAP, Kp, Bz, SFU, SSN, scales, X-ray, solar wind and the forecast discussion;
  - [prop.kc2g.com](https://prop.kc2g.com/): MUF and ionosonde data;
  - QRZ.com XML API, which needs a subscription.
