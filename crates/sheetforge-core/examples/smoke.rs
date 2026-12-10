use sheetforge_core::*;
fn main() {
    for path in std::env::args().skip(1) {
        let t = std::time::Instant::now();
        let p = std::path::Path::new(&path);
        let imp = if path.ends_with(".svg") {
            import::import_svg(&std::fs::read(p).unwrap(), None, &Default::default())
        } else {
            import::import_dxf(p, &Default::default())
        };
        let imp = match imp { Ok(i) => i, Err(e) => { println!("{path}: ERR {e}"); continue } };
        let bb = imp.bbox();
        let closed: usize = imp.layers.iter().flat_map(|l| l.1.iter()).filter(|c| c.closed).count();
        println!("{path}: {} contours ({closed} closed), layers {:?}, size {:.3}x{:.3} in, warnings {:?}", imp.count(), imp.layers.iter().map(|l| (&l.0, l.1.len())).collect::<Vec<_>>(), bb.w()/25.4, bb.h()/25.4, imp.warnings);
        let mut d = Document::default();
        let l = d.default_layer();
        for (_, cs) in imp.layers { for c in cs { d.add_entity(l, vec![c], None); } }
        d.operations.push(cam::Operation::default());
        let tp = cam::generate(&d);
        let m = library::builtin_machines().remove(0);
        let post = &post::builtin_posts()[0];
        let g = post.run(&post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: &path });
        let st = tp.stats(&d, m.rapid, m.ihs_time);
        println!("   cuts {} warnings {} gcode lines {} est {} ({:?})", tp.cuts.len(), tp.warnings.len(), g.lines().count(), util::fmt_duration(st.seconds), t.elapsed());
        if std::env::var("DUMP").is_ok() { println!("{}", g.lines().take(60).collect::<Vec<_>>().join("\n")); }
    }
}
