# SheetForge

**Free, open-source 2D CAD/CAM for CNC plasma tables.** Draw or import your art, set up the cut, simulate it, and post G-code for your table. Think SheetCAM, but free, fast, and friendly.

> ⚠️ Early development. Always test new programs on scrap before cutting real parts.

![A nested job: traced sign, mandala, gears, flanges, brackets and gussets on a 48 × 30 sheet](docs/images/job.png)

| Metal preview | Simulation |
|---|---|
| ![Metal preview](docs/images/metal-preview.png) | ![Simulation](docs/images/simulation.png) |

![FireControl G-code](docs/images/gcode.png)

## How it works

1. **Get art in:** import DXF/SVG, trace a PNG/JPG photo, draw it, or generate a part.
2. **Make it cuttable:** join, weld, bridge, and run the design check.
3. **Set up the cut:** pick a cut chart entry; kerf compensation, leads, hole size groups and cut order are automatic.
4. **Nest and simulate:** pack parts onto one or more sheets and watch the torch path.
5. **Post:** save `.nc` for your table (Langmuir FireControl, LinuxCNC, GRBL, or your own template).

## Features

- **Import:** DXF (lines, arcs, polylines with bulges, splines, ellipses, blocks; repairs sloppy files), SVG (with text), raster images (PNG/JPG to paths: outline, posterize into layers, centerline for line art, edge detection or halftone, with Fast/Fine/Max quality; or place one as a reference image to trace over), and existing G-code for preview.
- **Draw:** line, polyline, rectangle (rounded), circle, arc, polygon, star, slot, ellipse, and text from any system font. Snapping (end/mid/centre/grid) and exact-size entry.
- **Points and sketches:** Torchmate-style node editing on any shape (drag points, bend segments into arcs, add or delete points, exact X/Y, per-corner fillet and chamfer), CAD-style trim, plus Fusion-style constraint sketches: horizontal, vertical, parallel, perpendicular, tangent, equal, coincident, midpoint and fix constraints, and length, radius, distance and angle dimensions, with a live degrees-of-freedom count. Sketch fillet, mirror (symmetric copies) and offset; near-level lines snap to H/V as you draw.
- **Edit:** drag handles to scale and rotate, plus move, mirror, grid and circular arrays, offset, booleans (union/subtract/intersect), fillet and chamfer corners, simplify dense art, join open paths, explode, group, a right-click menu, stencil bridges for floating letter centres, and **backing plates** (wrap art in one solid outline).
- **Text:** any system font, multi-line, and **bent around an arc** (over or under) for round signs and seals.
- **Make:** parametric generators for flanges, gussets, brackets, involute gears, sprockets, signs with borders, mandala art, bolt circles, and kerf test coupons.
- **CAM:** auto inside/outside detection by nesting depth, kerf compensation that keeps true arcs, arc and line leads that never pierce into a neighboring part, overcut, inside-first ordering (islands before the holes that free them), optimized (2-opt) cut order, small-hole slowdown with THC-off and centre pierce, drill marks or skip for holes too small to cut, **micro-joint tabs**, **common-line cutting** (shared edges cut once), and etch/mark operations.
- **Shop tools:** a design check (open paths, sub-kerf features, holes smaller than the thickness, pieces that will drop out, off-bed shapes), a kerf calibration wizard, and a printable HTML job sheet.
- **Scripting:** a built-in Rhai console for generative art (sunflower spirals, sunbursts, halftones, rose curves, text rings) with examples. Agents can run scripts over MCP too.
- **Pattern fill:** fill any shape with circles, hexagons, squares, diamonds or slots, keeping a web from the edges and existing holes. Speaker grilles in one click.
- **Weld:** merge overlapping script letters or layered art into clean outlines.
- **Start points:** click where each part's cut should start (pierce).
- **Nesting:** true-shape raster nesting with rotations; small parts drop into the holes of big ones; several part orders tried and the best kept; awkward identical parts interlocked in pairs; nests around parts already placed; quantities and fill; **multi-sheet jobs** (overflow onto sheet 2, 3, …, one program per sheet); **remnant library** (save the leftover strip or a stepped outline, then cut the next job from it).
- **Simulation:** animated torch with time estimates, pierce count, and cut length.
- **Post-processors:** editable TOML templates. Ships with:
  - **Langmuir FireControl** (CrossFire / PRO / XR): IHS probing, H0/H1 THC control, `(PS…)` program-speed line, half-circle splitting, 4-decimal rounding, all per Langmuir's post guide.
  - LinuxCNC QtPlasmaC, GRBL (no Z), and a generic Z + G31 template for home-built tables.
- **Machine profiles and cut charts:** PrimeWeld CUT60 and generic 45 A starter charts, all editable.
- **CAD integrations:** a **SolidCraft plugin** (flat patterns, sketches, top views) and a **Fusion add-in** (sketches, flat patterns, planar faces) send parts with one click. There's also an inbox folder SheetForge watches, and `sheetforge send file.dxf` for scripts. See [integrations/README.md](integrations/README.md).
- **MCP server:** lets Claude or any MCP client drive SheetForge, either headless or live in the running app. Agents can draw, import, trace, nest, set up cuts, post G-code, take screenshots, and even click through the UI.

## Build

```bash
cargo build --release
./target/release/sheetforge            # the app
./target/release/sheetforge-mcp        # MCP server (stdio)
```

Linux needs the usual X11/Wayland dev libs. Windows builds with the same commands.

## MCP

Add to your MCP client config (e.g. Claude Code):

```bash
claude mcp add sheetforge -- /path/to/sheetforge-mcp
```

If the SheetForge app is running (it listens on `127.0.0.1:27879`), tools act on the open document live and you can see it happen. If the app isn't running, the MCP server works headless on its own document, and `launch_app` opens the window and hands the drawing over.

The control port only listens on localhost. Start the app with `--no-control` to turn it off.

## Documentation

See [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

## Layout

- `crates/sheetforge-core`: geometry, import/export, CAM, nesting, posts, the command API (no UI).
- `crates/sheetforge`: the egui desktop app.
- `crates/sheetforge-mcp`: the MCP server.

## License

MIT OR Apache-2.0
