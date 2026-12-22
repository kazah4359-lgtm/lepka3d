//! How long the parts of a picture take: `cargo run --release --example speed scene.lepka`
use lepka_core::{Scene, render::Stage};
use std::time::Instant;

fn main() {
    let src = std::fs::read_to_string(std::env::args().nth(1).expect("a scene file")).unwrap();
    let scene = Scene::parse(&src).unwrap_or_else(|d| panic!("{}", d.show("scene", &src)));
    for n in [16, 32, 64, 128] {
        let t = Instant::now();
        let world = scene.at(0.3, &Default::default()).unwrap();
        let a = t.elapsed();
        let stage = Stage::new(world, n);
        let b = t.elapsed();
        let cam = stage.camera(1.6);
        stage.draft(&cam, 640, 400, 1);
        let c = t.elapsed();
        let g = &stage.body.grid;
        let full: Vec<u32> = g.cells.iter().filter(|c| c.empty == 0).map(|c| c.len).collect();
        let free: Vec<u32> = g.cells.iter().filter(|c| c.empty != 0).map(|c| c.len).collect();
        let mean = |v: &[u32]| v.iter().sum::<u32>() as f32 / v.len().max(1) as f32;
        println!(
            "grid {n:>3}: words {a:.1?}, grid {:.1?}, picture {:.1?}; {} cells with a surface, {:.1} steps each, {:.1} in empty ones, code {} kB",
            b - a, c - b, full.len(), mean(&full), mean(&free), g.code.len() / 256
        );
    }
}
