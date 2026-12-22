# SheetForge user guide

From art to a cut part in five steps, plus the tools that make plasma art easier.

## The tabs

The buttons across the top pick a set of tools (hover over any of them for a reminder, or press Alt+1 … Alt+5):

| Tab | What it's for |
|---|---|
| **Draw** | Bring art in and draw it: open, import, save, lines, shapes, splines, text, and **Trace** (pictures to cut paths). **Make a part ▾** holds the ready-made things: signs, monograms, stacked layers, text on a curve, flanges, gussets, brackets, gears, sprockets, mandalas, bolt circles, pattern fill and scripts. |
| **Sketch** | Draw it roughly, then pin it down with typed sizes and constraints, the way you would in Fusion 360 or SolidCraft, but flat. |
| **Modify** | Fix and change shapes you already have, node by node: move, delete, join and bend nodes, and **Find problems** (little loops, specks, spikes, gaps). Also rotate, mirror, array, offset, corners, **Combine ▾** (union, subtract, weld, join, remove duplicates), **bridges**, a backing **plate**, and centre on the sheet. |
| **Cut (CAM)** | How it gets cut: the toolpath and solid-metal preview, the hole preview, start points, **nesting**, the design **check**, your machine, posts, cut chart and kerf wizard, then **Save .nc** for the table. |
| **Simulate** | A 3D model of your table running the real G-code. |

On the left, **Objects** lists layers and shapes, **Operations** holds the cut settings (click an operation to edit it on the right), and **Parts** is your saved parts library. Most settings explain themselves when you hover over their name.

## 1. Get your design in

| You have | Do this |
|---|---|
| A DXF (Fusion, Inkscape, downloaded art) | **Import** (Ctrl+I) or drag it onto the window. Hidden layers and `Defpoints` are skipped. Sloppy files are repaired automatically. |
| An SVG | Same as DXF. Text in the SVG is converted to outlines. |
| A picture (PNG/JPG) | **Draw ▸ Trace** (Image to paths), see below. |
| Nothing yet | Draw it (rectangle, circle, polygon, star, slot, text…), sketch it with sizes, use **Draw ▸ Make a part** for parametric parts, or write a **Script**. |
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

**Use as reference image** puts the picture under the drawing instead (set its opacity under Sheet & machine) so you can trace over it by hand with Line, Spline or a sketch.

Imported and generated art lands as one **group**: click it to select it all. To work on one piece without ungrouping:
- **double-click** a shape in the group: just that shape is selected and you're *inside* the group (a dashed purple box shows it). Clicks then pick single shapes in it, Shift adds more, and dragging moves only what's selected. Click outside the group or press **Esc** to go back to the whole group.
- **Alt+click** picks a single shape straight away.
- In **Objects**, click ▸ next to a group to list its shapes and click one.

Use **Ungroup** only when you want the pieces apart for good.

**Size it:** select it, then type a width or height in **Properties** (aspect ratio stays locked), or drag a corner handle. Drag the round knob above the selection to rotate (Shift snaps to 15°).

## Editing nodes (Modify tab)

On the **Modify** tab, **Edit nodes** (N) works on *any* shape, including imported DXFs and traced art:

- Click a shape to see its nodes. Drag a node to move it, or type an exact X/Y in the side panel.
- Drag the round handle in the middle of a piece to bend it into an arc.
- Double-click a line to add a node there. **Del** removes the picked nodes or pieces.
- Drag a box round several nodes to pick them, then delete them, line them up, merge them into one, or replace them with one straight line, one arc or a flowing curve.
- **Right-click** a node or a piece of line for everything you can do with it: delete, break the path there, make it straight or an arc, round or cut the corner, join an open end to the nearest one.
- **Find problems** looks for little loops, specks, spikes, doubled nodes and small gaps, rings them on the drawing and lists them. Click one to zoom to it, fix it, or press **Fix all** for the ones that are safe to fix without looking. One Ctrl+Z puts it all back.

**Trim (X)**: click the piece of a line or arc you want gone. It's cut back to where other shapes cross it, with a pink preview of what will be removed. Then **Modify ▸ Combine ▸ Join open paths** closes the result into a cuttable outline.

## Sketching (Sketch tab)

Press **New sketch**, draw the shape roughly, then pin it down. **From shapes** turns the selected shapes into a sketch instead (up to 400 points; anything bigger is better edited on the Modify tab). To open a sketch again, double-click it. **Finish sketch** closes it.

**Blue lines can still move, white ones are pinned.** The strip above the drawing counts what is *left to pin down* and says *Fully defined* when nothing is loose. You can finish and cut a sketch either way.

![A bracket on the Sketch tab, every size pinned down](images/sketch.png)

### Drawing
- **Line** keeps going: each click adds the next piece. It ends when you close the outline, right-click or press Esc. Press **A** mid-chain (or rest on the last point for a moment) for an arc that flows on from the line.
- **Type sizes as you draw**: boxes follow the cursor. Type a number (`6`, `1-1/2`, `25mm`), **Tab** to the next box, **Enter** to place it. In a sketch every typed value becomes a dimension.
- The strip offers the ways to draw each shape: arcs by three points, centre or tangent; circles by centre, two or three points; rectangles by corners, centre or one side (for an angled one). Slots, polygons and splines are there too.
- Hover an end, middle or centre, then move level with it or straight above it: a dotted guide lines you up. Ends you put on a line stay on it.
- **Construction** (X) makes guide lines: solved and shown dashed, never cut.

### Dimensions
Press **D** or **Dimension**, click what to measure, click where the number should go, type the size, Enter.
- One line gives its length, a circle or arc its Ø or radius, two points or a point and a line the distance, two lines the angle.
- Double-click a size to change it, and drag its number to move it out of the way.
- A size that already follows from the others is refused, and the status bar says so.

### Constraints
Click a constraint, then what it applies to (or pick the things first): **horizontal, vertical, coincident, tangent, equal, fix, parallel, perpendicular, midpoint, symmetric, concentric, in line**. Small symbols on the drawing show what holds what; click one and press **Del** to remove it. One that can't hold together with the rest isn't added. Drawing near level or plumb, or running smoothly into an arc, adds the constraint for you.

### Changing it
- **Drag** any point or line: the rest follows as the constraints allow. Drop an end on another to join them.
- **Fillet** rounds a corner, **Trim** (T) removes a piece back to what crosses it, **Extend** runs an end on to the next line, **Break** splits a line, **Offset** (O) makes a copy a set distance away. Trim, Extend and Offset show what will happen before you click.
- **Mirror**: pick what to copy, press Enter, then click the line to mirror across. The copy follows when you edit the original.
- **Right-click** a line or point for its menu. **Esc** steps back: first the tool, then the selection.

## Makers (Draw ▸ Make a part)

Finished pieces in a few clicks. Every maker shows the finished metal as you change it, and everything it makes is **one piece that won't fall apart**: letter centres get bridges, loose parts are joined, and small holes get metal around them.

### Sign
One or two lines of text in any font.
- **Cut out**: the letters are cut out of a plate. Borders: plain, rounded, or **double** (an inner frame line). With a double border, mounting holes sit on the frame line, which breaks round them.
- **Letters**: the letters are the sign, joined by rails under each line (and over it with **Top rail**), with an optional frame. Without a frame, end posts tie the lines together, pads carry the mounting holes, and dots, accents, apostrophes and hyphens get a bar to the nearest letter.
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

- **Open paths** (yellow with end circles) get cut on the line. If they should be closed shapes, use **Modify ▸ Combine ▸ Join open paths**.
- **Script or overlapping letters**: **Modify ▸ Combine ▸ Weld overlaps**, so overlaps aren't cut through.
- **Letter centres that would fall out** (O, A, B, e…): **Modify ▸ Bridges**.
- **Letters that should stay together as one sign**: **Modify ▸ Plate** wraps them in a solid backing plate.
- **Grilles and lightening holes**: select a shape, then **Draw ▸ Make a part ▸ Pattern fill**.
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

   Nothing gets skipped silently. Where two parts of an outline nearly touch (a gap whose mouth is narrower than the kerf, common between traced feathers or petals), the inside of the gap is cut like a small hole and the mouth stays joined, because cutting it would burn into both sides. An opening that pinches narrower than the kerf is cut in separate parts, and the neck between them stays metal. Both are listed as *Narrow gaps*. If a detail is too small for full kerf compensation, it's cut best-effort (compensation reduced as far as needed). A **"Some cuts were adjusted"** popup then lists every one, and pink boxes mark them on the drawing.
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
  - an outline sitting exactly on top of another (common in downloaded DXFs): it's cut once; **Modify ▸ Combine ▸ Remove duplicates** removes the copies,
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

### Your table

A **CrossFire PRO** (48 × 33 in), a **PRO MAX** (4 × 4 ft) and an **XR** (4 × 8 ft) are drawn from detailed models made in SolidCraft: the frame, water table and slats, gantry, carriage, Z axis, electronics and fasteners. The screws and ball nuts turn as it moves, and the XR's cable chains roll along with the gantry. Which one you get follows from your machine profile. Choose what is on it right in the ribbon:

- **Torch**: a Hypertherm Duramax machine torch, a hand torch, another machine torch (Duramax Lock, PrimeWeld CUT60 or your own size) in the same clamps, or no torch.
- PRO and PRO MAX: **Cable tube**, the tall tube that carries the torch lead, and (PRO only) the **Laptop stand**.
- XR: **Torch guard**, the cover around the torch (untick it to watch the torch and the Z axis), and the **Touchscreen**.

![A CrossFire XR cutting a 4 × 8 sheet](images/digital-twin-xr.png)

SheetForge remembers these for next time. The built-in machines have Langmuir's real sizes and rapid speeds: PRO 48.25 × 33.3 in (the limits FireControl uses), PRO MAX 48 × 48, XR 48.05 × 96.05, CrossFire 25 × 23, CrossFire XL 25 × 33. If you set your own **extent of travel** in FireControl, type the same numbers under Cut ▸ Machine.

**Twin setup** (or Cut ▸ Machine ▸ *Digital twin*) has the same choices, and the settings for every other table:

- **Detailed model** (PRO, PRO MAX and XR): untick it for simple shapes in your own colours.
- **Table**: open frame on legs, benchtop (CrossFire style), full-size (XR / production style) or home-built gantry, sized from your cutting area; frame and gantry colours; slat spacing; water tray.
- **Torch holder** (floating head with IHS switch, rigid clamp or magnetic breakaway) and **torch size**.

The models are for watching the program run, not for measuring your machine: Langmuir publishes only some sizes, and the rest were scaled from their drawings. (Overall the PRO comes to 66.8 × 52.7 in where Langmuir lists 69.5 × 54.2, and the XR to 62.5 × 111.5 in without its touchscreen where they list 62.4 × 108, so go by theirs for floor space.) The motion and heights come from the program and your machine settings (rapid speed, safe Z, switch offset). If the program would ever drive the torch into the plate, the twin says so.

The 3D view uses the graphics card (OpenGL 3.1 or WebGL 2). Without one it falls back to simple shapes by itself; if a driver misbehaves, start SheetForge with `SHEETFORGE_SIMPLE_3D=1` to force that.

## 5. Post and cut

**Cut (CAM) ▸ Save .nc** writes the program for the selected machine. For the Langmuir CrossFire the FireControl post:

- starts with `(v1.6-sc)` so FireControl accepts it,
- probes (IHS) before each pierce, fires, waits the pierce delay, drops to cut height, and turns THC on (`H1`),
- turns THC off (`H0`) before the torch goes off, and ends with the `(PS…)` program-speed line the THC needs.

Before cutting real parts, **Save dry run…** in the G-code window gives you the same program with the torch and THC disabled, so you can watch the motion and probing safely. A job on several sheets has a button per sheet at the top of that window.

If the drawing is set up for a machine that isn't in your list, SheetForge won't write G-code until you pick one of yours: a guess could mean the wrong program for your table.

## Machines and posts

- **Cut ▸ Machine** edits bed size, rapid speed, probe settings and switch offset. Duplicate a profile for a home-built table.
- **Cut ▸ Cut chart** holds your amps, kerf, speeds and heights. The material and thickness of an entry are what let SheetForge pick it for a sheet.
- Changes to machines and the cut chart save themselves.
- **Cut ▸ Posts** edits the G-code templates (TOML). `{?ihs}…{/ihs}` blocks appear only when a setting is on. Change the `name` to save it as a new post. A built-in post you changed can be put back as it was. Posts live in `~/.config/sheetforge/posts/`.

## Unsaved work

SheetForge keeps a copy of unsaved work once a minute, for each window on its own. If it crashes or the computer goes down, the next start offers it back under *Recover unsaved work?*

Files dropped in the inbox folder go to `Inbox/imported` once they're in the drawing. One that can't be read goes to `Inbox/failed`, and the **Log** (bottom right) says why.

## In a browser (web version)

SheetForge also runs in a web browser on a phone, tablet or any computer, built from the same code (`scripts/build-web.sh`, then `scripts/serve-web.sh` shows a link for devices on the same Wi-Fi). Everything runs on the device.

- **Open / Import / Trace** use the browser's file picker; you can also drag files onto the page. On a phone that means the photo library or camera, so **Trace ▸ Straighten photo** works straight from a picture you just took.
- **Save**, **Save .nc** and **Export** download the file (to Downloads on a phone). Copy the `.nc` to the table's PC or a USB stick.
- **Phones and tablets:** a toolbar along the bottom has the everyday buttons: **Objects**, **Select**, **Box**, **Pan**, **Fit**, **Undo**, **Redo**, **Delete**, **Properties**. On a phone, a small tablet or a tablet held upright, Objects and Properties slide over the drawing (✕ closes them); on a bigger tablet held sideways they sit beside it. In a sketch or while editing nodes, **Delete** removes only what you picked. The tab and tool rows at the top swipe sideways.
- **Touch:** tap a shape to pick it; drag a picked shape to move it; drag anywhere else to pan (so a stray finger can't move a part); pinch to zoom; press and hold for the shape menu (duplicate, rotate, mirror, group…), or to finish a line, polyline or spline. **Box** switches one-finger drags to drawing a selection box (around nodes in Modify). In Simulate, one finger orbits, two fingers pan, pinch zooms.
- **Put it online** so it works anywhere: `scripts/publish-web.sh OWNER/REPO` publishes it to GitHub Pages (any static web host works: upload the `web/` folder). The host only hands out the app's files; all the work happens on your phone, and your drawings never leave it. On the phone, open the link and choose **Add to Home Screen**: it gets an icon, opens full screen, and works offline after the first visit.
- Fonts: the web version carries its own (DejaVu Sans and Serif), since a browser can't read the device's fonts.
- Unsaved work is kept in the browser and offered back the next time you open the page there. It holds one drawing, so save your work if you use two tabs.
- Not in the web version: the inbox folder, recent files and the AI control port.

## Shortcuts

| Key | Action |
|---|---|
| Alt+1 … Alt+5 | Draw, Sketch, Modify, Cut (CAM), Simulate tabs |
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
| N | Edit nodes |
| In a sketch: D O X T | Dimension, offset, construction, trim |
| In a sketch, with something picked: H V E T | Horizontal, vertical, equal, tangent |
| Right-click | Menu for what's under the cursor; ends a tool |

## Scripting

**Draw ▸ Make a part ▸ Script** runs Rhai scripts in your drawing units:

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
- "Nest everything on a 48 × 33 sheet with 1/4 in spacing."

Safety note: always test new programs on scrap. SheetForge's cut charts are starting points.
