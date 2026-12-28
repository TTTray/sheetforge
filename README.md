<p align="center">
  <img src="docs/images/icon-128.png" width="112" alt="SheetForge icon">
</p>

<h1 align="center">SheetForge</h1>

<p align="center">
  <b>Free, open-source 2D CAD/CAM for CNC plasma tables.</b><br>
  Draw it, trace it, nest it, simulate it, and cut it. Think SheetCAM, but free, fast and friendly.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust">
  <img alt="Platforms" src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-4c566a">
  <img alt="Posts" src="https://img.shields.io/badge/posts-FireControl%20%7C%20Torchmate%20%7C%20LinuxCNC%20%7C%20GRBL-d08770">
  <img alt="MCP" src="https://img.shields.io/badge/AI-MCP%20server-88c0d0">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-a3be8c">
</p>

![A full job: a traced sign, a mandala, gears, flanges, brackets and gussets nested on a 48 × 30 sheet with toolpaths](docs/images/job.png)

> ⚠️ **Early development.** Air-cut new programs (**Save dry run**) and test on scrap before cutting real parts.

## Why SheetForge

- **One small native app.** No cloud, no account, no subscription. It opens in about a second and runs fine on an old shop PC.
- **Made for plasma.** Kerf compensation, lead-ins that stay in the scrap, inside-first cut order, small-hole handling and THC control are automatic, not afterthoughts.
- **From any picture.** Turn a photo or drawing into clean cut paths, then fix it with real CAD tools.
- **Not locked to one table.** Ships with a Langmuir FireControl post that follows Langmuir's guide, a Lincoln Torchmate post written from Lincoln's manual (not tried on a machine yet), and editable templates for LinuxCNC, GRBL or a home-built table.

## Light on resources

Made to run on the old PC next to the table.

- **Idle costs nothing:** the window only redraws when something changes. The inbox is watched by a tiny background thread that wakes the app only when a file arrives.
- **Animations run at 30 fps**, and the simulation rebuilds its program only when the drawing or machine changes, never per frame.
- About **100 MB of RAM** (most of it the graphics driver), starts in about **0.2 s**, and the app is a single **28 MB** file with no runtime to install. System fonts are memory-mapped, not loaded.
- Works anywhere OpenGL 2.0 / GLES 2.0 does: Linux and Windows. (The detailed 3D table needs OpenGL 3.1 or WebGL 2; without it the 3D view uses simple shapes.)

## How it works

| | Step | What happens |
|---|---|---|
| 1 | **Get art in** | Import DXF or SVG, trace a PNG/JPG, draw with CAD tools, or generate a part (gear, flange, sign…). Fusion and SolidCraft can send parts with one click. |
| 2 | **Make it cuttable** | Join open paths, weld overlapping letters, add bridges to letter centres, or wrap art in a backing plate. **Check** flags anything that won't cut well. |
| 3 | **Set up the cut** | Pick a cut chart entry (e.g. *CUT60 · 16 ga mild steel*). Kerf offset, leads, cut side and order are worked out for you. |
| 4 | **Nest & simulate** | Pack parts onto one or more sheets, preview the finished metal, and watch the torch run with a time estimate. |
| 5 | **Post & cut** | Save `.nc` for your controller. Multi-sheet jobs give one program per sheet. |

## Screenshots

| Pictures to paths | Constraint sketches |
|---|---|
| ![Image to paths window tracing a mountain sign](docs/images/image-to-paths.png) | ![A sketch with fillets, dimensions and constraints](docs/images/sketch.png) |
| **Multi-sheet nesting** | **Small holes, never silently dropped** |
| ![Forty gussets interlocked in pairs across two sheets](docs/images/multi-sheet-nesting.png) | ![The adjusted-cuts report listing drill marks and hole size groups](docs/images/small-holes.png) |
| **Metal preview** | **Simulation** |
| ![Parts shown as solid steel](docs/images/metal-preview.png) | ![Torch simulation mid-run](docs/images/simulation.png) |

| **Simulate: digital twin** | **Follow the torch** |
|---|---|
| ![The 3D table running the real program](docs/images/digital-twin.png) | ![Close-up of the torch cutting, with sparks](docs/images/digital-twin-closeup.png) |

![A CrossFire XR cutting a 4 × 8 sheet](docs/images/digital-twin-xr.png)

![A Lincoln Torchmate 4800 cutting a 4 × 8 sheet](docs/images/digital-twin-torchmate.png)

| **Sign maker** | **Monogram maker** |
|---|---|
| ![Sign maker: two lines of text cut out of a plate with a double border](docs/images/sign-maker.png) | ![Monogram maker: an initial in a ring with a name banner](docs/images/monogram-maker.png) |
| **Stacked layers** | **Text on a curve** |
| ![Stacked layers: the art over a grown backing layer with spacer holes](docs/images/stacked-layers.png) | ![Text around a circle, outside on top and hanging underneath](docs/images/text-on-curve.png) |

![Straighten a phone photo of a drawing on paper, then trace it at true size](docs/images/straighten-photo.png)

![FireControl G-code with IHS probing, THC on/off and the program-speed line](docs/images/gcode.png)

## Features

### Get your design in
- **DXF**: lines, arcs, bulge polylines, splines, ellipses and blocks. Sloppy files are repaired, and hidden or `Defpoints` layers are skipped.
- **SVG** (text converted to outlines) and existing **G-code** for preview.
- **Pictures to paths**: *Outline* (silhouettes), *Posterize* (2–6 tone layers for stacked art), *Centerline* (pen drawings to single etch lines), *Edges* (photos) and *Halftone* (hole grids). Fast/Fine/Max quality, adaptive threshold, and **Main piece only** to drop wall texture and fall-out bits from photos of metal art. Or place a picture underneath as a reference to trace by hand.
- **Phone photos of drawings**: **Straighten photo** finds the sheet of paper, flattens the perspective and traces at true size (Letter, Legal, Tabloid, A4, A3 or custom).
- **CAD hand-off**: a **SolidCraft plugin** (flat patterns, sketches, top views), a **Fusion add-in**, a watched inbox folder, and `sheetforge send part.dxf`. See [integrations](integrations/README.md).

### Draw and edit
- Line, polyline, rectangle, circle, arc, polygon, star, slot, ellipse, and **text in any system font**, including text bent around an arc.
- **Sketch tab** that looks and works like SolidCraft's, in 2D: the same toolbar groups, browser and sketch card. Lines, rectangles, circles, arcs, slots and polygons in every usual way, plus ellipses, splines, text and construction lines; sizes typed as you draw (`1-1/2`, `25mm`); thirteen constraints; fillet, chamfer, trim, extend, break, offset, move, scale and mirror; **circular and rectangular patterns** that follow the original; **named sizes and formulas** (`width/2 + 1/8`); reference sizes in brackets. Blue lines can still move, white ones are pinned.
- **Node editing on any shape** (Modify tab), like Lincoln's Torchmate CAD: white page and rulers, sharp, tangent and rounded nodes, eight tools round a node while you hold the right button, absolute, relative or polar positions, and the same keys. **Find problems** rings little loops, specks, spikes, doubled nodes and gaps in imported art, and fixes the safe ones in one go.
- Trim, join, booleans, offset, weld, arrays, **pattern fill** (grilles), **bridges**, **backing plates** and simplify.
- **Makers**: a **sign maker** (cut-out or connected letters, plain/rounded/double borders, mounting holes), a **monogram maker** (initial in a ring with a name banner), **stacked layers** (2–3 layers with lined-up spacer holes for a 3D piece) and **text on a curve** (around circles, along arcs and any outline). Each one previews the finished metal and always comes out as one piece.
- **Ready-made parts**: flanges, gussets, brackets, involute gears, sprockets, mandalas, bolt circles and kerf test coupons.
- **Scripting**: a built-in Rhai console for generative art.

### CAM that knows plasma
- Inside/outside detection, true-arc kerf compensation, and arc or line leads that stay in scrap and never pierce a neighboring part.
- Inside-first ordering (islands before the holes that free them) and an optimized cut order.
- **Hole size groups**: each size range gets its own action (normal, **cut undersize** as a pilot to drill, best effort, on the line, drill mark or skip), feed %, THC off and centre pierce, optionally for round holes only. Small round holes get a 1/8″ pilot by default. A **hole preview** rings every small hole with what will happen to it, and every adjusted detail is listed.
- **Corner lock**: THC off (`H0`) through sharp corners and tight arcs so the torch doesn't dive, back on (`H1`) after.
- **Per-shape lead-ins** and start points, and micro-joints only on parts small enough to tip.
- **Narrow gaps** (mouth narrower than the kerf) are cut as pockets instead of gouging the part.
- **Micro-joint tabs**, **common-line cutting** (shared edges cut once), start-point picking, and etch/mark operations.
- A design check and a printable job sheet.
- **Tuning**: small test cuts that find your real speed, cut height, pierce delay and kerf, saved as your own cut chart entry.

### Nesting and sheets
- True-shape nesting with rotations, parts inside the holes of other parts, and nesting around parts already placed.
- It tries several part orders and keeps the best, and **interlocks awkward identical parts in pairs** (triangles, L-brackets).
- Quantities, **fill the sheet**, and **multi-sheet jobs** where overflow goes to sheet 2, 3… and each sheet gets its own program.
- **Remnant library**: save a sheet's leftover as a clean strip or a stepped outline, then nest the next job inside it.

### Simulate: a digital twin of your table
- A **Simulate** tab like Fusion's or SolidCraft's: a 3D model of your table runs the **actual G-code**, line by line. IHS probing, pierce and cut heights, retracts, torch and THC on/off, arc and sparks, the kerf burning in.
- Readouts for X, Y, real torch height, feed and state, the program with the running line highlighted (click to jump), a timeline with every firing, and next/previous cut.
- **A detailed CrossFire PRO, PRO MAX and XR, and Lincoln Torchmate 4400 and 4800**, modelled in SolidCraft down to the bolts: pick the table's own machine torch, a hand torch or your own, choose the extras (cable tube, laptop stand, torch guard, touchscreen, plasma cutter), and watch the gantry, Z axis, screws, bellows and cable chains move. The models take 1.1 MB together, so they run in the browser and on phones too.
- **Other tables** (CrossFire, production-style, home-built) are drawn from simple shapes sized by the machine profile, with your colours, slats, water tray and **torch holder** (floating head, rigid clamp, breakaway).
- `twin_check` for agents: dry-run the program and get run time, firings, the pierce/cut heights seen and any problems.

### Machines and posts
- **Langmuir FireControl** (CrossFire, PRO, XR): IHS probing, `H0`/`H1` THC control, `(PS…)` program speed, split circles and 4-decimal output, per Langmuir's post guide.
- **Lincoln Electric Torchmate 4400 / 4800** (Accumove controller, VMD software): `.gm` programs with `M64`/`M65` torch control, for a controller that does its own touch-off, heights and arc voltage. Written from Lincoln's VMD manual; **not tried on a real machine yet**, so dry-run it first.
- LinuxCNC QtPlasmaC, GRBL, and a generic Z + `G31` template. Every post is an editable TOML template.
- Machine profiles (bed size, probing, rapids) and cut charts, including PrimeWeld CUT60 starter values.

### AI built in
- An **MCP server** lets Claude or any MCP client drive SheetForge, either headless or live in the running app. Agents can draw, trace, sketch, nest, set up cuts, post G-code and take screenshots.

## Install

**Windows**: download **[SheetForge.exe](https://github.com/TTTray/sheetforge/releases/latest/download/SheetForge.exe)** and double-click it. That's all: nothing gets installed. It isn't signed, so the first time Windows may say *Windows protected your PC*: click **More info**, then **Run anyway**. (For the AI helper, get [the zip](https://github.com/TTTray/sheetforge/releases/latest/download/sheetforge-windows-x64.zip) instead.)

**Linux**: download [sheetforge-linux-x86_64.zip](https://github.com/TTTray/sheetforge/releases/latest/download/sheetforge-linux-x86_64.zip), unzip it and run `./sheetforge`. It needs a very recent system (glibc 2.44 or newer, such as an up-to-date Arch or CachyOS); on anything older, build it as below.

**Updates**: when a newer release is out, a blue **Update** button shows at the top right. **Update now** downloads it, checks it against the release's checksum, swaps it in and offers a restart. SheetForge asks GitHub for the newest version at every start and once a day, and sends nothing about you or your drawings. **Help ▸ Check for updates automatically** turns that off.

### Build it yourself

**Linux** (installs to `~/.local`, with menu entry and icon):

```bash
./scripts/install.sh
```

Arch users can use `packaging/PKGBUILD`.

**Windows**: build on Windows with `cargo build --release`, or cross-compile from Linux with `scripts/build-windows.sh`. Either way gives `sheetforge.exe` and `sheetforge-mcp.exe`. `scripts/package-release.sh` makes the release files.

**From source** (Rust stable):

```bash
cargo build --release
./target/release/sheetforge            # the app
./target/release/sheetforge-mcp        # MCP server (stdio)
```

Linux needs the usual X11/Wayland development libraries.

**In a browser (phone, tablet, any computer)**: SheetForge also builds for the web. Everything still runs on the device; nothing is uploaded.

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130   # match the version in Cargo.lock
./scripts/build-web.sh      # builds into web/
./scripts/serve-web.sh      # prints a link your phone can open on the same Wi-Fi
```

The web version opens files with the browser's picker (or drag and drop), and Save / Save .nc download the file. On a phone it has a bottom toolbar, slide-over panels and touch gestures (tap to pick, pinch to zoom, drag to pan, press and hold for the menu).

To use it anywhere, publish it as a static site: `./scripts/publish-web.sh OWNER/REPO` pushes it to GitHub Pages (or upload `web/` to any static host). All the computing happens on the device that opens it, and it works offline after the first visit; use **Add to Home Screen** for an app icon.

## AI / MCP

```bash
claude mcp add sheetforge -- /path/to/sheetforge-mcp
```

When the app is running (it listens on `127.0.0.1:27879`, localhost only), tools act on the open document and you watch it happen. When it isn't, the server works headless, and `launch_app` opens the window with the drawing. Start the app with `--no-control` to turn the port off.

The port only answers requests that carry a secret token. The app makes a new one at every start and saves it in `control-token` in the SheetForge config folder (`~/.config/sheetforge`, `%APPDATA%\SheetForge` on Windows), readable only by you. The MCP server, `sheetforge send` and the CAD add-ins read it from there. Commands can only write their own kinds of files (`.nc`, `.sfg`, `.dxf`, `.svg`, `.html`, `.png`).

Try asking:
- "Trace `eagle.jpg` 24 inches wide, main piece only, and nest it on the sheet."
- "Make 40 gussets, nest them on as many 24 × 24 sheets as needed, and save the G-code."
- "Sketch a 6 × 3 bracket with 1/2-inch corner fillets and two 3/8 holes 1 inch from each end."
- "Make a monogram for the Rodriguez family, est. 2019, 18 inches, then stack it on a backing layer with 4 spacer holes."
- "Straighten `drawing.jpg` (it's on letter paper) and trace it at true size."

## Documentation

- [User guide](docs/USER_GUIDE.md): the whole workflow, every tool, shortcuts and scripting.
- [CAD integrations](integrations/README.md): SolidCraft plugin, Fusion add-in, inbox folder.

## Project layout

| Path | What's there |
|---|---|
| `crates/sheetforge-core` | Geometry, import/export, tracing, sketch solver, CAM, nesting, posts, the command API (no UI). `api/` is one table of commands with their parameters; `library.rs` holds machines, posts, cut chart, parts and remnants; `edit.rs` the edits; `job.rs` turns a drawing into programs and simulates them. The app and the MCP server both go through these |
| `crates/sheetforge` | The egui desktop app |
| `crates/sheetforge-mcp` | The MCP server |
| `crates/machine-model` | The 3D table's file format, and the tool that makes it from the SolidCraft design |
| `integrations/` | SolidCraft plugin and Fusion add-in |
| `packaging/` | Icons, desktop entry, PKGBUILD, CI workflow |

## Thanks

The Sketch tab follows the workflow of [SolidCraft](https://github.com/tangency-labs/solidcraft), an open-source parametric CAD app, and uses its constraint solver (see [THIRD-PARTY.md](THIRD-PARTY.md)). SheetForge is a separate project and isn't affiliated with SolidCraft.

The detailed 3D tables are this project's own models, made from published sizes, drawings and photos. Langmuir Systems, CrossFire, Hypertherm, Duramax and PrimeWeld are names of their owners, used only to say what is shown; none of them is involved with or endorses SheetForge.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Code from other projects is listed in [THIRD-PARTY.md](THIRD-PARTY.md).
