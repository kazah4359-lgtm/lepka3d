//! Works out the splash that `pool` draws: drops fall into a round vessel, the
//! liquid is solved as particles that push each other through a grid (FLIP), and what
//! a camera straight above sees is kept: which way the surface leans, how high it is,
//! where there is any. The result lies ready in `assets/splash.png`: 64 pictures,
//! red and green for the lean, blue for the height, solidity for the presence.
//!
//! cargo run --release -p lepka-core --example bake_splash

use glam::{IVec3, Vec3};
use rayon::prelude::*;

/// A cell of the grid; the vessel is 1.22 wide from its middle and half as deep.
const DX: f32 = 0.024;
const N: [usize; 3] = [170, 170, 108];
const VESSEL: f32 = 1.22;
const DEEP: f32 = 0.50;
/// Seconds of the liquid's own time in a second of the clip: a little slow motion.
const SLOW: f32 = 0.65;
/// The clip begins this long after the first touch.
const FROM: f32 = 0.06;
const LONG: f32 = 1.75;
const FRAMES: usize = 64;
/// Early pictures lie closer together: things are fast then.
const EARLY: f32 = 1.3;
/// Dots along one side of a picture, and how far from the middle it reaches, in vessels.
const SIDE: usize = 232;
const REACH: f32 = 2.0;
/// How far above the vessel the camera is, in the units of the grid.
const CAMERA: f32 = 8.0;
const COLS: usize = 8;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
}

const SX: usize = N[0] + 1;
const SY: usize = N[1] + 1;
const SZ: usize = N[2] + 1;
fn at(i: usize, j: usize, k: usize) -> usize {
    (i * SY + j) * SZ + k
}
type Grid = Vec<f32>;

fn middle() -> f32 {
    N[0] as f32 * DX * 0.5
}
fn solid(c: IVec3) -> bool {
    if c.x < 0 || c.y < 0 || c.z < 0 || c.x >= N[0] as i32 || c.y >= N[1] as i32 {
        return true;
    }
    let p = (c.as_vec3() + 0.5) * DX;
    (p.x - middle()).hypot(p.y - middle()) > VESSEL && p.z < DEEP + 0.02
}

const OFF: [Vec3; 3] = [Vec3::new(0.0, 0.5, 0.5), Vec3::new(0.5, 0.0, 0.5), Vec3::new(0.5, 0.5, 0.0)];

/// The eight corners around a point of grid `a`, with their weights.
fn corners(p: Vec3, a: usize) -> [(usize, f32); 8] {
    let q = p / DX - OFF[a];
    let i = q.floor();
    let f = q - i;
    let i = i.as_ivec3();
    std::array::from_fn(|n| {
        let d = IVec3::new(n as i32 & 1, n as i32 >> 1 & 1, n as i32 >> 2);
        let c = (i + d).clamp(IVec3::ZERO, IVec3::new(SX as i32 - 1, SY as i32 - 1, SZ as i32 - 1));
        let w = |d: i32, f: f32| if d == 1 { f } else { 1.0 - f };
        (at(c.x as usize, c.y as usize, c.z as usize), w(d.x, f.x) * w(d.y, f.y) * w(d.z, f.z))
    })
}
fn speed(g: &[Grid; 3], p: Vec3) -> Vec3 {
    Vec3::from_array(std::array::from_fn(|a| corners(p, a).iter().map(|(i, w)| g[a][*i] * w).sum()))
}

struct Water {
    p: Vec<Vec3>,
    v: Vec<Vec3>,
    /// Drops that left the grid: when, where, how fast.
    gone: Vec<(f32, Vec3, Vec3)>,
    time: f32,
}

impl Water {
    fn new() -> Water {
        let mut rng = Rng(0x1234_5678);
        let (mut p, mut v) = (Vec::new(), Vec::new());
        let h = DX * 0.5;
        let c = middle();
        let mut fill = |lo: Vec3, hi: Vec3, inside: &dyn Fn(Vec3) -> bool, push: &dyn Fn(Vec3) -> Vec3| {
            let n = ((hi - lo) / h).ceil().as_uvec3();
            for i in 0..n.x {
                for j in 0..n.y {
                    for k in 0..n.z {
                        let shake = Vec3::new(rng.next(), rng.next(), rng.next()) * 0.9 - 0.45;
                        let q = lo + (Vec3::new(i as f32, j as f32, k as f32) + 0.5 + shake) * h;
                        if inside(q) {
                            p.push(q);
                            v.push(push(q));
                        }
                    }
                }
            }
        };
        let (a, b) = (Vec3::new(c - VESSEL, c - VESSEL, 0.0), Vec3::new(c + VESSEL, c + VESSEL, DEEP));
        fill(a, b, &|q| (q.x - c).hypot(q.y - c) < VESSEL && q.z > 0.0 && q.z < DEEP, &|_| Vec3::ZERO);
        // one large drop and small ones after it, uneven, so that the crown is too
        for (at, r, push, n, wilder) in [
            (Vec3::new(0.05, -0.05, 0.74), 0.235, Vec3::new(0.4, 0.3, -9.6), 1.0, 0.16),
            (Vec3::new(0.65, -0.35, 1.02), 0.15, Vec3::new(1.3, -0.7, -9.0), 2.0, 0.1),
            (Vec3::new(0.43, 0.34, 1.42), 0.105, Vec3::new(0.8, 0.6, -8.8), 3.0, 0.1),
            (Vec3::new(-0.08, 0.60, 1.12), 0.12, Vec3::new(-0.2, 1.3, -8.8), 4.0, 0.1),
            (Vec3::new(-0.58, 0.21, 1.28), 0.15, Vec3::new(-1.3, 0.5, -9.0), 5.0, 0.1),
            (Vec3::new(-0.54, -0.59, 1.60), 0.125, Vec3::new(-1.0, -1.1, -8.6), 6.0, 0.1),
            (Vec3::new(0.18, -0.57, 1.86), 0.11, Vec3::new(0.4, -1.1, -8.4), 7.0, 0.1),
        ] {
            let o = Vec3::new(c, c, 0.0) + at;
            fill(o - r, o + r, &|q| q.distance(o) < r, &|q| {
                let a = (q.y - o.y).atan2(q.x - o.x);
                let wild: f32 = [3.0, 5.0, 8.0, 13.0, 17.0].iter().map(|k| (0.3 + 0.7 * (k * n * 1.7f32).sin().abs()) * (k * a + k * n * 2.3).sin()).sum();
                Vec3::new(push.x, push.y, push.z * (1.0 + wilder * wild))
            });
        }
        eprintln!("{} particles", p.len());
        Water { p, v, gone: Vec::new(), time: 0.0 }
    }

    /// The fastest step, no longer than `most`.
    fn step(&mut self, most: f32) {
        let fast = self.v.par_iter().map(|v| v.length_squared()).reduce(|| 0.0, f32::max).sqrt() + 1e-3;
        let dt = most.min(2.2 * DX / fast);
        let all = SX * SY * SZ;
        // particles to the grid
        let parts = rayon::current_num_threads();
        let chunk = self.p.len().div_ceil(parts);
        let mut g: [Grid; 3] = std::array::from_fn(|_| Vec::new());
        let mut known: [Vec<bool>; 3] = std::array::from_fn(|_| Vec::new());
        for a in 0..3 {
            let sums: Vec<(Grid, Grid)> = self
                .p
                .par_chunks(chunk)
                .zip(self.v.par_chunks(chunk))
                .map(|(p, v)| {
                    let (mut s, mut w) = (vec![0.0f32; all], vec![0.0f32; all]);
                    for (p, v) in p.iter().zip(v) {
                        for (i, k) in corners(*p, a) {
                            s[i] += k * v[a];
                            w[i] += k;
                        }
                    }
                    (s, w)
                })
                .collect();
            let (v, k): (Vec<f32>, Vec<bool>) = (0..all)
                .into_par_iter()
                .with_min_len(4096)
                .map(|i| {
                    let (s, w) = sums.iter().fold((0.0, 0.0), |(s, w), q| (s + q.0[i], w + q.1[i]));
                    if w > 1e-5 { (s / w, true) } else { (0.0, false) }
                })
                .unzip();
            (g[a], known[a]) = (v, k);
        }
        let old = g.clone();
        g[2].iter_mut().zip(&known[2]).filter(|(_, k)| **k).for_each(|(v, _)| *v -= 9.8 * dt);
        // which cells hold liquid
        let mut index = vec![-1i32; all];
        let mut cells: Vec<IVec3> = Vec::new();
        for p in &self.p {
            let c = (*p / DX).floor().as_ivec3();
            if c.min_element() < 0 || c.x >= N[0] as i32 || c.y >= N[1] as i32 || c.z >= N[2] as i32 || solid(c) {
                continue;
            }
            let i = at(c.x as usize, c.y as usize, c.z as usize);
            if index[i] < 0 {
                index[i] = 0;
                cells.push(c);
            }
        }
        cells.par_sort_by_key(|c| (c.x, c.y, c.z));
        for (n, c) in cells.iter().enumerate() {
            index[at(c.x as usize, c.y as usize, c.z as usize)] = n as i32;
        }
        let near = [IVec3::X, IVec3::NEG_X, IVec3::Y, IVec3::NEG_Y, IVec3::Z, IVec3::NEG_Z];
        // what flows out of each cell must be nothing
        let rows: Vec<([i32; 6], f32, f32)> = cells
            .par_iter()
            .map(|c| {
                let (i, j, k) = (c.x as usize, c.y as usize, c.z as usize);
                let flow = [g[0][at(i + 1, j, k)], -g[0][at(i, j, k)], g[1][at(i, j + 1, k)], -g[1][at(i, j, k)], g[2][at(i, j, k + 1)], -g[2][at(i, j, k)]];
                let (mut n, mut open, mut out) = ([-1; 6], 0.0, 0.0);
                for (s, d) in near.iter().enumerate() {
                    let q = *c + *d;
                    if q.z < N[2] as i32 && solid(q) {
                        continue;
                    }
                    open += 1.0;
                    out += flow[s];
                    if q.z < N[2] as i32 {
                        n[s] = index[at(q.x as usize, q.y as usize, q.z as usize)];
                    }
                }
                (n, f32::max(open, 1.0), -out)
            })
            .collect();
        let press = solve(&rows);
        for a in 0..3 {
            let back = [IVec3::X, IVec3::Y, IVec3::Z][a];
            g[a].par_iter_mut().zip(known[a].par_iter_mut()).enumerate().with_min_len(4096).for_each(|(i, (v, k))| {
                let c = IVec3::new((i / SZ / SY) as i32, (i / SZ % SY) as i32, (i % SZ) as i32);
                let b = c - back;
                let top = c.z >= N[2] as i32;
                if (!top && solid(c)) || solid(b) {
                    (*v, *k) = (0.0, true);
                    return;
                }
                let id = |c: IVec3| if c.z >= N[2] as i32 || c.x >= N[0] as i32 || c.y >= N[1] as i32 { -1 } else { index[at(c.x as usize, c.y as usize, c.z as usize)] };
                let (p, q) = (id(c), id(b));
                *k = p >= 0 || q >= 0;
                if *k {
                    let get = |i: i32| if i >= 0 { press[i as usize] } else { 0.0 };
                    *v -= get(p) - get(q);
                }
            });
            // carry the speed on into the air around
            for _ in 0..4 {
                let (gv, gk) = (&g[a], &known[a]);
                let (v, k): (Vec<f32>, Vec<bool>) = (0..all)
                    .into_par_iter()
                    .with_min_len(4096)
                    .map(|i| {
                        if gk[i] {
                            return (gv[i], true);
                        }
                        let c = [i / SZ / SY, i / SZ % SY, i % SZ];
                        let (mut s, mut n) = (0.0, 0);
                        for (d, (step, size)) in [(SY * SZ, SX), (SZ, SY), (1, SZ)].into_iter().enumerate() {
                            if c[d] > 0 && gk[i - step] {
                                s += gv[i - step];
                                n += 1;
                            }
                            if c[d] + 1 < size && gk[i + step] {
                                s += gv[i + step];
                                n += 1;
                            }
                        }
                        if n > 0 { (s / n as f32, true) } else { (0.0, false) }
                    })
                    .unzip();
                (g[a], known[a]) = (v, k);
            }
        }
        // and back to the particles
        let c = middle();
        self.p.par_iter_mut().zip(self.v.par_iter_mut()).with_min_len(1024).for_each(|(p, v)| {
            let now = speed(&g, *p);
            *v = now + (*v - speed(&old, *p)) * 0.965;
            *p += speed(&g, *p + now * dt * 0.5) * dt;
            if p.z < DX * 0.05 {
                p.z = DX * 0.05;
                v.z = v.z.max(0.0);
            }
            let r = (p.x - c).hypot(p.y - c);
            if r > VESSEL - DX * 0.05 && r < VESSEL + 2.5 * DX && p.z < DEEP {
                let s = (VESSEL - DX * 0.06) / r;
                (p.x, p.y) = (c + (p.x - c) * s, c + (p.y - c) * s);
            }
        });
        self.time += dt;
        let hi = (N[2] as f32 - 2.0) * DX;
        let mut i = 0;
        while i < self.p.len() {
            let p = self.p[i];
            // a round border: a square one would show in the shape of the crown
            let inside = (p.x - c).hypot(p.y - c) < c - 2.0 * DX && p.z < hi;
            let fell = (p.x - c).hypot(p.y - c) > VESSEL + DX && p.z < DEEP - 0.02;
            if inside && !fell {
                i += 1;
                continue;
            }
            if !fell && p.z > DEEP + 0.05 {
                self.gone.push((self.time, p, self.v[i]));
            }
            self.p.swap_remove(i);
            self.v.swap_remove(i);
        }
    }

    /// What a camera above sees: lean x, lean y, height, presence.
    fn seen(&self) -> Vec<[f32; 4]> {
        let h = 2.0 * REACH * VESSEL / SIDE as f32;
        let high = (N[2] as f32 * DX / h) as usize + 4;
        let r = 2.0 * DX;
        let low = 0.12;
        let lo = Vec3::new(middle() - REACH * VESSEL, middle() - REACH * VESSEL, low);
        let flying = self.gone.iter().map(|(t, p, v)| {
            let t = self.time - t;
            *p + *v * t - Vec3::Z * 4.9 * t * t
        });
        let all: Vec<Vec3> = self.p.iter().copied().chain(flying).filter(|p| p.z > low + 0.02).map(|p| {
            // what flies up comes nearer, and so spreads
            let k = 1.0 / (1.0 - ((p.z - DEEP) / CAMERA).clamp(-0.1, 0.5));
            let m = Vec3::new(middle(), middle(), 0.0);
            let q = (p - m) * Vec3::new(k, k, 1.0) + m;
            (q - lo) / h - 0.5
        }).collect();
        let n = (r / h).ceil() as i32;
        // by columns, so that each row of the picture is one thread's own
        let mut rows: Vec<Vec<Vec3>> = vec![Vec::new(); SIDE];
        for p in &all {
            let y = p.y.floor() as i32;
            for q in (y - n + 1).max(0)..=(y + n).min(SIDE as i32 - 1) {
                rows[q as usize].push(*p);
            }
        }
        let far = r * 0.6;
        let mut phi = vec![far; SIDE * SIDE * high];
        phi.par_chunks_mut(SIDE * high).zip(&rows).enumerate().for_each(|(y, (out, list))| {
            let mut sum = vec![(0.0f32, Vec3::ZERO); SIDE * high];
            for p in list {
                let (x, z) = (p.x.floor() as i32, p.z.floor() as i32);
                for i in (x - n + 1).max(0)..=(x + n).min(SIDE as i32 - 1) {
                    for k in (z - n + 1).max(0)..=(z + n).min(high as i32 - 1) {
                        let d = Vec3::new(i as f32, y as f32, k as f32) - *p;
                        let q = d.length_squared() * h * h / (r * r);
                        if q < 1.0 {
                            let w = (1.0 - q).powi(3);
                            let s = &mut sum[i as usize * high + k as usize];
                            s.0 += w;
                            s.1 += d * w;
                        }
                    }
                }
            }
            for (o, (w, s)) in out.iter_mut().zip(&sum) {
                if *w > 1e-6 {
                    *o = (s.length() / w * h - 0.72 * DX).clamp(-DX, far);
                }
            }
        });
        // smooth it a little, along each side
        for step in [1, high, SIDE * high] {
            let from = phi.clone();
            phi.par_iter_mut().enumerate().with_min_len(4096).for_each(|(i, v)| {
                let mut s = 0.0;
                for (k, w) in [(-2i64, 0.054), (-1, 0.244), (0, 0.404), (1, 0.244), (2, 0.054)] {
                    let j = i as i64 + k * step as i64;
                    let same = match step {
                        1 => j >= 0 && j as usize / high == i / high,
                        _ if step == high => j >= 0 && j as usize / (SIDE * high) == i / (SIDE * high),
                        _ => j >= 0 && (j as usize) < from.len(),
                    };
                    s += w * if same { from[j as usize] } else { far };
                }
                *v = s;
            });
        }
        let out = self.look(&phi, high, h, low);
        // the lean a little smoother than the outline: glints are then whole
        (0..SIDE * SIDE)
            .into_par_iter()
            .map(|i| {
                let (x, y) = ((i % SIDE) as i32, (i / SIDE) as i32);
                let me = out[i];
                if me[2] == 0.0 {
                    return me;
                }
                let mut s = Vec3::ZERO;
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let (a, b) = (x + dx, y + dy);
                        if a < 0 || b < 0 || a >= SIDE as i32 || b >= SIDE as i32 {
                            continue;
                        }
                        let q = out[b as usize * SIDE + a as usize];
                        // not across a step in height
                        let step = (q[2] - me[2]) / 0.12;
                        let w = q[3] * (-(dx * dx + dy * dy) as f32 * 0.35 - step * step).exp() * f32::from(q[2] > 0.0);
                        s += Vec3::new(q[0], q[1], 1.0) * w;
                    }
                }
                if s.z > 0.0 { [s.x / s.z, s.y / s.z, me[2], me[3]] } else { me }
            })
            .collect()
    }

    /// The upper side of the liquid in a grid of distances.
    fn look(&self, phi: &[f32], high: usize, h: f32, low: f32) -> Vec<[f32; 4]> {
        let get = |x: usize, y: usize, k: usize| phi[(y * SIDE + x) * high + k];
        (0..SIDE * SIDE)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % SIDE, i / SIDE);
                let c = ((x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0) * REACH;
                let d = ((y as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0) * REACH;
                let away = c.hypot(d);
                // beside the vessel only what flies is seen
                let floor = if away > 0.985 { (((DEEP + 0.07) - low) / h) as usize } else { 1 };
                let nearest = (floor..high).map(|k| get(x, y, k)).fold(f32::MAX, f32::min);
                let there = (0.5 - nearest / h * 0.5).clamp(0.02, 1.0);
                for k in (floor..high - 1).rev() {
                    let (a, b) = (get(x, y, k), get(x, y, k + 1));
                    if a > 0.0 {
                        continue;
                    }
                    let f = (a / (a - b)).clamp(0.0, 1.0);
                    let lean = |k: usize| {
                        let g = |a: usize, b: usize, c: usize, d: usize, e: usize, f: usize| get(a, b, c) - get(d, e, f);
                        Vec3::new(
                            g((x + 1).min(SIDE - 1), y, k, x.max(1) - 1, y, k),
                            g(x, (y + 1).min(SIDE - 1), k, x, y.max(1) - 1, k),
                            g(x, y, (k + 1).min(high - 1), x, y, k.max(1) - 1),
                        )
                    };
                    let n = lean(k).lerp(lean(k + 1), f).normalize_or(Vec3::Z);
                    return [n.x, n.y, low + (k as f32 + f + 0.5) * h, there];
                }
                [0.0, 0.0, 0.0, 0.0]
            })
            .collect()
    }
}

/// Pressures that make the liquid keep its volume (conjugate gradients).
fn solve(rows: &[([i32; 6], f32, f32)]) -> Vec<f32> {
    let n = rows.len();
    let mul = |p: &[f64]| -> Vec<f64> {
        (0..n).into_par_iter().with_min_len(2048).map(|i| rows[i].1 as f64 * p[i] - rows[i].0.iter().filter(|q| **q >= 0).map(|q| p[*q as usize]).sum::<f64>()).collect()
    };
    let dot = |a: &[f64], b: &[f64]| -> f64 { a.par_iter().zip(b).with_min_len(4096).map(|(a, b)| a * b).sum() };
    let mut x = vec![0.0f64; n];
    let mut r: Vec<f64> = rows.iter().map(|q| q.2 as f64).collect();
    let most = r.iter().fold(1e-9f64, |a, b| a.max(b.abs()));
    let mut z: Vec<f64> = r.iter().zip(rows).map(|(r, q)| r / q.1 as f64).collect();
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    for _ in 0..200 {
        let q = mul(&p);
        let a = rz / dot(&p, &q).max(1e-30);
        x.par_iter_mut().zip(&p).with_min_len(4096).for_each(|(x, p)| *x += a * p);
        r.par_iter_mut().zip(&q).with_min_len(4096).for_each(|(r, q)| *r -= a * q);
        if r.par_iter().with_min_len(4096).map(|v| v.abs()).reduce(|| 0.0, f64::max) < 2e-3 * most {
            break;
        }
        z.par_iter_mut().zip(&r).zip(rows).with_min_len(4096).for_each(|((z, r), q)| *z = r / q.1 as f64);
        let next = dot(&r, &z);
        let b = next / rz;
        rz = next;
        p.par_iter_mut().zip(&z).with_min_len(4096).for_each(|(p, z)| *p = z + b * *p);
    }
    x.into_iter().map(|v| v as f32).collect()
}

fn main() {
    let mut w = Water::new();
    let rows = FRAMES.div_ceil(COLS);
    let (aw, ah) = (SIDE * COLS, SIDE * rows);
    let mut out = vec![0u8; aw * ah * 4];
    let start = std::time::Instant::now();
    let mut level = DEEP;
    for f in 0..FRAMES {
        let t = FROM + LONG * SLOW * (f as f32 / (FRAMES - 1) as f32).powf(EARLY);
        while w.time < t - 1e-6 {
            w.step(t - w.time);
        }
        let s = w.seen();
        // the usual height, in the last picture
        let mut inner: Vec<f32> = s.iter().enumerate().filter(|(i, _)| ((i % SIDE) as f32 - SIDE as f32 * 0.5).hypot((i / SIDE) as f32 - SIDE as f32 * 0.5) < SIDE as f32 * 0.5 / REACH * 0.9).map(|(_, v)| v[2]).collect();
        inner.sort_by(f32::total_cmp);
        level = inner[inner.len() / 2];
        for (i, v) in s.iter().enumerate() {
            let (x, y) = (i % SIDE, SIDE - 1 - i / SIDE);
            let to = ((f / COLS * SIDE + y) * aw + f % COLS * SIDE + x) * 4;
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            if v[3] > 0.0 {
                out[to..to + 4].copy_from_slice(&[byte(v[0] * 0.5 + 0.5), byte(v[1] * 0.5 + 0.5), byte(v[2] / 2.0), byte(v[3])]);
            } else {
                out[to..to + 4].copy_from_slice(&[128, 128, 0, 0]);
            }
        }
        eprintln!("{f}: {:.3} s, {} particles, level {level:.3}, {:.0} s", w.time, w.p.len(), start.elapsed().as_secs_f32());
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/splash.png");
    let mut e = png::Encoder::new(std::fs::File::create(path).unwrap(), aw as u32, ah as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.write_header().unwrap().write_image_data(&out).unwrap();
    println!("{path}: {FRAMES} pictures of {SIDE}x{SIDE}, still water at {level:.3}");
}
