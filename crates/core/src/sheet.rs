//! Flat things: pictures, smoke, spots of light. Each becomes a `Sheet`, a
//! four-cornered piece of the screen with a rule for what colour each dot has.
//! Farther ones are drawn first, so nearer ones cover them; solid shapes hide
//! and are hidden by them through the depth of each dot.
//!
//! The rules exist twice: here and in `sheet.wgsl` in the app. Change both.

use crate::film::{Dot, encode};
use crate::field::noise1;
use crate::render::Lens;
use crate::shelf::{Image, Level, MARGIN, unpack};
use crate::world::{Camera, FlatDef, FlatKind, Shadow, What, World};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, DMat3, DVec3, Mat3, Vec2, Vec3, Vec4};
use rayon::prelude::*;
use std::collections::HashMap;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Sheet {
    /// Dot of the picture (x, y, 1) to the sheet's own place, all divided by the
    /// last row; one over that is the depth.
    pub to: [[f32; 4]; 3],
    /// Left, top, right, bottom edge on the screen, in dots.
    pub edge: [f32; 4],
    /// Colour as in a picture file, and how solid it is.
    pub color: [f32; 4],
    /// Half sizes and how much of the own space one dot of the picture takes.
    pub half: [f32; 2],
    pub pitch: [f32; 2],
    /// Meaning depends on the kind, see `FlatKind`.
    pub p: f32,
    pub seed: f32,
    /// Light for the halo.
    pub glow: f32,
    /// Which size of the picture to take: 0 is the full one, 1 is half of it.
    pub level: f32,
    pub shine: [f32; 3],
    pub kind: u32,
    /// Which of `World::pictures`.
    pub tex: u32,
    pub item: u32,
    pub pad: [u32; 2],
}

/// The sheets of a scene as this camera sees them, the farthest first.
pub fn sheets(world: &World, cam: &Camera, w: u32, h: u32) -> Vec<Sheet> {
    let mut b = Build { world, view: View::new(cam, w, h), out: Vec::new() };
    for &r in &world.roots {
        b.item(r, Affine3A::IDENTITY, 1.0, false);
    }
    // things at the same distance keep the order they are written in
    let step = 1e5 / (cam.look - cam.from).length().max(1e-6);
    let mut keyed: Vec<(i64, Sheet)> = b.out.into_iter().map(|(d, s)| ((d * step).round() as i64, s)).collect();
    keyed.sort_by_key(|(d, _)| -d);
    keyed.into_iter().map(|(_, s)| s).collect()
}

struct View {
    r: Vec3,
    u: Vec3,
    f: Vec3,
    from: Vec3,
    /// Dots at distance 1.
    dots: f32,
    w: f32,
    h: f32,
}

impl View {
    fn new(cam: &Camera, w: u32, h: u32) -> View {
        let (r, u, f, _) = cam.basis();
        View { r, u, f, from: cam.from, dots: 1.0 / Lens::new(cam, w, h).cone, w: w as f32, h: h as f32 }
    }
    /// Right, up and away, as the camera sees it.
    fn turn(&self, v: Vec3) -> Vec3 {
        Vec3::new(v.dot(self.r), v.dot(self.u), v.dot(self.f))
    }
}

/// Where a point of the world is on the screen, in dots, and how many dots a unit takes there.
pub fn on_screen(cam: &Camera, w: u32, h: u32, p: Vec3) -> Option<(Vec2, f32)> {
    let v = View::new(cam, w, h);
    let q = v.turn(p - v.from);
    (q.z > 1e-4).then(|| {
        let k = v.dots / q.z;
        (Vec2::new(v.w * 0.5 + q.x * k, v.h * 0.5 - q.y * k), k)
    })
}

struct Build<'w> {
    world: &'w World,
    view: View,
    out: Vec<(f32, Sheet)>,
}

impl Build<'_> {
    fn item(&mut self, i: u32, up: Affine3A, opacity: f32, quiet: bool) {
        let it = &self.world.items[i as usize];
        let opacity = opacity * it.air.opacity;
        if opacity <= 0.002 {
            return;
        }
        let place = up * it.place;
        // one shadow under everything it belongs to
        if let Some(s) = &it.air.shadow
            && !quiet
            && s.dark > 0.0
        {
            self.shade(i, up, opacity, s);
        }
        match &it.what {
            What::Prim(_) => {}
            What::Group(kids) => {
                for &k in kids {
                    self.item(k, place, opacity, quiet);
                }
            }
            What::Flat(f) => {
                let color = match (f.kind, f.tint) {
                    (FlatKind::Picture, None) => Vec3::ONE,
                    (FlatKind::Picture, Some(c)) => encode(c),
                    _ => encode(it.mat.color),
                };
                self.flat(i, f, &place, color, opacity, it.mat.glow, it.air.shine);
            }
        }
    }

    /// The shadows of all pictures in item `i`.
    fn shade(&mut self, i: u32, up: Affine3A, opacity: f32, s: &Shadow) {
        let it = &self.world.items[i as usize];
        let place = up * it.place;
        match &it.what {
            What::Prim(_) => {}
            What::Group(kids) => {
                for &k in kids {
                    let own = self.world.items[k as usize].air.opacity;
                    self.shade(k, place, opacity * own, s);
                }
            }
            What::Flat(f) if matches!(f.kind, FlatKind::Picture | FlatKind::Card) => {
                let by = self.view.r * s.by.x + self.view.u * s.by.y;
                let place = Affine3A::from_translation(by) * place;
                let own = Vec3::from(place.matrix3.x_axis).length().max(1e-9);
                let mut f = *f;
                let blur = s.blur / own;
                if f.kind == FlatKind::Card {
                    // a card's shadow is a card with a soft edge
                    f.seed = blur.max(1e-6);
                    self.flat(i, &f, &place, Vec3::ZERO, opacity * s.dark, 0.0, [0.0; 3]);
                } else {
                    f.kind = FlatKind::Shade;
                    f.p = blur;
                    self.flat(i, &f, &place, Vec3::ZERO, opacity * s.dark, 0.0, [0.0; 3]);
                }
            }
            What::Flat(_) => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flat(&mut self, i: u32, f: &FlatDef, place: &Affine3A, color: Vec3, opacity: f32, glow: f32, shine: [f32; 3]) {
        let v = &self.view;
        let o = v.turn(place.transform_point3(Vec3::ZERO) - v.from);
        let mut a = v.turn(place.matrix3.x_axis.into());
        let mut b = v.turn(place.matrix3.y_axis.into());
        if f.kind.turns_to_camera() {
            let (sa, sb) = (a.length(), b.length());
            let along = if f.kind == FlatKind::Steam { Vec2::X } else { a.truncate().normalize_or(Vec2::X) };
            a = Vec3::new(along.x, along.y, 0.0) * sa;
            b = Vec3::new(-along.y, along.x, 0.0) * sb;
        }
        if o.z <= 1e-4 {
            return;
        }
        let mut half = f.half;
        let mut level = 0.0;
        let mut dim = 0.0f32;
        let mut p = f.p;
        if f.kind == FlatKind::Shade {
            // a level is blurred by its own amount and has a margin around the outline
            let img = &self.world.pictures[f.tex as usize];
            let per = img.w as f32 / (2.0 * f.half.x);
            level = (f.p * per / crate::shelf::SOFT).max(1.0).log2().min(img.soft.len() as f32 - 1.0);
            let more = MARGIN as f32 * level.ceil().exp2() / per;
            half += Vec2::splat(more);
            p = 0.0;
        } else if f.kind == FlatKind::Picture && f.seed > 0.0 {
            // a smaller size of the picture, drawn smoothly, is a blurred one
            let img = &self.world.pictures[f.tex as usize];
            let per = img.w as f32 / (2.0 * f.half.x);
            dim = (f.seed * per / BLUR).max(1.0).log2().min(img.levels.len() as f32 - 1.0);
            half += Vec2::splat(2.5 * dim.ceil().exp2() / per);
        } else if f.kind == FlatKind::Card && f.seed > 0.0 {
            half += Vec2::splat(f.seed * 2.5);
        }
        // corners on the screen
        let (mut lo, mut hi) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let c = o + a * half.x * sx + b * half.y * sy;
            // what reaches behind the camera is too close to be seen
            if c.z <= o.z * 0.02 {
                return;
            }
            let q = Vec2::new(v.w * 0.5 + c.x / c.z * v.dots, v.h * 0.5 - c.y / c.z * v.dots);
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let (lo, hi) = ((lo - 1.0).max(Vec2::ZERO), (hi + 1.0).min(Vec2::new(v.w, v.h)));
        if hi.x <= lo.x || hi.y <= lo.y {
            return;
        }
        // own (x, y, 1) * depth = G^-1 * ray
        let g = DMat3::from_cols(a.as_dvec3(), b.as_dvec3(), o.as_dvec3());
        if g.determinant().abs() < 1e-12 * a.length() as f64 * b.length() as f64 * o.z as f64 {
            return; // seen exactly from the side
        }
        let k = 1.0 / v.dots as f64;
        let ray = DMat3::from_cols(DVec3::new(k, 0.0, 0.0), DVec3::new(0.0, -k, 0.0), DVec3::new(-0.5 * v.w as f64 * k, 0.5 * v.h as f64 * k, 1.0));
        let m = (g.inverse() * ray).transpose();
        let row = |v: DVec3| [v.x as f32, v.y as f32, v.z as f32, 0.0];
        let to = [row(m.x_axis), row(m.y_axis), row(m.z_axis)];
        // at the middle of the sheet own x = y = 0
        let q = 1.0 / o.z;
        let pitch = [Vec2::new(to[0][0], to[0][1]).length() / q, Vec2::new(to[1][0], to[1][1]).length() / q];
        if f.kind == FlatKind::Picture {
            let img = &self.world.pictures[f.tex as usize];
            let per = (pitch[0] * img.w as f32 / (2.0 * f.half.x)).max(pitch[1] * img.h as f32 / (2.0 * f.half.y));
            // a little sharper than the rule says: motion blurs enough
            level = (per * 0.8).max(1.0).log2().min(img.levels.len() as f32 - 1.0);
            if f.seed > 0.0 {
                level = level.max(dim);
            }
        }
        self.out.push((
            o.z,
            Sheet {
                to,
                edge: [lo.x, lo.y, hi.x, hi.y],
                color: color.extend(opacity).into(),
                half: f.half.into(),
                pitch,
                p,
                seed: f.seed,
                glow,
                level,
                shine,
                kind: f.kind as u32,
                tex: f.tex,
                item: i,
                pad: [0; 2],
            },
        ));
    }
}

/// What a sheet adds at a dot: colour multiplied by solidity, solidity, light for the halo.
#[derive(Clone, Copy)]
pub struct Film {
    pub c: Vec4,
    pub light: f32,
}

const CLEAR: Film = Film { c: Vec4::ZERO, light: 0.0 };

/// `far` is the depth of the solid surface at this dot.
#[inline]
pub fn look(s: &Sheet, images: &[&Image], x: f32, y: f32, far: f32) -> Film {
    let row = |r: &[f32; 4]| r[0] * x + r[1] * y + r[2];
    let q = row(&s.to[2]);
    if q <= 0.0 {
        return CLEAR;
    }
    let (u, v) = (row(&s.to[0]) / q, row(&s.to[1]) / q);
    let depth = 1.0 / q;
    let (hx, hy) = (s.half[0], s.half[1]);
    let color = Vec3::new(s.color[0], s.color[1], s.color[2]);
    let mut solid = s.color[3];
    let cut = f32::from(far > depth);
    match s.kind {
        0 => {
            let dim = s.seed > 0.0;
            let cover = if dim { cut * solid } else { edge(hx - u.abs(), s.pitch[0]) * edge(hy - v.abs(), s.pitch[1]) * cut * solid };
            if cover <= 0.0 {
                return CLEAR;
            }
            let img = images[s.tex as usize];
            let (x, y) = ((u / hx + 1.0) * 0.5, (1.0 - v / hy) * 0.5);
            let mut c = if dim { dimmed(img, x, y, s.level) } else { picture(img, &img.levels, 0.0, x, y, s.level) };
            if s.shine[2] > 0.0 && c.w > 0.0 {
                // the band leans, a narrow one runs behind the wide one; dark places stay dark
                let at = (u + v * 0.45) / hx * 0.5 + 0.5;
                let w = s.shine[1].max(1e-4);
                let band = |d: f32, w: f32| (-(d / w) * (d / w)).exp();
                let d = at - s.shine[0];
                let bright = (c.x * 0.3 + c.y * 0.6 + c.z * 0.1) / c.w;
                let m = (band(d, w) + 0.5 * band(d + 2.4 * w, w * 0.4)) * ((bright - 0.2) / 0.45).clamp(0.1, 1.0) * s.shine[2];
                c += (Vec4::splat(c.w) - c) * m.min(1.0);
            }
            c *= Vec4::new(color.x * s.p, color.y * s.p, color.z * s.p, 1.0);
            c = c.min(Vec4::splat(c.w)) * cover;
            Film { c, light: s.glow }
        }
        1 => {
            let r = s.p.min(hx.min(hy));
            let e = Vec2::new(u.abs() - hx + r, v.abs() - hy + r);
            let d = e.max(Vec2::ZERO).length() + e.max_element().min(0.0) - r;
            let cover = if s.seed > 0.0 {
                let k = (0.5 - d / (4.0 * s.seed)).clamp(0.0, 1.0);
                k * k * (3.0 - 2.0 * k)
            } else {
                edge(-d, s.pitch[0].max(s.pitch[1]))
            };
            solid *= cover * cut;
            Film { c: (color * solid).extend(solid), light: s.glow }
        }
        2 => {
            let p = Vec2::new(u / hx, v / hx);
            let n = cloud(p, s.seed);
            if n <= 0.0 {
                return CLEAR;
            }
            // lit from the upper left: thinner on the lit side means brighter
            let m = cloud(p + Vec2::new(-0.16, 0.2), s.seed);
            let lit = (1.0 + (n - m) * 0.55).clamp(0.62, 1.12);
            solid *= n * soft_cut(far, depth, hx * 0.5);
            Film { c: ((color * lit).min(Vec3::ONE) * solid).extend(solid), light: s.glow }
        }
        3 => {
            solid *= steam(images[s.tex as usize], (u / hx + 1.0) * 0.5, (1.0 - v / hy) * 0.5, s.p, s.seed) * soft_cut(far, depth, hx * 0.5);
            Film { c: (color * solid).extend(solid), light: s.glow }
        }
        4 => {
            let d = (u * u + v * v) / (hx * hx);
            let k = ((-3.5 * d).exp() - 0.030_2).max(0.0) / 0.969_8;
            solid *= k * soft_cut(far, depth, hx * 0.5);
            Film { c: (color * solid).extend(0.0), light: s.glow }
        }
        5 => {
            let (x, y) = (u.abs() / hx, v.abs() / hx);
            let d = x.hypot(y);
            let k = (-x * 3.4 - y * 36.0).exp() + (-y * 3.4 - x * 36.0).exp() + 0.9 * (-d * d * 70.0).exp() + 0.22 * (-d * d * 7.0).exp();
            solid = (k * solid).min(1.0) * (1.0 - d).clamp(0.0, 1.0) * cut;
            // bright in the middle whatever its colour is
            let c = color.lerp(Vec3::ONE, (k - 0.5).clamp(0.0, 1.0));
            Film { c: (c * solid).extend(solid * 0.6), light: s.glow }
        }
        6 => {
            let d = (u.hypot(v) - (hx - 2.0 * s.p)) / s.p.max(1e-6);
            let k = if d > 0.0 { (-d * d * 2.0).exp() } else { (-d * d * 2.0).exp() * 0.65 + (d * 0.45).exp() * 0.35 };
            solid *= k * cut;
            Film { c: (color * solid).extend(0.0), light: s.glow }
        }
        _ => {
            let img = images[s.tex as usize];
            let c = picture(img, &img.soft, MARGIN as f32, (u / hx + 1.0) * 0.5, (1.0 - v / hy) * 0.5, s.level);
            Film { c: Vec4::new(0.0, 0.0, 0.0, c.w * solid * cut), light: 0.0 }
        }
    }
}

/// How much of a dot is on this side of an edge `d` away.
#[inline]
fn edge(d: f32, pitch: f32) -> f32 {
    (d / pitch + 0.5).clamp(0.0, 1.0)
}

/// Smoke does not end at a line where it meets a wall.
#[inline]
fn soft_cut(far: f32, depth: f32, soft: f32) -> f32 {
    ((far - depth) / soft).clamp(0.0, 1.0)
}

/// A dot of a picture, `x` and `y` from 0 to 1, between two of its sizes.
#[inline]
fn picture(img: &Image, levels: &[Level], margin: f32, x: f32, y: f32, level: f32) -> Vec4 {
    let k = level.floor();
    let f = level - k;
    let at = |k: usize| {
        let l = &levels[k.min(levels.len() - 1)];
        let scale = (k.min(levels.len() - 1) as f32).exp2();
        cubic(img, l, x * img.w as f32 / scale + margin, y * img.h as f32 / scale + margin)
    };
    let a = at(k as usize);
    if f < 0.004 { a } else { a.lerp(at(k as usize + 1), f) }
}

/// How far one step of a picture is blurred by `dimmed`, in dots of that size.
const BLUR: f32 = 0.645;

/// The same without anything sharp in it: beyond its edge a picture is clear.
fn dimmed(img: &Image, x: f32, y: f32, level: f32) -> Vec4 {
    let at = |k: usize| {
        let k = k.min(img.levels.len() - 1);
        let l = &img.levels[k];
        let scale = (k as f32).exp2();
        let (x, y) = (x * img.w as f32 / scale - 0.5, y * img.h as f32 / scale - 0.5);
        let (ix, iy) = (x.floor(), y.floor());
        let (wx, wy) = (smooth_weights(x - ix), smooth_weights(y - iy));
        let mut out = Vec4::ZERO;
        for (j, wy) in wy.iter().enumerate() {
            for (i, wx) in wx.iter().enumerate() {
                let (qx, qy) = (ix as i32 + i as i32 - 1, iy as i32 + j as i32 - 1);
                if qx >= 0 && qy >= 0 && qx < l.w as i32 && qy < l.h as i32 {
                    out += dot(img, l, qx, qy) * (wx * wy);
                }
            }
        }
        out
    };
    let k = level.floor();
    let a = at(k as usize);
    if level - k < 0.004 { a } else { a.lerp(at(k as usize + 1), level - k) }
}

/// Weights of a cubic B-spline.
fn smooth_weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [(1.0 - 3.0 * t + 3.0 * t2 - t3) / 6.0, (4.0 - 6.0 * t2 + 3.0 * t3) / 6.0, (1.0 + 3.0 * t + 3.0 * t2 - 3.0 * t3) / 6.0, t3 / 6.0]
}

#[inline]
fn dot(img: &Image, l: &Level, x: i32, y: i32) -> Vec4 {
    let (x, y) = (x.clamp(0, l.w as i32 - 1) as u32, y.clamp(0, l.h as i32 - 1) as u32);
    Vec4::from(unpack(img.dots[(l.start + y * l.w + x) as usize]))
}

/// Between the dots of a picture (Catmull-Rom). On a dot it is that dot exactly.
#[inline]
fn cubic(img: &Image, l: &Level, x: f32, y: f32) -> Vec4 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ix, iy) = (ix as i32, iy as i32);
    let whole = |f: f32| !(0.004..=0.996).contains(&f);
    if whole(fx) && whole(fy) {
        return dot(img, l, ix + i32::from(fx > 0.5), iy + i32::from(fy > 0.5));
    }
    let (wx, wy) = (weights(fx), weights(fy));
    let mut out = Vec4::ZERO;
    for (j, wy) in wy.iter().enumerate() {
        let mut row = Vec4::ZERO;
        for (i, wx) in wx.iter().enumerate() {
            row += dot(img, l, ix + i as i32 - 1, iy + j as i32 - 1) * *wx;
        }
        out += row * *wy;
    }
    let a = out.w.clamp(0.0, 1.0);
    out.clamp(Vec4::ZERO, Vec4::splat(a))
}

pub fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [0.5 * (-t + 2.0 * t2 - t3), 0.5 * (2.0 - 5.0 * t2 + 3.0 * t3), 0.5 * (t + 4.0 * t2 - 3.0 * t3), 0.5 * (t3 - t2)]
}

/// How thick a ball of smoke is at a point of it, 0..1.
fn cloud(p: Vec2, seed: f32) -> f32 {
    let d = p.length();
    if d >= 1.0 {
        return 0.0;
    }
    let q = Vec3::new(p.x * 1.7 + seed * 3.1, p.y * 1.7 - seed * 1.7, seed * 7.3);
    let n = noise1(q) + 0.55 * noise1(q * 2.1 + 17.3) + 0.3 * noise1(q * 4.3 + 5.7);
    let k = ((1.0 - d + 0.30 * n * (0.4 + d)) / 0.75).clamp(0.0, 1.0);
    // the noise must not reach the edge of the sheet
    let rim = ((1.0 - d) * 5.0).min(1.0);
    k * k * (3.0 - 2.0 * k) * rim * (0.82 + 0.18 * n).clamp(0.0, 1.0)
}

/// How the steam lies in its picture: see `examples/bake_steam.rs`.
const STEAM: (i32, i32, i32, i32) = (144, 184, 6, 96);

/// Rising steam, `x` and `y` from the top left, 0..1. `phase` counts turns: after a
/// whole one the picture is the same again.
fn steam(img: &Image, x: f32, y: f32, phase: f32, seed: f32) -> f32 {
    if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
        return 0.0;
    }
    let (w, h, cols, frames) = STEAM;
    // each seed is another moment, every second one is turned over
    let x = if (seed * 0.5).fract().abs() >= 0.5 { 1.0 - x } else { x };
    let t = (phase + seed * 0.381_966).rem_euclid(1.0) * frames as f32;
    let (a, k) = ((t as i32) % frames, t.fract());
    let b = (a + 1) % frames;
    let (px, py) = (x * w as f32 - 0.5, y * h as f32 - 0.5);
    let (ix, iy) = (px.floor(), py.floor());
    let (wx, wy) = (smooth_weights(px - ix), smooth_weights(py - iy));
    let mut out = 0.0;
    for (j, wy) in wy.iter().enumerate() {
        for (i, wx) in wx.iter().enumerate() {
            let (qx, qy) = (ix as i32 + i as i32 - 1, iy as i32 + j as i32 - 1);
            if qx < 0 || qy < 0 || qx >= w || qy >= h {
                continue;
            }
            // four moments to a dot
            let get = |f: i32| {
                let c = f / 4;
                let at = (c / cols * h + qy) as u32 * img.w + (c % cols * w + qx) as u32;
                (img.dots[at as usize] >> (f % 4 * 8) & 255) as f32 / 255.0
            };
            out += (get(a) * (1.0 - k) + get(b) * k) * (wx * wy);
        }
    }
    out
}

/// Lay a film over a dot.
#[inline]
pub fn lay(d: &mut Dot, f: &Film, item: u32) {
    let keep = 1.0 - f.c.w;
    d.paint = d.paint * keep + f.c.truncate();
    // additive light has no solidity but still shines
    d.light = d.light * keep + f.c.truncate() * f.light;
    if f.c.w > 0.5 {
        d.id = item;
    }
}

/// Draw sheets over rows `y0..` of a picture `w` dots wide.
pub fn paint(list: &[Sheet], images: &[&Image], dots: &mut [Dot], w: u32, y0: u32) {
    let rows = dots.len() as u32 / w;
    paint_square(list, images, dots, (0, y0, w, y0 + rows));
}

/// Draw sheets over the part of the picture that `dots` holds: left, top, right, bottom.
pub fn paint_square(list: &[Sheet], images: &[&Image], dots: &mut [Dot], (x0, y0, x1, y1): (u32, u32, u32, u32)) {
    for s in list {
        paint_one(s, images, dots, (x0, y0, x1, y1));
    }
}

/// The dots a sheet can touch: left, top, right, bottom.
pub fn frame_of(s: &Sheet) -> [u32; 4] {
    [s.edge[0] as u32, s.edge[1] as u32, s.edge[2].ceil() as u32, s.edge[3].ceil() as u32]
}

/// A hoop shows only near its line: the middle, the radius and how near, in dots.
pub fn line_of(s: &Sheet) -> Option<(Vec2, f32, f32)> {
    if s.kind != FlatKind::Hoop as u32 {
        return None;
    }
    let c = corners(s);
    let wide = [c[0].distance(c[1]), c[1].distance(c[2])];
    // seen from the side it is no circle
    if (wide[0] - wide[1]).abs() > 0.5 {
        return None;
    }
    let per = wide[0] / (2.0 * s.half[0]);
    Some(((c[0] + c[2]) * 0.5, (s.half[0] - 2.0 * s.p) * per, 15.0 * s.p * per))
}

/// Add the part of a sheet that is seen through a clear solid: what lies between
/// its surface and the next solid one.
fn through(s: &Sheet, images: &[&Image], d: &Dot, x: f32, y: f32, f: &mut Film) {
    let (x, y) = (x + d.off.x, y + d.off.y);
    let far = look(s, images, x, y, d.deep);
    let near = look(s, images, x, y, d.depth);
    let c = far.c - near.c;
    // it covers what was behind, and the solid's own light stays in front of it
    f.c += (c.truncate() * d.clear + d.body * c.w).extend(c.w);
    f.light = f.light.max(far.light * d.clear);
}

pub fn paint_one(s: &Sheet, images: &[&Image], dots: &mut [Dot], (x0, y0, x1, y1): (u32, u32, u32, u32)) {
    let wide = (x1 - x0) as usize;
    let [left, top, right, bottom] = frame_of(s);
    for y in top.max(y0)..bottom.min(y1) {
        let row = (y - y0) as usize * wide;
        for x in left.max(x0)..right.min(x1) {
            let d = &mut dots[row + (x - x0) as usize];
            let mut f = look(s, images, x as f32 + 0.5, y as f32 + 0.5, d.depth);
            if d.clear > 0.0 {
                through(s, images, d, x as f32 + 0.5, y as f32 + 0.5, &mut f);
            }
            if f.c != Vec4::ZERO {
                lay(d, &f, s.item);
            }
        }
    }
}

/// Corners on the screen, in dots.
fn corners(s: &Sheet) -> [Vec2; 4] {
    // invert the map: own place to the screen
    let m = Mat3::from_cols(Vec3::from_slice(&s.to[0][..3]), Vec3::from_slice(&s.to[1][..3]), Vec3::from_slice(&s.to[2][..3])).transpose().inverse();
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
        let p = m * Vec3::new(x * s.half[0], y * s.half[1], 1.0);
        p.truncate() / p.z
    })
}

fn apart(a: &[Vec2; 4], b: &[Vec2; 4]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

/// What a thing is, whatever its place in the scene's list of items, and how many
/// like it came before: the same thing at another moment has the same key.
type Key = (u32, u32, [u32; 3], u32);

fn keys(l: &[Sheet]) -> HashMap<Key, u32> {
    let mut seen: HashMap<Key, u32> = HashMap::with_capacity(16);
    let mut out = HashMap::with_capacity(l.len());
    for (i, s) in l.iter().enumerate() {
        let mut key = (s.kind, s.tex, [s.half[0], s.half[1], s.seed].map(f32::to_bits), 0);
        let n = seen.entry(key).or_insert(0);
        key.3 = *n;
        *n += 1;
        out.insert(key, i as u32);
    }
    out
}

/// How far the corners of each sheet go from one list to the other, in dots.
pub fn travel(a: &[Sheet], b: &[Sheet]) -> Vec<f32> {
    let (then, here) = (keys(a), keys(b));
    // when one of many alike came or went, nobody knows which: leave them out
    let many = |m: &HashMap<Key, u32>| m.keys().fold(HashMap::new(), |mut n: HashMap<_, u32>, k| {
        *n.entry((k.0, k.1, k.2)).or_default() += 1;
        n
    });
    let (na, nb) = (many(&then), many(&here));
    then.par_iter()
        .filter(|(k, _)| na.get(&(k.0, k.1, k.2)) == nb.get(&(k.0, k.1, k.2)))
        .filter_map(|(key, i)| Some(apart(&corners(&a[*i as usize]), &corners(&b[*here.get(key)? as usize]))))
        .collect()
}

/// Between the moments of a frame most flat things stay where they are, or go so
/// little that nobody can see it. Make those exactly the same in all lists, with
/// the colour they have on average, and say for each sheet whether it is one of
/// them: it can then be drawn once.
pub fn settle(lists: &mut [Vec<Sheet>]) -> Vec<Vec<bool>> {
    let mut fixed: Vec<Vec<bool>> = lists.iter().map(|l| vec![false; l.len()]).collect();
    if lists.len() < 2 {
        return fixed;
    }
    let maps: Vec<HashMap<Key, u32>> = lists.par_iter().map(|l| keys(l)).collect();
    let mid = lists.len() / 2;
    let calm: Vec<(Vec<u32>, Sheet)> = maps[mid]
        .par_iter()
        .filter_map(|(key, i)| {
            let me = lists[mid][*i as usize];
            let soft = [FlatKind::Puff, FlatKind::Steam, FlatKind::Light].iter().any(|k| *k as u32 == me.kind);
            let own = corners(&me);
            // smoke has nothing sharp in it, and thin smoke is hardly seen at all
            let far = if soft { (0.06 * me.half[0] / me.pitch[0].max(1e-9)).max(1.0) * (0.1 / me.color[3].max(1e-3)).max(1.0) } else { 0.35 };
            let mut at = Vec::with_capacity(lists.len());
            let mut color = Vec4::ZERO;
            for (l, m) in lists.iter().zip(&maps) {
                let i = *m.get(key)?;
                let s = &l[i as usize];
                let same = (s.level - me.level).abs() < 0.05
                    && (s.glow - me.glow).abs() < 0.05
                    && (0..4).all(|k| (s.color[k] - me.color[k]).abs() < 0.08)
                    && (0..3).all(|k| (s.shine[k] - me.shine[k]).abs() < 0.004)
                    // steam changes shape all the time, but slowly
                    && (s.p == me.p || me.kind == FlatKind::Steam as u32);
                if !same || apart(&own, &corners(s)) > far {
                    return None;
                }
                color += Vec4::from(s.color);
                at.push(i);
            }
            Some((at, Sheet { color: (color / lists.len() as f32).into(), ..me }))
        })
        .collect();
    for (at, s) in calm {
        for ((l, f), i) in lists.iter_mut().zip(&mut fixed).zip(at) {
            let old = &mut l[i as usize];
            *old = Sheet { item: old.item, ..s };
            f[i as usize] = true;
        }
    }
    fixed
}
