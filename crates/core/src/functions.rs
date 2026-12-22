//! The functions a scene can call. Angles are in degrees everywhere.

use glam::{DVec3, Vec3};

#[derive(Clone, Debug)]
pub enum V {
    Num(f64),
    Vec(DVec3),
    Color(Vec3),
    List(Vec<V>),
    Str(String),
    Other,
}

pub enum Fail {
    Unknown,
    /// How it should be called.
    Usage(&'static str),
}

pub const NAMES: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan2", "abs", "sign", "floor", "ceil", "int", "frac",
    "sqrt", "min", "max", "clamp", "mix", "smooth", "keys", "wave", "bounce", "noise", "rand",
    "when", "pick", "len", "dist", "dot", "cross", "unit", "polar", "elbow", "curve", "ngon", "star", "hsv",
    "exp", "fade", "pulse", "spring", "shiver", "throw",
];

pub fn call(name: &str, a: &[V]) -> Result<V, Fail> {
    use V::*;
    let bad = |u: &'static str| Err(Fail::Usage(u));
    let one = |f: fn(f64) -> f64, u: &'static str| match a {
        [Num(x)] => Ok(Num(f(*x))),
        _ => Err(Fail::Usage(u)),
    };
    match name {
        "sin" => one(|x| x.to_radians().sin(), "sin(degrees)"),
        "cos" => one(|x| x.to_radians().cos(), "cos(degrees)"),
        "tan" => one(|x| x.to_radians().tan(), "tan(degrees)"),
        "asin" => one(|x| x.clamp(-1.0, 1.0).asin().to_degrees(), "asin(x)"),
        "acos" => one(|x| x.clamp(-1.0, 1.0).acos().to_degrees(), "acos(x)"),
        "atan2" => match a {
            [Num(y), Num(x)] => Ok(Num(y.atan2(*x).to_degrees())),
            _ => bad("atan2(y, x)"),
        },
        "abs" => match a {
            [Num(x)] => Ok(Num(x.abs())),
            [Vec(v)] => Ok(Vec(v.abs())),
            _ => bad("abs(x)"),
        },
        "sign" => one(|x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }, "sign(x)"),
        "floor" => one(f64::floor, "floor(x)"),
        "ceil" => one(f64::ceil, "ceil(x)"),
        "int" => one(f64::trunc, "int(x)"),
        "frac" => one(|x| x - x.floor(), "frac(x)"),
        "sqrt" => one(|x| x.max(0.0).sqrt(), "sqrt(x)"),
        "min" | "max" => {
            let mut best = None;
            for v in a {
                let Num(x) = v else { return bad("min(a, b, ...), max(a, b, ...)") };
                best = Some(match best {
                    None => *x,
                    Some(b) if name == "min" => x.min(b),
                    Some(b) => x.max(b),
                });
            }
            best.map(Num).ok_or(Fail::Usage("min(a, b, ...), max(a, b, ...)"))
        }
        "clamp" => match a {
            [Num(x), Num(lo), Num(hi)] => Ok(Num(x.min(lo.max(*hi)).max(*lo))),
            _ => bad("clamp(x, low, high)"),
        },
        "mix" => match a {
            [a, b, Num(k)] => mix(a, b, *k).ok_or(Fail::Usage("mix(a, b, 0..1)")),
            _ => bad("mix(a, b, 0..1)"),
        },
        "smooth" => match a {
            [Num(a), Num(b), Num(x)] => Ok(Num(ease((x - a) / (b - a)))),
            _ => bad("smooth(start, end, x)"),
        },
        "keys" => keys(a),
        "wave" => one(|x| (x * std::f64::consts::TAU).sin(), "wave(turns)"),
        "bounce" => one(|x| (x * std::f64::consts::PI).sin().abs(), "bounce(hops)"),
        "noise" => match a {
            [Num(x)] => Ok(Num(noise(*x, 0.0))),
            [Num(x), Num(k)] => Ok(Num(noise(*x, *k))),
            _ => bad("noise(x) or noise(x, seed)"),
        },
        "rand" => match a {
            [Num(i)] => Ok(Num(rand(*i, 0.0))),
            [Num(i), Num(k)] => Ok(Num(rand(*i, *k))),
            _ => bad("rand(i) or rand(i, seed)"),
        },
        "when" => match a {
            [Num(c), a, b] => Ok(if *c != 0.0 { a.clone() } else { b.clone() }),
            _ => bad("when(condition, yes, no)"),
        },
        "pick" => match a {
            [List(l), Num(i)] if !l.is_empty() => Ok(l[(i.floor() as i64).rem_euclid(l.len() as i64) as usize].clone()),
            _ => bad("pick([a, b, c], i): counted from 0, round and round"),
        },
        "len" => match a {
            [Vec(v)] => Ok(Num(v.length())),
            [List(l)] => Ok(Num(l.len() as f64)),
            _ => bad("len(point) or len(list)"),
        },
        "dist" => match a {
            [Vec(a), Vec(b)] => Ok(Num(a.distance(*b))),
            _ => bad("dist(a, b)"),
        },
        "dot" => match a {
            [Vec(a), Vec(b)] => Ok(Num(a.dot(*b))),
            _ => bad("dot(a, b)"),
        },
        "cross" => match a {
            [Vec(a), Vec(b)] => Ok(Vec(a.cross(*b))),
            _ => bad("cross(a, b)"),
        },
        "unit" => match a {
            [Vec(v)] => Ok(Vec(v.try_normalize().unwrap_or(DVec3::Y))),
            _ => bad("unit(point)"),
        },
        "polar" => match a {
            [Num(d), Num(r)] => Ok(Vec(polar(*d, *r, 0.0))),
            [Num(d), Num(r), Num(y)] => Ok(Vec(polar(*d, *r, *y))),
            _ => bad("polar(degrees, radius) or polar(degrees, radius, y): 0 is front, 90 is right"),
        },
        "elbow" => match a {
            [Vec(a), Vec(b), Num(l), Vec(d)] => Ok(Vec(
                crate::eval::elbow(a.as_vec3(), b.as_vec3(), *l as f32, d.as_vec3()).as_dvec3(),
            )),
            _ => bad("elbow(a, b, length, direction)"),
        },
        "curve" => match a {
            [List(l)] | [List(l), Num(_)] => {
                let steps = if let Some(Num(n)) = a.get(1) { n.clamp(1.0, 32.0) as usize } else { 6 };
                let pts: Option<std::vec::Vec<Vec3>> =
                    l.iter().map(|p| if let Vec(v) = p { Some(v.as_vec3()) } else { None }).collect();
                match pts {
                    Some(p) if p.len() >= 3 => Ok(List(
                        crate::eval::smooth_line(&p, true, steps).into_iter().map(|p| Vec(p.as_dvec3())).collect(),
                    )),
                    _ => bad("curve([(x, y), (x, y), (x, y), ...]) or curve([...], steps)"),
                }
            }
            _ => bad("curve([(x, y), (x, y), (x, y), ...]) or curve([...], steps)"),
        },
        "ngon" => match a {
            [Num(n), Num(r)] => Ok(List(around(n.clamp(3.0, 256.0) as usize, |_| *r))),
            _ => bad("ngon(corners, radius)"),
        },
        "star" => match a {
            [Num(n), Num(r1), Num(r2)] => {
                Ok(List(around(n.clamp(2.0, 128.0) as usize * 2, |i| if i % 2 == 0 { *r1 } else { *r2 })))
            }
            _ => bad("star(points, outer radius, inner radius)"),
        },
        "exp" => one(f64::exp, "exp(x)"),
        // the next ones take seconds since something happened, see `after`
        "fade" => match a {
            [Num(x), Num(k)] => Ok(Num(if *x < 0.0 { 0.0 } else { (-k * x).exp() })),
            _ => bad("fade(seconds since, speed)"),
        },
        "pulse" => match a {
            [Num(x), Num(up), Num(down)] => {
                Ok(Num(if *x < 0.0 { 0.0 } else if x < up { ease(x / up) } else { 1.0 - ease((x - up) / down) }))
            }
            _ => bad("pulse(seconds since, time up, time down)"),
        },
        "spring" | "shiver" => {
            let (x, f, d) = match a {
                [Num(x)] => (*x, 3.0, 7.0),
                [Num(x), Num(f), Num(d)] => (*x, *f, *d),
                _ => return bad("spring(seconds since, swings a second, damping), shiver the same way"),
            };
            let turn = std::f64::consts::TAU * f * x;
            Ok(Num(match (x < 0.0, name) {
                (true, _) => 0.0,
                (_, "spring") => 1.0 - (-d * x).exp() * turn.cos(),
                _ => (-d * x).exp() * turn.sin(),
            }))
        }
        "throw" => match a {
            [Vec(p), Vec(v), Num(g), Num(x)] => {
                let x = x.max(0.0);
                Ok(Vec(*p + *v * x - DVec3::Y * (0.5 * g * x * x)))
            }
            _ => bad("throw(from, speed, gravity, seconds since)"),
        },
        "hsv" => match a {
            [Num(h), Num(s), Num(v)] => Ok(Color(hsv(*h, *s, *v))),
            _ => bad("hsv(0..360, 0..1, 0..1)"),
        },
        _ => Err(Fail::Unknown),
    }
}

fn mix(a: &V, b: &V, k: f64) -> Option<V> {
    Some(match (a, b) {
        (V::Num(a), V::Num(b)) => V::Num(a + (b - a) * k),
        (V::Vec(a), V::Vec(b)) => V::Vec(a.lerp(*b, k)),
        (V::Color(a), V::Color(b)) => V::Color(a.lerp(*b, k as f32)),
        _ => return None,
    })
}

fn ease(x: f64) -> f64 {
    let x = if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
    x * x * (3.0 - 2.0 * x)
}

/// `keys(t, t0, v0, t1, v1, ...)`: from value to value, slowing down at each.
fn keys(a: &[V]) -> Result<V, Fail> {
    const USAGE: Fail = Fail::Usage("keys(t, 0, value, 0.5, value, 1, value): times go up");
    let [V::Num(t), rest @ ..] = a else { return Err(USAGE) };
    if rest.len() < 2 || rest.len() % 2 != 0 {
        return Err(USAGE);
    }
    let mut frames = Vec::new();
    for p in rest.chunks(2) {
        let V::Num(at) = p[0] else { return Err(USAGE) };
        if frames.last().is_some_and(|(last, _)| at < *last) {
            return Err(USAGE);
        }
        frames.push((at, &p[1]));
    }
    if *t <= frames[0].0 {
        return Ok(frames[0].1.clone());
    }
    for w in frames.windows(2) {
        if *t < w[1].0 {
            return mix(w[0].1, w[1].1, ease((t - w[0].0) / (w[1].0 - w[0].0))).ok_or(USAGE);
        }
    }
    Ok(frames[frames.len() - 1].1.clone())
}

fn hash(x: i64, k: i64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (k as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// The same number from 0 to 1 for the same arguments, every time.
fn rand(i: f64, k: f64) -> f64 {
    hash((i * 1024.0).round() as i64, (k * 1024.0).round() as i64 + 77)
}

/// A smooth random wander from -1 to 1.
fn noise(x: f64, k: f64) -> f64 {
    let i = x.floor();
    let g = |n: f64| hash(n as i64, (k * 1024.0).round() as i64) * 2.0 - 1.0;
    let f = x - i;
    g(i) + (g(i + 1.0) - g(i)) * ease(f)
}

fn polar(deg: f64, r: f64, y: f64) -> DVec3 {
    let a = deg.to_radians();
    DVec3::new(a.sin() * r, y, a.cos() * r)
}

fn around(n: usize, r: impl Fn(usize) -> f64) -> Vec<V> {
    (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            V::Vec(DVec3::new(a.sin() * r(i), a.cos() * r(i), 0.0))
        })
        .collect()
}

fn hsv(h: f64, s: f64, v: f64) -> Vec3 {
    let f = |n: f64| {
        let k = (n + h.rem_euclid(360.0) / 60.0) % 6.0;
        let c = v - v * s * k.min(4.0 - k).clamp(0.0, 1.0);
        (c.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    crate::world::srgb_to_linear([f(5.0), f(3.0), f(1.0)])
}
