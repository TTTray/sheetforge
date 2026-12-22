# Sending parts to SheetForge from CAD

Design in your CAD program, press one button, and the part shows up in SheetForge ready to cut.

Both integrations hand SheetForge a DXF the same way:

1. **Straight into the running app** when SheetForge is open on the same computer (it listens on
   `127.0.0.1:27879` and only accepts requests carrying the secret from the `control-token`
   file in its config folder; the add-ins read it from there).
2. **Through the inbox folder** otherwise: `~/SheetForge/Inbox` (Windows:
   `%USERPROFILE%\SheetForge\Inbox`). SheetForge imports whatever lands there as soon as it's
   running, then moves the file to `Inbox/imported` (or `Inbox/failed` if it can't be read). A project (`.sfg`) dropped there adds its shapes
   to the drawing; it never replaces the one you're working on. To use another folder (for example a synced
   or network folder shared between two PCs), set it in **File ▸ Inbox folder**.

Imported parts land beside what's already on the sheet. Bend lines, notes and centerlines go on
**reference layers** (marked *ref* in the Layers list). They're shown dashed and never cut.

You can also send files from a terminal or a script:

```bash
sheetforge send part.dxf other.svg
```

## SolidCraft plugin

`solidcraft/` builds **Send to SheetForge**, a SolidCraft plugin. It adds three entries, under
Plugins, the File menu, and the ribbon tab named in brackets:

| Entry | Exports |
|---|---|
| **Flat pattern** (Sheet Metal) | The sheet-metal flat pattern, arcs and lines only. Bend lines are optional (SheetForge won't cut them). Letters can be cut or etched. Can do one file per sheet body. |
| **Sketch** (Sketch) | A sketch's profile, closed loops as arc polylines. |
| **Top view** (Solid) | Looking straight down, model origin at 0,0. This is the outline and holes of plate parts. |

Install: **Preferences ▸ Plugins ▸ Install plugin…** → `solidcraft/sheetforge.zip`. When it asks
for the **inbox** folder, pick SheetForge's inbox (`~/SheetForge/Inbox`). That folder is the only
place the plugin can write. SolidCraft plugins never get network access.

Rebuild: `solidcraft/build.sh`. You need the `wasm32-unknown-unknown` Rust target, `wasm-tools`
and `solidcraft-cli`. The script runs SolidCraft's own `plugin check` and `plugin test`.

## Fusion add-in

`fusion360/SendToSheetForge` is a Fusion add-in (Python, Windows and macOS).

1. Copy the `SendToSheetForge` folder into Fusion's add-ins folder:
   - Windows: `%AppData%\Autodesk\Autodesk Fusion 360\API\AddIns\`
   - macOS: `~/Library/Application Support/Autodesk/Autodesk Fusion 360/API/AddIns/`
2. In Fusion: **Utilities ▸ Add-Ins** (Shift+S) ▸ **Add-Ins** tab ▸ **Send to SheetForge** ▸ **Run**.
   Tick *Run on Startup*.
3. Select a **sketch**, a **planar face**, or a **face of a sheet-metal part**, then press
   **Send to SheetForge** in the add-ins panel.

| You select | It exports |
|---|---|
| A sketch | The sketch (`Sketch.saveAsDXF`) |
| A face of a sheet-metal part | The flat pattern (made with that face lying flat if there isn't one), splines converted to polylines |
| Any other planar face | That face's outline and holes |

If Fusion runs on another computer (for example Windows) than SheetForge (Linux), set the
add-in's **Inbox folder** to a folder both machines share. SheetForge picks parts up from there.
