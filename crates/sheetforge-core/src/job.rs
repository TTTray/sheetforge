//! From a drawing to the programs a machine runs, in one place: which machine and post, one
//! program per sheet, the dry run, and a simulated run of exactly that G-code. The app's "Save
//! G-code", the G-code window, the 3D simulation and the API all come through here.

use crate::cam::Toolpath;
use crate::doc::Document;
use crate::library::{Library, Machine};
use crate::post::{self, Post, PostInput};
use crate::sim::{self, Firing, Track, TwinParams};
use std::path::{Path, PathBuf};

/// The program for one sheet.
#[derive(Clone, Debug)]
pub struct Program {
    /// Which sheet (0 = the first).
    pub sheet: usize,
    pub gcode: String,
    /// The toolpath it was written from, in that sheet's own coordinates.
    pub toolpath: Toolpath,
}

/// What to write the programs with.
#[derive(Clone, Copy, Debug)]
pub struct Setup<'a> {
    pub machine: &'a Machine,
    pub post: &'a Post,
}

impl<'a> Setup<'a> {
    /// The machine and post this drawing asks for, or what's missing.
    pub fn of(doc: &Document, lib: &'a Library) -> Result<Setup<'a>, String> {
        let machine = lib.machine_of(doc)?;
        Ok(Setup { machine, post: lib.post_of(machine)? })
    }
}

/// Write the programs: one for each sheet that has something to cut. `name` goes in the
/// program's header. `dry` leaves the torch and height control off, to watch the motion.
pub fn programs(doc: &Document, tp: &Toolpath, lib: &Library, name: &str, dry: bool) -> Result<Vec<Program>, String> {
    let Setup { machine, post } = Setup::of(doc, lib)?;
    if tp.cuts.is_empty() {
        return Err("Nothing to cut: add shapes and turn on an operation that cuts them.".into());
    }
    let many = doc.sheet_count > 1;
    let sheets = if many { tp.split_sheets(doc) } else { vec![tp.clone()] };
    let mut out = vec![];
    for (sheet, toolpath) in sheets.into_iter().enumerate().filter(|(_, t)| !t.cuts.is_empty()) {
        let filename = if many { format!("{name}-sheet{}", sheet + 1) } else { name.to_string() };
        let mut gcode = post.run(&PostInput { doc, toolpath: &toolpath, machine, filename: &filename })?;
        if dry {
            gcode = post::dry_run(&gcode, &post.comment);
        }
        out.push(Program { sheet, gcode, toolpath });
    }
    Ok(out)
}

/// Where a sheet's program is saved: the chosen file, or "name-sheet2.nc" beside it when the job
/// has more than one sheet.
pub fn program_path(chosen: &Path, sheet: usize, sheet_count: usize, extension: &str) -> PathBuf {
    if sheet_count <= 1 {
        return chosen.to_path_buf();
    }
    let stem = chosen.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "program".into());
    // Saving again over a sheet's file isn't "name-sheet1-sheet1".
    let stem = stem.rsplit_once("-sheet").filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map(|(a, _)| a.to_string()).unwrap_or(stem);
    let ext = chosen.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| extension.to_string());
    chosen.with_file_name(format!("{stem}-sheet{}.{ext}", sheet + 1))
}

/// The numbers the simulation needs from this machine, post and toolpath.
pub fn twin_params(doc: &Document, tp: &Toolpath, setup: Setup) -> TwinParams {
    let m = setup.machine;
    let firings = if setup.post.controller_z {
        tp.cuts
            .iter()
            // A post with its own `restart` block carries on after a tab without a new pierce.
            .filter(|c| !c.restart || setup.post.restart.trim().is_empty())
            .filter_map(|c| doc.operations.get(c.op).map(|op| (c, op)))
            .map(|(c, op)| if c.mark { Firing { pierce: op.mark.height, cut: op.mark.height, delay: op.mark.delay } } else { Firing { pierce: op.tool.pierce_height, cut: op.tool.cut_height, delay: op.tool.pierce_delay } })
            .collect()
    } else {
        vec![]
    };
    TwinParams {
        rapid_xy: m.rapid.max(100.0),
        rapid_z: (m.rapid * 0.25).max(600.0),
        float_travel: m.switch_offset.max(0.0),
        start_height: if m.has_z { m.safe_z.max(25.4) } else { sim::HAND_SET_HEIGHT },
        bed: Some(crate::geom::v2(m.bed_w, m.bed_h)),
        firings,
        touch_off: m.touch_off_time(),
    }
}

/// Run a program the way the machine would.
pub fn simulate(doc: &Document, prog: &Program, setup: Setup) -> Track {
    sim::simulate(&prog.gcode, &twin_params(doc, &prog.toolpath, setup))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_files_are_named_after_the_chosen_file() {
        let f = |p: &str, k, n| program_path(Path::new(p), k, n, "nc").display().to_string();
        assert_eq!(f("/a/sign.tap", 0, 1), "/a/sign.tap");
        assert_eq!(f("/a/sign.tap", 1, 3), "/a/sign-sheet2.tap");
        assert_eq!(f("/a/sign-sheet1.tap", 1, 3), "/a/sign-sheet2.tap");
        assert_eq!(f("/a/sign", 0, 2), "/a/sign-sheet1.nc");
        assert_eq!(f("/a/two-sheets.nc", 0, 2), "/a/two-sheets-sheet1.nc");
    }

    /// Every built-in machine: post the job, run it, and see the torch where the chart says.
    #[test]
    fn every_machine_runs_a_real_job_at_the_right_height() {
        let lib = Library::builtin();
        for m in &lib.machines {
            let mut doc = Document { machine: m.name.clone(), ..Default::default() };
            let l = doc.default_layer();
            doc.add_entity(l, vec![crate::Contour::rect(crate::geom::v2(30.0, 30.0), crate::geom::v2(130.0, 90.0)), crate::Contour::circle(crate::geom::v2(80.0, 60.0), 10.0)], None);
            doc.operations.push(Default::default());
            let tp = crate::cam::generate(&doc);
            let setup = Setup::of(&doc, &lib).unwrap();
            let progs = programs(&doc, &tp, &lib, "t", false).unwrap();
            assert_eq!(progs.len(), 1);
            let tr = simulate(&doc, &progs[0], setup);
            assert!(tr.warnings.is_empty(), "{}: {:?}", m.name, tr.warnings);
            assert_eq!(tr.cuts, 2, "{}", m.name);
            let burnt: f64 = tr.burnt(tr.total).iter().map(|p| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
            let cam: f64 = tp.cuts.iter().map(|c| c.length()).sum();
            assert!((burnt - cam).abs() < cam * 0.02, "{}: burnt {burnt}, toolpath {cam}", m.name);
            let want = if m.has_z { doc.operations[0].tool.cut_height } else { sim::HAND_SET_HEIGHT };
            for s in tr.steps.iter().filter(|s| s.torch && s.kind == sim::StepKind::Feed && s.xy_len() > 1.0) {
                assert!((s.a.z - want).abs() < 0.01, "{}: cutting at {} mm, not {want}", m.name, s.a.z);
            }
            // The dry run moves the same way with the torch off.
            let dry = programs(&doc, &tp, &lib, "t", true).unwrap();
            assert_eq!(simulate(&doc, &dry[0], setup).cuts, 0, "{}", m.name);
        }
    }
}
