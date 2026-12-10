# SheetForge user guide

From art to a cut part in five steps, plus the tools that make plasma art easier.

## 1. Get your design in

| You have | Do this |
|---|---|
| A DXF (Fusion, Inkscape, downloaded art) | **Import** (Ctrl+I) or drag it onto the window. Hidden layers and `Defpoints` are skipped. Sloppy files are repaired automatically. |
| An SVG | Same as DXF. Text in the SVG is converted to outlines. |
| A picture (PNG/JPG) | **Draw ▸ Trace**: adjust threshold and smoothness, set the width, then **Add to drawing**. |
| Nothing yet | Draw it (rectangle, circle, polygon, star, slot, text…), use **Make** for parametric parts, or write a **Script**. |
| A G-code file | **Open** it to preview the toolpath (handy for checking old Fusion programs). |

Imported art lands at the sheet corner as one **group**: click it to select it all. Use **Ungroup** to edit single pieces.

**Size it:** select it, then type a width or height in **Properties** (aspect ratio stays locked), or drag a corner handle. Drag the round knob above the selection to rotate (Shift snaps to 15°).

## 2. Make it cuttable

- **Open paths** (yellow with end circles) get cut on the line. If they should be closed shapes, use **Modify ▸ Join**.
- **Script or overlapping letters**: **Modify ▸ Weld**, so overlaps aren't cut through.
- **Letter centres that would fall out** (O, A, B, e…): **Modify ▸ Bridges**.
- **Letters that should stay together as one sign**: **Modify ▸ Plate** wraps them in a solid backing plate.
- **Grilles and lightening holes**: select a shape, then **Make ▸ Pattern fill**.
- **Cut (CAM) ▸ Check** lists problems: open paths, features smaller than the kerf, holes smaller than the material thickness, pieces that will drop out, and shapes off the sheet or bed.
- **Cut (CAM) ▸ Metal** previews the finished part as solid steel.

## 3. Set up the cut

Open the **Operations** tab (left panel):

1. **Cut chart**: pick your material and thickness (e.g. *CUT60 · Mild steel 16 ga*). That fills in amps, kerf, speed, pierce height and delay, and cut height.
2. **Cut side**: *Auto* is right almost always. It cuts outside parts, inside holes, and islands before the holes that free them.
3. **Leads**: an arc lead-in and a short line lead-out are good defaults. Leads always start in scrap and never pierce a neighboring part.
4. **Small holes**: slower feed and THC off inside holes up to a size you choose. Optionally **drill-mark** or skip holes too small to cut cleanly.
5. **Tabs**: micro-joints keep parts from tipping into the slats.
6. **Start pt** (Cut ribbon): click a part's edge to choose exactly where it pierces.

Run the **Kerf wizard** once with your torch and consumables, then save the result as your own cut chart entry.

## 4. Check it

- **Simulate** (Space toggles play/pause) shows the torch moving, with a time estimate and pierce count.
- **Nest** packs parts onto the sheet. Small parts can go inside holes of big ones.
- The status bar shows pierces, cut length and estimated time all the time.

## 5. Post and cut

**Cut (CAM) ▸ Save .nc** writes the program for the selected machine. For the Langmuir CrossFire the FireControl post:

- starts with `(v1.6-sc)` so FireControl accepts it,
- probes (IHS) before each pierce, fires, waits the pierce delay, drops to cut height, and turns THC on (`H1`),
- turns THC off (`H0`) before the torch goes off, and ends with the `(PS…)` program-speed line the THC needs.

Before cutting real parts, **Save dry run…** in the G-code window gives you the same program with the torch and THC disabled, so you can watch the motion and probing safely.

## Machines and posts

- **Cut ▸ Machine** edits bed size, rapid speed, probe settings and switch offset. Duplicate a profile for a home-built table.
- **Cut ▸ Posts** edits the G-code templates (TOML). `{?ihs}…{/ihs}` blocks appear only when a setting is on. Change the `name` to save it as a new post. Posts live in `~/.config/sheetforge/posts/`.

## Shortcuts

| Key | Action |
|---|---|
| V / H | Select / pan |
| L P R C A G S K E T M | Line, polyline, rectangle, circle, arc, polygon, star, slot, ellipse, text, measure |
| Shift while drawing | Constrain to 15° or square |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+C / V / X / D | Copy / paste / cut / duplicate |
| Ctrl+R | Rotate 90° |
| Arrows (+Shift) | Nudge by grid (×10) |
| F | Zoom to fit |
| Ctrl+G | Post and preview G-code |
| Right-click | Context menu (in Select) |

## Scripting

**Make ▸ Script** runs Rhai scripts in your drawing units:

```rust
// Sunflower of holes
circle(7, 7, 13);
for i in 1..260 {
    let a = i * 137.508.to_radians();
    let r = 0.36 * sqrt(i);
    circle(7 + r * cos(a), 7 + r * sin(a), 0.1 + i * 0.0009);
}
```

Functions: `circle rect rrect line polygon star slot ellipse arc poly text text_arc`, plus `sin cos sqrt abs pow rad deg rand seed print`.

## AI (MCP)

`sheetforge-mcp` lets Claude drive SheetForge. With the app open you watch it work live. Things to ask:

- "Make a 16 × 6 in sign that says SMITH SHOP with a border and two mounting holes, then post it."
- "Trace ~/Pictures/deer.png at 18 inches wide and check it for problems."
- "Nest everything on a 48 × 30 sheet with 1/4 in spacing."

Safety note: always test new programs on scrap. SheetForge's cut charts are starting points.
