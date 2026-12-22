//! How long the parts of a picture take: `cargo run --release --example speed scene.lepka`
use lepka_core::render::{Stage, cells_for};
use lepka_core::{Scene, film};
use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("a scene file");
    let src = std::fs::read_to_string(&path).unwrap();
    let dir = std::path::Path::new(&path).parent().unwrap();
    let scene = Scene::parse_in(&src, Scene::shelf_in(dir)).unwrap_or_else(|d| panic!("{}", d.show("scene", &src)));
    let (w, h) = (640, 400);
    for n in [32, 64, 128] {
        let t = Instant::now();
        let world = scene.at(0.3, &Default::default()).unwrap();
        let words = t.elapsed();
        let own = cells_for(&world, false);
        let t = Instant::now();
        let stage = Stage::new(world, n);
        let grid = t.elapsed();
        let cam = stage.camera(1.6);
        let lens = stage.lens(&cam, w, h);
        let time = |f: &(dyn Fn(f32, f32) + Sync)| {
            let t = Instant::now();
            (0..w * h).into_par_iter().with_min_len(256).for_each(|i| f((i % w) as f32 + 0.5, (i / w) as f32 + 0.5));
            t.elapsed()
        };
        let rays = time(&|x, y| {
            std::hint::black_box(stage.body.trace(cam.from, lens.ray(x, y), 0.0, f32::MAX, lens.cone).map(|h| h.t));
        });
        let all = time(&|x, y| {
            std::hint::black_box(stage.solid(&lens, &cam, x, y));
        });
        let t = Instant::now();
        film::frame(&[film::Moment { stage: &stage, cam }], w, h, 4, 1);
        let g = &stage.body.grid;
        let full = g.cells.iter().filter(|c| c.empty == 0);
        println!(
            "grid {n:>3}{}: words {words:.1?}, grid {grid:.1?}, first hit {rays:.1?}, with light {all:.1?}, smooth edges {:.1?}; {:.1} steps in a cell",
            if n == own { "*" } else { " " },
            t.elapsed(),
            full.clone().map(|c| c.len).sum::<u32>() as f32 / full.count().max(1) as f32
        );
    }
}
