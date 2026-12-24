//! The language, its error messages, and changes made by hand.

use glam::Vec3;
use lepka_core::diag::Diag;
use lepka_core::world::World;
use lepka_core::{Scene, edit, look};
use std::collections::HashMap;

fn at(src: &str, t: f64) -> Result<World, Box<Diag>> {
    Scene::parse(src)?.at(t, &HashMap::new())
}

fn world(src: &str) -> World {
    at(src, 0.0).unwrap_or_else(|d| panic!("{}", d.show("test", src)))
}

/// Where the first shape ended up.
fn place(src: &str) -> Vec3 {
    let w = world(src);
    w.to_world(w.roots[0]).translation.into()
}

#[test]
fn values() {
    let x = |e: &str| place(&format!("ball(1) at ({e}, 0, 0)")).x;
    for (e, want) in [
        ("1 + 2 * 3", 7.0),
        ("-2 ^ 2", -4.0),
        ("2 ^ 3 ^ 2 / 512", 1.0),
        ("10 - 4 - 3", 3.0),
        ("(1, 2, 3).y", 2.0),
        ("-7 % 3", 2.0),
        ("sin(90) + cos(180)", 0.0),
        ("keys(0.5, 0, 0, 1, 4)", 2.0),
        ("keys(9, 0, 0, 1, 4)", 4.0),
        ("when(2 > 1, 5, 6)", 5.0),
        ("dist((0, 0, 0), (3, 4, 0))", 5.0),
        ("smooth(1, 3, 2)", 0.5),
        ("wave(0.25)", 1.0),
        ("len([1, 2, 3])", 3.0),
        ("polar(90, 2).x", 2.0),
        ("mix((0, 0, 0), (4, 0, 0), 0.25).x", 1.0),
        ("clamp(7, 0, 3)", 3.0),
        ("(1 < 2 && 2 < 1) + (1 < 2 || 2 < 1) * 3", 3.0),
        // `&&` binds closer than `||`
        ("1 || 0 && 0", 1.0),
        ("pick([4, 5, 6], 4)", 5.0),
        ("fade(-1, 3) + fade(0, 3)", 1.0),
        ("pulse(0.1, 0.1, 0.3)", 1.0),
        ("spring(0, 3, 7) + shiver(0, 3, 7)", 0.0),
        ("throw((0, 0, 0), (2, 5, 0), 10, 0.5).x", 1.0),
        // the clip is four seconds long: what happens at its end was just now
        ("after(3.5)", 0.5),
    ] {
        assert!((x(e) - want).abs() < 1e-5, "{e} = {} and not {want}", x(e));
    }
}

#[test]
fn names_are_lexical() {
    // a function sees the names around the place where it is written
    let src = "let k = 1  let f(x) = x + k  group { let k = 100 ball(1) at (f(1), 0, 0) }";
    let w = world(src);
    assert_eq!(w.items[0].place.translation.x, 2.0);
    // shapes may be used above their description and can have defaults
    assert_eq!(world("eye(2) shape eye(r, s=3) { ball(r) at (s, 0, 0) }").items[0].place.translation.x, 3.0);
}

#[test]
fn turning_order_is_x_then_y_then_z() {
    let w = world("group turn (90, 0, 90) { ball(1) at (0, 1, 0) }");
    let p: Vec3 = w.to_world(0).translation.into();
    assert!(p.distance(Vec3::new(0.0, 0.0, 1.0)) < 1e-5, "{p}");
    let w = world("group turn (0, 0, 90) pivot (1, 0, 0) { ball(1) }");
    let p: Vec3 = w.to_world(0).translation.into();
    assert!(p.distance(Vec3::new(1.0, -1.0, 0.0)) < 1e-5, "{p}");
}

#[test]
fn arms_keep_their_length_and_bend_the_right_way() {
    let (a, b) = (Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0));
    let m = lepka_core::eval::elbow(a, b, 2.0, Vec3::Y);
    assert!((m.distance(a) - 1.0).abs() < 1e-5 && (m.distance(b) - 1.0).abs() < 1e-5 && m.y > 0.0);
    // out of reach: straight
    assert!(lepka_core::eval::elbow(a, b * 5.0, 2.0, Vec3::Y).y.abs() < 1e-5);
}

#[test]
fn mistakes_are_explained() {
    for (src, at_text, word) in [
        ("bal(1)", "bal", "`ball`"),
        ("ball(1) colr #fff", "colr", "`color`"),
        ("ball(1) at 5", "5", "(x, y, z)"),
        ("ball(sine(3))", "sine(3)", "`sin`"),
        ("ball(rr)", "rr", "let rr"),
        ("ball()", "ball", "ball(r)"),
        ("ball(1, 2)", "2", "ball(r)"),
        ("box(1, 2, dd=3)", "dd", "box(w, h, d)"),
        ("group {\n ball(1)", "{", "closed"),
        ("ball(1) color #12", "#12", "#f80"),
        ("at (1, 2, 3)", "at", "after the shape"),
        ("ball(1) at (1/0, 0, 0)", "at (1/0, 0, 0)", "finite"),
        ("ball(1) { ball(2) }", "ball", "group"),
        ("lathe([(0, 0), (-1, 0), (1, 1)])", "lathe", "axis"),
        ("shape a() { a() } a()", "a", "without end"),
        ("let f(x) = f(x) ball(f(1))", "f(x)", "without end"),
        ("word(\"漢\", 1)", "word", "漢"),
        ("for i 0..3 { ball(1) }", "0", "for i in 0..12"),
        ("knob a = 1 ball(a)", "ball", "from 0.5 to 2"),
        ("ball(1) mirror (1, 0, 0)", "(1, 0, 0)", "x, y or z"),
        ("\"text", "\"text", "closed"),
        ("ball(1) blur 3", "blur 3", "picture and card"),
    ] {
        let e = match at(src, 0.0) {
            Err(e) => e,
            Ok(_) => panic!("{src} should not work"),
        };
        let shown = e.show("f", src);
        assert!(shown.contains(word), "{src}\nno {word} in:\n{shown}");
        assert_eq!(&src[e.span.range()], at_text, "{src}\n{shown}");
    }
}

/// Whatever is in the file, the engine answers and does not fall over.
#[test]
fn nonsense_does_not_crash() {
    let seeds = include_str!("../../../examples/pelmen.lepka");
    let words: Vec<&str> = seeds.split_inclusive([' ', '(', ')', '\n', ',']).collect();
    let mut x = 12345u32;
    let mut roll = |n: usize| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (x >> 8) as usize % n
    };
    for _ in 0..3000 {
        let n = 1 + roll(30);
        let s: String = (0..n).map(|_| words[roll(words.len())]).collect();
        let _ = at(&s, 0.3).map_err(|d| d.show("f", &s));
        // and a good file with a hole in it
        let mut cut = seeds.to_string();
        let (mut a, mut b) = (roll(seeds.len()), roll(40));
        while !cut.is_char_boundary(a) {
            a -= 1;
        }
        while !cut.is_char_boundary((a + b).min(cut.len())) {
            b += 1;
        }
        let end = (a + b).min(cut.len());
        cut.replace_range(a..end, "");
        let _ = Scene::parse(&cut).map_err(|d| d.show("f", &cut));
    }
}

#[test]
fn dragging_changes_the_right_number() {
    let by = Vec3::new(0.5, -0.25, 0.0);
    for (src, want) in [
        ("ball(1)", "ball(1) at (0.5, -0.25, 0)"),
        ("ball(1) color #fff // c", "ball(1) color #fff at (0.5, -0.25, 0) // c"),
        ("ball(1) at (1, 2, 3) soft 1", "ball(1) at (1.5, 1.75, 3) soft 1"),
        ("ball(1) at (-0.5, 1 + sin(t), t)", "ball(1) at (0, 0.75 + sin(t), t)"),
        ("ball(1) at (t, sin(t) * 2, 0)", "ball(1) at (t + 0.5, sin(t) * 2 - 0.25, 0)"),
        ("ball(1) at (t - 0.5, 0.25, 0)", "ball(1) at (t, 0, 0)"),
        ("let p = (1, 2, 3) ball(1) at p", "let p = (1, 2, 3) ball(1) at p + (0.5, -0.25, 0)"),
        ("let p = (1, 2, 3) ball(1) at p + (0, 1, 0)", "let p = (1, 2, 3) ball(1) at p + (0.5, 0.75, 0)"),
        ("group { ball(1) }", "group at (0.5, -0.25, 0) { ball(1) }"),
    ] {
        let s = Scene::parse(src).unwrap();
        let w = s.at(0.7, &HashMap::new()).unwrap();
        let root = w.roots[0];
        let new = edit::shift(src, &s.stmts, w.items[root as usize].span, by).unwrap();
        assert_eq!(new, want);
        let after = at(&new, 0.7).unwrap();
        let moved = after.items[root as usize].place.translation - w.items[root as usize].place.translation;
        assert!((Vec3::from(moved) - by).length() < 1e-3, "{src} moved by {moved}");
    }
}

#[test]
fn knobs_and_colours_are_written_back() {
    let src = "knob a = 1 from 0 to 2 // k\nball(a) color #fff";
    let s = Scene::parse(src).unwrap();
    let w = s.at(0.0, &HashMap::new()).unwrap();
    assert_eq!(edit::knob(src, &w.knobs[0], 1.25).unwrap(), src.replace("= 1", "= 1.25"));
    assert_eq!(edit::set(src, &s.stmts, w.items[0].span, "color", "#102030").unwrap(), src.replace("#fff", "#102030"));
}

fn remarks(src: &str) -> Vec<String> {
    remarks_of(&Scene::parse(src).unwrap())
}

fn remarks_of(s: &Scene) -> Vec<String> {
    let r = look::report(s, 0.0, &HashMap::new()).unwrap();
    r.notes.iter().map(|n| n.show("f", &s.src)).collect()
}

#[test]
fn the_report_sees_what_is_wrong() {
    for (src, word) in [
        ("head: ball(1) at (0, 1, 0) eye: ball(0.1) at (0, 1, 0.5)", "`eye` cannot be seen: it is all inside `head`"),
        ("clay(0.1) { a: ball(1) at (0, 1, 0) b: ball(0.3) at (0, 3, 0) }", "`b` hangs apart"),
        ("a: ball(1)", "goes 1.00 below the ground"),
        ("ball(1) at (0, 1, 0) group { x: ball(0.1) at (0, 3, 0) cut ball(0.2) at (0, 1, 1) }", "`ball` touches nothing"),
        ("ball(1) at (0, 1, 0) paint spot: ball(0.2) at (0, 1, 0) color #f00", "`spot` is all inside"),
        ("group { cut ball(1) ball(1) at (0, 1, 0) }", "nothing before this shape"),
        ("length(2) a: ball(1) at (t, 1, 0)", "`a` jumps by 2.00"),
        ("camera((0, 1, 5), look=(0, 1, 9)) ball(1) at (0, 1, 0)", "the camera sees almost nothing"),
        ("screen(120, 120) box(12, 88, 8) twist 35 at (60, 60, 0)", "`twist` turns this shape around about"),
    ] {
        let all = remarks(src).join("\n");
        assert!(all.contains(word), "{src}\nno «{word}» in:\n{all}");
    }
}

#[test]
fn examples_are_clean() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut n = 0;
    for f in std::fs::read_dir(dir).unwrap().chain(std::fs::read_dir(format!("{dir}/ad")).unwrap()) {
        let path = f.unwrap().path();
        if path.extension().is_none_or(|e| e != "lepka") {
            continue;
        }
        n += 1;
        let src = std::fs::read_to_string(&path).unwrap();
        let s = Scene::parse_in(&src, Scene::shelf_in(path.parent().unwrap())).unwrap_or_else(|d| panic!("{}", d.show("f", &src)));
        let len = s.at(0.0, &HashMap::new()).unwrap().length;
        for k in 0..20 {
            s.at(len * k as f64 / 20.0, &HashMap::new()).unwrap_or_else(|d| panic!("{}", d.show("f", &src)));
        }
        let notes = remarks_of(&s);
        assert!(notes.is_empty(), "{}:\n{}", path.display(), notes.join("\n"));
    }
    assert!(n >= 3);
}

/// The guide's first scene is the blank that `lepka new` hands out: nobody learns a style from it.
#[test]
fn guide_shows_the_starter() {
    let starter = include_str!("../../../examples/starter.lepka").replace('\r', "");
    let guide = include_str!("../../../docs/LANGUAGE.md").replace('\r', "");
    let scene = starter[starter.find("camera(").unwrap()..].trim().replace("\"Грудь\"", "\"Chest\"");
    assert!(guide.contains(&scene), "docs/LANGUAGE.md does not show examples/starter.lepka any more");
}

/// What swims in a pool is carried by the waves as one piece and comes back.
#[test]
fn pieces_swim() {
    let there = |t: f64| {
        let w = world(&format!("pool(100, {t}) at (10, 20, 0) {{ card(20, 20) at (30, 40, 0) }}"));
        let kids = match &w.items[w.roots[0] as usize].what {
            lepka_core::world::What::Group(k) => k.clone(),
            _ => panic!("a pool with a block is a group"),
        };
        assert_eq!(kids.len(), 2);
        w.to_world(kids[1])
    };
    let rest = there(-1.0);
    assert!(Vec3::from(rest.translation).distance(Vec3::new(40.0, 60.0, 0.0)) < 1e-3);
    let moved = (1..8).map(|k| there(k as f64 * 0.12)).map(|m| {
        // no piece is torn: right and up stay at right angles and equally long
        let (x, y) = (m.matrix3.x_axis, m.matrix3.y_axis);
        assert!(x.dot(y).abs() < 1e-4 && (x.length() - y.length()).abs() < 1e-4);
        Vec3::from(m.translation).distance(Vec3::new(40.0, 60.0, 0.0))
    });
    let far = moved.fold(0.0, f32::max);
    assert!(far > 2.0 && far < 60.0, "carried by {far}");
    assert!(Vec3::from(there(1.749).translation).distance(rest.translation.into()) < 1.0);
}

/// The hint names every sign there is.
#[test]
fn signs_are_listed() {
    let w = world("word(\"25 м²; 3 м³… • @супдня · 990 ₸ № 5 – 10°\", 1)");
    assert!(w.items.len() > 40);
    let d = at("word(\"a^b\", 1)", 0.0).unwrap_err();
    let hint = format!("{:?}", d.help);
    for c in "₽№«»−×°…;•²₸@".chars() {
        assert!(hint.contains(c), "no {c} in {hint}");
    }
}
