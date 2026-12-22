//! Works out the steam that `steam()` draws: hot air over a wide pot, solved as a
//! flow of gas in a plane. It takes a minute, so the result lies ready in
//! `assets/steam.png`: 96 pictures that repeat without a seam, four to a dot
//! (red, green, blue, solidity), side by side.
//!
//! cargo run --release -p lepka-core --example bake_steam

use rayon::prelude::*;

/// The space the gas moves in. Pictures are half as fine.
const W: usize = 288;
const H: usize = 440;
/// Rows at the top where it thins out and that are not kept.
const TOP: usize = 72;
const FRAMES: usize = 96;
const FIRST: usize = 110;
/// The last pictures melt into the first ones.
const MELT: usize = 36;
const STEPS: usize = 2;
const COLS: usize = 6;

type Grid = Vec<f32>;

fn at(x: usize, y: usize) -> usize {
    y * W + x
}

fn each(f: impl Fn(usize, usize) -> f32 + Sync) -> Grid {
    let mut out = vec![0.0; W * H];
    out.par_chunks_mut(W).enumerate().for_each(|(y, row)| row.iter_mut().enumerate().for_each(|(x, v)| *v = f(x, y)));
    out
}

/// The value between cells; nothing comes in from outside.
fn between(g: &Grid, x: f32, y: f32) -> f32 {
    if !(0.0..(W - 1) as f32).contains(&x) || !(0.0..(H - 1) as f32).contains(&y) {
        return 0.0;
    }
    let (ix, iy) = (x as usize, y as usize);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let i = at(ix, iy);
    (g[i] * (1.0 - fx) + g[i + 1] * fx) * (1.0 - fy) + (g[i + W] * (1.0 - fx) + g[i + W + 1] * fx) * fy
}

fn carry(g: &Grid, u: &Grid, v: &Grid, dt: f32) -> Grid {
    each(|x, y| {
        let i = at(x, y);
        between(g, x as f32 - dt * u[i], y as f32 - dt * v[i])
    })
}

/// The same, there and back again to win back what blurs on the way.
fn carry_sharp(g: &Grid, u: &Grid, v: &Grid, dt: f32) -> Grid {
    let a = carry(g, u, v, dt);
    let b = carry(&a, u, v, -dt);
    each(|x, y| {
        let i = at(x, y);
        let (px, py) = (x as f32 - dt * u[i], y as f32 - dt * v[i]);
        if !(1.0..(W - 2) as f32).contains(&px) || !(1.0..(H - 2) as f32).contains(&py) {
            return a[i];
        }
        let k = at(px as usize, py as usize);
        let c = [g[k], g[k + 1], g[k + W], g[k + W + 1]];
        let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        (a[i] + 0.5 * (g[i] - b[i])).clamp(lo, hi)
    })
}

/// Take out what would press the gas together. `p` is the last answer.
fn even_out(u: &mut Grid, v: &mut Grid, p: &mut Grid) {
    let get = |g: &Grid, x: isize, y: isize| if x < 0 || y < 0 || x >= W as isize || y >= H as isize { 0.0 } else { g[y as usize * W + x as usize] };
    let div = each(|x, y| {
        let (x, y) = (x as isize, y as isize);
        0.5 * (get(u, x + 1, y) - get(u, x - 1, y) + get(v, x, y + 1) - get(v, x, y - 1))
    });
    for _ in 0..90 {
        for odd in 0..2 {
            let q = p.clone();
            p.par_chunks_mut(W).enumerate().for_each(|(y, row)| {
                for x in ((y + odd) % 2..W).step_by(2) {
                    let (sx, sy) = (x as isize, y as isize);
                    let n = 0.25 * (get(&q, sx - 1, sy) + get(&q, sx + 1, sy) + get(&q, sx, sy - 1) + get(&q, sx, sy + 1) - div[at(x, y)]);
                    row[x] += 1.75 * (n - row[x]);
                }
            });
        }
    }
    let (du, dv) = (
        each(|x, y| 0.5 * (get(p, x as isize + 1, y as isize) - get(p, x as isize - 1, y as isize))),
        each(|x, y| 0.5 * (get(p, x as isize, y as isize + 1) - get(p, x as isize, y as isize - 1))),
    );
    u.iter_mut().zip(du).for_each(|(a, b)| *a -= b);
    v.iter_mut().zip(dv).for_each(|(a, b)| *a -= b);
}

/// Smooth noise that repeats, as many hills as `n` across and down.
fn hills(seed: u32, n: usize) -> Grid {
    let rnd = |x: usize, y: usize| {
        let mut h = (x % n) as u32 ^ ((y % n) as u32).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
        (h ^ (h >> 15)) as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    each(|x, y| {
        let (px, py) = (x as f32 / W as f32 * n as f32, y as f32 / H as f32 * n as f32);
        let (ix, iy) = (px as usize, py as usize);
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (fx, fy) = (s(px.fract()), s(py.fract()));
        (rnd(ix, iy) * (1.0 - fx) + rnd(ix + 1, iy) * fx) * (1.0 - fy) + (rnd(ix, iy + 1) * (1.0 - fx) + rnd(ix + 1, iy + 1) * fx) * fy
    })
}

fn main() {
    let (cx, cy, rx, ry) = (W as f32 * 0.5, H as f32 - 84.0, 84.0, 50.0);
    let (a, b, push) = (hills(3, 16), hills(11, 26), hills(29, 9));
    let (mut u, mut v, mut d, mut p) = (vec![0.0; W * H], vec![0.0; W * H], vec![0.0; W * H], vec![0.0; W * H]);
    let mut shots: Vec<Grid> = Vec::new();
    for f in 0..FIRST + FRAMES + MELT {
        for s in 0..STEPS {
            let t = f as f32 + s as f32 / STEPS as f32;
            let dt = 1.0 / STEPS as f32;
            let roll = |g: &Grid, x: usize, y: usize, right: f32, down: f32| g[at((x + right as usize) % W, (y + down as usize) % H)];
            // it comes off the pot in patches that wander
            let from = each(|x, y| {
                let (ex, ey) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
                let m = (1.3 - ex * ex - ey * ey).clamp(0.0, 1.0);
                if m <= 0.0 { 0.0 } else { m * (roll(&a, x, y, t * 0.9, t * 1.6) + 0.7 * roll(&b, x, y, t * 0.5 + 40.0, t * 2.2) + 0.22).max(0.0) }
            });
            let thin = |y: usize| 1.0 - (y as f32 / TOP as f32 / 1.6).min(1.0);
            let turn = each(|x, y| if x == 0 || y == 0 || x == W - 1 || y == H - 1 { 0.0 } else { 0.5 * (v[at(x + 1, y)] - v[at(x - 1, y)] - u[at(x, y + 1)] + u[at(x, y - 1)]) });
            for i in 0..W * H {
                let (x, y) = (i % W, i / W);
                d[i] = (d[i] + dt * from[i] * 0.05) * (1.0 - 0.012 * dt) * (1.0 - thin(y) * 0.12 * dt);
                v[i] -= dt * (d[i] * 0.85 + from[i] * 0.012);
                u[i] += dt * (0.010 * (t * 0.11).sin() + (0.10 * d[i].min(1.0) + 0.02 * from[i]) * roll(&push, x, y, t * 0.7, t * 2.5) + 0.006);
                v[i] *= 1.0 - thin(y) * 0.05 * dt;
                // keep small whirls alive
                if x > 1 && y > 1 && x < W - 2 && y < H - 2 {
                    let gx = 0.5 * (turn[i + 1].abs() - turn[i - 1].abs());
                    let gy = 0.5 * (turn[i + W].abs() - turn[i - W].abs());
                    let g = gx.hypot(gy) + 1e-5;
                    u[i] += dt * 0.07 * gy / g * turn[i];
                    v[i] -= dt * 0.07 * gx / g * turn[i];
                }
            }
            even_out(&mut u, &mut v, &mut p);
            let (nu, nv) = (carry(&u, &u, &v, dt), carry(&v, &u, &v, dt));
            (u, v) = (nu, nv);
            u.iter_mut().chain(&mut v).for_each(|q| *q *= 1.0 - 0.006 * dt);
            d = carry_sharp(&d, &u, &v, dt);
        }
        if f >= FIRST {
            shots.push(d.clone());
        }
        eprint!("\r{} / {}, most {:.2} ", f + 1, FIRST + FRAMES + MELT, d.iter().fold(0.0f32, |a, b| a.max(*b)));
    }
    // half as fine, without a seam in time
    let (pw, ph) = (W / 2, (H - TOP) / 2);
    let small = |g: &Grid| -> Vec<f32> {
        (0..pw * ph)
            .map(|i| {
                let k = at(i % pw * 2, i / pw * 2 + TOP);
                let m = (g[k] + g[k + 1] + g[k + W] + g[k + W + 1]) * 0.25;
                1.0 - (-m * 1.15).exp()
            })
            .collect()
    };
    let small: Vec<Vec<f32>> = shots.iter().map(small).collect();
    let rows = FRAMES.div_ceil(4).div_ceil(COLS);
    let (aw, ah) = (pw * COLS, ph * rows);
    let mut out = vec![0u8; aw * ah * 4];
    for f in 0..FRAMES {
        let k = if f < MELT { f as f32 / MELT as f32 } else { 1.0 };
        let (cell, channel) = (f / 4, f % 4);
        for i in 0..pw * ph {
            let q = small[f][i] * k + if f < MELT { small[f + FRAMES][i] * (1.0 - k) } else { 0.0 };
            // nothing may touch the sides of the picture
            let (x, y) = (i % pw, i / pw);
            let rim = |v: usize, n: usize| ((v.min(n - 1 - v)) as f32 / 14.0).min(1.0);
            let high = (y as f32 / (ph as f32 * 0.3)).min(1.0);
            let q = q * rim(x, pw) * rim(y, ph) * high * high * (3.0 - 2.0 * high);
            let to = (cell / COLS * ph + y) * aw + cell % COLS * pw + x;
            out[to * 4 + channel] = (q * 255.0 + 0.5) as u8;
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/steam.png");
    let mut e = png::Encoder::new(std::fs::File::create(path).unwrap(), aw as u32, ah as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    e.write_header().unwrap().write_image_data(&out).unwrap();
    eprintln!("\n{path}: {pw}x{ph}, {FRAMES} pictures");
}
