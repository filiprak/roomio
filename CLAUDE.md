# Roomio

Native Linux-first interior design app: draw an apartment plan in 2D, see it in
3D, furnish it. Rust, GPUI for the interface, a separate wgpu engine for 3D.

## Crates

| Crate | Role | Must not depend on |
|---|---|---|
| `roomio-core` | Plan model, geometry, room detection, units, commands | UI, GPU, disk |
| `roomio-store` | `.roomio` SQLite file: autosave, undo history, versions, assets | UI, GPU |
| `roomio-io` | Model/texture import, `Scene` (project as meshes), exports | UI, GPU, store |
| `roomio-render` | wgpu engine, windowless; scene in, pixels out | UI |
| `roomio-ui` | Design tokens, icons, components, gallery | domain crates |
| `roomio-app` | Desktop app (`roomio-app`) | |
| `roomio-cli` | `roomio` command for people and AI agents | UI |

## Rules

- **Every edit is a `Command`** in `roomio-core`. Never mutate a `Project`
  from the app or CLI directly: undo, autosave and CLI parity depend on it.
- A new feature is done when it works in the app **and** the CLI.
- Lengths are `f64` millimetres, angles are degrees in the model. Plan axes: x right, y down.
  3D axes: metres, y up, plan (x, y) maps to (x, z).
- Convert units only at the edges, through `UnitSystem`. Metric is the default.
- The app and the CLI may have the same file open. `Store::apply` always works on
  the newest revision; the app polls `Store::refresh` for outside changes.
- What is selected in the app is in the project file for the CLI to read, but not in the `Project`:
  `roomio selection`. Change it through `Editor::select`, which also publishes it.
- Things that are there move only on the plan and only with Shift held, never in the 3D view.
- Preferences of the person go in `roomio_store::Settings` and the settings dialog; what belongs
  to a home (units, facade) stays in the `Project`.
- Surroundings are photos in `roomio-render/assets` (CC0, see its README), one for each place and
  time of day. `examples/make_outside.rs` prepares them. The sun of the photo is turned to ours.
- Furniture with a left and a right version is one model; `Item::flipped` swaps its sides. Scenes
  get a mirrored mesh (`Library::flipped_model`), never a negative scale, which shows the inside.
- Lamps are furniture: an `Item` whose model or own `light` (lumens) is set. They shine when the
  sun is low, or as `Lighting::lamps` says. Light comes from the glowing parts of the model; a part named `shade` is a lampshade.
  Long, thin ones (LED strips) are lines of light (`Lamp::half`), never rows of small lamps, which
  show as patches.
  Models that `hang` are placed from the ceiling down; their part named `cord` gets longer.
- Rooms are derived from walls, never drawn or stored as geometry.
- Colours, spacing and type come from `roomio-ui` tokens, never literals in the app.
- `Project::lighting` balances lamps, sun and sky (in `Scene`, needs new light) and says how pictures
  are developed (`Options::developed`, only under a roof, keeps the light). `Look` has the presets.
  Daylight is far stronger than lamps, so what counts is their ratio; the meter evens out the rest.
- Furniture is added while the program runs, never by rebuilding it. Only a few basic models are
  built in and committed (`catalog.rs`, `make_assets`); all others go to the person's library
  (`roomio_store::Shelf`, `~/.local/share/roomio/models`, `roomio library add`) and never into
  this repository. The app watches that folder. Placing a model copies it into the project.
  The skill `furniture-from-url` makes a model from the page of a product.
- Files come in through `roomio_io::import`, used by the app and the CLI alike.
- `gpui_platform` opens no window without its `wayland` feature, and says nothing. Its `x11`
  feature does not build in 0.3.0 (missing `zed-xim` release), so the app needs Wayland.
- GPUI can't embed GPU textures on Linux, so 3D frames are read back and painted
  as images. Keep rendering off the UI thread.

- How bright pictures are indoors depends on where one stands, never on what is in view:
  `Tracer::meter` gives stops to add to `Options::exposure`. The app gets used to them bit by
  bit (`Eyes`) and fades from the quick picture to the exact one (`Fade`).
- Edges are smooth because the parts of a pixel are developed (exposure, tone mapping) before they
  are mixed, never after. For `Renderer` these are its samples, for `Tracer` the surface in the
  middle and the rest (`Beside`), which the denoiser leaves alone.
- `Renderer` draws every frame while things move. `Tracer` follows light: `bake` lights the
  surfaces for the renderer (a lightmap, without direct sun), `refine` perfects a still view.
  Anything visible has to be added to both. The tracer uses its own ray tree in compute
  shaders, as many computers (and wgpu) have no dependable ray tracing hardware support.
  The tree has eight children a node, with boxes in a byte a side (`bvh.rs`). Rays to lights are
  not traced where they are needed: `hope` notes them, and `trace` follows all rays of a step in
  one loop, so that pixels wait less for each other.
  Sunlight that bounces on is looked up in a map (`map_sun`), made once for each scene.
  After 8 samples of `bake`, paths end at surfaces whose light is known (`known_light`), so
  bake before `refine`: it is several times faster. Keep what runs per step of a path small
  and alike for all pixels; they wait for each other. Measure with the `speed` example.

## Commands

```sh
cargo run -p roomio-app -- path/to/home.roomio
cargo run -p roomio-cli -- --help
cargo run -p roomio-cli -- selection home.roomio   # what the person has selected in the app
cargo run -p roomio-cli -- library add chair.glb --name "My chair"   # shows up in the app at once
cargo run -p roomio-cli -- render home.roomio out.png --room kitchen
cargo run --release -p roomio-cli -- render home.roomio out.png --room kitchen --realistic
cargo run -p roomio-io --example make_assets   # regenerate the bundled furniture and textures
cargo run -p roomio-ui --example gallery --features testing
cargo run --release -p roomio-render --example speed   # time per frame and per light sample
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Tests, clippy and fmt must pass before each commit. Check visual changes by
looking at a render or screenshot, not only by compiling.

## Commits

Always commit when a piece of work is done and the checks pass, without being asked.
Commit directly to `main`; don't create a branch unless asked to.

Use [Conventional Commits](https://www.conventionalcommits.org): `type(scope): summary`.

- Types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`, `chore`.
- The scope is the crate without its prefix (`core`, `store`, `io`, `render`, `ui`, `app`,
  `cli`). Leave it out when a change is about the whole project.
- The summary is imperative, starts in lower case and has no full stop at the end.
- Mark breaking changes, such as to the `.roomio` format or CLI arguments, with `!` after the
  type and scope, and a `BREAKING CHANGE:` footer.
