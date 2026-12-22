//! The core against things that are known exactly.

use glam::Vec3;
use lepka_core::field::{Body, FAR, FAR_OFF, Field};
use lepka_core::mesh::mesh;
use lepka_core::Scene;
use lepka_core::world::World;
use std::collections::HashMap;
use std::f64::consts::PI;

fn world_at(src: &str, t: f64) -> World {
    let run = || Scene::parse(src)?.at(t, &HashMap::new());
    run().unwrap_or_else(|d| panic!("{}", d.show("test", src)))
}

fn body(src: &str) -> Body {
    Body::new(Field::new(&world_at(src, 0.0)), 32)
}

struct Dice(u32);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32
    }
    fn point(&mut self, lo: Vec3, hi: Vec3) -> Vec3 {
        lo + (hi - lo) * Vec3::new(self.roll(), self.roll(), self.roll())
    }
}

const SHAPES: &[&str] = &[
    "ball(1)",
    "egg(1, 0.4, 0.7)",
    "egg(0.2, 1, 1)",
    "box(1, 2, 0.6)",
    "box(1, 2, 0.6) round 0.2",
    "tube(0.6, 1.4)",
    "tube(0.6, 1.4) round 0.1",
    "cone(0.9, 0.2, 1.3)",
    "cone(0.9, 0.2, 1.3) round 0.08",
    "ring(1, 0.3)",
    "limb((0, 0, 0), (1, 1, 0.4), 0.4, 0.1)",
    "slab(star(5, 1, 0.5), 0.4)",
    "slab(ngon(6, 1), 0.8) round 0.1",
    "lathe([(0, 0), (0.6, 0), (0.3, 0.5), (0.5, 1.2), (0, 1.2)])",
    "rope([(0, 0, 0), (1, 1, 0), (2, 0, 1)], 0.2, 0.05)",
    "arm((0, 0, 0), (0.6, 0.9, 0), 1.5, 0.2, 0.1)",
    "word(\"Лепка 3D\", 1)",
    "clay(0.3) { ball(0.7) box(0.6, 1.6, 0.6) at (0.6, 0, 0) cut tube(0.2, 4) soft 0.1 }",
    "group { ball(1) keep box(1.2, 1.2, 1.2) }",
    "box(0.5, 2, 0.5) twist 60",
    "box(0.4, 2, 0.4) bend 30",
    "ball(1) bump (0.08, 5)",
    "group { ball(1) } shell 0.1",
    "group size (1.4, 0.6, 1) turn (20, 30, 40) { ball(0.5) box(0.3, 2, 0.3) }",
];

/// Ask a grid at many points: cells answer exactly like the whole program, except
/// far from everything, and never promise too much. Gives back how many were far off.
fn holds(b: &Body, src: &str) -> usize {
    let mut dice = Dice(7);
    let mut far_off = 0;
    for _ in 0..20_000 {
        let p = dice.point(b.grid.min, b.grid.max());
        let whole = b.field.dist(&b.field.code, p);
        let cell = b.grid.at(p);
        let off = p - b.grid.center(b.grid.cell_of(p));
        if cell.empty == FAR_OFF {
            far_off += 1;
            let about = cell.about(off);
            assert!((about - whole).abs() < 0.12 * whole, "{src}\nat {p}: {whole}, taken for {about}");
        } else {
            let short = b.field.dist(b.grid.program(cell), p);
            assert!((whole - short).abs() < 2e-5 * (1.0 + whole.abs()), "{src}\nat {p}: {whole} and {short}");
        }
        if cell.empty != 0 {
            assert!(whole.abs() >= cell.bound - off.length() - 1e-4, "{src}\nat {p}: {whole}, promised {}", cell.bound - off.length());
        }
    }
    far_off
}

/// The short program of a cell must answer exactly like the whole one.
#[test]
fn pruning_changes_nothing() {
    let mut all: Vec<String> = SHAPES.iter().map(|s| s.to_string()).collect();
    // everything at once, softly joined
    let many: Vec<String> = SHAPES
        .iter()
        .enumerate()
        .map(|(i, s)| format!("group at ({}, {}, 0) {{ {s} }}", i % 5, i / 5))
        .collect();
    all.push(format!("clay(0.2) {{ {} }}", many.join("\n")));
    for src in &all {
        holds(&body(src), src);
    }
}

/// Many small things close together must not make the programs of all the empty
/// space around them long.
#[test]
fn a_crowd_stays_cheap() {
    let src = "for i in 0..300 { ball(0.1 + 0.1 * rand(i)) at (rand(i, 1), rand(i, 2), rand(i, 3)) } ball(0.1) at (30, 9, 4)";
    let b = body(src);
    assert!(holds(&b, src) > 10_000);
    assert!(b.grid.code.len() < 200_000, "{} words", b.grid.code.len());
}

/// A grid shared by the moments of a frame holds for each of them.
#[test]
fn shared_grid_holds() {
    let src = "clay(0.2) { ball(0.5) at (0.4 * t, 0, 0) limb((0, 0, 0), (1, 1 + 0.3 * t, 0), 0.2, 0.1) turn (0, 0, 40 * t) cut ball(0.2 + 0.05 * t) at (0, 0.3 - 0.1 * t, 0.3) }
        group shell 0.1 at (2, 0.2 * t, 0) { ball(0.6) } ball(0.4) bump (0.05, 5) at (-2, -0.2 * t, 0) box(9, 0.1, 9) at (0, -2, 0)";
    let scene = Scene::parse(src).unwrap();
    let worlds = (0..5).map(|k| scene.at(k as f64 * 0.02, &HashMap::new()).unwrap()).collect();
    let stages = lepka_core::render::Stage::moments(worlds, 32, true);
    assert!(std::sync::Arc::ptr_eq(&stages[1].body.grid, &stages[4].body.grid), "the moments do not share a grid");
    for s in &stages {
        holds(&s.body, src);
    }
}

/// While little moves, several frames share one grid, and it holds for all of them.
#[test]
fn frames_share_a_grid() {
    let src = "ball(0.5) at (0.02 * t, 0, 0) limb((0, 1, 0), (1, 1, 0), 0.2, 0.1) turn (0, 0, 2 * t) box(0.6, 0.6, 0.6) at (3, 40 * max(0, t - 0.5) ^ 2, 0)";
    let scene = Scene::parse(src).unwrap();
    let at = |t: f64| scene.at(t, &HashMap::new()).unwrap();
    let frames = |from: f64| lepka_core::render::Stage::frames((0..4).map(|f| (0..3).map(|k| at(from + f as f64 * 0.04 + k as f64 * 0.005)).collect()).collect());
    let shared = |f: &[Vec<lepka_core::render::Stage>]| std::sync::Arc::ptr_eq(&f[0][0].body.grid, &f[3][2].body.grid);
    let (calm, wild) = (frames(0.0), frames(0.9));
    assert!(shared(&calm), "nothing much moves, and still each frame has its own grid");
    assert!(!shared(&wild), "the box flies off, no grid can hold all of that");
    for s in calm.iter().chain(&wild).flatten() {
        holds(&s.body, src);
    }
}

/// Never promise more free space than there is: the distance changes no faster
/// than the point moves.
#[test]
fn distance_is_honest() {
    for src in SHAPES {
        let b = body(src);
        let mut dice = Dice(3);
        let (lo, hi) = (b.grid.min - 0.5, b.grid.max() + 0.5);
        let mut worst = 0.0f32;
        for _ in 0..20_000 {
            let p = dice.point(lo, hi);
            let q = p + (dice.point(Vec3::splat(-1.0), Vec3::ONE)) * 0.05;
            let (a, c) = (b.field.dist(&b.field.code, p), b.field.dist(&b.field.code, q));
            worst = worst.max((a - c).abs() / p.distance(q));
        }
        assert!(worst < 1.03, "{src}: slope {worst}");
    }
}

#[test]
fn volumes_are_right() {
    let cases = [
        ("ball(1)", 4.0 / 3.0 * PI),
        ("egg(1, 0.5, 0.7)", 4.0 / 3.0 * PI * 0.35),
        ("box(1, 2, 0.6)", 1.2),
        ("tube(0.6, 1.4)", PI * 0.36 * 1.4),
        ("cone(0.9, 0.3, 1.2)", PI * 1.2 / 3.0 * (0.81 + 0.27 + 0.09)),
        ("ring(1, 0.3)", 2.0 * PI * PI * 0.09),
        ("slab([(0, 0), (2, 0), (0, 1)], 0.5)", 0.5),
        ("lathe([(0, 0), (1, 0), (1, 0.7), (0, 0.7)])", PI * 0.7),
        ("group { box(2, 2, 2) cut box(1, 1, 4) }", 6.0),
        ("group { ball(1) } shell 0.2", 4.0 / 3.0 * PI * (1.0 - 0.512)),
        ("ball(0.5) at (2, 0, 0) mirror x", 2.0 * 4.0 / 3.0 * PI * 0.125),
        ("ball(1) size (2, 0.5, 1)", 4.0 / 3.0 * PI),
    ];
    for (src, want) in cases {
        let h = mesh(&body(src), 4).health();
        assert_eq!(h.open, 0, "{src} has holes");
        assert!((h.volume / want - 1.0).abs() < 0.01, "{src}: volume {} instead of {want}", h.volume);
    }
}

#[test]
fn every_shape_is_closed() {
    for src in SHAPES {
        let m = mesh(&body(src), 3);
        let h = m.health();
        assert!(!m.tris.is_empty(), "{src} is empty");
        assert_eq!(h.open, 0, "{src} has holes");
        assert!(h.volume > 0.0, "{src} is inside out");
    }
}

#[test]
fn boxes_keep_sharp_edges() {
    let m = mesh(&body("box(1, 1, 1) turn (10, 20, 30)"), 3);
    let far = m.points.iter().map(|p| p.length()).fold(0.0, f32::max);
    assert!((far - 0.75f32.sqrt()).abs() < 0.01, "the corner is at {far}");
}

#[test]
fn soft_joints_are_soft() {
    let gap = |soft: &str| {
        let b = body(&format!("clay({soft}) {{ ball(1) ball(1) at (1.9, 0, 0) }}"));
        b.dist(Vec3::new(0.95, 0.45, 0.0))
    };
    assert!(gap("0") > 0.0 && gap("0.5") < 0.0);
}

#[test]
fn empty_scene_is_fine() {
    let b = body("ground(#fff)");
    assert_eq!(b.dist(Vec3::ZERO), FAR);
    assert!(mesh(&b, 2).tris.is_empty());
}
