//! A second pair of eyes for the agent: a sheet of pictures from every side,
//! and the same thing in words, with what is most likely wrong and on which line.

use crate::ast::{Op, Stmt};
use crate::diag::{Diag, Res, Span, line_col};
use crate::field::{Body, Bounds, Field, Prim};
use crate::render::{GROUND, NOTHING, Picture, SIDES, Stage, cells_for};
use crate::{Scene, tr};
use crate::world::{Camera, FlatKind, What, World};
use glam::{Affine3A, Vec3};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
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
    // without `-0.00`
    let v = (v * 100.0).round() / 100.0 + 0.0;
    format!("({:.2}, {:.2}, {:.2})", v.x, v.y, v.z)
}

/// The item with this name. Of several, the one best seen by the scene's camera.
pub fn find(stage: &Stage, name: &str) -> Option<u32> {
    let w = &stage.world;
    let all: Vec<u32> = (0..w.items.len() as u32).filter(|&i| w.items[i as usize].label.as_deref() == Some(name) && !is_half(w, i)).collect();
    if all.len() < 2 {
        return all.first().copied();
    }
    let p = stage.draft(&stage.camera(16.0 / 9.0), 320, 180, 1);
    let dots = |i: u32| p.ids.iter().filter(|&&id| id != NOTHING && id != GROUND && w.path(id).contains(&i)).count();
    all.into_iter().rev().max_by_key(|&i| dots(i))
}

/// A camera close to one item, from a side where other things do not hide it.
pub fn close_up(stage: &Stage, item: u32, aspect: f32) -> Camera {
    let part = Stage::with(stage.world.clone(), Field::of(&stage.world, &[item], None), 16);
    let sides = [Vec3::new(0.35, 0.2, 1.0), Vec3::new(-0.6, 0.25, 1.0), Vec3::new(0.0, 0.7, 1.0), Vec3::X, -Vec3::X, -Vec3::Z];
    let seen = |cam: &Camera| {
        // paint has no body of its own: count the surface it covers
        let (all, own) = (stage.draft(cam, 96, 72, 1), part.draft(cam, 96, 72, 1));
        let lens = crate::render::Lens::new(cam, 96, 72);
        let (mut open, mut total) = (0, 0);
        for (i, _) in own.ids.iter().enumerate().filter(|(_, id)| **id != NOTHING && **id != GROUND) {
            total += 1;
            let d = lens.ray((i % 96) as f32 + 0.5, (i / 96) as f32 + 0.5);
            let near = |s: &Stage| s.body.trace(cam.from, d, 0.0, f32::MAX, lens.cone).map_or(f32::MAX, |h| h.t);
            let depth = near(&part);
            open += u32::from(all.ids[i] != GROUND && near(stage) > depth - part.size * 0.5);
        }
        open as f32 / total.max(1) as f32
    };
    let mut best = (part.fit(sides[0], aspect), -1.0);
    for s in sides {
        let cam = part.fit(s, aspect);
        let k = seen(&cam);
        if k > best.1 + 0.1 {
            best = (cam, k);
        }
        if k > 0.8 {
            break;
        }
    }
    best.0
}

/// The box around an item: its surface and its flat things.
fn room(w: &World, places: &[Affine3A], i: u32) -> Option<Bounds> {
    let mut all = extent(Field::of(w, &[i], None));
    let mut next = vec![i];
    while let Some(i) = next.pop() {
        match &w.items[i as usize].what {
            What::Group(kids) => next.extend(kids),
            What::Flat(f) => {
                // a pool is as large as its vessel, what flies out of it does not count
                let half = f.half.extend(0.0) / if f.kind == FlatKind::Pool { crate::sheet::POOL_REACH } else { 1.0 };
                let b = Bounds { min: -half, max: half }.moved(&places[i as usize]);
                all = Some(all.map_or(b, |a| a.join(b)));
            }
            What::Prim(_) => {}
        }
    }
    all
}

/// Does anything change with time?
pub fn moves(scene: &Scene, knobs: &HashMap<String, f64>) -> Res<bool> {
    let first = crate::eval::eval(scene, 0.0, knobs)?;
    let a = Field::new(&first);
    let flat = |w: &World| {
        let cam = w.camera.unwrap_or(Camera { from: Vec3::Z * 10.0, look: Vec3::ZERO, lens: 45.0 });
        bytemuck::cast_slice::<_, u8>(&crate::sheet::sheets(w, &cam, 256, 256)).to_vec()
    };
    for k in [0.137, 0.41, 0.73] {
        let w = crate::eval::eval(scene, first.length * k, knobs)?;
        let b = Field::new(&w);
        let same = a.code == b.code
            && a.prims.iter().zip(&b.prims).all(|(x, y)| x.inv == y.inv && x.p == y.p)
            && a.mats.len() == b.mats.len()
            && a.mats.iter().zip(&b.mats).all(|(x, y)| x.color == y.color && x.glow == y.glow)
            && flat(&first) == flat(&w);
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

/// The box the surface really fills. `Field::bounds` may be a little larger.
fn extent(f: Field) -> Option<Bounds> {
    f.bounds?;
    let body = Body::new(f, 32);
    let (mut fine, mut rough) = (Bounds::NONE, Bounds::NONE);
    for p in crate::mesh::mesh(&body, 1).points {
        fine = fine.join(Bounds { min: p, max: p });
    }
    let g = &body.grid;
    for i in (0..g.n * g.n * g.n).filter(|&i| g.cells[i as usize].empty == 0) {
        let c = g.center([i % g.n, i / g.n % g.n, i / g.n / g.n]);
        rough = rough.join(Bounds { min: c, max: c });
    }
    if rough.is_none() {
        return None;
    }
    // things thinner than a cell slip through the mesh: there the cells know better
    let far = |a: f32, b: f32| (a - b).abs() > 1.2 * g.cell;
    let pick = |fine: Vec3, rough: Vec3| Vec3::from_array(std::array::from_fn(|k| if far(fine[k], rough[k]) { rough[k] } else { fine[k] }));
    Some(Bounds { min: pick(fine.min, rough.min), max: pick(fine.max, rough.max) })
}

pub fn report(scene: &Scene, t: f64, knobs: &HashMap<String, f64>) -> Res<Report> {
    let src = &scene.src[..];
    let world = Arc::new(crate::eval::eval(scene, t, knobs)?);
    let stage = Stage::new(world.clone(), 32);
    let mut facts = Vec::new();
    let mut notes = Vec::new();
    let moving = moves(scene, knobs)?;

    let flat = world.items.iter().filter(|i| matches!(i.what, What::Flat(_))).count();
    if stage.body.field.code.is_empty() && flat == 0 {
        facts.push(tr!("В сцене нет ни одной фигуры.", "There are no shapes in the scene."));
        return Ok(Report { facts, notes });
    }
    let places = crate::film::places(&world);
    let b = world.roots.iter().filter_map(|i| room(&world, &places, *i)).reduce(Bounds::join).unwrap_or(stage.bounds);
    let s = b.size();
    facts.push(tr!(
        "Момент {:.2} с. Размер {:.2} x {:.2} x {:.2}, от {} до {}. Фигур: {}.",
        "Time {:.2} s. Size {:.2} x {:.2} x {:.2}, from {} to {}. Shapes: {}.",
        t, s.x, s.y, s.z, xyz(b.min), xyz(b.max), stage.body.field.prims.len()
    ));
    if let Some((w, h)) = world.finish.size {
        facts.push(tr!("Экран {}x{}, плоских вещей: {}.", "The screen is {}x{}, flat things: {}.", w, h, flat));
    } else if flat > 0 {
        facts.push(tr!("Плоских вещей: {}.", "Flat things: {}.", flat));
    }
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

    let (w, h) = world.finish.size.map_or((480, 270), |(w, h)| {
        let k = 480.0 / w.max(h) as f32;
        ((w as f32 * k).ceil() as u32, (h as f32 * k).ceil() as u32)
    });
    let own = stage.draft(&stage.camera(w as f32 / h as f32), w, h, 1);
    let mut share = vec![0u32; world.items.len()];
    for &id in own.ids.iter().filter(|&&i| i != NOTHING && i != GROUND) {
        for i in world.path(id) {
            share[i as usize] += 1;
        }
    }
    // copies made by a loop stand in one line
    let mut named: Vec<(u32, u32, u32)> = Vec::new();
    for i in 0..world.items.len() as u32 {
        let it = &world.items[i as usize];
        if it.label.is_none() || is_half(&world, i) {
            continue;
        }
        match named.iter_mut().find(|n| world.items[n.0 as usize].span == it.span) {
            Some(n) => (n.1, n.2) = (n.1 + 1, n.2 + share[i as usize]),
            None => named.push((i, 1, share[i as usize])),
        }
    }
    if !named.is_empty() {
        facts.push(tr!("Части (строка, центр, размер, доля кадра):", "Parts (line, centre, size, share of the camera's picture):"));
        for &(i, copies, dots) in named.iter().take(80) {
            let it = &world.items[i as usize];
            let line = line_col(src, it.span.start as usize).0;
            let Some(b) = room(&world, &places, i) else { continue };
            let s = b.size();
            let name = if copies > 1 { format!("{} x{copies}", world.name(i)) } else { world.name(i) };
            let kind = match it.op {
                Op::Add => "",
                Op::Cut => " cut",
                Op::Keep => " keep",
                Op::Paint => " paint",
            };
            let seen = if it.op != Op::Add {
                String::new()
            } else if dots == 0 && Field::of(&world, &[i], None).code.is_empty() {
                // smoke and light are never counted
                tr!("прозрачное или не в кадре", "see-through or not in the picture")
            } else if dots == 0 {
                tr!("не в кадре", "not in the picture")
            } else {
                format!("{:.1}%", dots as f32 * 100.0 / own.ids.len() as f32)
            };
            facts.push(format!("  {:<18} {line:>4}  {}  {:.2} x {:.2} x {:.2}  {seen}{kind}", name, xyz(b.center()), s.x, s.y, s.z));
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

    // copies made by a loop are one statement: it is enough that one of them is seen
    let shown: HashSet<Span> = (0..world.items.len()).filter(|&i| seen[i] != [0; 6]).map(|i| world.items[i].span).collect();
    let mut checked: HashSet<(Span, u8)> = HashSet::new();
    for (i, it) in world.items.iter().enumerate() {
        let i = i as u32;
        if let What::Group(kids) = &it.what
            && let Some(&k) = kids.first()
        {
            nothing_to_cut(&world, k, &mut notes, &mut tell);
        }
        if it.inner || is_half(&world, i) {
            continue;
        }
        let own = Field::of(&world, &[i], None);
        let Some(b) = own.bounds else { continue };
        let most = it.twist.abs().max(it.bend.abs());
        if most > 0.0 {
            // both are for one unit of height, which is little on a screen of dots
            let tall = b.size().max_element() / places[i as usize].matrix3.y_axis.length().max(1e-9);
            if most * tall > 1440.0 {
                let word = if it.twist.abs() >= it.bend.abs() { "twist" } else { "bend" };
                tell(
                    &mut notes,
                    it.span,
                    tr!("`{}` закручивает эту фигуру примерно на {:.0} оборотов", "`{}` turns this shape around about {:.0} times", word, most * tall / 360.0),
                    tr!("число это градусы на одну единицу высоты, а высота здесь {:.0}: попробуй {:.2}", "the number is degrees for one unit of height, and it is {:.0} tall: try {:.2}", tall, 40.0 / tall),
                );
                continue;
            }
        }
        let leaf = match &it.what {
            What::Prim(_) => true,
            What::Flat(_) => continue,
            What::Group(k) => k.iter().all(|k| world.items[*k as usize].inner || is_half(&world, *k)),
        };
        let small = b.size().max_element() < stage.size / 100.0;
        if matches!(it.op, Op::Cut | Op::Paint) && notes.len() < 20 {
            if checked.insert((it.span, 0)) {
                in_vain(&world, i, own, &mut notes, &mut tell);
            }
        } else if leaf && !small && it.op == Op::Add && !shown.contains(&it.span) && notes.len() < 20 {
            if checked.insert((it.span, 1)) {
                hidden(&world, &stage, i, own, &mut notes, &mut tell);
            }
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
            let own = Field::of(&world, &[i], None);
            if own.bounds.is_none_or(|b| b.min.y >= g.y) {
                continue;
            }
            let Some(b) = extent(own) else { continue };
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
            && let Some(span) = setting(&scene.stmts, "camera")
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
        seam(scene, knobs, &world, &mut notes, &mut tell)?;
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

/// `cut` and `paint` only reach what stands above them in their own block.
fn in_vain(w: &World, i: u32, own: Field, notes: &mut Vec<Diag>, tell: Tell) {
    let it = &w.items[i as usize];
    let around = match it.parent {
        Some(p) => match &w.items[p as usize].what {
            What::Group(k) => k,
            What::Prim(_) | What::Flat(_) => return,
        },
        None => &w.roots,
    };
    let before: Vec<u32> = around.iter().copied().take_while(|&k| k != i).filter(|&k| w.items[k as usize].op == Op::Add).collect();
    if before.is_empty() {
        return; // told already: nothing to cut
    }
    let body = Body::new(own, 8);
    let rest = Body::new(Field::of(w, &before, None), 16);
    let mut pts = skin(&body, 160);
    if pts.is_empty() {
        return;
    }
    pts.push(body.field.bounds.unwrap().center());
    let d: Vec<f32> = pts.iter().map(|p| rest.dist(*p)).collect();
    let (near, far) = (d.iter().copied().fold(f32::MAX, f32::min), d.iter().copied().fold(f32::MIN, f32::max));
    let name = w.name(i);
    if near > it.soft.max(1e-4) {
        tell(
            notes,
            it.span,
            tr!("`{}` ничего не задевает: до фигур выше в этом блоке {:.2}", "`{}` touches nothing: the shapes above it in this block are {:.2} away", name, near),
            tr!("cut и paint действуют только на то, что стоит выше в том же блоке {{ }}", "cut and paint only work on what is above them in the same {{ }} block"),
        );
    } else if it.op == Op::Paint && far < -it.soft * 0.5 {
        tell(
            notes,
            it.span,
            tr!("`{}` целиком внутри, до поверхности краска не доходит", "`{}` is all inside and its paint never reaches the surface", name),
            tr!("сдвинь или увеличь: до поверхности {:.2}", "move it or make it larger: the surface is {:.2} away", -far),
        );
    }
}

fn hidden(w: &World, stage: &Stage, i: u32, own: Field, notes: &mut Vec<Diag>, tell: Tell) {
    let it = &w.items[i as usize];
    let body = Body::new(own, 8);
    let rest = Body::new(without(w, i), 16);
    let pts = skin(&body, 200);
    let Some((p, d)) = pts.iter().map(|p| (*p, rest.dist(*p))).max_by(|a, b| a.1.total_cmp(&b.1)) else { return };
    if d < stage.size * 0.002 {
        let q = body.field.bounds.unwrap().center();
        let out = (p - q).normalize_or(Vec3::Z);
        let inside = rest.surf(p).item;
        tell(
            notes,
            it.span,
            tr!("`{}` не видно: оно целиком внутри `{}`", "`{}` cannot be seen: it is all inside `{}`", w.name(i), w.name(w.written(inside))),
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
fn seam(scene: &Scene, knobs: &HashMap<String, f64>, w: &World, notes: &mut Vec<Diag>, tell: Tell) -> Res<()> {
    let len = w.length;
    let a = crate::eval::eval(scene, 0.0, knobs)?;
    let b = crate::eval::eval(scene, len, knobs)?;
    let (fa, fb) = (Field::new(&a), Field::new(&b));
    let help = tr!(
        "ролик повторяется каждые {} с: при loop = 0 и loop = 1 должно получаться одно и то же, то есть целое число кругов",
        "the clip repeats every {} s: loop = 0 and loop = 1 must give the same value, that is, a whole number of cycles",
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
    // the worst jump of each statement
    let mut jumps: Vec<(Span, String, f32)> = Vec::new();
    let mut faded: Vec<(Span, String, f32)> = Vec::new();
    for (p, q) in fa.prims.iter().zip(&fb.prims) {
        let i = a.written(p.item);
        let it = &a.items[i as usize];
        let color = |f: &Field, p: &Prim| Vec3::from(f.mats[p.mat as usize].color) * (1.0 + f.mats[p.mat as usize].glow);
        for (list, by) in [
            (&mut jumps, middle(p).distance(middle(q)) / size),
            (&mut faded, (color(&fa, p) - color(&fb, q)).abs().max_element()),
        ] {
            if by > 0.02 {
                match list.iter_mut().find(|j| j.0 == it.span) {
                    Some(j) => j.2 = j.2.max(by),
                    None => list.push((it.span, a.name(i), by)),
                }
            }
        }
    }
    for list in [&mut jumps, &mut faded] {
        list.sort_by(|a, b| b.2.total_cmp(&a.2));
    }
    for (span, name, by) in jumps.iter().take(4) {
        tell(notes, *span, tr!("на стыке ролика `{}` прыгает на {:.2}", "`{}` jumps by {:.2} where the clip repeats", name, by * size), help.clone());
    }
    for (span, name, _) in faded.iter().take(4) {
        tell(notes, *span, tr!("на стыке ролика `{}` резко меняет цвет", "`{}` changes its colour at once where the clip repeats", name), help.clone());
    }
    Ok(())
}

/// The sheet: the scene's own view, five sides, and a strip of moments when it
/// moves. With `only`, the sides show that item alone, without the things around it.
pub fn sheet(scene: &Scene, t: f64, knobs: &HashMap<String, f64>, only: Option<u32>) -> Res<Picture> {
    let world = Arc::new(crate::eval::eval(scene, t, knobs)?);
    let stage = Stage::new(world.clone(), cells_for(&world, false));
    let part = only.map(|i| Stage::with(world.clone(), Field::of(&world, &[i], None), 64));
    let moving = moves(scene, knobs)?;
    if let Some(size) = world.finish.size {
        return screens(scene, t, knobs, size, moving);
    }
    const W: u32 = 480;
    const H: u32 = 360;
    const G: u32 = 4;
    let (sw, sh) = (W / 2 - G / 2, 135);
    let rows = 2 * (H + G) + if moving { sh } else { 0 };
    let mut out = Picture::blank(3 * W + 2 * G, rows - if moving { 0 } else { G }, [40, 40, 44]);
    let aspect = W as f32 / H as f32;
    let mut views = vec![(tr!("камера", "camera"), stage.camera(aspect))];
    for (name, from) in SIDES.iter() {
        if views.len() < 6 && !(world.camera.is_none() && *name == "corner") {
            views.push((side_name(name), part.as_ref().unwrap_or(&stage).fit(*from, aspect)));
        }
    }
    for (k, (name, cam)) in views.iter().enumerate() {
        let from = if k == 0 { &stage } else { part.as_ref().unwrap_or(&stage) };
        let mut p = from.draft(cam, W, H, 2);
        p.label(10.0, 10.0, 15.0, name);
        out.put(k as u32 % 3 * (W + G), k as u32 / 3 * (H + G), &p);
    }
    if moving {
        let frames: Vec<Res<Picture>> = (0..6)
            .into_par_iter()
            .map(|k| {
                let at = world.length * k as f64 / 6.0;
                let w = crate::eval::eval(scene, at, knobs)?;
                let cells = cells_for(&w, true);
                let st = Stage::new(w, cells);
                // one camera for all, or the motion could not be judged
                let mut p = st.draft(&stage.world.camera.map_or(stage.camera(aspect), |_| st.camera(aspect)), sw, sh, 2);
                p.label(6.0, 6.0, 11.0, &tr!("{:.2} с", "{:.2} s", at));
                Ok(p)
            })
            .collect();
        for (k, p) in frames.into_iter().enumerate() {
            out.put(k as u32 * (sw + G), 2 * (H + G), &p?);
        }
    }
    Ok(out)
}

/// A flat ad has no sides to look at: show moments of it.
fn screens(scene: &Scene, t: f64, knobs: &HashMap<String, f64>, (w, h): (u32, u32), moving: bool) -> Res<Picture> {
    const WIDE: u32 = 1640;
    const G: u32 = 4;
    let shape = w as f32 / h as f32;
    let cols = match shape {
        _ if !moving => 1,
        x if x < 0.6 => 8,
        x if x < 1.5 => 4,
        _ => 2,
    };
    let sw = if moving { WIDE / cols - G } else { w.min(WIDE) };
    let sh = ((sw as f32 / shape) as u32).max(1);
    let n = if moving { 8 } else { 1 };
    let mut out = Picture::blank(cols * (sw + G) - G, n / cols * (sh + G) - G, [40, 40, 44]);
    let frames: Vec<Res<Picture>> = (0..n)
        .into_par_iter()
        .map(|k| {
            let length = crate::eval::eval(scene, t, knobs)?.length;
            let at = (t + length * k as f64 / n as f64) % length;
            let w = crate::eval::eval(scene, at, knobs)?;
            let cells = cells_for(&w, true);
            let st = Stage::new(w, cells);
            let mut p = st.draft(&st.camera(shape), sw, sh, 2);
            p.label(6.0, 6.0, 11.0, &tr!("{:.2} с", "{:.2} s", at));
            Ok(p)
        })
        .collect();
    for (k, p) in frames.into_iter().enumerate() {
        out.put(k as u32 % cols * (sw + G), k as u32 / cols * (sh + G), &p?);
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
