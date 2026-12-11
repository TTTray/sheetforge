# SheetForge user guide

From art to a cut part in five steps, plus the tools that make plasma art easier.

## The tabs

The buttons across the top pick a set of tools (hover over any of them for a reminder, or press Alt+1 … Alt+5):

| Tab | What it's for |
|---|---|
| **Draw** | Bring art in and draw it: open, import, save, lines, shapes, text, constraint sketches, and **Trace** (pictures to cut paths). |
| **Modify** | Change shapes you already have: rotate, mirror, array, offset, corners, union/subtract, **weld** overlapping letters, **join** open paths, **bridges**, a backing **plate**, centre on the sheet. |
| **Cut (CAM)** | How it gets cut: the toolpath and solid-metal preview, the hole preview, start points, **nesting**, the design **check**, your machine, posts, cut chart and kerf wizard, then **Save .nc** for the table. |
| **Make** | Ready-made things: the sign, monogram, stacked-layer and text-on-curve makers, plus parametric flanges, gussets, brackets, gears, sprockets, mandalas, bolt circles, pattern fill and scripts. |
| **Simulate** | A 3D model of your table running the real G-code. |

On the left, **Objects** lists layers and shapes, **Operations** holds the cut settings (click an operation to edit it on the right), and **Parts** is your saved parts library. Most settings explain themselves when you hover over their name.

## 1. Get your design in

| You have | Do this |
|---|---|
| A DXF (Fusion, Inkscape, downloaded art) | **Import** (Ctrl+I) or drag it onto the window. Hidden layers and `Defpoints` are skipped. Sloppy files are repaired automatically. |
| An SVG | Same as DXF. Text in the SVG is converted to outlines. |
| A picture (PNG/JPG) | **Draw ▸ Trace** (Image to paths), see below. |
| Nothing yet | Draw it (rectangle, circle, polygon, star, slot, text…), use **Make** for parametric parts, or write a **Script**. |
| A G-code file | **Open** it to preview the toolpath (handy for checking old Fusion programs). |

### Pictures to paths

**Draw ▸ Trace** turns a PNG or JPG into cut paths. Pick what kind of picture it is:

| Mode | For | Gives |
|---|---|---|
| **Outline** | Silhouettes, logos, stencil art | Closed outlines around the dark areas (the metal) |
| **Posterize** | Shaded art for layered/stacked pieces | 2–6 tones, each on its own layer |
| **Centerline** | Pen drawings, signatures, line art | One path down the middle of each stroke: etch or score it |
| **Edges** | Photos | Lines where the picture changes sharply |
| **Halftone** | Photos | A grid of holes sized by brightness |

**Artwork width** is the width of the traced shapes, not of the whole photo, so a 24″ setting gives a 24″ part even when the picture has a wall around it. The window shows the size it will come out.

**Main piece only** (Outline) keeps the biggest piece and its holes and drops everything else: wall texture, mortar lines, shadows, and islands that would fall out when cut. Use it for photos of finished metal art. Without it, the window tells you how many loose bits and islands it found.

**Quality** sets how hard it works: *Fast* traces the image as it is; *Fine* (default) doubles the resolution and smooths it first, which gives cleaner curves and fewer jaggies; *Max* triples it and is the slowest. Tracing runs in the background, so the window stays usable. Use **Adaptive** for photos of paper with uneven light, **Speckle** to drop specks, **Smooth** for fewer, rounder moves.

**Straighten photo…** is for a drawing on paper that you photographed with your phone at an angle. SheetForge finds the sheet of paper and marks its four corners (drag any corner to fix it, or click **Clear** and click the four corners yourself). Pick the paper size (Letter, Legal, Tabloid, A4, A3 or a custom size) and press **Straighten**. The picture is flattened square-on, works out whether the page was portrait or landscape from the perspective, and traces at **true size**: a 2″ circle drawn on the paper comes out 2″. The window offers this by itself when the picture looks like a page on a table.

![Straighten a phone photo: corners found automatically (left), then traced at true size (right)](images/straighten-photo.png)

**Use as reference image** puts the picture under the drawing instead (set its opacity under Sheet & machine) so you can trace over it by hand with Points, Polyline or a Sketch.

Imported and generated art lands as one **group**: click it to select it all. To work on one piece without ungrouping:
- **double-click** a shape in the group: just that shape is selected and you're *inside* the group (a dashed purple box shows it). Clicks then pick single shapes in it, Shift adds more, and dragging moves only what's selected. Click outside the group or press **Esc** to go back to the whole group.
- **Alt+click** picks a single shape straight away.
- In **Objects**, click ▸ next to a group to list its shapes and click one.

Use **Ungroup** only when you want the pieces apart for good.

**Size it:** select it, then type a width or height in **Properties** (aspect ratio stays locked), or drag a corner handle. Drag the round knob above the selection to rotate (Shift snaps to 15°).

## Points and sketches (precise editing)

**Points tool (N)** edits nodes on *any* shape, including imported DXF and traced art:

- Click a shape to show its points: squares are points, round handles sit mid-segment.
- Drag a square to move a point. In the side panel you can type an exact X/Y.
- Drag a round handle to bend that segment into an arc. Drag it back to straighten it, or pick *Straight / Arc* in the panel and set the sweep.
- Double-click a segment to add a point. **Delete** removes selected points.
- With a corner point selected, **Fillet** or **Chamfer** rounds or cuts off just that corner, at the radius you set.

**Trim (X)**: click the piece of a line or arc you want gone. It's cut back to where other shapes cross it, with a pink preview of what will be removed. Then **Modify ▸ Join** closes the result into a cuttable outline. Overlapping rectangles become a clean plus-sign part in a few clicks.

**Sketches** add Fusion-style constraints on top of points:

- **Draw ▸ Sketch** starts a new sketch, or converts the selection into one. You can also use **Convert to sketch** in the Points panel or the right-click menu.
- In a sketch, lines and arcs share their end points. Axis-aligned lines get horizontal/vertical constraints, and smooth joins get tangency, automatically.
- Click points or curves (Shift adds more), then a constraint on the sketch bar: **H, V, ∥ (parallel), ⊥, T (tangent), = (equal), ⦿ (coincident), Mid, Fix**.
- **Dim** adds a dimension: a line gives its length, a circle or arc its radius, two points their distance, two lines their angle. Change any value in the side panel and the sketch re-solves.
- **Double-click a dimension on the drawing** to type a new value right there. You can type `2.5`, `3/4`, `1 1/2`, `1-1/2`, `25mm` or `2in`.
- **Sym** mirrors two points across a line. **Constr** turns curves into construction (reference) geometry: it's solved and shown dashed, but never cut.
- **Fillet**: select corner points where two lines meet, set **r**, press Fillet. The lines are trimmed back and a tangent arc with a radius dimension goes in. Change the dimension later and the corner follows.
- **Mirror**: select the curves, then the mirror line *last*, press Mirror. The copy is tied to the original with symmetry constraints, so editing one side edits both. Make the mirror line construction (**Constr**) so it isn't cut.
- **Offset**: select curves, set the distance (+ outward, − inward), press Offset. Circles stay concentric (they share the centre point).
- Lines you draw within 3° of level or plumb snap straight and get an H or V constraint.
- The bar shows how many **degrees of freedom** are left. *Fully constrained* means nothing can move by accident.
- Drag points to try the sketch: it stays solved. Constraints that conflict are refused.
- While a sketch is open, the Line, Polyline, Rect, Circle and Arc tools draw into it.
- **Type sizes as you draw** (like SolidCraft): after the first click, value boxes follow the cursor. Line has *Length* and *Angle*, Rect *Width* and *Height*, Circle *Ø*. Type a number (fractions and units work: `1-1/2`, `25mm`), **Tab** to the next box, **Enter** to place it. In a sketch every typed value becomes a dimension, so a rectangle typed as 6 Tab 3 Enter is already dimensioned.
- **Line keeps going** in a sketch: each click adds the next segment from the last end. Right-click or Esc ends the chain.
- **Tangent arcs in a chain:** press **A**, or move away from the chain's last point, come back and rest on it for a moment. The next click ends an arc tangent to the previous piece (the cursor label says *Tangent arc*). Do the same again to go back to lines.
- **Trim** (**T** in a sketch, or the Trim button on the sketch bar): click the piece of a line, arc or circle you want gone; it's cut back to the nearest crossing or line end on each side, and the new ends stay attached to what crossed them (a pink preview shows what will go). A curve that crosses nothing is removed. Rectangle + circle on its edge, trim twice, and you have a notch.
- **Alignment guides:** hover an end point, midpoint or centre, then move level with it or straight above/below it: a dotted guide appears and the cursor lines up exactly. The last two points you hovered count; Esc forgets them.
- **Keys in a sketch:** **D** dimensions the selection and lets you type its value right away, **O** offsets, **T** trims (with nothing selected), and with something selected **H** horizontal, **V** vertical, **E** equal, **T** tangent, **X** construction. L, R, C, P pick the drawing tools as usual; **A** starts the Arc tool, or switches to a tangent arc mid-chain.
- Closed profiles are shaded while you sketch, and the curves turn **white** once the sketch is fully constrained (blue while something can still move).
- Double-click a sketch later to edit it again. **Finish sketch** (or Esc) closes it.

## Makers (Make tab)

Finished pieces in a few clicks. Every maker shows the finished metal as you change it, and everything it makes is **one piece that won't fall apart**: letter centres get bridges, loose parts are joined, and small holes get metal around them.

### Sign
One or two lines of text in any font.
- **Cut out**: the letters are cut out of a plate. Borders: plain, rounded, or **double** (an inner frame line). With a double border, mounting holes sit on the frame line, which breaks round them.
- **Letters**: the letters are the sign, joined by rails under each line (and over it with **Top rail**), with an optional frame. Without a frame, end posts tie the lines together and pads carry the mounting holes.
- Set the letter height, line 2 size, margin, the rail/bridge width, and 0, 2 or 4 mounting holes.

![Sign maker](images/sign-maker.png)

### Monogram
A big initial in a ring with the name on a ribbon banner, and an optional line under it (EST. 2019). The initial reaches into the ring top and bottom and is trimmed where it would poke out; a wide letter (W, M) is shrunk to fit. Long names shrink to fit the banner. Add 1 or 2 hanging holes.

![Monogram maker](images/monogram-maker.png)

### Stacked layers
Select some art (a traced picture, a monogram, a sign) and press **Stack**. You get 2 or 3 layers: the art on top and solid backing layers under it, each growing by **Each layer grows**. **Spacer holes** go through every layer where the top has metal, spread out and lined up, so you can bolt the layers together with standoffs or nuts between them for a 3D look. The preview shows the layers stacked. The layers land side by side on their own layers: *Stack 1 (top)*, *Stack 2*…

![Stacked layers](images/stacked-layers.png)

### Text on curve
Select a line, arc, circle, spline or any outline and press **Text on curve**.
- On a **closed shape** the text stands outside it, centred over the top. Tick **Other side** for text along the bottom, still reading left to right.
- On an **open curve** it reads left to right whichever way the curve was drawn; **Other side** hangs it underneath.
- **Gap from curve** moves the text away from the curve (negative moves it across), **Along** sets start/middle/end, and **Shift along** slides it.
- The curve stays in the drawing. Delete it, or move it to a layer that isn't cut, if it shouldn't be cut. The text keeps its own copy of the curve, so it stays editable in **Properties**.

![Text around a circle](images/text-on-curve.png)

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
4. **Hole size groups** control how small holes are cut. Each group has a size limit (in inches/mm, × kerf, or × material thickness) and an action: *Normal*, *Best effort*, *On the line*, *Drill mark* or *Skip*, plus its own feed %, THC off, centre pierce and lead-out. The defaults are:
   - smaller than the kerf → drill mark (see below),
   - under 2× kerf → best effort at 40% feed,
   - under the material thickness → best effort at 50% feed,
   - up to 1.5″ → normal cut at 60% feed with THC off.

   **Round holes under ½″ (pilot)** is on by default: plasma can't hold size on small round holes, so it cuts a 1/8″ pilot at the same centre for you to drill or ream to size. Untick the group to cut them full size, or change the pilot diameter. A group can be set to **Round holes only**, so slots, squares and other shapes fall through to the next group. Circles from DXFs drawn as many short lines count as round too.

   A **drill mark** doesn't cut the hole: the torch probes, fires for a moment at the hole's centre and goes off, leaving a dimple that starts a drill bit in the right place. Set it under **Drill marks** at the bottom of the operation: **Torch on for** (0.05–0.15 s dimples thin sheet; longer for thick plate, too long pierces through) and **Mark height** (closer = a smaller, sharper dimple; off = the pierce height). Test on scrap.

   **Cut ▸ Holes** shows a hole preview: every small hole gets a coloured ring with its size and what will happen to it (orange = pilot, with the pilot size drawn inside; pink = drill mark; yellow = best effort; blue = normal cut).

   Nothing gets skipped silently. Where two parts of an outline nearly touch (a gap whose mouth is narrower than the kerf, common between traced feathers or petals), the inside of the gap is cut like a small hole and the mouth stays joined, because cutting it would burn into both sides. These are listed as *Narrow gaps*. If a detail is too small for full kerf compensation, it's cut best-effort (compensation reduced as far as needed). A **"Some cuts were adjusted"** popup then lists every one, and pink boxes mark them on the drawing.
5. **Tabs**: micro-joints keep parts from tipping into the slats. After each tab the torch does a full pierce again (touch-off, pierce height, pierce delay), because it lands on solid metal. Each tab adds a pierce, and a small pierce mark on the part edge, so use as few as hold the part.
6. **Corner lock** (needs THC on): the machine slows in sharp corners and tight arcs, arc voltage rises and the torch height control would dive the torch into the plate. With *THC off through corners* on, the program turns THC off (`H0`) a short way before each sharp corner and tight arc and back on (`H1`) after. Set the corner angle, the distance and the arc radius in the operation.
7. **Tabs only on small parts**: big parts can't tip into the slats, so you can limit micro-joints to parts under a size.
8. **Lead-in per shape**: select shapes and, under *Lead-in & start* in the properties panel, give them their own lead (Arc, Line or None) and length, or pick their start point. Leads are still shortened automatically if they would hit the part or a neighbour.
9. **Common-line**: parts butted together exactly one kerf apart share a cut. With *Cut shared edges once* on, each shared edge is cut only once and the rest of each part starts in that kerf (no pierce delay). The easy way: **Modify ▸ Array ▸ Common-line (gap = kerf)** sets the gap and turns it on. Good for strips, squares and blanks; not for parts that need lead-ins on every edge.
10. **Start pt** (Cut ribbon): click a part's edge to choose exactly where it pierces.

Run the **Kerf wizard** once with your torch and consumables, then save the result as your own cut chart entry.

## 4. Check it

- **Simulate** (Space toggles play/pause) shows the torch moving, with a time estimate and pierce count.
- **Nest** packs parts onto the sheet. Small parts can go inside holes of big ones, and shapes you didn't select stay put (the nest works around them). It tries several part orders and keeps the tightest result. Awkward identical parts (triangles, L-brackets) are tried as interlocked pairs, one turned 180°.
  - **Pack toward Left** leaves the leftover as a clean strip on the right; **Bottom** leaves it along the top.
  - **Quantity** makes copies; **Fill the sheet** adds as many as fit.
  - **Sheets: up to N** lets what doesn't fit spill onto sheet 2, 3, …, laid out side by side. Each sheet gets its own program: **Save .nc** writes `name-sheet1.nc`, `name-sheet2.nc`, …, each in that sheet's own coordinates. Set the number of sheets by hand under *Sheet & machine*.
- **Remnants**: after nesting, **Nest ▸ Keep leftover** saves what's left of a sheet. *Strip* is the biggest clean rectangle on the right or top (cut it off and rack it). *Hug the parts* keeps a stepped outline around what was cut, so you can put the same sheet back on the table and cut more from it. Saved remnants are under **Parts ▸ Remnants**; **Use** makes one the sheet, and nesting stays inside its outline.
  - Parts that don't fit are moved beside the last sheet (off the material), selected, so you can see them and nothing gets cut on top of a placed part.
- The status bar shows pierces, cut length and estimated time all the time. A **⚠** there lists warnings about the drawing; hover over it to read them:
  - an outline sitting exactly on top of another (common in downloaded DXFs): it's cut once; **Modify ▸ Dedupe** removes the copies,
  - a shape that crosses itself (a figure 8): redraw it or **Union** it,
  - parts that overlap each other,
  - cuts with no room for a lead-in (parts closer than about a kerf), which pierce right on the outline.

## Simulate tab (digital twin)

The **Simulate** tab runs the actual G-code SheetForge writes on a 3D model of your table, like the simulation workspaces in Fusion or SolidCraft. It isn't a guess from the drawing: it reads the program line by line, so you see exactly what the controller will do:

- the gantry and carriage travelling, the **Z axis probing** the plate (IHS), rising to **pierce height**, firing, dropping to **cut height**, and retracting;
- the floating head being pushed up during the probe and the switch-offset move taking it back, so the torch height shown is the real tip height above the plate;
- torch on/off (`M3`/`M5`), height control on/off (`H1`/`H0`), the arc, sparks blowing out under the plate, and the kerf burning in behind the torch.

Controls: **Play/Pause** (Space), **Restart** (Home), **Prev/Next cut**, speed (¼× to 100×), and drag the timeline (orange ticks are torch firings). Views: Iso, Top, Front, Side, or **Follow torch** for a close-up. Drag to orbit, Shift- or right-drag to pan, scroll to zoom. Show or hide the machine, the planned cuts, rapids and sparks.

The panel on the right shows the state (Rapid, IHS probe, Piercing, Cutting), X, Y, **torch height**, feed, torch and THC, and the program with the running line highlighted. Click any line to jump there. Multi-sheet jobs have a program picker.

**Twin setup** (or Cut ▸ Machine ▸ *Digital twin*) sets what the twin looks like for each machine profile:

- **Table**: open frame on legs (CrossFire PRO style, modelled to the published size: 69.5″ × 54.2″ overall, 30.4″ to the rails, 2″ legs 62.5″ × 29″ apart, with the end-plate motors and Z column; it stretches with your bed size), benchtop (CrossFire style), full-size (XR / production style) or home-built gantry; frame and gantry colours; slat spacing; water tray.
- **Torch holder**: floating head with IHS switch, rigid clamp, or magnetic breakaway.
- **Torch**: Hypertherm Duramax-type, Duramax Lock-type, PrimeWeld CUT60-type, a hand torch in a holder, or Custom with your own length, diameter and tip length.

The shapes are approximate (for watching the program run); the motion and heights come from the program and your machine settings (rapid speed, safe Z, switch offset). If the program would ever drive the torch into the plate, the twin says so.

## 5. Post and cut

**Cut (CAM) ▸ Save .nc** writes the program for the selected machine. For the Langmuir CrossFire the FireControl post:

- starts with `(v1.6-sc)` so FireControl accepts it,
- probes (IHS) before each pierce, fires, waits the pierce delay, drops to cut height, and turns THC on (`H1`),
- turns THC off (`H0`) before the torch goes off, and ends with the `(PS…)` program-speed line the THC needs.

Before cutting real parts, **Save dry run…** in the G-code window gives you the same program with the torch and THC disabled, so you can watch the motion and probing safely.

## Machines and posts

- **Cut ▸ Machine** edits bed size, rapid speed, probe settings and switch offset. Duplicate a profile for a home-built table.
- **Cut ▸ Posts** edits the G-code templates (TOML). `{?ihs}…{/ihs}` blocks appear only when a setting is on. Change the `name` to save it as a new post. Posts live in `~/.config/sheetforge/posts/`.

## In a browser (web version)

SheetForge also runs in a web browser on a phone, tablet or any computer, built from the same code (`scripts/build-web.sh`, then `scripts/serve-web.sh` shows a link for devices on the same Wi-Fi). Everything runs on the device.

- **Open / Import / Trace** use the browser's file picker; you can also drag files onto the page. On a phone that means the photo library or camera, so **Trace ▸ Straighten photo** works straight from a picture you just took.
- **Save**, **Save .nc** and **Export** download the file (to Downloads on a phone). Copy the `.nc` to the table's PC or a USB stick.
- **Phones:** a toolbar along the bottom has the everyday buttons: **Objects**, **Select**, **Box**, **Pan**, **Fit**, **Undo**, **Redo**, **Delete**, **Properties**. Objects and Properties slide over the drawing (✕ closes them). The tab and tool rows at the top swipe sideways.
- **Touch:** tap a shape to pick it; drag a picked shape to move it; drag anywhere else to pan (so a stray finger can't move a part); pinch to zoom; press and hold for the shape menu (duplicate, rotate, mirror, group…). **Box** switches one-finger drags to drawing a selection box. In Simulate, one finger orbits, two fingers pan, pinch zooms.
- **Put it online** so it works anywhere: `scripts/publish-web.sh OWNER/REPO` publishes it to GitHub Pages (any static web host works: upload the `web/` folder). The host only hands out the app's files; all the work happens on your phone, and your drawings never leave it. On the phone, open the link and choose **Add to Home Screen**: it gets an icon, opens full screen, and works offline after the first visit.
- Fonts: the web version carries its own (DejaVu Sans and Serif), since a browser can't read the device's fonts.
- Not in the web version: the inbox folder, recent files and the AI control port.

## Shortcuts

| Key | Action |
|---|---|
| Alt+1 … Alt+5 | Draw, Modify, Cut (CAM), Make, Simulate tabs |
| Double-click / Alt+click | Pick one shape inside a group (Esc goes back to the whole group) |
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
