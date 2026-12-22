//! Pictures without a screen or a graphics card.
//!
//! `draft` is quick and looks the same as the live window (same formulas as the
//! shader). `fine` follows light around the scene: soft shadows, colour bouncing
//! from one thing to another, real reflections.

use crate::field::{Beam, Body, Bounds, Field, Grid};
use crate::film;
use crate::world::{Camera, Mat, World, linear_to_srgb};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use std::sync::Arc;

/// `Picture::ids` for a dot where there is no shape.
pub const NOTHING: u32 = u32::MAX;
pub const GROUND: u32 = u32::MAX - 1;

/// The sky lights things less than it shines into the camera, so that the
/// background keeps the colour it was given and shapes are not washed out.
pub const FILL: f32 = 0.6;

/// Space between letters on flat pictures.
const GAP: f32 = 0.3;
/// How strongly clear things bend what is behind them.
pub const LENS: f32 = 0.35;

#[derive(Clone, Debug)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<[u8; 3]>,
    /// Which item each dot shows.
    pub ids: Vec<u32>,
}

/// A world ready to be looked at.
pub struct Stage {
    pub world: Arc<World>,
    pub body: Body,
    pub bounds: Bounds,
    /// The size the look depends on: shading distances, the edge of the ground.
    pub size: f32,
}

/// Six ways to walk around a model.
pub const SIDES: [(&str, Vec3); 6] = [
    ("front", Vec3::new(0.0, 0.12, 1.0)),
    ("right", Vec3::new(1.0, 0.12, 0.0)),
    ("back", Vec3::new(0.0, 0.12, -1.0)),
    ("left", Vec3::new(-1.0, 0.12, 0.0)),
    ("top", Vec3::new(0.0, 1.0, 0.001)),
    ("corner", Vec3::new(0.75, 0.45, 1.0)),
];

#[derive(Clone, Copy)]
struct Dot {
    p: Vec3,
    n: Vec3,
    mat: Mat,
    id: u32,
    t: f32,
}

/// What reaches a point: how open it is, and how much of each light it sees,
/// the sun first. Below zero: not asked, that light is behind the surface.
#[derive(Clone, Copy)]
struct Seen {
    open: f32,
    lights: [f32; 9],
}

impl Stage {
    pub fn new(world: impl Into<Arc<World>>, grid: u32) -> Stage {
        let world = world.into();
        let field = Field::new(&world);
        Self::with(world, field, grid)
    }

    pub fn with(world: Arc<World>, field: Field, grid: u32) -> Stage {
        Self::of(world, Body::new(field, grid))
    }

    fn of(world: Arc<World>, body: Body) -> Stage {
        let bounds = body.field.bounds.unwrap_or(Bounds { min: Vec3::ZERO, max: Vec3::ONE });
        let size = bounds.size().max_element().max(1e-3);
        Stage { world, body, bounds, size }
    }

    /// The moments of one frame. Things move little between them, so all but the
    /// first share one grid, made to hold for each. The first is drawn in full:
    /// a grid of its own pays off. Unless `whole`, the others get no grid at all:
    /// `film::frame` finds its way without and takes the light from the first.
    pub fn moments(worlds: Vec<World>, grid: u32, whole: bool) -> Vec<Stage> {
        let mut fields = worlds.par_iter().map(Field::new).collect::<Vec<_>>().into_iter();
        let mut worlds = worlds.into_iter();
        let mut out = vec![Self::with(worlds.next().expect("a frame has a moment").into(), fields.next().unwrap(), grid)];
        let mut fields: Vec<Field> = fields.collect();
        let shared = if whole {
            fields.split_first_mut().and_then(|(first, rest)| {
                let one = !rest.is_empty() && first.sweep(&rest.iter().collect::<Vec<_>>(), 0.35);
                one.then(|| (Arc::new(Grid::new(first, grid)), first.bounds))
            })
        } else {
            Some((Arc::default(), None))
        };
        let rest: Vec<(World, Field)> = worlds.zip(fields).collect();
        out.par_extend(rest.into_par_iter().map(|(w, mut field)| {
            let grid = match &shared {
                Some((g, bounds)) => {
                    field.bounds = bounds.or(field.bounds);
                    g.clone()
                }
                None => Arc::new(Grid::new(&field, grid)),
            };
            Self::of(w.into(), Body { field, grid })
        }));
        // the look must not change from moment to moment
        let (bounds, size) = (out[0].bounds, out[0].size);
        for s in &mut out {
            (s.bounds, s.size) = (bounds, size);
        }
        out
    }

    /// Several frames in a row for the graphics card, each with all its moments. Making
    /// a grid is most of the processor's work, and in ads many things stand still: while
    /// little moves, one grid is made for as many of these frames as it can hold.
    pub fn frames(all: Vec<Vec<World>>) -> Vec<Vec<Stage>> {
        let fields: Vec<Vec<Field>> = all.par_iter().map(|f| f.par_iter().map(Field::new).collect()).collect();
        let cells: Vec<u32> = all.iter().map(|f| cells_for(&f[0], true)).collect();
        // halves, until each part holds together; a frame that does not goes the other way
        let mut parts: Vec<std::ops::Range<usize>> = std::iter::once(0..all.len()).collect();
        let mut done: Vec<(std::ops::Range<usize>, Option<Field>)> = Vec::new();
        while let Some(r) = parts.pop() {
            let mut first = fields[r.start][0].clone();
            let rest: Vec<&Field> = fields[r.clone()].iter().flatten().skip(1).collect();
            let most = if r.len() > 1 { 0.1 } else { 0.2 };
            if cells[r.clone()].iter().all(|c| *c == cells[r.start]) && (rest.is_empty() || first.sweep(&rest, most)) {
                done.push((r, Some(first)));
            } else if r.len() == 1 {
                done.push((r, None));
            } else {
                let mid = r.start + r.len() / 2;
                parts.extend([mid..r.end, r.start..mid]);
            }
        }
        done.sort_by_key(|(r, _)| r.start);
        let grids: Vec<Option<(Arc<Grid>, Option<Bounds>)>> =
            done.par_iter().map(|(r, f)| f.as_ref().map(|f| (Arc::new(Grid::new(f, cells[r.start])), f.bounds))).collect();
        let shared = done.iter().zip(&grids).flat_map(|((r, _), g)| r.clone().map(move |_| g.clone()));
        let list: Vec<_> = all.into_iter().zip(fields).zip(cells).zip(shared).collect();
        list.into_par_iter()
            .map(|(((worlds, fields), cells), grid)| {
                let Some((grid, hull)) = grid else { return Self::moments(worlds, cells, true) };
                // the look depends on the frame alone, not on what it shares a grid with
                let own = fields[0].bounds;
                let mut out: Vec<Stage> = worlds
                    .into_iter()
                    .zip(fields)
                    .map(|(w, mut field)| {
                        field.bounds = own;
                        let mut s = Self::of(w.into(), Body { field, grid: grid.clone() });
                        s.body.field.bounds = hull;
                        s
                    })
                    .collect();
                out.shrink_to_fit();
                out
            })
            .collect()
    }

    /// The scene's own camera, or one that fits everything in. A scene made for a
    /// screen is seen whole whatever shape the picture has: what is too wide shows
    /// more on the sides.
    pub fn camera(&self, aspect: f32) -> Camera {
        let Some(mut cam) = self.world.camera else { return self.fit(Vec3::new(0.45, 0.3, 1.0), aspect) };
        if let Some((w, h)) = self.world.finish.size {
            cam.lens *= (w as f32 / h as f32 / aspect).min(1.0);
        }
        cam
    }

    /// Look at the whole model from a direction.
    pub fn fit(&self, from: Vec3, aspect: f32) -> Camera {
        let lens = 55.0;
        let look = self.bounds.center();
        let mut cam = Camera { from: look + from.normalize(), look, lens };
        let (r, u, f, k) = cam.basis();
        let mut far = 0.0f32;
        for i in 0..8 {
            let pick = |b: i32, lo: f32, hi: f32| if i & b == 0 { lo } else { hi };
            let c = Vec3::new(
                pick(1, self.bounds.min.x, self.bounds.max.x),
                pick(2, self.bounds.min.y, self.bounds.max.y),
                pick(4, self.bounds.min.z, self.bounds.max.z),
            ) - look;
            let side = c.dot(r).abs() / k;
            let tall = c.dot(u).abs() / (k / aspect);
            far = far.max(side.max(tall) * 1.12 - c.dot(f));
        }
        cam.from = look + from.normalize() * far.max(self.size * 0.1);
        cam
    }

    pub fn sky(&self, d: Vec3) -> Vec3 {
        let x = ((d.y + 0.08) / 0.75).clamp(0.0, 1.0);
        self.world.sky_bottom.lerp(self.world.sky_top, x * x * (3.0 - 2.0 * x))
    }

    /// What is seen where there is nothing, as a picture file has it.
    fn empty(&self, lens: &Lens, d: Vec3) -> Vec3 {
        let w = &*self.world;
        if let Some(v) = w.finish.bare {
            return Vec3::splat(v);
        }
        if !w.backdrop() {
            return film::encode(tone(self.sky(d)));
        }
        let down = 0.5 - d.dot(lens.u) / (d.dot(lens.f) * lens.cone * lens.h);
        film::encode(w.sky_top.min(Vec3::ONE)).lerp(film::encode(w.sky_bottom.min(Vec3::ONE)), down.clamp(0.0, 1.0))
    }

    /// On a screen there is nothing around that metal could mirror but the backdrop.
    /// So it stands in a studio: a wide soft light above, a weaker one in front,
    /// some light from below, and dark in between.
    fn studio(&self, r: Vec3, rough: f32) -> Vec3 {
        if self.world.finish.size.is_none() {
            return Vec3::ZERO;
        }
        let soft = |a: f32, b: f32, v: f32| {
            let x = ((v - a + rough * 0.5) / (b - a + rough)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        self.world.sun.light * (0.7 * soft(0.1, 0.55, r.y) + 0.4 * soft(0.55, 1.0, r.z) + 0.2 * soft(0.25, 0.8, -r.y))
    }

    fn hit(&self, o: Vec3, d: Vec3, t0: f32, cone: f32) -> Option<Dot> {
        let ground = self.world.ground.and_then(|g| {
            let t = (g.y - o.y) / d.y;
            (t > 0.0 && t.is_finite()).then_some((t, g))
        });
        let far = ground.map_or(f32::MAX, |g| g.0);
        if self.body.field.code.is_empty() {
            // an empty scene still has its ground
        } else if let Some(h) = self.body.trace(o, d, t0, far, cone) {
            let e = (cone * h.t * 0.7).max(self.body.grid.cell * 0.01).min(self.body.grid.cell * 0.08);
            let s = self.body.surf(h.p);
            return Some(Dot { p: h.p, n: self.body.normal(h.p, e), mat: s.mat, id: s.item, t: h.t });
        }
        let (t, g) = ground?;
        let p = o + d * t;
        Some(Dot { p, n: Vec3::Y, mat: Mat { color: g.color, rough: g.rough, metal: 0.0, glow: 0.0, clear: 0.0 }, id: GROUND, t })
    }

    /// What is seen at a dot of a picture: the item and the point on its surface.
    pub fn pick(&self, cam: &Camera, w: u32, h: u32, x: f32, y: f32) -> Option<(u32, Vec3)> {
        let lens = Lens::new(cam, w, h);
        let dot = self.hit(cam.from, lens.ray(x, y), 0.0, lens.cone)?;
        (dot.id != GROUND).then_some((dot.id, dot.p))
    }

    /// The ground melts into the sky with distance: no hard horizon.
    fn haze(&self, dot: &Dot) -> f32 {
        if dot.id != GROUND {
            return 0.0;
        }
        let c = self.bounds.center();
        let r = Vec2::new(dot.p.x - c.x, dot.p.z - c.z).length() / self.size;
        let x = ((r - 1.5) / 7.0).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }

    // ------------------------------------------------------------ quick look

    /// 1 in full light, 0 in full shadow. `soft` is the light's angular size.
    fn shadow(&self, o: Vec3, l: Vec3, soft: f32, far: f32) -> f32 {
        let g = &self.body.grid;
        let inv = l.recip();
        let (a, b) = ((g.min - o) * inv, (g.max() - o) * inv);
        let start = g.cell * 0.05;
        let mut t = a.min(b).max_element().max(start);
        let end = a.max(b).min_element().min(far);
        let mut lit = 1.0f32;
        for _ in 0..96 {
            if t >= end {
                break;
            }
            let wide = soft.max(0.004) * t;
            let d = self.body.free(o + l * t, wide);
            lit = lit.min(0.5 + 0.5 * d / wide);
            if lit <= 0.0 {
                return 0.0;
            }
            // small steps where the edge of the shadow is, or it comes out in stripes
            let step = if d < wide * 2.0 { 0.5 } else { 1.0 };
            t += (d.abs() * step).max(g.cell * 0.12);
        }
        lit * lit * (3.0 - 2.0 * lit)
    }

    /// How open the surroundings of a point are, 0..1.
    fn open(&self, p: Vec3, n: Vec3) -> f32 {
        let reach = self.size * 0.09;
        let (mut shut, mut w) = (0.0, 1.0);
        for i in 1..=5 {
            let h = reach * i as f32 / 5.0;
            shut += (h - self.body.free(p + n * h, h)).max(0.0) * w;
            w *= 0.72;
        }
        let ground = self.world.ground.map_or(1.0, |g| {
            if n.y >= 0.0 { 1.0 } else { 1.0 + n.y * 0.5 * (1.0 - ((p.y - g.y) / reach / 3.0).clamp(0.0, 1.0)) }
        });
        ground / (1.0 + 1.5 * shut / reach)
    }

    /// The light number `k` at a point: towards it, how strong, how large it looks, how far.
    fn light(&self, k: usize, p: Vec3) -> (Vec3, Vec3, f32, f32) {
        if k == 0 {
            let sun = &self.world.sun;
            return (sun.dir, sun.light, sun.soft, f32::MAX);
        }
        let lamp = &self.world.lamps[k - 1];
        let to = lamp.at - p;
        let dist = to.length().max(1e-4);
        (to / dist, lamp.light / (dist * dist).max(lamp.radius * lamp.radius), lamp.radius / dist, dist)
    }

    /// The dear part of lighting a point: rays to every light and around it.
    fn seen(&self, dot: &Dot) -> Seen {
        let mut out = Seen { open: self.open(dot.p, dot.n), lights: [-1.0; 9] };
        for (k, l) in out.lights.iter_mut().enumerate().take(1 + self.world.lamps.len()) {
            *l = self.reach(k, dot);
        }
        out
    }

    /// How much of light `k` reaches a point; below zero when it is behind the surface.
    fn reach(&self, k: usize, dot: &Dot) -> f32 {
        let (l, light, soft, far) = self.light(k, dot.p);
        if dot.n.dot(l) > 0.0 && light.max_element() > 0.0 {
            self.shadow(dot.p + dot.n * self.body.grid.cell * 0.05, l, soft, far)
        } else {
            -1.0
        }
    }

    /// The light a point sends to the camera: from inside the surface, thrown back
    /// at once, and how much the surface throws back of what comes head on.
    fn quick(&self, d: Vec3, dot: &Dot, seen: &Seen) -> (Vec3, Vec3, f32) {
        let Dot { p, n, mat, .. } = dot;
        let v = -d;
        let open = seen.open;
        let nv = n.dot(v).max(0.0);
        let f0 = Vec3::splat(0.04).lerp(mat.color, mat.metal);
        let diffuse = mat.color * (1.0 - mat.metal);
        // light from the sky above and from the ground below
        let up = 0.5 + 0.5 * n.y;
        let floor = self.world.ground.map_or(self.world.sky_bottom, |g| g.color * 0.75);
        let around = floor.lerp(self.world.sky_top.lerp(self.world.sky_bottom, 0.5), up) * FILL;
        let mut out = diffuse * around * open;
        let r = d - *n * 2.0 * d.dot(*n);
        let edge = (1.0 - nv).powi(5) * (1.0 - mat.rough);
        let f = f0 + (Vec3::ONE - f0) * edge;
        let mirror = if r.y >= 0.0 { self.sky(r) } else { floor.lerp(self.sky(r), (1.0 + r.y * 4.0).max(0.0)) };
        let mirror = mirror.lerp(around / FILL, mat.rough);
        let mut shine = f * (mirror + self.studio(r, mat.rough) * mat.metal) * FILL * open;
        for (k, s) in seen.lights.iter().enumerate().filter(|(_, s)| **s > 0.0) {
            let (l, light, ..) = self.light(k, *p);
            let nl = n.dot(l);
            if nl > 0.0 {
                out += diffuse * light * nl * *s;
                shine += gloss(*n, v, l, mat.rough, f0) * light * nl * *s;
            }
        }
        (out + mat.color * mat.glow, shine, f.max_element())
    }

    pub fn lens(&self, cam: &Camera, w: u32, h: u32) -> Lens {
        Lens::new(cam, w, h)
    }

    /// What the ray through a point of the picture finds: solid shapes, ground or sky.
    pub fn solid(&self, lens: &Lens, cam: &Camera, x: f32, y: f32) -> film::Dot {
        let d = lens.ray(x, y);
        self.colour(lens, cam, d, self.hit(cam.from, d, 0.0, lens.cone), None, 0)
    }

    /// `layer`: how many clear things are in front.
    fn colour(&self, lens: &Lens, cam: &Camera, d: Vec3, hit: Option<Dot>, seen: Option<&Seen>, layer: u32) -> film::Dot {
        let Some(dot) = hit else {
            return film::Dot { paint: self.empty(lens, d), depth: film::DEEP, id: NOTHING, ..film::Dot::EMPTY };
        };
        let haze = self.haze(&dot);
        let (inside, shine, edge) = match seen {
            _ if haze >= 1.0 => (Vec3::ZERO, Vec3::ZERO, 0.0),
            Some(s) => self.quick(d, &dot, s),
            None => self.quick(d, &dot, &self.seen(&dot)),
        };
        let clear = dot.mat.clear * (1.0 - dot.mat.metal) * (1.0 - edge) * (1.0 - haze);
        let c = (inside + shine).lerp(self.sky(Vec3::new(d.x, 0.0, d.z).normalize()), haze);
        let mut out = film::Dot {
            paint: film::encode(tone(c)),
            depth: dot.t * d.dot(lens.f),
            light: dot.mat.color * dot.mat.glow * (1.0 - haze),
            id: dot.id,
            ..film::Dot::EMPTY
        };
        if clear > 0.004 {
            // what it throws back stays, the rest gives way to what is behind
            out.paint -= film::encode(tone(inside)) * clear;
            self.behind(lens, cam, d, dot.p, dot.n, clear, &mut out, layer);
        }
        out
    }

    /// Where a ray that meets a clear body at `p`, `depth` away from the camera,
    /// goes on behind it, and how far aside. The body bends the view as a lens does,
    /// by how thick it is there and how much its surface leans.
    fn past(&self, lens: &Lens, d: Vec3, p: Vec3, n: Vec3, depth: f32) -> (Vec3, Vec3) {
        let tiny = self.body.grid.cell * 1e-3;
        // a ray stops up to half a dot before the surface
        let dot = lens.cone * depth;
        let leave = |from: Vec3| {
            let mut t = dot / n.dot(-d).max(0.2) + tiny;
            for _ in 0..64 {
                let f = -self.body.dist(from + d * t);
                if f < tiny {
                    break;
                }
                t += f.max(tiny * 4.0);
            }
            t
        };
        let thick = leave(p);
        let shift = (n - lens.f * n.dot(lens.f)) * (thick * -LENS);
        // aside it may still be inside
        let o = p + d * thick + shift;
        (o + d * (leave(o) + dot), shift)
    }

    /// What the ray `d` from `o` hits, behind something clear.
    fn next(&self, lens: &Lens, cam: &Camera, o: Vec3, d: Vec3) -> Option<Dot> {
        // the way to it counts from the camera
        self.hit(o, d, 0.0, lens.cone).map(|q| Dot { t: (q.p - cam.from).dot(lens.f) / d.dot(lens.f), ..q })
    }

    /// Add what shows through the clear body in `out`.
    #[allow(clippy::too_many_arguments)]
    fn behind(&self, lens: &Lens, cam: &Camera, d: Vec3, p: Vec3, n: Vec3, clear: f32, out: &mut film::Dot, layer: u32) {
        let (o, shift) = self.past(lens, d, p, n, out.depth);
        let next = if layer < 2 { self.next(lens, cam, o, d) } else { None };
        out.body = out.paint;
        out.clear = clear;
        out.deep = next.as_ref().map_or(film::DEEP, |q| q.t * d.dot(lens.f));
        out.off = Vec2::new(shift.dot(lens.r), -shift.dot(lens.u)) / (lens.cone * out.depth.max(1e-6));
        let back = self.colour(lens, cam, d, next, None, layer + 1);
        out.paint += back.paint * clear;
        out.light += back.light * clear;
    }

    /// The whole picture, one ray a dot. Shadows change slowly from dot to dot:
    /// they are found for every other one, and in between only where those differ.
    pub fn solids(&self, cam: &Camera, w: u32, h: u32) -> Vec<film::Dot> {
        let lens = Lens::new(cam, w, h);
        let ray = |i: usize| lens.ray((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        if self.body.field.code.is_empty() && self.world.ground.is_none() {
            return (0..(w * h) as usize).into_par_iter().with_min_len(4096).map(|i| self.colour(&lens, cam, ray(i), None, None, 0)).collect();
        }
        // rays of a small square go through the empty space in front of the scene together
        const S: u32 = 8;
        let sw = w.div_ceil(S);
        let clear: Vec<f32> = (0..sw * h.div_ceil(S))
            .into_par_iter()
            .with_min_len(16)
            .map(|i| {
                let d = lens.ray((i % sw * S + S / 2) as f32, (i / sw * S + S / 2) as f32);
                self.body.clear(cam.from, d, lens.cone * S as f32 * 0.75)
            })
            .collect();
        let hits: Vec<Option<Dot>> = (0..(w * h) as usize)
            .into_par_iter()
            .with_min_len(256)
            .map(|i| self.hit(cam.from, ray(i), clear[(i as u32 / w / S * sw + i as u32 % w / S) as usize], lens.cone))
            .collect();
        // columns and rows with even numbers, and the last ones
        let (cw, ch) = (w / 2 + 1, h / 2 + 1);
        let place = |cx: u32, cy: u32| ((cy * 2).min(h - 1) * w + (cx * 2).min(w - 1)) as usize;
        let far = |dot: &Dot| self.haze(dot) >= 1.0;
        let coarse: Vec<Option<Seen>> = (0..cw * ch)
            .into_par_iter()
            .with_min_len(64)
            .map(|i| hits[place(i % cw, i / cw)].as_ref().filter(|d| !far(d)).map(|d| self.seen(d)))
            .collect();
        let near = |a: &Dot, b: &Dot| a.id == b.id && a.n.dot(b.n) > 0.95 && (a.t - b.t).abs() < a.t * lens.cone * 8.0;
        (0..(w * h) as usize)
            .into_par_iter()
            .with_min_len(128)
            .map(|i| {
                let (x, y) = (i as u32 % w, i as u32 / w);
                let Some(dot) = &hits[i] else { return self.colour(&lens, cam, ray(i), None, None, 0) };
                if far(dot) {
                    return self.colour(&lens, cam, ray(i), Some(*dot), Some(&Seen { open: 1.0, lights: [0.0; 9] }), 0);
                }
                let (cx, cy) = (x / 2, y / 2);
                let (ox, oy) = (x % 2, y % 2);
                let mut seen: Option<Seen> = None;
                if ox + oy == 0 {
                    seen = coarse[(cy * cw + cx) as usize];
                } else {
                    let mut mean = Seen { open: 0.0, lights: [0.0; 9] };
                    let (mut lo, mut hi) = ([f32::MAX; 10], [f32::MIN; 10]);
                    let mut fits = true;
                    let n = (1 + ox) * (1 + oy);
                    for k in 0..n {
                        let (a, b) = if ox == 0 { (0, k) } else { (k % 2, k / 2) };
                        let (Some(q), Some(s)) = (&hits[place(cx + a, cy + b)], &coarse[((cy + b) * cw + cx + a) as usize]) else {
                            fits = false;
                            break;
                        };
                        fits &= near(dot, q);
                        mean.open += s.open / n as f32;
                        (lo[9], hi[9]) = (lo[9].min(s.open), hi[9].max(s.open));
                        for l in 0..9 {
                            mean.lights[l] += s.lights[l] / n as f32;
                            (lo[l], hi[l]) = (lo[l].min(s.lights[l]), hi[l].max(s.lights[l]));
                        }
                    }
                    if fits {
                        // ask again only for what differs around this dot
                        for l in 0..=self.world.lamps.len() {
                            if hi[l] - lo[l] >= 0.05 {
                                mean.lights[l] = self.reach(l, dot);
                            }
                        }
                        if hi[9] - lo[9] >= 0.05 {
                            mean.open = self.open(dot.p, dot.n);
                        }
                        seen = Some(mean);
                    }
                }
                self.colour(&lens, cam, ray(i), Some(*dot), seen.as_ref(), 0)
            })
            .collect()
    }

    /// Everything that dots `x0..x1`, `y0..y1` of the picture can meet; `wide` is an
    /// earlier answer for a larger part.
    pub fn beam(&self, cam: &Camera, lens: &Lens, (x0, y0, x1, y1): (u32, u32, u32, u32), wide: Option<&Beam>) -> Beam {
        let f = &self.body.field;
        if f.code.is_empty() {
            return Beam::default();
        }
        let d = lens.ray((x0 + x1) as f32 * 0.5, (y0 + y1) as f32 * 0.5);
        let far = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .into_iter()
            .map(|(x, y)| {
                let c = lens.ray(x as f32, y as f32);
                (c / c.dot(d).max(1e-3)).distance(d)
            })
            .fold(0.0, f32::max);
        match wide {
            Some(w) => w.narrow(f, cam.from, d, far),
            None => Beam::new(f, &f.code, cam.from, d, far),
        }
    }

    /// Only what is hit. `mid` is the ray in the middle of the beam.
    pub fn touch<'b>(&self, cam: &Camera, lens: &Lens, beam: &'b Beam, mid: Vec3, d: Vec3) -> Option<Touch<'b>> {
        let ground = self.world.ground.and_then(|g| {
            let t = (g.y - cam.from.y) / d.y;
            (t > 0.0 && t.is_finite()).then_some(t)
        });
        let f = &self.body.field;
        if let Some((h, code)) = beam.trace(f, cam.from, d, 1.0 / d.dot(mid), ground.unwrap_or(f32::MAX), lens.cone) {
            return Some(Touch { id: f.surf(code, h.p).item, p: h.p, t: h.t, code });
        }
        ground.map(|t| Touch { id: GROUND, p: cam.from + d * t, t, code: &[] })
    }

    /// The look of a point found by `touch`. What light reaches it is asked at
    /// `then` of `other`, the same scene a little earlier.
    pub fn show(&self, lens: &Lens, cam: &Camera, d: Vec3, q: &Touch, other: &Stage, then: Vec3) -> film::Dot {
        let (f, cell) = (&self.body.field, other.body.grid.cell);
        let mut dot = match self.world.ground {
            Some(g) if q.id == GROUND => Dot { p: q.p, n: Vec3::Y, mat: Mat { color: g.color, rough: g.rough, metal: 0.0, glow: 0.0, clear: 0.0 }, id: GROUND, t: q.t },
            _ => {
                let e = (lens.cone * q.t * 0.7).max(cell * 0.01).min(cell * 0.08);
                Dot { p: q.p, n: f.normal(q.code, q.p, e), mat: f.surf(q.code, q.p).mat, id: q.id, t: q.t }
            }
        };
        dot.p = then;
        // what is behind a clear thing is asked there too: only `other` has a grid
        other.colour(lens, cam, d, Some(dot), None, 0)
    }

    /// A dot where there is nothing.
    pub fn nothing(&self, lens: &Lens, cam: &Camera, d: Vec3) -> film::Dot {
        self.colour(lens, cam, d, None, None, 0)
    }

    /// The quick picture. `aa` x `aa` rays for each dot.
    pub fn draft(&self, cam: &Camera, w: u32, h: u32, aa: u32) -> Picture {
        film::frame(&[film::Moment { stage: self, cam: *cam }], w, h, aa * aa, 0)
    }

    // ----------------------------------------------------------- fine picture

    /// Follow light around: `rays` paths for each dot, then clean up the grain.
    pub fn fine(&self, cam: &Camera, w: u32, h: u32, rays: u32, seed: u32) -> Picture {
        film::fine(&[film::Moment { stage: self, cam: *cam }], w, h, rays, seed)
    }

    pub fn fine_dots(&self, cam: &Camera, w: u32, h: u32, rays: u32, seed: u32) -> Vec<film::Dot> {
        let lens = Lens::new(cam, w, h);
        let see_through = self.body.field.mats.iter().any(|m| m.clear > 0.0);
        #[derive(Clone, Copy)]
        struct Sample {
            light: Vec3,
            color: Vec3,
            n: Vec3,
            t: f32,
            id: u32,
            direct: Vec3,
            /// What shines by itself, for the halo.
            glow: Vec3,
            /// The backdrop of a screen, and the share of rays that see it.
            bare: Vec3,
            missed: f32,
        }
        let mut buf: Vec<Sample> = (0..w * h)
            .into_par_iter()
            .with_min_len(64)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut rng = Rng::new(i ^ seed.wrapping_mul(0x9E37_79B9));
                let shift = Vec2::new(rng.next(), rng.next());
                let mut s = Sample { light: Vec3::ZERO, color: Vec3::ZERO, n: Vec3::ZERO, t: 0.0, id: NOTHING, direct: Vec3::ZERO, glow: Vec3::ZERO, bare: Vec3::ZERO, missed: 0.0 };
                for k in 0..rays {
                    // evenly spread offsets inside the dot
                    let off = Vec2::new(
                        (shift.x + k as f32 * 0.754_877_7).fract(),
                        (shift.y + k as f32 * 0.569_840_3).fract(),
                    );
                    let d = lens.ray(x as f32 + off.x, y as f32 + off.y);
                    let mut hit = self.hit(cam.from, d, 0.0, lens.cone);
                    for deep in 0..4 {
                        // some of the rays go through what is clear, as evenly as they can
                        let Some(q) = hit.as_ref().filter(|q| q.mat.clear > 0.0) else { break };
                        let edge = 0.04 + 0.96 * (1.0 - q.n.dot(-d).clamp(0.0, 1.0)).powi(5) * (1.0 - q.mat.rough);
                        let dice = if deep == 0 { (shift.x * 7.3 + k as f32 * 0.618_034).fract() } else { rng.next() };
                        if dice >= q.mat.clear * (1.0 - q.mat.metal) * (1.0 - edge) {
                            break;
                        }
                        let (o, _) = self.past(&lens, d, q.p, q.n, q.t * d.dot(lens.f));
                        hit = self.next(&lens, cam, o, d);
                    }
                    let Some(dot) = hit else {
                        if self.world.backdrop() || self.world.finish.bare.is_some() {
                            // it keeps its colour, whatever the light
                            s.bare += film::decode(self.empty(&lens, d));
                            s.missed += 1.0;
                        } else {
                            s.direct += self.sky(d);
                        }
                        s.color += Vec3::ONE;
                        s.t += 1e5;
                        continue;
                    };
                    let haze = self.haze(&dot);
                    if k == 0 {
                        s.id = dot.id;
                    }
                    let glow = dot.mat.color * dot.mat.glow * (1.0 - haze);
                    s.direct += self.sky(Vec3::new(d.x, 0.0, d.z).normalize()) * haze + glow;
                    s.glow += glow;
                    s.n += dot.n;
                    s.t += dot.t;
                    s.color += dot.mat.color;
                    if haze < 1.0 {
                        // grain is cleaned with the surface's own colour taken out
                        let c = self.follow(d, &dot, &mut rng) * (1.0 - haze);
                        s.light += c / (dot.mat.color + 0.02);
                    }
                }
                let k = 1.0 / rays as f32;
                Sample { light: s.light * k, color: s.color * k, n: s.n.normalize_or_zero(), t: s.t * k, id: s.id, direct: s.direct * k, glow: s.glow * k, bare: s.bare * k, missed: s.missed * k }
            })
            .collect();

        // a dot much brighter than all its neighbours is grain, not light
        let lum: Vec<f32> = buf.iter().map(|s| luma(s.light)).collect();
        for y in 1..h as usize - 1 {
            for x in 1..w as usize - 1 {
                let i = y * w as usize + x;
                let around = [i - 1, i + 1, i - w as usize, i + w as usize, i - w as usize - 1, i - w as usize + 1, i + w as usize - 1, i + w as usize + 1];
                let most = around.iter().map(|&k| lum[k]).fold(0.0, f32::max) * 1.5 + 0.02;
                if lum[i] > most {
                    buf[i].light *= most / lum[i];
                }
            }
        }

        for step in [1i32, 2, 4, 8] {
            let from = &buf;
            let next: Vec<Vec3> = (0..(w * h) as i32)
                .into_par_iter()
                .with_min_len(256)
                .map(|i| {
                    let (x, y) = (i % w as i32, i / w as i32);
                    let me = from[i as usize];
                    let (mut sum, mut total) = (Vec3::ZERO, 0.0);
                    for dy in -2..=2i32 {
                        for dx in -2..=2i32 {
                            let (qx, qy) = (x + dx * step, y + dy * step);
                            if qx < 0 || qy < 0 || qx >= w as i32 || qy >= h as i32 {
                                continue;
                            }
                            let q = &from[(qy * w as i32 + qx) as usize];
                            let kernel = [0.375, 0.25, 0.0625][dx.unsigned_abs() as usize] * [0.375, 0.25, 0.0625][dy.unsigned_abs() as usize];
                            let wn = me.n.dot(q.n).max(0.0).powi(48);
                            let wt = (-(me.t - q.t).abs() / (me.t * lens.cone * step as f32 * 6.0 + 1e-6)).exp();
                            // light itself may change sharply: a shadow's edge
                            let grain = 3.0 / (rays as f32).sqrt() / step as f32;
                            let dl = (luma(me.light) - luma(q.light)).abs() / (luma(me.light) + luma(q.light) + 0.05);
                            let wl = (-(dl / grain).powi(2)).exp();
                            let k = kernel * wn * wt * wl;
                            sum += q.light * k;
                            total += k;
                        }
                    }
                    if total > 1e-6 { sum / total } else { me.light }
                })
                .collect();
            for (b, l) in buf.iter_mut().zip(next) {
                b.light = l;
            }
        }
        buf.par_iter()
            .enumerate()
            .map(|(i, s)| {
                let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
                let light = s.light * (s.color + 0.02) + s.direct;
                let paint = if s.missed > 0.0 {
                    let part = 1.0 - s.missed;
                    film::encode(if part > 1e-3 { tone(light / part) * part } else { Vec3::ZERO } + s.bare)
                } else {
                    film::encode(tone(light))
                };
                let dot = film::Dot {
                    paint,
                    depth: if s.id == NOTHING { film::DEEP } else { s.t * lens.ray(x, y).dot(lens.f) },
                    light: s.glow,
                    id: s.id,
                    ..film::Dot::EMPTY
                };
                if !see_through {
                    return dot;
                }
                // flat things behind something clear are laid over later: say where it is
                let q = self.solid(&lens, cam, x, y);
                if q.clear > 0.0 { film::Dot { paint: dot.paint, light: dot.light, ..q } } else { dot }
            })
            .collect()
    }

    /// Light that a surface sends towards the camera, its own glow left out.
    fn follow(&self, d: Vec3, first: &Dot, rng: &mut Rng) -> Vec3 {
        let mut out = Vec3::ZERO;
        let mut through = Vec3::ONE;
        let mut dir = d;
        let mut here = Dot { p: first.p, n: first.n, mat: first.mat, id: first.id, t: first.t };
        let lift = self.body.grid.cell * 0.03;
        for bounce in 0..4 {
            let (n, mat) = (here.n, here.mat);
            let n = if n.dot(dir) > 0.0 { (n - dir * n.dot(dir)).normalize_or(n) } else { n };
            let v = -dir;
            let o = here.p + n * lift;
            let f0 = Vec3::splat(0.04).lerp(mat.color, mat.metal);
            let diffuse = mat.color * (1.0 - mat.metal);

            let mut lit = Vec3::ZERO;
            let mut add = |l: Vec3, light: Vec3, far: f32| {
                let nl = n.dot(l);
                if nl > 0.0 && self.body.trace(o, l, 0.0, far, 1e-3).is_none() {
                    lit += (diffuse + gloss(n, v, l, mat.rough, f0)) * light * nl;
                }
            };
            // every light for the surface that is seen, one picked at random for the rest
            let lights = 1 + self.world.lamps.len();
            let one = (bounce > 0).then(|| ((rng.next() * lights as f32) as usize).min(lights - 1));
            for k in 0..lights {
                if one.is_some_and(|o| o != k) {
                    continue;
                }
                let more = if one.is_some() { lights as f32 } else { 1.0 };
                if k == 0 {
                    let sun = &self.world.sun;
                    if sun.light.max_element() > 0.0 {
                        add(in_cone(sun.dir, sun.soft, rng), sun.light * more, f32::MAX);
                    }
                } else {
                    let lamp = &self.world.lamps[k - 1];
                    let to = lamp.at + on_ball(rng) * lamp.radius - here.p;
                    let dist = to.length().max(1e-4);
                    add(to / dist, lamp.light * more / (dist * dist).max(lamp.radius * lamp.radius), dist);
                }
            }
            let lit = through * lit;
            // a rare very bright path would leave a speck
            out += if bounce == 0 { lit } else { lit.min(Vec3::splat(2.0)) };
            if bounce == 3 {
                break;
            }

            // where the light could have come from
            let nv = n.dot(v).clamp(0.0, 1.0);
            let f = f0 + (Vec3::ONE - f0) * (1.0 - nv).powi(5) * (1.0 - mat.rough * 0.7);
            let shine = luma(f) / (luma(f) + luma(diffuse) * (1.0 - luma(f)) + 1e-6);
            let shine = shine.clamp(0.08, 1.0);
            if rng.next() < shine {
                let a = mat.rough * mat.rough;
                let half = facet(n, v, a, rng);
                dir = (half * 2.0 * v.dot(half) - v).normalize();
                if dir.dot(n) <= 0.0 {
                    break;
                }
                let fh = f0 + (Vec3::ONE - f0) * (1.0 - v.dot(half).max(0.0)).powi(5);
                through *= fh * smith(n.dot(dir), a) / shine;
            } else {
                dir = (n + on_ball(rng) * 0.999).normalize();
                through *= diffuse * (Vec3::ONE - f) / (1.0 - shine);
            }
            let strong = through.max_element();
            if strong < 0.01 {
                break;
            }
            match self.hit(o, dir, 0.0, 2e-3) {
                None => {
                    out += through * (self.sky(dir) + self.studio(dir, 0.0) * here.mat.metal) * FILL;
                    break;
                }
                Some(next) => {
                    let haze = self.haze(&next);
                    if haze > 0.5 {
                        out += through * self.world.sky_bottom * FILL;
                        break;
                    }
                    out += (through * next.mat.color * next.mat.glow).min(Vec3::splat(3.0));
                    here = next;
                }
            }
        }
        out
    }
}

/// What a ray found: the item, the point, how far, and the program that is exact there.
pub struct Touch<'b> {
    pub id: u32,
    pub p: Vec3,
    pub t: f32,
    code: &'b [u32],
}

/// How finely to cut space for a scene. A crowded one is worth more cells: the
/// programs in them get short. A `live` picture must also build them every frame.
pub fn cells_for(w: &World, live: bool) -> u32 {
    let solid = w.items.iter().filter(|i| matches!(i.what, crate::world::What::Prim(_))).count();
    if solid == 0 {
        return 8;
    }
    let crowded = solid > 60;
    match (live, crowded) {
        (true, false) => 32,
        (true, true) | (false, false) => 64,
        (false, true) => 128,
    }
}

pub struct Lens {
    r: Vec3,
    u: Vec3,
    pub f: Vec3,
    /// Size of one dot at distance 1.
    pub cone: f32,
    w: f32,
    h: f32,
}

impl Lens {
    pub fn new(cam: &Camera, w: u32, h: u32) -> Lens {
        let (r, u, f, k) = cam.basis();
        Lens { r, u, f, cone: 2.0 * k / w as f32, w: w as f32, h: h as f32 }
    }
    /// Where a point of the world is in the picture.
    pub fn find(&self, cam: &Camera, p: Vec3) -> Option<Vec2> {
        let v = p - cam.from;
        let z = v.dot(self.f);
        (z > 0.0).then(|| Vec2::new(v.dot(self.r) / z / self.cone + self.w * 0.5, self.h * 0.5 - v.dot(self.u) / z / self.cone))
    }
    pub fn ray(&self, x: f32, y: f32) -> Vec3 {
        (self.f + self.r * (x - self.w * 0.5) * self.cone - self.u * (y - self.h * 0.5) * self.cone).normalize()
    }
}

/// Mirror-like part of the light (GGX).
fn gloss(n: Vec3, v: Vec3, l: Vec3, rough: f32, f0: Vec3) -> Vec3 {
    let h = (v + l).normalize_or(n);
    let a = (rough * rough).max(0.002);
    let (nh, nv, nl, vh) = (n.dot(h).max(0.0), n.dot(v).max(1e-3), n.dot(l).max(1e-3), v.dot(h).max(0.0));
    let q = nh * nh * (a * a - 1.0) + 1.0;
    let d = a * a / (q * q);
    let k = a * 0.5;
    let g = 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k));
    // light is given as if already divided by pi, hence no pi here
    (f0 + (Vec3::ONE - f0) * (1.0 - vh).powi(5)) * d * g
}

fn smith(nl: f32, a: f32) -> f32 {
    2.0 * nl / (nl + (a * a + (1.0 - a * a) * nl * nl).sqrt()).max(1e-6)
}

/// A random microfacet seen from `v` (Dupuy and Benyoub, 2023).
fn facet(n: Vec3, v: Vec3, a: f32, rng: &mut Rng) -> Vec3 {
    let (t, b) = n.any_orthonormal_pair();
    let w = Vec3::new(v.dot(t) * a, v.dot(b) * a, v.dot(n).max(1e-4)).normalize();
    let phi = std::f32::consts::TAU * rng.next();
    let z = (1.0 - rng.next()) * (1.0 + w.z) - w.z;
    let s = (1.0 - z * z).max(0.0).sqrt();
    let h = Vec3::new(s * phi.cos(), s * phi.sin(), z) + w;
    (t * h.x * a + b * h.y * a + n * h.z.max(1e-6)).normalize()
}

fn on_ball(rng: &mut Rng) -> Vec3 {
    let z = 1.0 - 2.0 * rng.next();
    let r = (1.0 - z * z).max(0.0).sqrt();
    let a = std::f32::consts::TAU * rng.next();
    Vec3::new(r * a.cos(), r * a.sin(), z)
}

fn in_cone(d: Vec3, soft: f32, rng: &mut Rng) -> Vec3 {
    let (t, b) = d.any_orthonormal_pair();
    let r = soft * rng.next().sqrt();
    let a = std::f32::consts::TAU * rng.next();
    (d + t * r * a.cos() + b * r * a.sin()).normalize()
}

struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Rng {
        let mut r = Rng(seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453));
        r.next();
        r
    }
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let w = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277_803_737);
        (((w >> 22) ^ w) >> 8) as f32 / 16_777_216.0
    }
}

pub fn luma(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

fn png_of(data: &[u8], w: u32, h: u32, color: png::ColorType) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(color);
    e.set_depth(png::BitDepth::Eight);
    e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut w = e.write_header().expect("a picture has a size");
    w.write_image_data(data).expect("writing to memory cannot fail");
    w.finish().expect("writing to memory cannot fail");
    out
}

/// Squeeze bright light into what a screen can show and keep colours as they
/// are named in the scene (the Khronos "neutral" curve).
pub fn tone(c: Vec3) -> Vec3 {
    let c = c.max(Vec3::ZERO);
    let x = c.min_element();
    let off = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let c = c - off;
    let peak = c.max_element();
    let start = 0.8 - 0.04;
    if peak < start {
        return c;
    }
    let d = 1.0 - start;
    let new = 1.0 - d * d / (peak + d - start);
    let c = c * new / peak;
    let g = 1.0 - 1.0 / (0.15 * (peak - new) + 1.0);
    c.lerp(Vec3::splat(new), g)
}

pub fn bytes(c: Vec3) -> [u8; 3] {
    [c.x, c.y, c.z].map(|v| (linear_to_srgb(v) * 255.0 + 0.5) as u8)
}

impl Picture {
    pub fn blank(w: u32, h: u32, c: [u8; 3]) -> Picture {
        let n = (w * h) as usize;
        Picture { w, h, rgb: vec![c; n], ids: vec![NOTHING; n] }
    }

    pub fn png(&self) -> Vec<u8> {
        png_of(self.rgb.as_flattened(), self.w, self.h, png::ColorType::Rgb)
    }

    pub fn png_clear(rgba: &[[u8; 4]], w: u32, h: u32) -> Vec<u8> {
        png_of(rgba.as_flattened(), w, h, png::ColorType::Rgba)
    }

    /// This picture was drawn on black, `white` is the same one on white: together
    /// they tell what is see-through. Laid over black or white the result is exact.
    pub fn cut_out(&self, white: &Picture) -> Vec<[u8; 4]> {
        self.rgb
            .iter()
            .zip(&white.rgb)
            .map(|(b, w)| {
                let through = (0..3).map(|k| w[k].saturating_sub(b[k])).min().unwrap();
                let solid = 255 - through;
                if solid == 0 {
                    return [0; 4];
                }
                let c = b.map(|v| ((v as u32 * 255 + solid as u32 / 2) / solid as u32).min(255) as u8);
                [c[0], c[1], c[2], solid]
            })
            .collect()
    }

    pub fn put(&mut self, x: u32, y: u32, p: &Picture) {
        for j in 0..p.h.min(self.h.saturating_sub(y)) {
            for i in 0..p.w.min(self.w.saturating_sub(x)) {
                let (a, b) = (((y + j) * self.w + x + i) as usize, (j * p.w + i) as usize);
                self.rgb[a] = p.rgb[b];
                self.ids[a] = p.ids[b];
            }
        }
    }

    /// A caption that can be read on any background.
    pub fn label(&mut self, x: f32, y: f32, h: f32, text: &str) {
        self.text(x, y, h, 0.2, text, [250, 250, 250]);
        self.text(x, y, h, 0.075, text, [24, 24, 28]);
    }

    /// Write a line of text with our own letters. `h` is the height of a capital,
    /// `thick` is half the width of a stroke, in letter heights.
    pub fn text(&mut self, x: f32, y: f32, h: f32, thick: f32, text: &str, c: [u8; 3]) {
        let (lines, _) = crate::letters::strokes(text, GAP);
        let half = crate::letters::width(text, GAP) * 0.5;
        let r = h * thick;
        for l in &lines {
            for w in l.windows(2) {
                let p = |q: [f32; 2]| Vec2::new(x + (q[0] + half) * h, y + (1.0 - q[1]) * h);
                let (a, b) = (p(w[0]), p(w[1]));
                let (lo, hi) = (a.min(b) - r - 1.0, a.max(b) + r + 1.0);
                for j in lo.y.max(0.0) as u32..(hi.y.max(0.0) as u32 + 1).min(self.h) {
                    for i in lo.x.max(0.0) as u32..(hi.x.max(0.0) as u32 + 1).min(self.w) {
                        let q = Vec2::new(i as f32 + 0.5, j as f32 + 0.5);
                        let k = ((q - a).dot(b - a) / (b - a).length_squared().max(1e-9)).clamp(0.0, 1.0);
                        let cover = (r + 0.5 - q.distance(a + (b - a) * k)).clamp(0.0, 1.0);
                        let dot = &mut self.rgb[(j * self.w + i) as usize];
                        for n in 0..3 {
                            dot[n] = (dot[n] as f32 + (c[n] as f32 - dot[n] as f32) * cover) as u8;
                        }
                    }
                }
            }
        }
    }
}
