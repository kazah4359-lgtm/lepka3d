//! A second pair of eyes for the agent: a sheet of pictures from every side,
//! and the same thing in words, with what is most likely wrong and on which line.

use crate::ast::{Op, Stmt};
use crate::diag::{Diag, Res, Span, line_col};
use crate::field::{Body, Bounds, Field, Prim};
use crate::render::{GROUND, NOTHING, Picture, SIDES, Stage};
use crate::tr;
use crate::world::{What, World};
use glam::Vec3;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

pub struct Report {
    /// What is in the scene, line by line.
    pub facts: Vec<String>,
    /// What looks like a mistake.
    pub notes: Vec<Diag>,
}

impl Report {
    pub fn text(&self, file: &str, src: &str) -> String {
        let mut s = self.facts.join("\n");
        s.push('\n');
        if self.notes.is_empty() {
            s += &tr!("Замечаний нет.", "Nothing looks wrong.");
            s.push('\n');
        } else {
            s += &tr!("\nЗамечания ({}):\n", "\nWorth checking ({}):\n", self.notes.len());
            for n in &self.notes {
                s += &n.show(file, src);
            }
        }
        s
    }
}

fn xyz(v: Vec3) -> String {
    format!("({:.2}, {:.2}, {:.2})", v.x, v.y, v.z)
}

/// Does anything change with time?
pub fn moves(stmts: &[Stmt], knobs: &HashMap<String, f64>) -> Res<bool> {
    let first = crate::eval::eval(stmts, 0.0, knobs)?;
    let a = Field::new(&first);
    for k in [0.137, 0.41, 0.73] {
        let w = crate::eval::eval(stmts, first.length * k, knobs)?;
        let b = Field::new(&w);
        let same = a.code == b.code
            && a.prims.iter().zip(&b.prims).all(|(x, y)| x.inv == y.inv && x.p == y.p)
            && a.mats.len() == b.mats.len()
            && a.mats.iter().zip(&b.mats).all(|(x, y)| x.color == y.color && x.glow == y.glow);
        let camera = match (first.camera, w.camera) {
            (Some(a), Some(b)) => a.from == b.from && a.look == b.look,
            _ => true,
        };
        if !same || !camera || a.outline != b.outline {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn report(stmts: &[Stmt], src: &str, t: f64, knobs: &HashMap<String, f64>) -> Res<Report> {
    let world = Arc::new(crate::eval::eval(stmts, t, knobs)?);
    let stage = Stage::new(world.clone(), 32);
    let mut facts = Vec::new();
    let mut notes = Vec::new();
    let moving = moves(stmts, knobs)?;

    if stage.body.field.code.is_empty() {
        facts.push(tr!("В сцене нет ни одной фигуры.", "There are no shapes in the scene."));
        return Ok(Report { facts, notes });
    }
    let b = stage.bounds;
    let s = b.size();
    facts.push(tr!(
        "Момент {:.2} с. Размер {:.2} x {:.2} x {:.2}, от {} до {}. Фигур: {}.",
        "Time {:.2} s. Size {:.2} x {:.2} x {:.2}, from {} to {}. Shapes: {}.",
        t, s.x, s.y, s.z, xyz(b.min), xyz(b.max), stage.body.field.prims.len()
    ));
    facts.push(if moving {
        tr!("Есть движение, ролик {:.2} с.", "It moves; the clip is {:.2} s long.", world.length)
    } else {
        tr!("Движения нет.", "Nothing moves.")
    });

    // who is seen from where
    let views: Vec<Picture> = SIDES
        .iter()
        .map(|(_, from)| stage.draft(&stage.fit(*from, 1.0), 256, 256, 1))
        .collect();
    let mut seen = vec![[0u32; 6]; world.items.len()];
    for (k, v) in views.iter().enumerate() {
        for &id in v.ids.iter().filter(|&&i| i != NOTHING && i != GROUND) {
            for i in world.path(id) {
                seen[i as usize][k] += 1;
            }
        }
    }

    let named: Vec<u32> = (0..world.items.len() as u32)
        .filter(|&i| world.items[i as usize].label.is_some() && !is_half(&world, i))
        .collect();
    if !named.is_empty() {
        facts.push(tr!("Части (строка, центр, размер, доля вида спереди):", "Parts (line, centre, size, share of the front view):"));
        for &i in named.iter().take(80) {
            let it = &world.items[i as usize];
            let line = line_col(src, it.span.start as usize).0;
            let Some(b) = Field::of(&world, &[i], None).bounds else { continue };
            let s = b.size();
            let front = seen[i as usize][0] as f32 / 65536.0 * 100.0;
            facts.push(format!(
                "  {:<16} {line:>4}  {}  {:.2} x {:.2} x {:.2}  {front:.0}%",
                world.name(i), xyz(b.center()), s.x, s.y, s.z
            ));
        }
        if named.len() > 80 {
            facts.push(tr!("  и ещё {}", "  and {} more", named.len() - 80));
        }
    }

    // each statement is reported once, however many copies a loop made
    let mut told: HashMap<Span, ()> = HashMap::new();
    let mut tell = |notes: &mut Vec<Diag>, span: Span, msg: String, help: String| {
        if told.insert(span, ()).is_none() && notes.len() < 20 {
            notes.push(Diag { span: first_line(src, span), msg, help: Some(help) });
        }
    };

    if let Some(i) = stage.body.field.too_deep {
        tell(
            &mut notes,
            world.items[i as usize].span,
            tr!("группы вложены слишком глубоко, часть фигур пропала", "groups are nested too deeply, some shapes are missing"),
            tr!("не глубже {} уровней", "at most {} levels", crate::field::STACK - 1),
        );
    }

    for (i, it) in world.items.iter().enumerate() {
        let i = i as u32;
        if let What::Group(kids) = &it.what {
            if let Some(&k) = kids.first() {
                nothing_to_cut(&world, k, &mut notes, &mut tell);
            }
        }
        if it.inner || is_half(&world, i) {
            continue;
        }
        let own = Field::of(&world, &[i], None);
        let Some(b) = own.bounds else { continue };
        let leaf = match &it.what {
            What::Prim(_) => true,
            What::Group(k) => k.iter().all(|k| world.items[*k as usize].inner || is_half(&world, *k)),
        };
        let small = b.size().max_element() < stage.size / 100.0;
        if leaf && !small && matches!(it.op, Op::Add | Op::Paint) && seen[i as usize] == [0; 6] && notes.len() < 20 {
            hidden(&world, &stage, i, own, &mut notes, &mut tell);
        } else if it.lump && it.op == Op::Add && notes.len() < 20 {
            loose(&world, &stage, i, own, &mut notes, &mut tell);
        }
    }
    if let Some(&k) = world.roots.first() {
        nothing_to_cut(&world, k, &mut notes, &mut tell);
    }

    if let Some(g) = world.ground {
        for &i in &world.roots {
            let it = &world.items[i as usize];
            let Some(b) = Field::of(&world, &[i], None).bounds else { continue };
            let under = g.y - b.min.y;
            if it.op == Op::Add && under > stage.size * 0.02 && under > b.size().y * 0.04 {
                tell(
                    &mut notes,
                    it.span,
                    tr!("`{}` уходит под пол на {:.2}", "`{}` goes {:.2} below the ground", world.name(i), under),
                    tr!("подними на {:.2} или убери пол: ground(off)", "raise it by {:.2} or remove the ground: ground(off)", under),
                );
            }
        }
    }

    if let Some(cam) = world.camera {
        let p = stage.draft(&cam, 160, 90, 1);
        let share = p.ids.iter().filter(|&&i| i != NOTHING && i != GROUND).count() as f32 / p.ids.len() as f32;
        if share < 0.01
            && let Some(span) = setting(stmts, "camera")
        {
            tell(
                &mut notes,
                span,
                tr!("камера почти ничего не видит", "the camera sees almost nothing"),
                tr!("середина сцены {}, размер {:.1}", "the middle of the scene is {}, its size is {:.1}", xyz(b.center()), stage.size),
            );
        }
    }

    if moving {
        seam(stmts, knobs, &world, &mut notes, &mut tell)?;
    }
    notes.sort_by_key(|n| n.span.start);
    Ok(Report { facts, notes })
}

type Tell<'a> = &'a mut dyn FnMut(&mut Vec<Diag>, Span, String, String);

/// One of the two halves that `mirror` makes: the pair speaks for both.
fn is_half(w: &World, i: u32) -> bool {
    let it = &w.items[i as usize];
    it.parent.is_some_and(|p| w.items[p as usize].span == it.span)
}

/// Point at the line, not at a whole block.
fn first_line(src: &str, s: Span) -> Span {
    let text = src.get(s.range()).unwrap_or("");
    let len = text.find(['\n', '{']).unwrap_or(text.len());
    Span::new(s.start as usize, s.start as usize + text[..len].trim_end().len().max(1))
}

fn setting(stmts: &[Stmt], name: &str) -> Option<Span> {
    stmts.iter().rev().find_map(|s| match s {
        Stmt::Setting { name: n, span, .. } if n == name => Some(*span),
        _ => None,
    })
}

fn nothing_to_cut(w: &World, k: u32, notes: &mut Vec<Diag>, tell: Tell) {
    let it = &w.items[k as usize];
    if it.op != Op::Add {
        tell(
            notes,
            it.span,
            tr!("до этой фигуры в блоке ничего нет, поэтому она не действует", "there is nothing before this shape in its block, so it does nothing"),
            tr!("cut, keep и paint меняют то, что стоит выше в том же блоке", "cut, keep and paint change what is above them in the same block"),
        );
    }
}

/// Points on the surface of a body, shot from all around.
fn skin(b: &Body, n: u32) -> Vec<Vec3> {
    let Some(q) = b.field.bounds else { return Vec::new() };
    let (c, r) = (q.center(), q.size().length() * 0.5 + 1e-4);
    (0..n)
        .filter_map(|i| {
            // evenly spread directions
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let a = i as f32 * 2.399_963;
            let s = (1.0 - y * y).sqrt();
            let d = Vec3::new(s * a.cos(), y, s * a.sin());
            // long thin things are missed by rays through the centre
            let shift = q.size() * 0.35 * Vec3::new((i % 3) as f32 - 1.0, (i / 3 % 3) as f32 - 1.0, (i / 9 % 3) as f32 - 1.0);
            b.trace(c + shift + d * r * 2.0, -d, 0.0, 4.0 * r, 1e-3).map(|h| h.p)
        })
        .collect()
}

/// Everything except item `i` and what is inside it.
fn without(w: &World, i: u32) -> Field {
    Field::of(w, &w.roots, Some(&|k| k != i))
}

fn hidden(w: &World, stage: &Stage, i: u32, own: Field, notes: &mut Vec<Diag>, tell: Tell) {
    let it = &w.items[i as usize];
    let body = Body::new(own, 8);
    let rest = Body::new(without(w, i), 16);
    let pts = skin(&body, 200);
    let Some((p, d)) = pts.iter().map(|p| (*p, rest.dist(*p))).max_by(|a, b| a.1.total_cmp(&b.1)) else { return };
    let name = w.name(i);
    if it.op == Op::Paint {
        // paint works on the surface: does it reach one?
        if pts.iter().all(|p| rest.dist(*p) < 0.0) {
            tell(
                notes,
                it.span,
                tr!("`{}` целиком внутри, до поверхности краска не доходит", "`{}` is all inside and its paint never reaches the surface", name),
                tr!("сдвинь или увеличь: до поверхности {:.2}", "move it or make it larger: the surface is {:.2} away", -d),
            );
        } else if pts.iter().all(|p| rest.dist(*p) > 0.0) {
            tell(
                notes,
                it.span,
                tr!("`{}` не касается поверхности, краски не видно", "`{}` does not touch the surface, so nothing is painted", name),
                tr!("до поверхности {:.2}", "the surface is {:.2} away", pts.iter().map(|p| rest.dist(*p)).fold(f32::MAX, f32::min)),
            );
        }
        return;
    }
    if d < stage.size * 0.002 {
        let q = body.field.bounds.unwrap().center();
        let out = (p - q).normalize_or(Vec3::Z);
        let inside = rest.surf(p).item;
        tell(
            notes,
            it.span,
            tr!("`{}` не видно: оно целиком внутри `{}`", "`{}` cannot be seen: it is all inside `{}`", name, w.name(w.written(inside))),
            tr!("ближе всего наружу: сдвинуть примерно на {}", "the shortest way out: move it by about {}", xyz(out * (-d + b_radius(&body) * 0.5))),
        );
    }
}

fn b_radius(b: &Body) -> f32 {
    b.field.bounds.map_or(0.0, |b: Bounds| b.size().min_element() * 0.5)
}

/// Parts of `clay` should be one lump.
fn loose(w: &World, stage: &Stage, i: u32, own: Field, notes: &mut Vec<Diag>, tell: Tell) {
    let it = &w.items[i as usize];
    let Some(p) = it.parent else { return };
    let What::Group(kids) = &w.items[p as usize].what else { return };
    let others: Vec<u32> = kids.iter().copied().filter(|&k| k != i && w.items[k as usize].op == Op::Add).collect();
    if others.is_empty() {
        return;
    }
    let rest = Field::of(w, &others, None);
    // quick answer for most parts: their boxes, then their surfaces, meet
    let body = Body::new(own, 8);
    let rest = Body::new(rest, 16);
    let allow = (it.soft * 0.5).max(stage.size * 0.004);
    let mut gap = f32::MAX;
    let mut near = Vec3::ZERO;
    for mut q in skin(&body, 48) {
        for _ in 0..6 {
            let d = rest.dist(q);
            if d < gap {
                (gap, near) = (d, q);
            }
            if gap <= allow {
                return;
            }
            // to the nearest point of the others and back
            q -= rest.normal(q, 1e-3 * stage.size) * d;
            q -= body.normal(q, 1e-3 * stage.size) * body.dist(q);
        }
    }
    if gap > allow && gap < f32::MAX {
        let to = rest.surf(near - rest.normal(near, 1e-3 * stage.size) * gap).item;
        tell(
            notes,
            it.span,
            tr!("`{}` висит отдельно: до остальной глины {:.2}", "`{}` hangs apart: the rest of the clay is {:.2} away", w.name(i), gap),
            tr!("ближе всего `{}`; придвинь или вынеси из clay", "the closest part is `{}`; move it closer or take it out of clay", w.name(w.written(to))),
        );
    }
}

/// Does the last frame lead into the first?
fn seam(stmts: &[Stmt], knobs: &HashMap<String, f64>, w: &World, notes: &mut Vec<Diag>, tell: Tell) -> Res<()> {
    let len = w.length;
    let a = crate::eval::eval(stmts, 0.0, knobs)?;
    let b = crate::eval::eval(stmts, len, knobs)?;
    let (fa, fb) = (Field::new(&a), Field::new(&b));
    let help = tr!(
        "ролик повторяется каждые {} с; движение зациклится, если считать его от loop (0..1): wave(loop * 2)",
        "the clip repeats every {} s; motion closes its loop when it is made from loop (0..1): wave(loop * 2)",
        len
    );
    if fa.prims.len() != fb.prims.len() {
        // things appear and vanish: that is a choice, not a slip
        return Ok(());
    }
    let size = fa.bounds.map_or(1.0, |b| b.size().max_element());
    let middle = |p: &Prim| {
        let m = p.inv.map(glam::Vec4::from);
        // solve inv * x = 0: the own origin in the world
        let a = glam::Mat3::from_cols(m[0].truncate(), m[1].truncate(), m[2].truncate()).transpose();
        a.inverse() * -Vec3::new(m[0].w, m[1].w, m[2].w)
    };
    let worst = fa
        .prims
        .iter()
        .zip(&fb.prims)
        .map(|(p, q)| (middle(p).distance(middle(q)), p.item))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((jump, item)) = worst
        && jump > size * 0.02
    {
        let i = a.written(item);
        tell(
            notes,
            a.items[i as usize].span,
            tr!("на стыке ролика `{}` прыгает на {:.2}", "`{}` jumps by {:.2} where the clip repeats", a.name(i), jump),
            help,
        );
    }
    Ok(())
}

/// The sheet: the scene's own view, five sides, and a strip of moments when it moves.
pub fn sheet(stmts: &[Stmt], t: f64, knobs: &HashMap<String, f64>) -> Res<Picture> {
    let world = Arc::new(crate::eval::eval(stmts, t, knobs)?);
    let stage = Stage::new(world.clone(), 64);
    let moving = moves(stmts, knobs)?;
    const W: u32 = 480;
    const H: u32 = 360;
    const G: u32 = 4;
    let (sw, sh) = (W / 2 - G / 2, 135);
    let rows = 2 * (H + G) + if moving { sh } else { 0 };
    let mut out = Picture::blank(3 * W + 2 * G, rows - if moving { 0 } else { G }, [40, 40, 44]);
    let ink = [30, 30, 34];
    let aspect = W as f32 / H as f32;
    let mut views = vec![(tr!("камера", "camera"), stage.camera(aspect))];
    for (name, from) in SIDES.iter() {
        if views.len() < 6 && !(world.camera.is_none() && *name == "corner") {
            views.push((side_name(name), stage.fit(*from, aspect)));
        }
    }
    for (k, (name, cam)) in views.iter().enumerate() {
        let mut p = stage.draft(cam, W, H, 2);
        p.text(10.0, 10.0, 15.0, name, ink);
        out.put(k as u32 % 3 * (W + G), k as u32 / 3 * (H + G), &p);
    }
    if moving {
        let frames: Vec<Res<Picture>> = (0..6)
            .into_par_iter()
            .map(|k| {
                let at = world.length * k as f64 / 6.0;
                let w = crate::eval::eval(stmts, at, knobs)?;
                let st = Stage::new(w, 32);
                // one camera for all, or the motion could not be judged
                let mut p = st.draft(&stage.world.camera.map_or(stage.camera(aspect), |_| st.camera(aspect)), sw, sh, 2);
                p.text(6.0, 6.0, 11.0, &tr!("{:.2} с", "{:.2} s", at), ink);
                Ok(p)
            })
            .collect();
        for (k, p) in frames.into_iter().enumerate() {
            out.put(k as u32 * (sw + G), 2 * (H + G), &p?);
        }
    }
    Ok(out)
}

fn side_name(n: &str) -> String {
    match n {
        "front" => tr!("спереди", "front"),
        "right" => tr!("справа (+x)", "right (+x)"),
        "back" => tr!("сзади", "back"),
        "left" => tr!("слева (-x)", "left (-x)"),
        "top" => tr!("сверху", "top"),
        _ => tr!("с угла", "corner"),
    }
}
