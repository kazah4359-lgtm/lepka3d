//! The clay field: for any point in space, how far it is from the surface.
//!
//! A `World` becomes a short program in reverse Polish notation: "push this
//! primitive", "join the top two softly", and so on. The program for a whole
//! scene is long, but in any small box only a few shapes matter. `Grid` cuts
//! the space into boxes and keeps for each one a shortened program that gives
//! exactly the same answer there. The same programs run in Rust (pictures and
//! meshes) and in the shader (the live window).
//!
//! Dropping parts by their distance bounds is the idea of "Lipschitz pruning"
//! (Barbier et al., 2025); the code and the program format are our own.

use crate::ast::Op;
use crate::world::{Item, Mat, PrimKind, What, World};
use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Vec3, Vec4};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// World to own space: three rows of a 3x4 matrix.
type Inv = [[f32; 4]; 3];

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Prim {
    pub inv: Inv,
    pub p: [f32; 4],
    pub kind: u32,
    pub scale: f32,
    pub mat: u32,
    pub item: u32,
    /// First point and number of points of the outline.
    pub outline: [u32; 2],
    pub pad: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Join {
    pub op: u32,
    pub k: f32,
}

pub const ADD: u32 = 0;
pub const CUT: u32 = 1;
pub const KEEP: u32 = 2;
pub const PAINT: u32 = 3;

/// Something done to a finished shape.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Post {
    pub inv: Inv,
    pub kind: u32,
    pub a: f32,
    pub freq: f32,
    pub lip: f32,
}

pub const ROUND: u32 = 0;
pub const SHELL: u32 = 1;
pub const BUMP: u32 = 2;

/// Space twisted around Y or bent along Y before the shape inside is measured.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Warp {
    pub inv: Inv,
    /// Radians per unit.
    pub twist: f32,
    pub bend: f32,
    pub scale: f32,
    pub lip: f32,
    /// A ball around the result, in the space outside the warp.
    pub center: [f32; 3],
    pub radius: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuMat {
    pub color: [f32; 3],
    pub rough: f32,
    pub metal: f32,
    pub glow: f32,
    pub clear: f32,
    pub pad: f32,
}

// An instruction: what to do in the top three bits, which one in the rest.
const SHIFT: u32 = 29;
const INDEX: u32 = (1 << SHIFT) - 1;
pub const I_PRIM: u32 = 0;
pub const I_JOIN: u32 = 1;
pub const I_POST: u32 = 2;
pub const I_WARP: u32 = 3;
pub const I_UNWARP: u32 = 4;

/// How deep groups inside groups can go.
pub const STACK: usize = 24;
pub const WARPS: usize = 6;
/// A program longer than this is worth cutting even where there is no surface.
const LONG: u32 = 12;
/// The distance reported when there is nothing at all.
pub const FAR: f32 = 1e6;

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    pub const NONE: Bounds = Bounds { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY };
    pub fn is_none(&self) -> bool {
        self.min.x > self.max.x
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn size(&self) -> Vec3 {
        if self.is_none() { Vec3::ZERO } else { self.max - self.min }
    }
    pub fn join(self, o: Bounds) -> Bounds {
        Bounds { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    pub fn grow(self, r: f32) -> Bounds {
        if self.is_none() { self } else { Bounds { min: self.min - r, max: self.max + r } }
    }
    /// The box around this box after `m`.
    pub fn moved(self, m: &Affine3A) -> Bounds {
        if self.is_none() {
            return self;
        }
        let c = m.transform_point3(self.center());
        let h = self.size() * 0.5;
        let a = m.matrix3;
        let e = Vec3::from(a.x_axis.abs()) * h.x + Vec3::from(a.y_axis.abs()) * h.y + Vec3::from(a.z_axis.abs()) * h.z;
        Bounds { min: c - e, max: c + e }
    }
}

/// The surface at a point.
#[derive(Clone, Copy, Debug)]
pub struct Surf {
    pub d: f32,
    pub mat: Mat,
    pub item: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Field {
    pub prims: Vec<Prim>,
    pub joins: Vec<Join>,
    pub posts: Vec<Post>,
    pub warps: Vec<Warp>,
    pub mats: Vec<GpuMat>,
    pub outline: Vec<[f32; 2]>,
    /// The program for the whole scene.
    pub code: Vec<u32>,
    pub bounds: Option<Bounds>,
    /// The scene is nested deeper than the program's stack: the item to blame.
    pub too_deep: Option<u32>,
    slack: Option<Slack>,
}

/// How much the values in a program change over the moments of a frame.
#[derive(Clone, Debug)]
struct Slack {
    prims: Vec<f32>,
    /// The widest seam and how much its width changes.
    joins: Vec<[f32; 2]>,
    posts: Vec<f32>,
}

struct Build<'w> {
    w: &'w World,
    f: Field,
    mats: HashMap<[u32; 7], u32>,
    only: Option<&'w dyn Fn(u32) -> bool>,
    /// The first item is measured by itself, even if it cuts or paints.
    lone: bool,
}

impl Field {
    pub fn new(w: &World) -> Field {
        Self::of(w, &w.roots, None)
    }

    /// The field of some items only, in their places. `only` can leave out single items inside.
    pub fn of(w: &World, items: &[u32], only: Option<&dyn Fn(u32) -> bool>) -> Field {
        let mut b = Build { w, f: Field::default(), mats: HashMap::new(), only, lone: false };
        let mut bounds = Bounds::NONE;
        let mut bulge = 0.0;
        let mut any = false;
        b.lone = items.len() == 1;
        for &i in items {
            // a lone item keeps the place its parents give it
            let up = w.items[i as usize].parent.map_or(Affine3A::IDENTITY, |p| w.to_world(p));
            let mut scale = 1.0;
            let mut p = w.items[i as usize].parent;
            while let Some(k) = p {
                scale *= w.items[k as usize].scale;
                p = w.items[k as usize].parent;
            }
            b.member(i, &up, scale, &mut bounds, &mut bulge, &mut any, 1, 0);
        }
        if any && !bounds.is_none() {
            b.f.bounds = Some(bounds.grow(bulge));
        }
        b.f
    }

    /// Allow for motion: a grid made from this field afterwards holds for `others`
    /// too, which are the same scene at other moments. False when they differ in
    /// more than places and sizes, or move more than `most` boxes of a grid of 64 on
    /// average; then each needs its own grid.
    pub fn sweep(&mut self, others: &[&Field], most: f32) -> bool {
        let alike = |o: &Field| {
            o.code == self.code
                && o.outline == self.outline
                && o.prims.iter().zip(&self.prims).all(|(a, b)| a.kind == b.kind)
                && o.joins.iter().zip(&self.joins).all(|(a, b)| a.op == b.op)
                && bytemuck::cast_slice::<_, u8>(&o.warps) == bytemuck::cast_slice::<_, u8>(&self.warps)
        };
        if !others.iter().all(|o| alike(o)) {
            return false;
        }
        let mut s = Slack {
            prims: vec![0.0; self.prims.len()],
            joins: self.joins.iter().map(|j| [j.k, 0.0]).collect(),
            posts: vec![0.0; self.posts.len()],
        };
        for o in others {
            for ((a, b), s) in self.prims.iter().zip(&o.prims).zip(&mut s.prims) {
                if a.inv != b.inv || a.p != b.p {
                    let (a, b) = (self.corners(a), o.corners(b));
                    // a surface moves no farther than the box around it
                    *s = a.iter().zip(&b).map(|(a, b)| a.distance(*b)).fold(*s, f32::max);
                }
            }
            for ((a, b), s) in self.joins.iter().zip(&o.joins).zip(&mut s.joins) {
                *s = [s[0].max(b.k), s[1].max((a.k - b.k).abs())];
            }
            for ((a, b), s) in self.posts.iter().zip(&o.posts).zip(&mut s.posts) {
                let most = if a.kind == BUMP { 3.0 * a.a.abs().max(b.a.abs()) } else { (a.a - b.a).abs() };
                if a.inv != b.inv || a.a != b.a || a.freq != b.freq {
                    *s = s.max(most);
                }
            }
            if let (Some(a), Some(b)) = (self.bounds, o.bounds) {
                self.bounds = Some(a.join(b));
            }
        }
        for v in &mut s.prims {
            *v *= 1.05;
        }
        // where most things rush about, boxes that hold for all moments hold too much
        let cell = self.bounds.map_or(1.0, |b| b.size().max_element()) / 64.0;
        if s.prims.iter().map(|v| (v / cell).min(4.0)).sum::<f32>() > s.prims.len() as f32 * most {
            return false;
        }
        self.slack = Some(s);
        true
    }

    /// The box around a primitive, in the space it is measured in.
    pub fn corners(&self, q: &Prim) -> [Vec3; 8] {
        let kind = [
            PrimKind::Ball,
            PrimKind::Egg,
            PrimKind::Box,
            PrimKind::Tube,
            PrimKind::Cone,
            PrimKind::Ring,
            PrimKind::Limb,
            PrimKind::Slab,
            PrimKind::Lathe,
        ][q.kind as usize];
        let outline = &self.outline[q.outline[0] as usize..(q.outline[0] + q.outline[1]) as usize];
        let b = prim_bounds(kind, q.p, outline, &Affine3A::IDENTITY);
        let r = q.inv.map(Vec4::from);
        let m = Affine3A::from_mat3_translation(
            glam::Mat3::from_cols(r[0].truncate(), r[1].truncate(), r[2].truncate()).transpose(),
            Vec3::new(r[0].w, r[1].w, r[2].w),
        )
        .inverse();
        std::array::from_fn(|i| {
            let pick = |k: usize, lo: f32, hi: f32| if i >> k & 1 == 0 { lo } else { hi };
            m.transform_point3(Vec3::new(pick(0, b.min.x, b.max.x), pick(1, b.min.y, b.max.y), pick(2, b.min.z, b.max.z)))
        })
    }

    #[inline]
    pub fn dist(&self, code: &[u32], p: Vec3) -> f32 {
        let mut st = [FAR; STACK];
        let mut n = 0;
        let mut ps = [Vec3::ZERO; WARPS];
        let mut np = 0;
        let mut p = p;
        for &c in code {
            let i = (c & INDEX) as usize;
            match c >> SHIFT {
                I_PRIM => {
                    st[n] = self.prim(&self.prims[i], p);
                    n += 1;
                }
                I_JOIN => {
                    let j = &self.joins[i];
                    n -= 1;
                    st[n - 1] = join(j, st[n - 1], st[n]);
                }
                I_POST => st[n - 1] = post(&self.posts[i], st[n - 1], p),
                I_WARP => {
                    ps[np] = p;
                    np += 1;
                    p = warp(&self.warps[i], p);
                }
                _ => {
                    np -= 1;
                    p = ps[np];
                    st[n - 1] = unwarp(&self.warps[i], st[n - 1], p);
                }
            }
        }
        st[0]
    }

    /// Distance, material and the item the surface belongs to.
    pub fn surf(&self, code: &[u32], p: Vec3) -> Surf {
        let mut st: Vec<Surf> = Vec::with_capacity(8);
        let mut ps = Vec::new();
        let mut p = p;
        for &c in code {
            let i = (c & INDEX) as usize;
            match c >> SHIFT {
                I_PRIM => {
                    let q = &self.prims[i];
                    let m = &self.mats[q.mat as usize];
                    st.push(Surf {
                        d: self.prim(q, p),
                        mat: Mat { color: m.color.into(), rough: m.rough, metal: m.metal, glow: m.glow, clear: m.clear },
                        item: q.item,
                    });
                }
                I_JOIN => {
                    let j = &self.joins[i];
                    let b = st.pop().unwrap();
                    let a = st.last_mut().unwrap();
                    let w = join_weight(j, a.d, b.d);
                    a.d = join(j, a.d, b.d);
                    a.mat = Mat {
                        color: a.mat.color.lerp(b.mat.color, w),
                        rough: a.mat.rough + (b.mat.rough - a.mat.rough) * w,
                        metal: a.mat.metal + (b.mat.metal - a.mat.metal) * w,
                        glow: a.mat.glow + (b.mat.glow - a.mat.glow) * w,
                        clear: a.mat.clear + (b.mat.clear - a.mat.clear) * w,
                    };
                    if w > 0.5 {
                        a.item = b.item;
                    }
                }
                I_POST => {
                    let s = st.last_mut().unwrap();
                    s.d = post(&self.posts[i], s.d, p);
                }
                I_WARP => {
                    ps.push(p);
                    p = warp(&self.warps[i], p);
                }
                _ => {
                    p = ps.pop().unwrap();
                    let s = st.last_mut().unwrap();
                    s.d = unwarp(&self.warps[i], s.d, p);
                }
            }
        }
        st.pop().unwrap_or(Surf { d: FAR, mat: Mat::default(), item: 0 })
    }

    #[inline]
    /// Where the surface looks at a point of it, asking `h` away.
    pub fn normal(&self, code: &[u32], p: Vec3, h: f32) -> Vec3 {
        let mut n = Vec3::ZERO;
        for e in TETRA {
            n += e * self.dist(code, p + e * h);
        }
        n.try_normalize().unwrap_or(Vec3::Y)
    }

    fn prim(&self, q: &Prim, p: Vec3) -> f32 {
        let l = apply(&q.inv, p);
        let [a, b, c, e] = q.p;
        let d = match q.kind {
            0 => l.length() - a,
            1 => egg(l, Vec3::new(a, b, c)),
            2 => {
                let v = l.abs() - Vec3::new(a, b, c) + e;
                v.max(Vec3::ZERO).length() + v.max_element().min(0.0) - e
            }
            3 => {
                let x = (l.x * l.x + l.z * l.z).sqrt() - a + c;
                let y = l.y.abs() - b + c;
                (x.max(0.0).powi(2) + y.max(0.0).powi(2)).sqrt() + x.max(y).min(0.0) - c
            }
            4 => cone(l, a, b, c, e),
            5 => {
                let x = (l.x * l.x + l.z * l.z).sqrt() - a;
                (x * x + l.y * l.y).sqrt() - b
            }
            6 => limb(l, a, b, c),
            7 => {
                let x = self.outline(q.outline, l.x, l.y, false) + b;
                let y = l.z.abs() - a + b;
                (x.max(0.0).powi(2) + y.max(0.0).powi(2)).sqrt() + x.max(y).min(0.0) - b
            }
            _ => self.outline(q.outline, (l.x * l.x + l.z * l.z).sqrt(), l.y, true) - b,
        };
        d * q.scale
    }

    /// Signed distance to a closed outline. For a lathe the side that lies on the
    /// axis is not a wall: it only closes the outline.
    fn outline(&self, r: [u32; 2], x: f32, y: f32, axis: bool) -> f32 {
        let pts = &self.outline[r[0] as usize..(r[0] + r[1]) as usize];
        let mut best = f32::MAX;
        let mut inside = false;
        let mut a = pts[pts.len() - 1];
        for &b in pts {
            let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
            let (wx, wy) = (x - a[0], y - a[1]);
            let h = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(1e-12)).clamp(0.0, 1.0);
            let (dx, dy) = (wx - ex * h, wy - ey * h);
            if !(axis && a[0] <= 1e-6 && b[0] <= 1e-6) {
                best = best.min(dx * dx + dy * dy);
            }
            if (a[1] > y) != (b[1] > y) && x < ex * (y - a[1]) / ey + a[0] {
                inside = !inside;
            }
            a = b;
        }
        if inside { -best.sqrt() } else { best.sqrt() }
    }

    /// Shorten `code` for the ball at `c` with radius `r`: inside it the new
    /// program gives the same distance. Returns between what values that distance
    /// stays inside the ball.
    pub fn prune(&self, code: &[u32], c: Vec3, r: f32, out: &mut Vec<u32>) -> (f32, f32) {
        #[derive(Clone, Copy)]
        struct S {
            lo: f32,
            hi: f32,
            start: usize,
        }
        let slack = self.slack.as_ref();
        let base = out.len();
        let mut st: [S; STACK] = [S { lo: FAR, hi: FAR, start: base }; STACK];
        let mut n = 0;
        let mut ps = [(Vec3::ZERO, 0.0f32, 0usize); WARPS];
        let mut np = 0;
        let (mut p, mut pr) = (c, r);
        for &ins in code {
            let i = (ins & INDEX) as usize;
            match ins >> SHIFT {
                I_PRIM => {
                    let v = self.prim(&self.prims[i], p);
                    let r = pr + slack.map_or(0.0, |s| s.prims[i]);
                    st[n] = S { lo: v - r, hi: v + r, start: out.len() };
                    n += 1;
                    out.push(ins);
                }
                I_JOIN => {
                    let mut j = self.joins[i];
                    let [k, more] = slack.map_or([j.k, 0.0], |s| s.joins[i]);
                    n -= 1;
                    let (a, b) = (st[n - 1], st[n]);
                    let drop_b = match j.op {
                        ADD => b.lo >= a.hi + k,
                        CUT => a.lo >= -b.lo + k,
                        KEEP => a.lo >= b.hi + k,
                        _ => b.lo > k * 0.5,
                    };
                    if drop_b {
                        out.truncate(b.start);
                        continue;
                    }
                    if j.op == ADD && a.lo >= b.hi + k {
                        out.drain(a.start..b.start);
                        st[n - 1] = S { start: a.start, ..b };
                        continue;
                    }
                    // every joint grows with its first shape; cutting shrinks with the second
                    j.k = k;
                    let (blo, bhi) = if j.op == CUT { (b.hi, b.lo) } else { (b.lo, b.hi) };
                    let more = more * 0.25;
                    st[n - 1] = S { lo: join(&j, a.lo, blo) - more, hi: join(&j, a.hi, bhi) + more, start: a.start };
                    out.push(ins);
                }
                I_POST => {
                    let q = &self.posts[i];
                    let s = &mut st[n - 1];
                    let mut more = slack.map_or(0.0, |s| s.posts[i]);
                    let (lo, hi) = (post(q, s.lo, p), post(q, s.hi, p));
                    if q.kind == BUMP {
                        more = (more + (2.0 * q.a.abs()).min((q.lip - 1.0) * pr)) / q.lip;
                    }
                    // the middle of a hollow shape's wall is its deepest place
                    let wall = q.kind == SHELL && s.lo <= -q.a * 0.5 && s.hi >= -q.a * 0.5;
                    let deep = if wall { -q.a * 0.5 } else { lo.min(hi) };
                    (s.lo, s.hi) = (deep - more, lo.max(hi) + more);
                    out.push(ins);
                }
                I_WARP => {
                    let w = &self.warps[i];
                    ps[np] = (p, pr, out.len());
                    np += 1;
                    let l = apply(&w.inv, p);
                    p = warp(w, p);
                    let around = if w.twist != 0.0 { l.x.hypot(l.z) } else { l.x.hypot(l.y) };
                    let own = pr / w.scale;
                    pr = own * (1.0 + w.twist.abs().max(w.bend.abs()) * (around + own));
                    out.push(ins);
                }
                _ => {
                    let w = &self.warps[i];
                    np -= 1;
                    let (q, qr, start) = ps[np];
                    (p, pr) = (q, qr);
                    let s = &mut st[n - 1];
                    let v = unwarp(w, (s.lo + s.hi) * 0.5, p);
                    let r = ((s.hi - s.lo) * 0.5 * w.scale / w.lip).max(pr);
                    *s = S { lo: v - r, hi: v + r, start };
                    out.push(ins);
                }
            }
        }
        if n == 0 { (FAR, FAR) } else { (st[0].lo, st[0].hi) }
    }
}

impl Build<'_> {
    /// Emit item `i` and join it with what the group already has.
    #[allow(clippy::too_many_arguments)]
    fn member(&mut self, i: u32, up: &Affine3A, up_scale: f32, bounds: &mut Bounds, bulge: &mut f32, any: &mut bool, depth: usize, warps: usize) {
        let it = &self.w.items[i as usize];
        if self.only.is_some_and(|f| !f(i)) {
            return;
        }
        // cutting, keeping and painting need something to work on
        let own = if std::mem::take(&mut self.lone) { Op::Add } else { it.op };
        if !*any && own != Op::Add {
            return;
        }
        if depth >= STACK || warps >= WARPS {
            self.f.too_deep.get_or_insert(i);
            return;
        }
        let Some(b) = self.item(i, it, up, up_scale, depth, warps) else { return };
        let k = (it.soft * up_scale).max(0.0);
        let op = match own {
            Op::Add => ADD,
            Op::Cut => CUT,
            Op::Keep => KEEP,
            Op::Paint => PAINT,
        };
        match own {
            Op::Add => {
                *bounds = bounds.join(b);
                // n shapes melted at one place bulge out by k/4 each, but never by more than k
                if *any {
                    *bulge = (*bulge + k * 0.25).min(k.max(*bulge));
                }
            }
            Op::Keep => {
                bounds.min = bounds.min.max(b.min);
                bounds.max = bounds.max.min(b.max);
            }
            _ => {}
        }
        if *any {
            self.f.joins.push(Join { op, k });
            self.f.code.push(I_JOIN << SHIFT | (self.f.joins.len() as u32 - 1));
        }
        *any = true;
    }

    /// Emit an item's program. Returns its box, or `None` when it is empty.
    fn item(&mut self, i: u32, it: &Item, up: &Affine3A, up_scale: f32, depth: usize, warps: usize) -> Option<Bounds> {
        let full = *up * it.place;
        let full_scale = up_scale * it.scale;
        let code_start = self.f.code.len();
        let warped = it.twist != 0.0 || it.bend != 0.0;
        let warp_at = self.f.warps.len();
        let (own, own_scale) = if warped {
            self.f.warps.push(Warp {
                inv: rows(&full),
                twist: it.twist.to_radians(),
                bend: it.bend.to_radians(),
                scale: full_scale,
                lip: 1.0,
                center: [0.0; 3],
                radius: 0.0,
            });
            self.f.code.push(I_WARP << SHIFT | warp_at as u32);
            (Affine3A::IDENTITY, 1.0)
        } else {
            (full, full_scale)
        };
        let mut b = match &it.what {
            What::Flat(_) => {
                self.f.code.truncate(code_start);
                self.f.warps.truncate(warp_at);
                return None;
            }
            What::Prim(def) => {
                let mat = self.mat(&it.mat);
                let first = self.f.outline.len() as u32;
                self.f.outline.extend_from_slice(&def.outline);
                self.f.prims.push(Prim {
                    inv: rows(&own),
                    p: def.p,
                    kind: def.kind as u32,
                    scale: own_scale,
                    mat,
                    item: i,
                    outline: [first, def.outline.len() as u32],
                    pad: [0; 2],
                });
                self.f.code.push(I_PRIM << SHIFT | (self.f.prims.len() as u32 - 1));
                prim_bounds(def.kind, def.p, &def.outline, &own)
            }
            What::Group(kids) => {
                let mut b = Bounds::NONE;
                let mut bulge = 0.0;
                let mut any = false;
                for &k in kids {
                    self.member(k, &own, own_scale, &mut b, &mut bulge, &mut any, depth + 1, warps + usize::from(warped));
                }
                if !any {
                    self.f.code.truncate(code_start);
                    self.f.warps.truncate(warp_at);
                    return None;
                }
                b.grow(bulge)
            }
        };
        if warped {
            let far = b.min.abs().max(b.max.abs());
            let (around, bent) = if it.twist != 0.0 {
                let r = far.x.hypot(far.z);
                (r, Bounds { min: Vec3::new(-r, b.min.y, -r), max: Vec3::new(r, b.max.y, r) })
            } else {
                let r = far.x.hypot(far.y);
                (r, Bounds { min: Vec3::new(-r, -r, b.min.z), max: Vec3::new(r, r, b.max.z) })
            };
            // both at once: the bend works on what the twist gave
            let bent = if it.twist != 0.0 && it.bend != 0.0 { Bounds { min: Vec3::splat(-far.length()), max: Vec3::splat(far.length()) } } else { bent };
            b = bent.moved(&full);
            let k = it.twist.abs().max(it.bend.abs()).to_radians();
            let w = &mut self.f.warps[warp_at];
            w.lip = 1.0 + k * around * 1.25;
            w.center = b.center().into();
            w.radius = (bent.size().length() * 0.5) * full_max_stretch(&full);
            self.f.code.push(I_UNWARP << SHIFT | warp_at as u32);
        }
        let mut add = |kind, a: f32, freq: f32| {
            let lip = if kind == BUMP { 1.0 + a.abs() * freq.abs() / full_scale * 4.0 } else { 1.0 };
            self.f.posts.push(Post { inv: rows(&full), kind, a, freq, lip });
            self.f.code.push(I_POST << SHIFT | (self.f.posts.len() as u32 - 1));
        };
        if it.round != 0.0 {
            add(ROUND, it.round * full_scale, 0.0);
            b = b.grow(it.round * full_scale);
        }
        if it.bump[0] != 0.0 {
            add(BUMP, it.bump[0] * full_scale, it.bump[1]);
            b = b.grow(it.bump[0].abs() * full_scale * 1.5);
        }
        if it.shell > 0.0 {
            add(SHELL, it.shell * full_scale, 0.0);
        }
        Some(b)
    }

    fn mat(&mut self, m: &Mat) -> u32 {
        let g = GpuMat { color: m.color.into(), rough: m.rough, metal: m.metal, glow: m.glow, clear: m.clear, pad: 0.0 };
        let key = [m.color.x, m.color.y, m.color.z, m.rough, m.metal, m.glow, m.clear].map(f32::to_bits);
        *self.mats.entry(key).or_insert_with(|| {
            self.f.mats.push(g);
            self.f.mats.len() as u32 - 1
        })
    }
}

fn full_max_stretch(m: &Affine3A) -> f32 {
    m.matrix3.x_axis.length().max(m.matrix3.y_axis.length()).max(m.matrix3.z_axis.length())
}

fn rows(m: &Affine3A) -> Inv {
    let i = m.inverse();
    let (x, y, z, w) = (i.matrix3.x_axis, i.matrix3.y_axis, i.matrix3.z_axis, i.translation);
    [[x.x, y.x, z.x, w.x], [x.y, y.y, z.y, w.y], [x.z, y.z, z.z, w.z]]
}

#[inline]
fn apply(m: &Inv, p: Vec3) -> Vec3 {
    let v = p.extend(1.0);
    Vec3::new(Vec4::from(m[0]).dot(v), Vec4::from(m[1]).dot(v), Vec4::from(m[2]).dot(v))
}

/// The box around an ellipsoid with half axes `r`, centred at `c`, after `m`.
fn egg_bounds(m: &Affine3A, c: Vec3, r: Vec3) -> Bounds {
    let a = m.matrix3;
    let (x, y, z) = (Vec3::from(a.x_axis) * r.x, Vec3::from(a.y_axis) * r.y, Vec3::from(a.z_axis) * r.z);
    let h = (x * x + y * y + z * z).powf(0.5);
    let c = m.transform_point3(c);
    Bounds { min: c - h, max: c + h }
}

fn prim_bounds(kind: PrimKind, p: [f32; 4], outline: &[[f32; 2]], m: &Affine3A) -> Bounds {
    let h = match kind {
        PrimKind::Ball => return egg_bounds(m, Vec3::ZERO, Vec3::splat(p[0])),
        PrimKind::Egg => return egg_bounds(m, Vec3::ZERO, Vec3::new(p[0], p[1], p[2])),
        PrimKind::Limb => {
            let top = Vec3::new(0.0, p[2], 0.0);
            return egg_bounds(m, Vec3::ZERO, Vec3::splat(p[0])).join(egg_bounds(m, top, Vec3::splat(p[1])));
        }
        PrimKind::Box => Vec3::new(p[0], p[1], p[2]),
        PrimKind::Tube => Vec3::new(p[0], p[1], p[0]),
        PrimKind::Cone => Vec3::new(p[0].max(p[1]), p[2], p[0].max(p[1])),
        PrimKind::Ring => Vec3::new(p[0] + p[1], p[1], p[0] + p[1]),
        PrimKind::Slab | PrimKind::Lathe => {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for q in outline {
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let b = if kind == PrimKind::Slab {
                Bounds { min: Vec3::new(lo[0], lo[1], -p[0]), max: Vec3::new(hi[0], hi[1], p[0]) }
            } else {
                let r = hi[0] + p[1];
                Bounds { min: Vec3::new(-r, lo[1] - p[1], -r), max: Vec3::new(r, hi[1] + p[1], r) }
            };
            return b.moved(m);
        }
    };
    Bounds { min: -h, max: h }.moved(m)
}

// ------------------------------------------------- the shapes and the joints

/// Outside: three steps of Newton's method towards the nearest point of the
/// ellipsoid, which approach the true distance from below. Inside: a lower bound.
#[inline]
fn egg(p: Vec3, r: Vec3) -> f32 {
    let k = (p / r).length();
    if k < 1.0 {
        return (k - 1.0) * r.min_element();
    }
    let r2 = r * r;
    let ry = r * p;
    let ry = ry * ry;
    let mut s = 0.0f32;
    for _ in 0..3 {
        let q = Vec3::splat(s) + r2;
        let a = ry / (q * q);
        let f = a.element_sum();
        let g = (a / q).element_sum();
        s = (s + f * (f.sqrt() - 1.0) / g.max(1e-20)).max(0.0);
    }
    (p - r2 * p / (Vec3::splat(s) + r2)).length()
}

/// Capped cone, shrunk by `e` first and grown back, which rounds its edges.
#[inline]
fn cone(p: Vec3, r1: f32, r2: f32, h: f32, e: f32) -> f32 {
    let (r1, r2, h) = ((r1 - e).max(0.0), (r2 - e).max(0.0), h - e);
    let q = [(p.x * p.x + p.z * p.z).sqrt(), p.y];
    let k2 = [r2 - r1, 2.0 * h];
    let ca = [q[0] - q[0].min(if q[1] < 0.0 { r1 } else { r2 }), q[1].abs() - h];
    let t = (((r2 - q[0]) * k2[0] + (h - q[1]) * k2[1]) / (k2[0] * k2[0] + k2[1] * k2[1])).clamp(0.0, 1.0);
    let cb = [q[0] - r2 + k2[0] * t, q[1] - h + k2[1] * t];
    let s = if cb[0] < 0.0 && ca[1] < 0.0 { -1.0 } else { 1.0 };
    s * (ca[0] * ca[0] + ca[1] * ca[1]).min(cb[0] * cb[0] + cb[1] * cb[1]).sqrt() - e
}

/// Two balls and the cone that touches both.
#[inline]
fn limb(p: Vec3, r1: f32, r2: f32, h: f32) -> f32 {
    if (r1 - r2).abs() >= h {
        // one ball swallows the other
        return if r1 >= r2 { p.length() - r1 } else { (p - Vec3::new(0.0, h, 0.0)).length() - r2 };
    }
    let x = (p.x * p.x + p.z * p.z).sqrt();
    let b = (r1 - r2) / h;
    let a = (1.0 - b * b).sqrt();
    let k = -b * x + a * p.y;
    if k < 0.0 {
        (x * x + p.y * p.y).sqrt() - r1
    } else if k > a * h {
        (x * x + (p.y - h) * (p.y - h)).sqrt() - r2
    } else {
        x * a + p.y * b - r1
    }
}

/// Smaller of two, with a soft step of width `k` where they are close.
#[inline]
fn soft_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[inline]
fn join(j: &Join, a: f32, b: f32) -> f32 {
    match j.op {
        ADD => soft_min(a, b, j.k),
        CUT => -soft_min(-a, b, j.k),
        KEEP => -soft_min(-a, -b, j.k),
        _ => a,
    }
}

/// How much of `b`'s look the joined surface has.
#[inline]
fn join_weight(j: &Join, a: f32, b: f32) -> f32 {
    let side = |a: f32, b: f32| {
        if j.k > 0.0 { (0.5 + 0.5 * (a - b) / j.k).clamp(0.0, 1.0) } else { f32::from(b < a) }
    };
    match j.op {
        ADD => side(a, b),
        CUT => side(-a, b),
        KEEP => 0.0,
        _ => {
            let w = j.k.max(1e-4);
            let x = (0.5 - b / w).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        }
    }
}

#[inline]
fn post(q: &Post, d: f32, p: Vec3) -> f32 {
    match q.kind {
        ROUND => d - q.a,
        SHELL => d.max(-d - q.a),
        _ => (d - q.a * noise(apply(&q.inv, p) * q.freq)) / q.lip,
    }
}

#[inline]
fn warp(w: &Warp, p: Vec3) -> Vec3 {
    let mut l = apply(&w.inv, p);
    if w.bend != 0.0 {
        let (s, c) = (w.bend * l.y).sin_cos();
        l = Vec3::new(c * l.x - s * l.y, s * l.x + c * l.y, l.z);
    }
    if w.twist != 0.0 {
        let (s, c) = (w.twist * l.y).sin_cos();
        l = Vec3::new(c * l.x - s * l.z, l.y, s * l.x + c * l.z);
    }
    l
}

/// Back outside a warp: slow the distance down by how much the warp stretches,
/// and far away trust the ball around the shape instead.
#[inline]
fn unwarp(w: &Warp, d: f32, p: Vec3) -> f32 {
    let ball = (p - Vec3::from(w.center)).length() - w.radius;
    (d * w.scale / w.lip).min(ball.max(0.0) + w.radius * 0.5).max(ball)
}

pub fn lattice(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h >> 8) as f32 / 8_388_608.0 - 1.0
}

pub fn noise1(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let row = |y, z| mix(lattice(x, y, z), lattice(x.wrapping_add(1), y, z), u.x);
    let layer = |z| mix(row(y, z), row(y.wrapping_add(1), z), u.y);
    mix(layer(z), layer(z.wrapping_add(1)), u.z)
}

/// Lumps of two sizes, about -1..1.
pub fn noise(p: Vec3) -> f32 {
    noise1(p) + 0.5 * noise1(p * 2.03 + 17.3)
}

// ---------------------------------------------------------------------- grid

/// One box of the grid. With `empty` at 0 there may be a surface in it, at 1 there
/// is none; both have a program that is exact inside. At `FAR_OFF` everything is so
/// far away that the distance changes evenly: instead of a program the cell holds
/// the distance at its middle (`len`, the bits of an `f32`) and where it grows
/// (`start`, see `pack`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Cell {
    pub start: u32,
    pub len: u32,
    /// The surface is at least this far from the middle of an empty cell.
    pub bound: f32,
    pub empty: u32,
}

pub const FAR_OFF: u32 = 2;

/// Four corners of a cube that are equally far from each other.
const TETRA: [Vec3; 4] = [Vec3::new(1., -1., -1.), Vec3::new(-1., -1., 1.), Vec3::new(-1., 1., -1.), Vec3::new(1., 1., 1.)];

/// A direction in ten bits for each axis.
fn pack(d: Vec3) -> u32 {
    let q = ((d.clamp(Vec3::NEG_ONE, Vec3::ONE) * 0.5 + 0.5) * 1023.0).round();
    q.x as u32 | (q.y as u32) << 10 | (q.z as u32) << 20
}

fn unpack(b: u32) -> Vec3 {
    Vec3::new((b & 1023) as f32, (b >> 10 & 1023) as f32, (b >> 20 & 1023) as f32) / 511.5 - 1.0
}

/// Space cut into `n`³ boxes, each with its own short program.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub min: Vec3,
    pub cell: f32,
    pub n: u32,
    pub cells: Vec<Cell>,
    pub code: Vec<u32>,
}

impl Grid {
    /// `n` is a power of two, 8 or more.
    pub fn new(f: &Field, n: u32) -> Grid {
        assert!(n.is_power_of_two() && n >= 8);
        let b = f.bounds.unwrap_or(Bounds { min: Vec3::ZERO, max: Vec3::ONE });
        let size = b.size().max_element().max(1e-4) * 1.02;
        let min = b.center() - size * 0.5;
        let cell = size / n as f32;
        let mut grid = Grid { min, cell, n, cells: vec![Cell::zeroed(); (n * n * n) as usize], code: Vec::new() };

        // Cut the first two levels here and hand the 64 pieces to the threads.
        struct Piece {
            at: [u32; 3],
            code: Vec<u32>,
        }
        let mut pieces = vec![Piece { at: [0; 3], code: f.code.clone() }];
        for level in 1..=2u32 {
            let size = n >> level;
            pieces = pieces
                .into_par_iter()
                .flat_map_iter(|p| {
                    (0..8u32).map(move |k| {
                        let at = [p.at[0] + (k & 1) * size, p.at[1] + (k >> 1 & 1) * size, p.at[2] + (k >> 2) * size];
                        let mut code = Vec::new();
                        let (c, r) = grid_ball(min, cell, at, size);
                        f.prune(&p.code, c, r, &mut code);
                        Piece { at, code }
                    })
                })
                .collect();
        }
        let size = n >> 2;
        type Filled = (Vec<(u32, Cell)>, Vec<u32>);
        let done: Vec<Filled> = pieces
            .into_par_iter()
            .map(|p| {
                let mut cells = Vec::with_capacity((size * size * size) as usize);
                let mut code = Vec::new();
                grid.fill(f, p.at, size, &p.code, &mut cells, &mut code);
                (cells, code)
            })
            .collect();
        for (cells, code) in done {
            let base = grid.code.len() as u32;
            for (i, mut c) in cells {
                if c.empty != FAR_OFF {
                    c.start += base;
                }
                grid.cells[i as usize] = c;
            }
            grid.code.extend(code);
        }
        grid
    }

    fn fill(&self, f: &Field, at: [u32; 3], size: u32, code: &[u32], cells: &mut Vec<(u32, Cell)>, all: &mut Vec<u32>) {
        let (c, r) = grid_ball(self.min, self.cell, at, size);
        let start = all.len();
        let (lo, hi) = f.prune(code, c, r, all);
        let empty = lo > 0.0 || hi < 0.0;
        let len = (all.len() - start) as u32;
        // a crowd far away looks like one thing from here, unless there are two of them
        let even = |here: &[u32]| {
            let (at_c, grows) = (f.dist(here, c), f.normal(here, c, r * 0.3));
            let close = TETRA.iter().all(|e| {
                let off = *e * (r * 0.577);
                let d = f.dist(here, c + off);
                (at_c + grows.dot(off) - d).abs() < 0.05 * d
            });
            close.then_some((at_c, grows))
        };
        if empty
            && len > LONG
            && lo > 2.0 * r
            && let Some((at_c, grows)) = even(&all[start..])
        {
            all.truncate(start);
            self.each(at, size, cells, |own| Cell {
                start: pack(grows),
                len: (at_c + grows.dot(own - c)).to_bits(),
                bound: r.min((hi - lo) * 0.5) + lo - own.distance(c),
                empty: FAR_OFF,
            });
            return;
        }
        // empty blocks are cut further while their program is long: soft shadows ask there too
        if size == 1 || (empty && len <= LONG) {
            // as if the field had slope one: v at the centre, less with every step away
            let v = r.min((hi - lo) * 0.5) + if lo > 0.0 { lo } else { -hi };
            self.each(at, size, cells, |own| Cell { start: start as u32, len, bound: v - own.distance(c), empty: empty as u32 });
            return;
        }
        let half = size / 2;
        let here = all.split_off(start);
        for k in 0..8u32 {
            let a = [at[0] + (k & 1) * half, at[1] + (k >> 1 & 1) * half, at[2] + (k >> 2) * half];
            self.fill(f, a, half, &here, cells, all);
        }
    }

    fn each(&self, at: [u32; 3], size: u32, cells: &mut Vec<(u32, Cell)>, make: impl Fn(Vec3) -> Cell) {
        for z in at[2]..at[2] + size {
            for y in at[1]..at[1] + size {
                for x in at[0]..at[0] + size {
                    cells.push((self.index([x, y, z]), make(self.center([x, y, z]))));
                }
            }
        }
    }

    pub fn index(&self, c: [u32; 3]) -> u32 {
        c[0] + self.n * (c[1] + self.n * c[2])
    }

    pub fn center(&self, c: [u32; 3]) -> Vec3 {
        self.min + (Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) + 0.5) * self.cell
    }

    pub fn max(&self) -> Vec3 {
        self.min + self.cell * self.n as f32
    }

    /// The cell a point is in; the nearest one when it is outside.
    #[inline]
    pub fn cell_of(&self, p: Vec3) -> [u32; 3] {
        let q = (p - self.min) / self.cell;
        let top = (self.n - 1) as f32;
        [q.x.clamp(0.0, top) as u32, q.y.clamp(0.0, top) as u32, q.z.clamp(0.0, top) as u32]
    }

    #[inline]
    pub fn at(&self, p: Vec3) -> &Cell {
        &self.cells[self.index(self.cell_of(p)) as usize]
    }

    /// Empty for a cell that is `FAR_OFF`.
    #[inline]
    pub fn program(&self, c: &Cell) -> &[u32] {
        if c.empty == FAR_OFF {
            return &[];
        }
        &self.code[c.start as usize..(c.start + c.len) as usize]
    }
}

impl Cell {
    /// The distance at a point `off` from the middle of a cell that is `FAR_OFF`.
    #[inline]
    pub fn about(&self, off: Vec3) -> f32 {
        f32::from_bits(self.len) + unpack(self.start).dot(off)
    }
}

/// A ball around a block of cells, a little larger so that nearby samples agree.
fn grid_ball(min: Vec3, cell: f32, at: [u32; 3], size: u32) -> (Vec3, f32) {
    let h = size as f32 * 0.5;
    let c = min + (Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32) + h) * cell;
    (c, (h + 0.05) * cell * 1.7321)
}

/// A field with its grid: the thing pictures and meshes are made from.
#[derive(Clone, Debug)]
pub struct Body {
    pub field: Field,
    /// Shared by the moments of one frame.
    pub grid: Arc<Grid>,
}

pub struct Hit {
    pub t: f32,
    pub p: Vec3,
}

impl Body {
    pub fn new(field: Field, n: u32) -> Body {
        let grid = Arc::new(Grid::new(&field, n));
        Body { field, grid }
    }

    #[inline]
    pub fn dist(&self, p: Vec3) -> f32 {
        let q = p.clamp(self.grid.min, self.grid.max());
        let out = p.distance(q);
        let c = self.grid.cell_of(q);
        let cell = &self.grid.cells[self.grid.index(c) as usize];
        let d = if cell.empty == FAR_OFF { cell.about(q - self.grid.center(c)) } else { self.field.dist(self.grid.program(cell), q) };
        // outside the grid the nearest point of its edge is a good guess
        if out > 0.0 { d.max(0.0) + out } else { d }
    }

    /// The distance, or less than that but at least `enough`: in empty space the
    /// cell often knows without running its program.
    #[inline]
    pub fn free(&self, p: Vec3, enough: f32) -> f32 {
        let g = &self.grid;
        let q = p.clamp(g.min, g.max());
        let out = p.distance(q);
        let c = g.cell_of(q);
        let cell = &g.cells[g.index(c) as usize];
        if cell.empty != 0 {
            let known = cell.bound - q.distance(g.center(c));
            if known + out >= enough {
                return known + out;
            }
            if cell.empty == FAR_OFF {
                return cell.about(q - g.center(c)).max(known) + out;
            }
        }
        let d = self.field.dist(g.program(cell), q);
        if out > 0.0 { d.max(0.0) + out } else { d }
    }

    pub fn surf(&self, p: Vec3) -> Surf {
        self.field.surf(self.grid.program(self.grid.at(p)), p)
    }

    pub fn normal(&self, p: Vec3, h: f32) -> Vec3 {
        self.field.normal(self.grid.program(self.grid.at(p)), p, h)
    }

    /// How far a bundle of rays around `d` surely meets nothing. `wide` is how far
    /// from its middle the bundle reaches at distance 1.
    pub fn clear(&self, o: Vec3, d: Vec3, wide: f32) -> f32 {
        let g = &self.grid;
        let inv = d.recip();
        let (a, b) = ((g.min - o) * inv, (g.max() - o) * inv);
        // the middle ray may miss the box while others hit it: go up to it first
        let mut t = (o.clamp(g.min, g.max()).distance(o) - 1e-3 * g.cell).max(0.0) / (1.0 + wide);
        let end = a.max(b).min_element().max(t) + g.cell * g.n as f32 * 2.0;
        for _ in 0..200 {
            if t >= end {
                break;
            }
            let r = wide * t;
            let f = self.free(o + d * t, r * 2.0 + g.cell) - r;
            if f < r * 0.25 + g.cell * 0.05 {
                break;
            }
            t += f / (1.0 + wide);
        }
        t
    }

    /// First surface along the ray. `cone` is how wide one picture dot is at distance 1.
    pub fn trace(&self, o: Vec3, d: Vec3, t0: f32, t1: f32, cone: f32) -> Option<Hit> {
        let g = &self.grid;
        let inv = d.recip();
        let (a, b) = ((g.min - o) * inv, (g.max() - o) * inv);
        let mut t = a.min(b).max_element().max(t0);
        let end = a.max(b).min_element().min(t1);
        let floor = g.cell * 1e-3;
        for _ in 0..600 {
            // a ray that misses the box gives NaN here now and then
            if t.is_nan() || t >= end {
                return None;
            }
            let p = o + d * t;
            let c = g.cell_of(p);
            let cell = &g.cells[g.index(c) as usize];
            if cell.empty != 0 {
                let lo = g.min + Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * g.cell;
                let exit = ((lo - o) * inv).max((lo + g.cell - o) * inv).min_element();
                let free = cell.bound - p.distance(lo + g.cell * 0.5);
                t = (exit + floor * 0.1).max(t + free).max(t + floor * 0.1);
                continue;
            }
            let f = self.field.dist(g.program(cell), p);
            let eps = (cone * t * 0.5).max(floor * 0.2);
            if f < eps {
                return Some(Hit { t, p });
            }
            t += f.max(eps);
        }
        None
    }
}

/// What a narrow bundle of rays can meet, cut along its way into pieces with a
/// short program each. Cheaper than a grid when only a few surfaces are looked for.
#[derive(Default)]
pub struct Beam {
    /// From, to (along the axis), start and length of the program.
    parts: Vec<(f32, f32, u32, u32)>,
    code: Vec<u32>,
}

impl Beam {
    /// `wide` is how far from the axis `d` the bundle reaches at distance 1.
    pub fn new(f: &Field, code: &[u32], o: Vec3, d: Vec3, wide: f32) -> Beam {
        let mut out = Beam::default();
        if let Some(b) = f.bounds {
            let (c, r) = (b.center(), b.size().length() * 0.5);
            let mid = (c - o).dot(d);
            out.cut(f, code, o, d, wide, (mid - r).max(0.0), mid + r);
        }
        out
    }

    /// The same for a narrower bundle inside this one.
    pub fn narrow(&self, f: &Field, o: Vec3, d: Vec3, wide: f32) -> Beam {
        let mut out = Beam::default();
        for &(a, b, start, len) in &self.parts {
            out.cut(f, &self.code[start as usize..(start + len) as usize], o, d, wide, a, b);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn cut(&mut self, f: &Field, code: &[u32], o: Vec3, d: Vec3, wide: f32, a: f32, b: f32) {
        if b <= a {
            return;
        }
        let (half, side) = ((b - a) * 0.5, wide * b);
        let start = self.code.len();
        let (lo, hi) = f.prune(code, o + d * ((a + b) * 0.5), half.hypot(side) * 1.001, &mut self.code);
        if lo > 0.0 {
            self.code.truncate(start);
            return;
        }
        let len = self.code.len() - start;
        if len <= 3 || half <= side * 1.5 || hi < 0.0 {
            self.parts.push((a, b, start as u32, len as u32));
            return;
        }
        let here = self.code.split_off(start);
        self.cut(f, &here, o, d, wide, a, a + half);
        self.cut(f, &here, o, d, wide, a + half, b);
    }

    /// How long all its programs are.
    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// First surface along a ray of the bundle, and the program that knows it.
    /// `lean` is how much longer the way along the ray is than along the axis,
    /// `cone` how wide a dot is at distance 1.
    pub fn trace(&self, f: &Field, o: Vec3, d: Vec3, lean: f32, end: f32, cone: f32) -> Option<(Hit, &[u32])> {
        let mut t = 0.0f32;
        for &(a, b, start, len) in &self.parts {
            let code = &self.code[start as usize..(start + len) as usize];
            t = t.max(a * lean);
            let stop = (b * lean).min(end);
            for _ in 0..200 {
                if t >= stop {
                    break;
                }
                let p = o + d * t;
                let far = f.dist(code, p);
                let eps = cone * t * 0.5;
                if far < eps {
                    return Some((Hit { t, p }, code));
                }
                t += far.max(eps);
            }
        }
        None
    }
}
