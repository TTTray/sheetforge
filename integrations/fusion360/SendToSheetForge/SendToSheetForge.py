"""Send to SheetForge — a Fusion add-in.

Select a sketch, a planar face, or a face of a sheet-metal body and press **Send to SheetForge**
(UTILITIES ▸ ADD-INS, and the Sheet Metal tab's add-ins panel). The add-in writes a DXF and then:

1. hands it straight to SheetForge if SheetForge is running on this computer (local control
   port 127.0.0.1:27879), or
2. drops it into the SheetForge inbox folder (default ~/SheetForge/Inbox), which SheetForge
   imports automatically. Point it at a shared / synced folder when Fusion runs on another PC.

What gets exported:
* Sketch            → the sketch's curves (Sketch.saveAsDXF)
* Sheet-metal face  → the flat pattern (ExportManager DXF flat pattern, splines → polylines)
* Other planar face → the face's outline and holes (projected into a temporary sketch)
"""

import adsk.core
import adsk.fusion
import json
import os
import re
import shutil
import socket
import tempfile
import traceback

CMD_ID = "sheetforgeSendToSheetForge"
CMD_NAME = "Send to SheetForge"
CMD_TIP = "Export the selected sketch, flat pattern or planar face as DXF and open it in SheetForge (plasma CAM)."
PORT = 27879
HERE = os.path.dirname(os.path.realpath(__file__))
SETTINGS = os.path.join(HERE, "settings.json")

_app = None
_ui = None
_handlers = []  # keep event handlers alive


def sheetforge_config_dir():
    """SheetForge's settings folder (same rules as the app)."""
    if os.environ.get("SHEETFORGE_CONFIG"):
        return os.environ["SHEETFORGE_CONFIG"]
    if os.name == "nt" and os.environ.get("APPDATA"):
        return os.path.join(os.environ["APPDATA"], "SheetForge")
    if os.environ.get("XDG_CONFIG_HOME"):
        return os.path.join(os.environ["XDG_CONFIG_HOME"], "sheetforge")
    return os.path.join(os.path.expanduser("~"), ".config", "sheetforge")


def control_token():
    """The running app's secret for its control port (only this user can read the file)."""
    try:
        with open(os.path.join(sheetforge_config_dir(), "control-token"), "r", encoding="utf-8") as f:
            return f.read().strip()
    except Exception:
        return None


def default_inbox():
    return os.path.join(os.path.expanduser("~"), "SheetForge", "Inbox")


def load_settings():
    try:
        with open(SETTINGS, "r", encoding="utf-8") as f:
            s = json.load(f)
    except Exception:
        s = {}
    s.setdefault("inbox", default_inbox())
    s.setdefault("mode", "Auto")
    return s


def save_settings(s):
    try:
        with open(SETTINGS, "w", encoding="utf-8") as f:
            json.dump(s, f, indent=2)
    except Exception:
        pass


def safe_name(name, fallback="part"):
    name = re.sub(r"[^A-Za-z0-9._-]+", "-", (name or "").strip()).strip(".-") or fallback
    return name[:80] if name.lower().endswith(".dxf") else name[:76] + ".dxf"


# ------------------------------------------------------------------------------- hand-off


def send_to_running_sheetforge(path):
    """Ask a running SheetForge to open the file. Returns True on success."""
    token = control_token()
    if not token:
        return False
    try:
        with socket.create_connection(("127.0.0.1", PORT), timeout=0.6) as s:
            s.settimeout(60)
            msg = {"id": 1, "method": "open_file", "params": {"path": os.path.abspath(path)}, "token": token}
            s.sendall((json.dumps(msg) + "\n").encode("utf-8"))
            buf = b""
            while not buf.endswith(b"\n"):
                chunk = s.recv(65536)
                if not chunk:
                    break
                buf += chunk
        # Only a real answer counts: a closed connection or an empty reply means it wasn't
        # opened, so the file goes to the inbox instead of being lost.
        if not buf.strip():
            return False
        reply = json.loads(buf.decode("utf-8"))
        return isinstance(reply, dict) and "result" in reply and "error" not in reply
    except Exception:
        return False


def deliver(dxf_path, inbox):
    """Running SheetForge first (only works on the same computer), then the inbox folder."""
    if send_to_running_sheetforge(dxf_path):
        return "Opened in SheetForge."
    os.makedirs(inbox, exist_ok=True)
    target = os.path.join(inbox, os.path.basename(dxf_path))
    # Write under a temporary name, then rename, so SheetForge never reads half a file.
    tmp = target + ".part"
    shutil.copyfile(dxf_path, tmp)
    os.replace(tmp, target)
    return "Saved to the SheetForge inbox:\n" + target + "\n\nSheetForge imports it as soon as it's running."


# ------------------------------------------------------------------------------- exports


def is_sheet_metal(body):
    try:
        if getattr(body, "isSheetMetal", False):
            return True
    except Exception:
        pass
    try:
        comp = body.parentComponent
        return comp.flatPattern is not None
    except Exception:
        return False


def export_sketch(sketch, path):
    if not sketch.saveAsDXF(path):
        raise RuntimeError("Fusion could not save that sketch as DXF.")
    return "sketch '%s'" % sketch.name


def export_face_outline(face, path):
    """Project the face's edges into a temporary sketch on the face and save that."""
    comp = face.body.parentComponent
    sk = comp.sketches.add(face)
    try:
        sk.name = "SheetForge export (temporary)"
        # Sketches on a face may already include its edges; project anything missing.
        if sk.sketchCurves.count == 0:
            for edge in face.edges:
                sk.project(edge)
        if not sk.saveAsDXF(path):
            raise RuntimeError("Fusion could not save the face outline as DXF.")
    finally:
        sk.deleteMe()
    return "face outline"


def export_flat_pattern(design, face, path):
    comp = face.body.parentComponent
    fp = comp.flatPattern
    if fp is None:
        fp = comp.createFlatPattern(face)
        if fp is None:
            raise RuntimeError("Couldn't make a flat pattern: pick the face that should lie flat.")
    em = design.exportManager
    opts = em.createDXFFlatPatternExportOptions(path, fp)
    # Plasma controllers want lines and arcs, not splines.
    try:
        opts.isSplineConvertedToPolyline = True
        opts.convertToPolylineTolerance = 0.001  # cm
    except Exception:
        pass
    if not em.execute(opts):
        raise RuntimeError("Fusion could not export the flat pattern.")
    return "flat pattern of '%s'" % comp.name


# ------------------------------------------------------------------------------- UI


class CreatedHandler(adsk.core.CommandCreatedEventHandler):
    def notify(self, args):
        try:
            s = load_settings()
            cmd = args.command
            inputs = cmd.commandInputs
            sel = inputs.addSelectionInput("sel", "Geometry", "A sketch, a planar face, or a face of a sheet-metal part")
            for f in ("Sketches", "PlanarFaces"):
                try:
                    sel.addSelectionFilter(f)
                except Exception:
                    pass
            sel.setSelectionLimits(1, 1)
            mode = inputs.addDropDownCommandInput("mode", "Export", adsk.core.DropDownStyles.TextListDropDownStyle)
            for m in ("Auto", "Face outline", "Flat pattern"):
                mode.listItems.add(m, m == s["mode"])
            design = adsk.fusion.Design.cast(_app.activeProduct)
            doc_name = _app.activeDocument.name if _app.activeDocument else "part"
            inputs.addStringValueInput("name", "File name", safe_name(doc_name))
            inputs.addStringValueInput("inbox", "Inbox folder", s["inbox"])
            inputs.addTextBoxCommandInput(
                "help", "", "Goes straight to SheetForge when it's running on this computer; otherwise into the inbox folder (use a shared folder if SheetForge is on another PC).", 3, True
            )
            on_exec = ExecuteHandler()
            cmd.execute.add(on_exec)
            _handlers.append(on_exec)
            if design is None:
                _ui.messageBox("Open a design first.")
        except Exception:
            _ui.messageBox("Send to SheetForge failed:\n" + traceback.format_exc())


class ExecuteHandler(adsk.core.CommandEventHandler):
    def notify(self, args):
        try:
            inputs = args.command.commandInputs
            design = adsk.fusion.Design.cast(_app.activeProduct)
            sel = inputs.itemById("sel")
            mode = inputs.itemById("mode").selectedItem.name
            name = safe_name(inputs.itemById("name").value)
            inbox = inputs.itemById("inbox").value.strip() or default_inbox()
            save_settings({"inbox": inbox, "mode": mode})
            if sel.selectionCount < 1:
                _ui.messageBox("Select a sketch or a planar face first.")
                return
            ent = sel.selection(0).entity
            out_dir = tempfile.mkdtemp(prefix="sheetforge-")
            try:
                path = os.path.join(out_dir, name)
                sketch = adsk.fusion.Sketch.cast(ent)
                face = adsk.fusion.BRepFace.cast(ent)
                if sketch:
                    what = export_sketch(sketch, path)
                elif face:
                    flat = mode == "Flat pattern" or (mode == "Auto" and is_sheet_metal(face.body))
                    what = export_flat_pattern(design, face, path) if flat else export_face_outline(face, path)
                else:
                    _ui.messageBox("Select a sketch or a planar face.")
                    return
                # SheetForge has read the file once it answers (or it's been copied to the inbox),
                # so the temporary copy can go.
                result = deliver(path, inbox)
            finally:
                shutil.rmtree(out_dir, ignore_errors=True)
            _ui.messageBox("Sent the %s.\n\n%s" % (what, result), CMD_NAME)
        except Exception:
            _ui.messageBox("Send to SheetForge failed:\n" + traceback.format_exc())


def run(context):
    global _app, _ui
    try:
        _app = adsk.core.Application.get()
        _ui = _app.userInterface
        defs = _ui.commandDefinitions
        cmd_def = defs.itemById(CMD_ID) or defs.addButtonDefinition(CMD_ID, CMD_NAME, CMD_TIP, os.path.join(HERE, "resources", "SendToSheetForge"))
        on_created = CreatedHandler()
        cmd_def.commandCreated.add(on_created)
        _handlers.append(on_created)
        # Every add-ins panel (Design ▸ Utilities, Sheet Metal, …) gets the button.
        for i in range(_ui.allToolbarPanels.count):
            panel = _ui.allToolbarPanels.item(i)
            if panel.id.endswith("ScriptsAddinsPanel") and not panel.controls.itemById(CMD_ID):
                ctrl = panel.controls.addCommand(cmd_def)
                ctrl.isPromoted = True
    except Exception:
        if _ui:
            _ui.messageBox("Send to SheetForge failed to start:\n" + traceback.format_exc())


def stop(context):
    try:
        for i in range(_ui.allToolbarPanels.count):
            panel = _ui.allToolbarPanels.item(i)
            ctrl = panel.controls.itemById(CMD_ID)
            if ctrl:
                ctrl.deleteMe()
        cmd_def = _ui.commandDefinitions.itemById(CMD_ID)
        if cmd_def:
            cmd_def.deleteMe()
    except Exception:
        pass
