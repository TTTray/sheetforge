use sheetforge_core::raster::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = sheetforge_core::import::load_image(std::path::Path::new(&a[1])).unwrap();
    for (m, q) in [(TraceMode::Centerline, TraceQuality::Fast), (TraceMode::Centerline, TraceQuality::Fine), (TraceMode::Centerline, TraceQuality::Max), (TraceMode::Outline, TraceQuality::Max), (TraceMode::Edges, TraceQuality::Fine)] {
        let t = std::time::Instant::now();
        let r = trace(&img, &RasterOpts { mode: m, quality: q, smooth: 0.15, ..Default::default() }).unwrap();
        let n = r.count();
        let verts: usize = r.layers.iter().flat_map(|l| l.1.iter()).map(|c| c.verts.len()).sum();
        println!("{m:?} {q:?}: {n} paths, {verts} vertices, {:?}", t.elapsed());
    }
}
