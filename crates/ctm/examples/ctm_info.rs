//! cargo run -p ctm --example ctm_info -- models/aurora_mk1.ctm
fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("usage: ctm_info <file.ctm>");
    let bytes = std::fs::read(&path)?;
    let t = std::time::Instant::now();
    let mesh = ctm::decode(&bytes)?;
    let (lo, hi) = mesh.bounds();
    println!("{path}: {} vertices, {} triangles, decoded in {:?}", mesh.positions.len(), mesh.triangle_count(), t.elapsed());
    println!("bounds min {lo:?}\n       max {hi:?}");
    println!("extent {:?}", [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]);
    Ok(())
}
