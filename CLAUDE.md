# CLAUDE.md

Guidance for Claude Code in this repository.

## What this is

swlmap is a Rust/egui (eframe 0.36, glow backend) port of azMapGTK
(`../azMapGTK`, C/GTK4/OpenGL). It uses the sdroxide-inspired theme shared
with `../swlsched`. It is a single binary crate, edition 2024.

## Commands

```sh
cargo build --release
cargo test                      # pure-logic tests, no display or network
cargo test -- --ignored         # live_feeds: downloads and parses all 12 feeds
cargo clippy --all-targets      # keep at zero warnings
```

GUI windows cannot be captured from Claude's shell, because the compositor
refuses capture. To check rendering headlessly:

1. Copy the crate to a scratch directory.
2. In the copy only, add the dev-dependency
   `egui_kittest = { version = "0.36", features = ["wgpu", "snapshot"] }`.
3. Build `App::new(None, Options { live: false, .. })`. Feed it data with
   `App::ingest(feed, body, now)`.
4. Render with `Harness::builder().build_ui_state(...)`. On pass 0, call
   `theme::apply(ui.ctx())` and return without drawing.

## Layout

| Module | Role |
|---|---|
| `proj.rs` | AZEQ/ORTHO/MERC forward and inverse in km, plus distance, azimuth, destination and great-circle points |
| `geom.rs` | Shapefile parser for PolyLine/Polygon `.shp`. Line projection splits at jumps of more than 5000 km. Land rings are clipped (ORTHO hemisphere; AZEQ at 175° with boundary-arc insertion; MERC per-ring wrap) and tessellated even-odd with lyon. Also the graticule, range rings, and the polar or rectangular `alpha_mesh` used for night, aurora and DRAP |
| `overlay.rs` | Feed URLs and pure parsers. Includes IDW plus marching squares for E's |
| `net.rs` | ureq (HTTPS only) fetch threads and the QRZ.com session/lookup |
| `ipc.rs` | Target FIFO `$XDG_RUNTIME_DIR/azmap-target.fifo`. The wire format is identical to azmap-gtk: `lat,lon,name\|station\|freq\|country\|site\|lang\|target` |
| `config.rs` | Same keys as `azmap.conf`, at `$XDG_CONFIG_HOME/swlmap/swlmap.conf`, seeded from `~/.config/azmap.conf`. Session state is merge-written on exit with 0600 permissions |
| `beacon.rs` | NCDXF 18-beacon × 5-band schedule (10 s slots) |
| `solar.rs` | Subsolar point and zenith angle |
| `app.rs` | State, input, map painting (km space → screen each frame) and the sidebar |
| `theme.rs` | Copied from swlsched |

Geometry is rebuilt only when it is dirty:
- `dirty_all` is set when the projection, centre or data change.
- `dirty_target` is set when the QTH or target changes.
- The night mesh is rebuilt every 60 s.

Painting transforms the cached km-space meshes each frame.

## Release process

The Arch package (`packaging/archlinux/PKGBUILD`) builds the git tag
`v$pkgver` from GitHub, not the working tree or `main`. It has no `pkgver()`
function on purpose: with one, makepkg rewrites `pkgver` in the PKGBUILD after
every build.

To release version X.Y.Z:

1. Set `version = "X.Y.Z"` in `Cargo.toml` and `pkgver=X.Y.Z` in the
   PKGBUILD. Reset `pkgrel=1` if it was raised.
2. Run `cargo build --release` to update `Cargo.lock`, then `cargo test` and
   `cargo clippy --all-targets`.
3. Commit `Cargo.toml`, `Cargo.lock`, the PKGBUILD and the change itself as
   `Release X.Y.Z: <summary>`.
4. `git tag -a vX.Y.Z -m "swlmap X.Y.Z"`, then `git push --follow-tags`.
5. The user builds and installs with
   `cd packaging/archlinux && makepkg -si`. That step needs sudo, so leave
   it to them.

To rebuild the same version with only packaging changes, raise `pkgrel`
instead and don't add a tag.

## Conventions

- Keep CLI arguments, FIFO path and format, and config keys compatible with
  azmap-gtk. swlsched depends on the FIFO.
- The three Natural Earth `.shp` files in `data/` are `include_bytes!`'d.
