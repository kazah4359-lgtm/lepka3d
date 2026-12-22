//! Where the time of a frame goes: `cargo run --release --example speed scene.lepka [seconds]`
use lepka_core::film::{self, Moment};
use lepka_core::render::{Stage, cells_for};
use lepka_core::{Scene, sheet};
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("a scene file");
    let src = std::fs::read_to_string(&path).unwrap();
    let dir = std::path::Path::new(&path).parent().unwrap();
    let scene = Scene::parse_in(&src, Scene::shelf_in(dir)).unwrap_or_else(|d| panic!("{}", d.show("scene", &src)));
    let at = |t: f64| scene.at(t, &Default::default()).unwrap_or_else(|d| panic!("{}", d.show("scene", &src)));
    let first = at(0.0);
    let (w, h) = first.finish.size.unwrap_or((960, 540));
    let asked: Vec<f64> = std::env::args().skip(2).filter_map(|a| a.parse().ok()).collect();
    let times = if asked.is_empty() { (0..4).map(|k| first.length * (k as f64 + 0.3) / 4.0).collect() } else { asked };
    for t0 in times {
        let open = first.finish.shutter as f64 / first.fps;
        let t = Instant::now();
        let (a, b) = (at(t0), at(t0 + open));
        let words = t.elapsed() / 2;
        let cam = |w: &lepka_core::world::World| w.camera.unwrap_or_else(|| Stage::new(at(t0), 8).camera(w as *const _ as usize as f32 * 0.0 + 1.78));
        let far = film::travel(&a, &cam(&a), &b, &cam(&b), w, h);
        let n = film::moments_for(far);
        let worlds: Vec<_> = (0..n).map(|k| at(t0 + open * k as f64 / n as f64)).collect();
        let cells = std::env::var("CELLS").map_or(cells_for(&worlds[0], n > 1), |c| c.parse().unwrap());
        let t = Instant::now();
        let stages = Stage::moments(worlds, cells, false);
        let grids = t.elapsed();
        let t = Instant::now();
        let flat = sheet::sheets(&stages[0].world, &cam(&stages[0].world), w, h).len();
        let list = t.elapsed();
        let m: Vec<Moment> = stages.iter().map(|s| Moment { stage: s, cam: cam(&s.world) }).collect();
        let t = Instant::now();
        m[0].stage.solids(&m[0].cam, w, h);
        let solid = t.elapsed();
        let t = Instant::now();
        film::frame(&m[..1], w, h, 1, 1);
        let one = t.elapsed();
        let t = Instant::now();
        film::frame(&m, w, h, 4, 1);
        println!(
            "{t0:.2} s: words {words:.1?}, {n} moments for {far:.0} dots, grids {grids:.1?}, {flat} flat things {list:.1?}, solids {solid:.1?}, one moment {one:.1?}, frame {:.1?}",
            t.elapsed()
        );
    }
}
