//! A finished frame: solid shapes, then flat things, then what is done to the
//! whole picture.
//!
//! A frame of a clip is several moments put together, as in a film camera while
//! its shutter is open. The first moment is drawn in full, the others only where
//! that changes something: along edges and where things move. The graphics card
//! does the same (`gpu` in the app has the twins).

use crate::field::Beam;
use crate::render::{GROUND, Lens, Picture, Stage};
use crate::sheet::{self, Sheet};
use crate::shelf::Image;
use crate::world::{Camera, What, World, decode1, linear_to_srgb};
use glam::{Affine3A, UVec2, Vec2, Vec3};
use rayon::prelude::*;
use std::sync::OnceLock;

/// A moment of a scene, ready to be drawn.
#[derive(Clone, Copy)]
pub struct Moment<'a> {
    pub stage: &'a Stage,
    pub cam: Camera,
}

/// One dot while a picture is being made.
#[derive(Clone, Copy, Debug)]
pub struct Dot {
    /// What the screen will show, 0..1 as in a picture file. Flat things are laid
    /// over each other in these numbers, as picture editors do it.
    pub paint: Vec3,
    /// How far the solid surface is, along the way the camera looks.
    pub depth: f32,
    /// Light that spills over the edge of what shines: the halo is made of it.
    pub light: Vec3,
    pub id: u32,
    /// How much shows through a clear thing here; the rest is about what is behind it.
    pub clear: f32,
    /// `paint` without what is behind.
    pub body: Vec3,
    /// How far the next solid surface is, and from how many dots aside flat things
    /// before it are seen.
    pub deep: f32,
    pub off: Vec2,
}

impl Dot {
    pub const EMPTY: Dot = Dot { paint: Vec3::ZERO, depth: DEEP, light: Vec3::ZERO, id: 0, clear: 0.0, body: Vec3::ZERO, deep: DEEP, off: Vec2::ZERO };
}

/// Nothing is that far away.
pub const DEEP: f32 = 1e30;

/// Work is given out in squares of this many dots.
const TILE: u32 = 16;
/// And looked over in squares of this many of those.
const WIDE: u32 = 4;

/// Where inside a dot ray `k` goes: evenly spread for any number of rays.
pub fn jitter(k: u32) -> Vec2 {
    let k = k as f32;
    Vec2::new((0.5 + k * 0.754_877_7).fract(), (0.5 + k * 0.569_840_3).fract())
}

pub fn encode(c: Vec3) -> Vec3 {
    Vec3::new(linear_to_srgb(c.x), linear_to_srgb(c.y), linear_to_srgb(c.z))
}

/// Back to light, from a table: it is asked for every dot of every moment.
pub fn decode(c: Vec3) -> Vec3 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let t = TABLE.get_or_init(|| (0..=4097).map(|i| decode1(i as f32 / 4096.0)).collect());
    let f = |v: f32| {
        let x = v.clamp(0.0, 1.0) * 4096.0;
        let i = x as usize;
        t[i] + (t[i + 1] - t[i]) * (x - i as f32)
    };
    Vec3::new(f(c.x), f(c.y), f(c.z))
}

/// How many moments a frame needs so that `far` dots of movement look smooth.
pub fn moments_for(far: f32) -> u32 {
    if far < 0.75 { 1 } else { ((far / 2.2).ceil() as u32).clamp(4, 16) }
}

/// The farthest anything goes on the screen between two moments, in dots.
pub fn travel(a: &World, ca: &Camera, b: &World, cb: &Camera, w: u32, h: u32) -> f32 {
    let mut far = reach(a, ca, b, cb, w, h).into_iter().fold(0.0, f32::max);
    let s = sheet::travel(&sheet::sheets(a, ca, w, h), &sheet::sheets(b, cb, w, h));
    far = s.into_iter().filter(|v| *v < w.max(h) as f32 * 0.25).fold(far, f32::max);
    let (wa, wb) = (Warp::new(a, ca, w, h), Warp::new(b, cb, w, h));
    far.max(wa.apart(&wb, w, h))
}

/// From where each item is at `now` back to where it was at `then`: three rows for
/// each. Empty when the two moments cannot be compared.
pub fn back(then: &World, now: &World) -> Vec<[f32; 4]> {
    if then.items.len() != now.items.len() {
        return Vec::new();
    }
    let here = places(then);
    places(now)
        .par_iter()
        .zip(&here)
        .with_min_len(256)
        .flat_map_iter(|(a, b)| {
            let m = *b * a.inverse();
            [0, 1, 2].map(|r| [m.matrix3.x_axis[r], m.matrix3.y_axis[r], m.matrix3.z_axis[r], m.translation[r]])
        })
        .collect()
}

/// Boxes around the solid things of moments that have more or fewer of them than
/// the first one: left, top, right, bottom, in dots.
pub fn fresh(moments: &[Moment], w: u32, h: u32) -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    for m in moments.iter().filter(|m| m.stage.world.items.len() != moments[0].stage.world.items.len()) {
        let f = &m.stage.body.field;
        for p in &f.prims {
            let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
            for c in f.corners(p).iter().filter_map(|c| sheet::on_screen(&m.cam, w, h, *c)) {
                (lo, hi) = (lo.min(c.0), hi.max(c.0));
            }
            let (lo, hi) = ((lo - 3.0).max(Vec2::ZERO).as_uvec2(), (hi + 4.0).max(Vec2::ZERO).as_uvec2().min(UVec2::new(w, h)));
            if lo.x < hi.x && lo.y < hi.y {
                out.push([lo.x, lo.y, hi.x, hi.y]);
            }
        }
    }
    out
}

/// How far each solid item goes. Empty when the two moments cannot be compared.
pub fn reach(a: &World, ca: &Camera, b: &World, cb: &Camera, w: u32, h: u32) -> Vec<f32> {
    if a.items.len() != b.items.len() {
        return Vec::new();
    }
    let (pa, pb) = (places(a), places(b));
    (0..a.items.len())
        .into_par_iter()
        .with_min_len(256)
        .map(|i| {
            let (What::Prim(p), What::Prim(q)) = (&a.items[i].what, &b.items[i].what) else { return 0.0 };
            let ends = |d: &crate::world::PrimDef| {
                let r = Vec3::from_slice(&d.p[..3]).max_element();
                let wide = d.outline.iter().fold(r, |r, p| r.max(p[0].abs()).max(p[1].abs()));
                let long = if d.kind == crate::world::PrimKind::Limb { d.p[2] } else { 0.0 };
                [Vec3::ZERO, Vec3::X * wide, Vec3::Y * (wide + long), Vec3::Z * wide, Vec3::NEG_X * wide, Vec3::NEG_Y * wide]
            };
            let mut far = 0.0f32;
            for (x, y) in ends(p).into_iter().zip(ends(q)) {
                let (x, y) = (sheet::on_screen(ca, w, h, pa[i].transform_point3(x)), sheet::on_screen(cb, w, h, pb[i].transform_point3(y)));
                if let (Some(x), Some(y)) = (x, y) {
                    far = far.max(x.0.distance(y.0));
                }
            }
            // what goes across a quarter of the picture at once did not fly there, it jumped
            if far < w.max(h) as f32 * 0.25 { far } else { 0.0 }
        })
        .collect()
}

/// The frame made of `moments`, with at least `rays` rays through every edge.
/// `seed` moves the grain that hides steps in smooth colours.
pub fn frame(moments: &[Moment], w: u32, h: u32, rays: u32, seed: u32) -> Picture {
    let first = &moments[0];
    let n = (moments.len() as u32).max(rays).max(1);
    let size = (w * h) as usize;
    let at = |k: u32| &moments[(k as usize * moments.len()) / n as usize];
    let mut lists: Vec<Vec<Sheet>> = moments.iter().map(|m| sheet::sheets(&m.stage.world, &m.cam, w, h)).collect();
    let fixed = sheet::settle(&mut lists);
    let which = |k: u32| (k as usize * moments.len()) / n as usize;
    let warps: Vec<Warp> = moments.iter().map(|m| Warp::new(&m.stage.world, &m.cam, w, h)).collect();
    let pics: Vec<Vec<&Image>> = moments.iter().map(|m| m.stage.world.pictures.iter().map(|p| &**p).collect()).collect();
    let pic = |k: u32| &pics[(k as usize * moments.len()) / n as usize][..];

    // solid shapes at the first moment
    let base = first.stage.solids(&first.cam, w, h);
    // and everything that goes over them
    let mut whole = base.clone();
    whole.par_chunks_mut((w * TILE) as usize).enumerate().for_each(|(b, part)| {
        sheet::paint(&lists[0], pic(0), part, w, b as u32 * TILE);
    });

    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut busy = Vec::new();
    let mut live = Vec::new();
    if n > 1 {
        let last = &moments[moments.len() - 1];
        let far = if moments.len() > 1 { reach(&first.stage.world, &first.cam, &last.stage.world, &last.cam, w, h) } else { Vec::new() };
        let same = moments.len() == 1;
        busy = edges(&base, w, h, |id| if same { 0.0 } else { far.get(id as usize).copied().unwrap_or(if far.is_empty() { 24.0 } else { 0.0 }) });
        // what is not there yet at the first moment has no edges in it
        for [x0, y0, x1, y1] in fresh(moments, w, h) {
            for y in y0..y1 {
                busy[(y * w + x0) as usize..(y * w + x1) as usize].fill(true);
            }
        }
        live = vec![false; (cols * rows) as usize];
        for (i, _) in busy.iter().enumerate().filter(|(_, b)| **b) {
            live[(i as u32 / w / TILE * cols + i as u32 % w / TILE) as usize] = true;
        }
        if !same {
            moving(&lists, &fixed, &mut live, cols, w, h);
        }
    }
    // for each square of each moment: the sheets that touch it
    let bins: Vec<Vec<Vec<u32>>> = if live.contains(&true) { lists.par_iter().map(|l| bins(l, &live, cols, w, h)).collect() } else { Vec::new() };
    // how many of them are the same at all moments, counted from the farthest
    let calm: Vec<usize> = (0..live.len())
        .into_par_iter()
        .with_min_len(64)
        .map(|t| bins.iter().zip(&fixed).map(|(b, f)| b[t].iter().take_while(|i| f[**i as usize]).count()).min().unwrap_or(0))
        .collect();
    // from where an item is at moment `k` back to where it was at the first one
    let back: Vec<Vec<Affine3A>> = if moments.len() > 1 && n > 1 {
        let here = places(&first.stage.world);
        moments
            .iter()
            .map(|m| if m.stage.world.items.len() == here.len() { places(&m.stage.world).par_iter().zip(&here).with_min_len(256).map(|(a, b)| *b * a.inverse()).collect() } else { Vec::new() })
            .collect()
    } else {
        Vec::new()
    };
    let eye = first.stage.lens(&first.cam, w, h);
    // the light on a thing hardly changes while the shutter is open: take it from
    // the first moment, and only look for what is seen where
    let solid = |k: u32, m: &Moment, lens: &Lens, beam: &Beam, mid: Vec3, x: f32, y: f32| -> Dot {
        let d = lens.ray(x, y);
        let Some(q) = m.stage.touch(&m.cam, lens, beam, mid, d) else {
            return m.stage.nothing(lens, &m.cam, d);
        };
        let then = match back.get(which(k)) {
            Some(b) if q.id != GROUND => b.get(q.id as usize).map(|b| b.transform_point3(q.p)),
            _ => Some(q.p),
        };
        if let Some(at) = then.and_then(|p| eye.find(&first.cam, p))
            && let Some((paint, light)) = borrow(&base, w, h, at, q.id)
        {
            return Dot { paint, depth: q.t * d.dot(lens.f), light, id: q.id, ..Dot::EMPTY };
        }
        m.stage.show(lens, &m.cam, d, &q, first.stage, then.unwrap_or(q.p))
    };
    // what rays can meet in larger squares, to cut smaller ones out of
    let lenses: Vec<Lens> = moments.iter().map(|m| m.stage.lens(&m.cam, w, h)).collect();
    let (wc, wr) = (cols.div_ceil(WIDE), rows.div_ceil(WIDE));
    let mut asked = vec![false; (wc * wr) as usize];
    for (i, _) in busy.iter().enumerate().filter(|(_, b)| **b) {
        asked[(i as u32 / w / TILE / WIDE * wc + i as u32 % w / TILE / WIDE) as usize] = true;
    }
    let wide: Vec<Option<Beam>> = (0..moments.len() * asked.len())
        .into_par_iter()
        .map(|i| {
            let (m, t) = (i / asked.len(), i % asked.len());
            let (x, y) = (t as u32 % wc * WIDE * TILE, t as u32 / wc * WIDE * TILE);
            asked[t].then(|| moments[m].stage.beam(&moments[m].cam, &lenses[m], (x, y, (x + WIDE * TILE).min(w), (y + WIDE * TILE).min(h)), None))
        })
        .collect();
    // all rays of a square; where much is close together, quarter by quarter
    fn quarters<'b>(
        (m, lens): (&'b Moment, &'b Lens),
        beam: &Beam,
        (x0, y0, x1, y1): (u32, u32, u32, u32),
        busy: &impl Fn(u32, u32) -> bool,
        dot: &mut impl FnMut(&Beam, Vec3, u32, u32),
    ) {
        if !(y0..y1).any(|y| (x0..x1).any(|x| busy(x, y))) {
            return;
        }
        let beam = m.stage.beam(&m.cam, lens, (x0, y0, x1, y1), Some(beam));
        let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
        if beam.len() > 40 && x1 - x0 > 4 && y1 - y0 > 4 {
            for part in [(x0, y0, mx, my), (mx, y0, x1, my), (x0, my, mx, y1), (mx, my, x1, y1)] {
                quarters((m, lens), &beam, part, busy, dot);
            }
            return;
        }
        let mid = lens.ray((x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5);
        for y in y0..y1 {
            for x in x0..x1 {
                if busy(x, y) {
                    dot(&beam, mid, x, y);
                }
            }
        }
    }
    let rays = |k: u32, beam: &Beam, part: (u32, u32, u32, u32), out: &mut [Dot], (tx, ty, wide): (u32, u32, u32)| {
        let (m, lens, j) = (at(k), &lenses[which(k)], jitter(k));
        quarters((m, lens), beam, part, &|x, y| busy[(y * w + x) as usize], &mut |beam, mid, x, y| {
            out[((y - ty) * wide + x - tx) as usize] = solid(k, m, lens, beam, mid, x as f32 + j.x, y as f32 + j.y);
        });
    };
    let square = |t: u32| {
        let (tx, ty) = (t % cols * TILE, t / cols * TILE);
        (tx, ty, (tx + TILE).min(w), (ty + TILE).min(h))
    };
    // a square without solid edges, with everything in it that never changes
    let under: Vec<Option<Vec<Dot>>> = (0..live.len() as u32)
        .into_par_iter()
        .map(|t| {
            let (tx, ty, ex, ey) = square(t);
            if !live[t as usize] || calm[t as usize] == 0 || (ty..ey).any(|y| busy[(y * w + tx) as usize..(y * w + ex) as usize].contains(&true)) {
                return None;
            }
            let mut d: Vec<Dot> = (ty..ey).flat_map(|y| &base[(y * w + tx) as usize..(y * w + ex) as usize]).copied().collect();
            for i in &bins[0][t as usize][..calm[t as usize]] {
                sheet::paint_one(&lists[0][*i as usize], pic(0), &mut d, (tx, ty, ex, ey));
            }
            Some(d)
        })
        .collect();
    let tile = |k: u32, t: u32, out: &mut Vec<Dot>| {
        // a square of the picture at moment `k`, before the whole is bent
        let (tx, ty, ex, ey) = square(t);
        out.clear();
        let mut from = 0;
        if let Some(d) = &under[t as usize] {
            out.extend_from_slice(d);
            from = calm[t as usize];
        } else {
            for y in ty..ey {
                out.extend_from_slice(&base[(y * w + tx) as usize..(y * w + ex) as usize]);
            }
            if let Some(b) = &wide[which(k) * asked.len() + (t / cols / WIDE * wc + t % cols / WIDE) as usize] {
                rays(k, b, (tx, ty, ex, ey), out, (tx, ty, ex - tx));
            }
        }
        let l = which(k);
        for i in &bins[l][t as usize][from..] {
            sheet::paint_one(&lists[l][*i as usize], pic(k), out, (tx, ty, ex, ey));
        }
    };

    let mut sum: Vec<(Vec3, Vec3)>;
    let part = 1.0 / n as f32;
    if warps.iter().all(|w| w.still()) {
        sum = whole.par_iter().with_min_len(4096).map(|d| (decode(d.paint), d.light)).collect();
        let done: Vec<(u32, Vec<(Vec3, Vec3)>)> = (0..live.len() as u32)
            .into_par_iter()
            .filter(|t| live[*t as usize])
            .map_init(Vec::new, |buf, t| {
                let mut acc: Vec<(Vec3, Vec3)> = Vec::new();
                for k in 0..n {
                    tile(k, t, buf);
                    acc.resize(buf.len(), (Vec3::ZERO, Vec3::ZERO));
                    for (a, d) in acc.iter_mut().zip(buf.iter()) {
                        a.0 += decode(d.paint) * part;
                        a.1 += d.light * part;
                    }
                }
                (t, acc)
            })
            .collect();
        for (t, acc) in done {
            put(&mut sum, w, t, cols, &acc);
        }
    } else {
        sum = vec![(Vec3::ZERO, Vec3::ZERO); size];
        let mut now = whole.clone();
        for k in 0..n {
            if k > 0 {
                let done: Vec<(u32, Vec<Dot>)> = (0..live.len() as u32)
                    .into_par_iter()
                    .filter(|t| live[*t as usize])
                    .map(|t| {
                        let mut buf = Vec::with_capacity((TILE * TILE) as usize);
                        tile(k, t, &mut buf);
                        (t, buf)
                    })
                    .collect();
                for (t, d) in done {
                    put(&mut now, w, t, cols, &d);
                }
            }
            let bend = &warps[(k as usize * moments.len()) / n as usize];
            sum.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
                for (x, s) in row.iter_mut().enumerate() {
                    let (c, l) = bend.dot(&now, w, h, x, y);
                    s.0 += decode(c) * part;
                    s.1 += l * part;
                }
            });
        }
    }
    let ids = whole.iter().map(|d| d.id).collect();
    develop(sum, ids, &first.stage.world, w, h, seed)
}

/// A moment drawn without any shortcuts, as light: what `frame` must come close to.
/// Halo and grain are left out.
pub fn whole(m: &Moment, w: u32, h: u32, k: u32) -> Vec<[f32; 3]> {
    let (lens, j) = (m.stage.lens(&m.cam, w, h), jitter(k));
    let mut dots: Vec<Dot> = (0..w * h).into_par_iter().map(|i| m.stage.solid(&lens, &m.cam, (i % w) as f32 + j.x, (i / w) as f32 + j.y)).collect();
    let pics: Vec<&Image> = m.stage.world.pictures.iter().map(|p| &**p).collect();
    sheet::paint(&sheet::sheets(&m.stage.world, &m.cam, w, h), &pics, &mut dots, w, 0);
    let bend = Warp::new(&m.stage.world, &m.cam, w, h);
    (0..dots.len()).map(|i| decode(bend.dot(&dots, w, h, i % w as usize, i / w as usize).0).into()).collect()
}

/// `frame` with real light: `rays` paths through each dot, shared by the moments.
pub fn fine(moments: &[Moment], w: u32, h: u32, rays: u32, seed: u32) -> Picture {
    let part = 1.0 / moments.len() as f32;
    let mut sum = vec![(Vec3::ZERO, Vec3::ZERO); (w * h) as usize];
    let mut ids = Vec::new();
    for (k, m) in moments.iter().enumerate() {
        let world = &m.stage.world;
        let mut dots = m.stage.fine_dots(&m.cam, w, h, rays.div_ceil(moments.len() as u32), seed.wrapping_mul(31).wrapping_add(k as u32));
        let list = sheet::sheets(world, &m.cam, w, h);
        let pics: Vec<&Image> = world.pictures.iter().map(|p| &**p).collect();
        dots.par_chunks_mut((w * TILE) as usize).enumerate().for_each(|(b, d)| sheet::paint(&list, &pics, d, w, b as u32 * TILE));
        let bend = Warp::new(world, &m.cam, w, h);
        sum.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
            for (x, s) in row.iter_mut().enumerate() {
                let (c, l) = bend.dot(&dots, w, h, x, y);
                s.0 += decode(c) * part;
                s.1 += l * part;
            }
        });
        if k == 0 {
            ids = dots.iter().map(|d| d.id).collect();
        }
    }
    develop(sum, ids, &moments[0].stage.world, w, h, seed)
}

/// Halo, grain, bytes.
fn develop(mut sum: Vec<(Vec3, Vec3)>, ids: Vec<u32>, world: &World, w: u32, h: u32, seed: u32) -> Picture {
    finish(&mut sum, world, w, h);
    let rgb = sum
        .par_iter()
        .enumerate()
        .with_min_len(4096)
        .map(|(i, (c, _))| {
            let e = encode(*c) * 255.0;
            let g = grain(i as u32 % w, i as u32 / w, seed);
            [e.x, e.y, e.z].map(|v| (v + 0.5 + g).clamp(0.0, 255.0) as u8)
        })
        .collect();
    Picture { w, h, rgb, ids }
}

/// The look of item `id` around a point of the picture, from the dots that show it.
fn borrow(d: &[Dot], w: u32, h: u32, at: Vec2, id: u32) -> Option<(Vec3, Vec3)> {
    let q = at - 0.5;
    let i = q.floor();
    let f = q - i;
    let (mut c, mut l, mut sum) = (Vec3::ZERO, Vec3::ZERO, 0.0);
    for (dx, wx) in [(0, 1.0 - f.x), (1, f.x)] {
        for (dy, wy) in [(0, 1.0 - f.y), (1, f.y)] {
            let (x, y) = (i.x as i32 + dx, i.y as i32 + dy);
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                continue;
            }
            let q = &d[(y as u32 * w + x as u32) as usize];
            if q.id == id {
                // what is behind it moves by itself
                if q.clear > 0.0 {
                    return None;
                }
                let k = wx * wy + 1e-3;
                c += q.paint * k;
                l += q.light * k;
                sum += k;
            }
        }
    }
    (sum > 0.1).then(|| (c / sum, l / sum))
}

/// Own space to the world for every item.
pub(crate) fn places(world: &World) -> Vec<Affine3A> {
    let mut out = vec![Affine3A::IDENTITY; world.items.len()];
    // parents come after their children
    for i in (0..world.items.len()).rev() {
        let it = &world.items[i];
        out[i] = it.parent.map_or(Affine3A::IDENTITY, |p| out[p as usize]) * it.place;
    }
    out
}

fn put<T: Copy>(all: &mut [T], w: u32, t: u32, cols: u32, d: &[T]) {
    let (tx, ty) = (t % cols * TILE, t / cols * TILE);
    let wide = (w - tx).min(TILE) as usize;
    for (r, row) in d.chunks(wide).enumerate() {
        let i = ((ty + r as u32) * w + tx) as usize;
        all[i..i + wide].copy_from_slice(row);
    }
}

/// Less than half a step up or down, so that a value a screen can show stays as it is.
fn grain(x: u32, y: u32, seed: u32) -> f32 {
    if seed == 0 {
        return 0.0;
    }
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    ((h >> 8) as f32 / 16_777_216.0 - 0.5) * 0.98
}

/// Dots where one ray is not enough. `far` says how many dots an item moves.
fn edges(d: &[Dot], w: u32, h: u32, far: impl Fn(u32) -> f32 + Sync) -> Vec<bool> {
    let differ = |a: &Dot, b: &Dot| a.id != b.id || (a.paint - b.paint).abs().max_element() > 0.03 || (a.light - b.light).abs().max_element() > 0.03;
    // for each dot on an edge: how wide around it things may change, plus one
    let wide: Vec<f32> = (0..w * h)
        .into_par_iter()
        .with_min_len(1024)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let me = &d[i as usize];
            let mut out = 0.0f32;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let q = &d[(ny as u32 * w + nx as u32) as usize];
                if differ(me, q) {
                    out = out.max(1.0 + far(me.id).max(far(q.id)).min(200.0));
                }
            }
            out
        })
        .collect();
    let mut on: Vec<bool> = wide.iter().map(|w| *w > 0.0).collect();
    // spread the wide ones, square by square
    const S: u32 = 4;
    let (cw, ch) = (w.div_ceil(S), h.div_ceil(S));
    let mut most = vec![0.0f32; (cw * ch) as usize];
    for (i, r) in wide.iter().enumerate().filter(|(_, r)| **r > 1.5) {
        let c = &mut most[(i as u32 / w / S * cw + i as u32 % w / S) as usize];
        *c = c.max(*r);
    }
    let mut mark = vec![false; (cw * ch) as usize];
    for (i, r) in most.iter().enumerate().filter(|(_, r)| **r > 0.0) {
        let (cx, cy) = ((i as u32 % cw) as i32, (i as u32 / cw) as i32);
        let n = (r / S as f32).ceil() as i32;
        for y in (cy - n).max(0)..=(cy + n).min(ch as i32 - 1) {
            for x in (cx - n).max(0)..=(cx + n).min(cw as i32 - 1) {
                if (x - cx).pow(2) + (y - cy).pow(2) <= n * n {
                    mark[(y as u32 * cw + x as u32) as usize] = true;
                }
            }
        }
    }
    on.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
        for (x, b) in row.iter_mut().enumerate() {
            *b |= mark[(y as u32 / S * cw + x as u32 / S) as usize];
        }
    });
    on
}

/// The squares a sheet touches.
fn squares(s: &Sheet, cols: u32, w: u32, h: u32) -> impl Iterator<Item = usize> {
    let [x0, y0, x1, y1] = sheet::frame_of(s);
    let (x1, y1) = (x1.min(w).max(x0 + 1), y1.min(h).max(y0 + 1));
    let all = (y0 / TILE..y1.div_ceil(TILE)).flat_map(move |y| (x0 / TILE..x1.div_ceil(TILE)).map(move |x| (x, y)));
    let ring = sheet::line_of(s);
    all.filter(move |(x, y)| {
        // a hoop is empty inside
        ring.is_none_or(|(at, r, near)| (at.distance(Vec2::new(*x as f32 + 0.5, *y as f32 + 0.5) * TILE as f32) - r).abs() < near + TILE as f32)
    })
    .map(move |(x, y)| (y * cols + x) as usize)
}

/// Mark the squares where flat things change between moments.
fn moving(lists: &[Vec<Sheet>], fixed: &[Vec<bool>], live: &mut [bool], cols: u32, w: u32, h: u32) {
    for (l, f) in lists.iter().zip(fixed) {
        for (s, _) in l.iter().zip(f).filter(|(_, f)| !**f) {
            squares(s, cols, w, h).for_each(|t| live[t] = true);
        }
    }
}

/// For each live square the sheets that touch it, in their order.
fn bins(list: &[Sheet], live: &[bool], cols: u32, w: u32, h: u32) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); live.len()];
    for (i, s) in list.iter().enumerate() {
        squares(s, cols, w, h).filter(|t| live[*t]).for_each(|t| out[t].push(i as u32));
    }
    out
}

// ------------------------------------------------------ the picture as a whole

/// One wave, in dots of the screen.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Bend {
    pub at: [f32; 2],
    pub r: f32,
    pub width: f32,
    pub push: f32,
    pub phase: f32,
    pub water: f32,
    pub pad: f32,
}

/// Where each dot of the finished picture comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Warp {
    pub by: Vec2,
    pub zoom: f32,
    /// Radians.
    pub turn: f32,
    pub bends: Vec<Bend>,
}

impl Warp {
    pub fn new(world: &World, cam: &Camera, w: u32, h: u32) -> Warp {
        let f = &world.finish;
        let unit = sheet::on_screen(cam, w, h, cam.look).map_or(1.0, |q| q.1);
        let by = Vec2::new(f.shake.by.x, -f.shake.by.y) * unit;
        let calm = by.length() < 0.12 && (f.shake.zoom - 1.0).abs() < 4e-4 && f.shake.turn.abs() < 0.01;
        let bends = f
            .waves
            .iter()
            .filter_map(|v| {
                let (at, k) = sheet::on_screen(cam, w, h, v.at)?;
                let b = Bend {
                    at: at.into(),
                    r: v.r * k,
                    width: (v.width * k).max(0.5),
                    push: v.push * k,
                    phase: v.water.unwrap_or(0.0),
                    water: f32::from(v.water.is_some()),
                    pad: 0.0,
                };
                (b.push.abs() > 0.1).then_some(b)
            })
            .collect();
        if calm {
            Warp { by: Vec2::ZERO, zoom: 1.0, turn: 0.0, bends }
        } else {
            Warp { by, zoom: f.shake.zoom.max(0.05), turn: f.shake.turn.to_radians(), bends }
        }
    }

    /// Nothing is moved.
    pub fn still(&self) -> bool {
        self.flat() && self.bends.is_empty()
    }

    fn flat(&self) -> bool {
        self.by == Vec2::ZERO && self.zoom == 1.0 && self.turn == 0.0
    }

    /// How far apart two warps put the corners of the picture and the waves.
    fn apart(&self, o: &Warp, w: u32, h: u32) -> f32 {
        let size = Vec2::new(w as f32, h as f32);
        let mut far = [Vec2::ZERO, size, Vec2::new(size.x, 0.0)].iter().map(|p| self.from(*p, size, false).distance(o.from(*p, size, false))).fold(0.0, f32::max);
        for (a, b) in self.bends.iter().zip(&o.bends) {
            if a.water == 0.0 && b.water == 0.0 {
                // a wave's front may run fast, but it only pushes a little
                far = far.max((a.r - b.r).abs().min(a.push.abs() * 2.0));
            }
        }
        far
    }

    fn from(&self, p: Vec2, size: Vec2, bends: bool) -> Vec2 {
        let mut q = p;
        if !self.flat() {
            let (s, c) = self.turn.sin_cos();
            let d = (p - size * 0.5 - self.by) / self.zoom;
            q = Vec2::new(c * d.x + s * d.y, c * d.y - s * d.x) + size * 0.5;
        }
        if bends {
            for b in &self.bends {
                let d = q - Vec2::from(b.at);
                let far = d.length().max(1e-3);
                if b.water > 0.0 {
                    q += water(d, b).0;
                } else {
                    let x = (far - b.r) / b.width;
                    q -= d / far * b.push * (-x * x).exp();
                }
            }
        }
        q
    }

    /// The colour and the light at a dot of the bent picture.
    fn dot(&self, d: &[Dot], w: u32, h: u32, x: usize, y: usize) -> (Vec3, Vec3) {
        let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
        let q = self.from(p, Vec2::new(w as f32, h as f32), true);
        let mut glint = 0.0;
        for b in self.bends.iter().filter(|b| b.water > 0.0) {
            glint += water(p - Vec2::from(b.at), b).1;
        }
        let here = &d[y * w as usize + x];
        if (q - p).abs().max_element() < 0.004 {
            return (here.paint + Vec3::splat(glint), here.light);
        }
        let get = |x: i32, y: i32| {
            // at its edges the picture is mirrored
            let turn = |v: i32, n: i32| (if v < 0 { -1 - v } else if v >= n { 2 * n - 1 - v } else { v }).clamp(0, n - 1);
            d[(turn(y, h as i32) * w as i32 + turn(x, w as i32)) as usize].paint
        };
        let q = q - 0.5;
        let i = q.floor();
        let (wx, wy) = (sheet::weights(q.x - i.x), sheet::weights(q.y - i.y));
        let mut c = Vec3::ZERO;
        for (n, wy) in wy.iter().enumerate() {
            for (m, wx) in wx.iter().enumerate() {
                c += get(i.x as i32 + m as i32 - 1, i.y as i32 + n as i32 - 1) * (wx * wy);
            }
        }
        (c.clamp(Vec3::ZERO, Vec3::ONE) + Vec3::splat(glint), here.light)
    }
}

/// Small waves on water in a round vessel: how they move what is seen through
/// them, and where they catch the light.
fn water(d: Vec2, b: &Bend) -> (Vec2, f32) {
    let rim = ((b.r - d.length()) / (b.r * 0.15)).clamp(0.0, 1.0);
    if rim <= 0.0 {
        return (Vec2::ZERO, 0.0);
    }
    // centres in shares of the radius, wave lengths in shares of `width`, whole turns
    const W: [[f32; 5]; 5] = [[0.1, 0.05, 1.0, 3.0, 1.0], [-0.45, 0.5, 0.76, 4.0, 0.55], [0.6, -0.4, 0.65, 5.0, 0.5], [1.7, 1.2, 1.5, 1.0, 0.5], [-1.6, -1.1, 1.8, 1.0, 0.5]];
    let mut g = Vec2::ZERO;
    for (k, [x, y, long, turns, high]) in W.iter().enumerate() {
        let e = d - Vec2::new(*x, *y) * b.r;
        let far = e.length().max(1e-3);
        let a = std::f32::consts::TAU * (far / (long * b.width) - turns * b.phase) + k as f32;
        g += e / far * (a.cos() * high);
    }
    let shine = (-g.x * 0.6 - g.y * 0.8 - 1.45).clamp(0.0, 2.0);
    (g * (b.push * 0.4 * rim), shine * rim * (b.push * 0.05).min(0.5))
}

/// Add the halo.
fn finish(sum: &mut [(Vec3, Vec3)], world: &World, w: u32, h: u32) {
    let f = &world.finish;
    if f.halo <= 0.0 || !sum.par_iter().with_min_len(4096).any(|s| s.1.max_element() > 1e-3) {
        return;
    }
    let light: Vec<Vec3> = sum.par_iter().map(|s| s.1).collect();
    let halo = halo(&light, w, h, halo_levels(f.halo_size, h));
    sum.par_chunks_mut(w as usize).enumerate().for_each(|(y, row)| {
        for (x, s) in row.iter_mut().enumerate() {
            let g = up(&halo.0, halo.1, halo.2, x, y) * f.halo;
            let g = Vec3::new(1.0 - (-g.x).exp(), 1.0 - (-g.y).exp(), 1.0 - (-g.z).exp());
            s.0 = s.0.min(Vec3::ONE);
            s.0 += (Vec3::ONE - s.0) * g;
        }
    });
}

/// How many times the light is halved so that the halo reaches `size` of the height.
pub fn halo_levels(size: f32, h: u32) -> u32 {
    ((h as f32 * size.max(0.001) / 1.5).max(2.0).log2().round() as u32).clamp(1, 9)
}

const TENT: [f32; 4] = [0.125, 0.375, 0.375, 0.125];

/// The light spread out: smaller and smaller copies, added up again. Half size.
fn halo(light: &[Vec3], w: u32, h: u32, levels: u32) -> (Vec<Vec3>, u32, u32) {
    let mut list: Vec<(Vec<Vec3>, u32, u32)> = Vec::new();
    for k in 0..levels {
        let (from, fw, fh): (&[Vec3], u32, u32) = match list.last() {
            None => (light, w, h),
            Some(l) => (&l.0, l.1, l.2),
        };
        if k > 0 && fw.max(fh) < 4 {
            break;
        }
        let (nw, nh) = (fw.div_ceil(2), fh.div_ceil(2));
        let small = (0..nw * nh)
            .into_par_iter()
            .with_min_len(512)
            .map(|i| {
                let (x, y) = ((i % nw * 2) as i32 - 1, (i / nw * 2) as i32 - 1);
                let mut c = Vec3::ZERO;
                for (n, a) in TENT.iter().enumerate() {
                    for (m, b) in TENT.iter().enumerate() {
                        let (px, py) = (x + m as i32, y + n as i32);
                        // light beyond the edge is unknown: none
                        if px >= 0 && py >= 0 && px < fw as i32 && py < fh as i32 {
                            c += from[(py as u32 * fw + px as u32) as usize] * (a * b);
                        }
                    }
                }
                c
            })
            .collect();
        list.push((small, nw, nh));
    }
    let part = 1.0 / list.len() as f32;
    let (mut sum, mut sw, mut sh) = list.pop().unwrap();
    while let Some((next, nw, nh)) = list.pop() {
        let from = sum;
        sum = next
            .into_par_iter()
            .enumerate()
            .with_min_len(512)
            .map(|(i, c)| c + up(&from, sw, sh, i % nw as usize, i / nw as usize))
            .collect();
        (sw, sh) = (nw, nh);
    }
    sum.par_iter_mut().for_each(|c| *c *= part);
    (sum, sw, sh)
}

/// A dot of a picture twice as large, smoothly.
fn up(d: &[Vec3], w: u32, h: u32, x: usize, y: usize) -> Vec3 {
    let mut c = Vec3::ZERO;
    let get = |x: i32, y: i32| d[(y.clamp(0, h as i32 - 1) as u32 * w + x.clamp(0, w as i32 - 1) as u32) as usize];
    // the small dot this one lies in, and the neighbour it is closer to
    let (sx, sy) = ((x / 2) as i32, (y / 2) as i32);
    let (ox, oy) = (x as i32 % 2 * 2 - 1, y as i32 % 2 * 2 - 1);
    for (k, wx) in [(0, 0.75), (ox, 0.25)] {
        for (l, wy) in [(0, 0.75), (oy, 0.25)] {
            c += get(sx + k, sy + l) * (wx * wy);
        }
    }
    c
}
