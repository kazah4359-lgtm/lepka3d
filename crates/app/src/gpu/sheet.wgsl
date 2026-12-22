// Flat things: pictures, smoke, spots of light. Every function has a twin in
// sheet.rs of the core: change both.

struct Sheet {
    to0: vec4f, to1: vec4f, to2: vec4f,
    edge: vec4f,
    color: vec4f,
    half_: vec2f, pitch: vec2f,
    p: f32, seed: f32, glow: f32, level: f32,
    shine: vec3f, kind: u32,
    tex: u32, item: u32, pad: vec2u,
}

@group(0) @binding(0) var<uniform> size: vec4f;
@group(0) @binding(1) var<storage, read> sheets: array<Sheet>;
// for each picture: its size, number of levels and of soft levels; then each
// level's start and size
@group(0) @binding(2) var<storage, read> images: array<vec4u>;
@group(0) @binding(3) var<storage, read> dots: array<u32>;
// how far the solid surface is, how far the next one behind a clear thing, and
// from how many dots aside flat things between the two are seen
@group(0) @binding(4) var solid_depth: texture_2d<f32>;
// the light of a clear thing itself, and how much shows through it
@group(0) @binding(5) var solid_body: texture_2d<f32>;
// where solid things are drawn again at every moment
@group(0) @binding(6) var busy: texture_2d<f32>;

const MARGIN = 5.0;

struct Corner {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) i: u32,
}

@vertex
fn corner(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Corner {
    let e = sheets[i].edge;
    let x = select(e.x, e.z, v == 1u || v == 2u || v == 4u);
    let y = select(e.y, e.w, v == 2u || v == 4u || v == 5u);
    return Corner(vec4f(x / size.x * 2.0 - 1.0, 1.0 - y / size.y * 2.0, 0.0, 1.0), i);
}

// ------------------------------------------------------------- the pictures

fn weights(t: f32) -> vec4f {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4f(-t + 2.0 * t2 - t3, 2.0 - 5.0 * t2 + 3.0 * t3, t + 4.0 * t2 - 3.0 * t3, t3 - t2);
}

fn one(l: vec4u, x: i32, y: i32) -> vec4f {
    let q = clamp(vec2i(x, y), vec2i(0), vec2i(l.yz) - 1);
    return unpack4x8unorm(dots[l.x + u32(q.y) * l.y + u32(q.x)]);
}

fn cubic(l: vec4u, at: vec2f) -> vec4f {
    let q = at - 0.5;
    let i = floor(q);
    let f = q - i;
    let n = vec2i(i);
    if (f.x < 0.004 || f.x > 0.996) && (f.y < 0.004 || f.y > 0.996) {
        return one(l, n.x + select(0, 1, f.x > 0.5), n.y + select(0, 1, f.y > 0.5));
    }
    let wx = weights(f.x);
    let wy = weights(f.y);
    var out = vec4f(0.0);
    for (var j = 0; j < 4; j++) {
        let r = one(l, n.x - 1, n.y + j - 1) * wx.x + one(l, n.x, n.y + j - 1) * wx.y
            + one(l, n.x + 1, n.y + j - 1) * wx.z + one(l, n.x + 2, n.y + j - 1) * wx.w;
        out += r * wy[j];
    }
    return clamp(out, vec4f(0.0), vec4f(clamp(out.w, 0.0, 1.0)));
}

fn level(head: u32, soft: bool, k: u32, at: vec2f) -> vec4f {
    let h = images[head];
    let last = select(h.z, h.w, soft) - 1u;
    let n = min(k, last);
    let l = images[head + 1u + select(0u, h.z, soft) + n];
    return cubic(l, at * vec2f(h.xy) / exp2(f32(n)) + select(0.0, MARGIN, soft));
}

fn picture(head: u32, soft: bool, at: vec2f, l: f32) -> vec4f {
    let k = floor(l);
    let a = level(head, soft, u32(k), at);
    if l - k < 0.004 { return a; }
    return mix(a, level(head, soft, u32(k) + 1u, at), l - k);
}

// ------------------------------------------------------------ smoke and steam

fn cloud(p: vec2f, seed: f32) -> f32 {
    let d = length(p);
    if d >= 1.0 { return 0.0; }
    let q = vec3f(p.x * 1.7 + seed * 3.1, p.y * 1.7 - seed * 1.7, seed * 7.3);
    let n = noise1(q) + 0.55 * noise1(q * 2.1 + 17.3) + 0.3 * noise1(q * 4.3 + 5.7);
    let k = clamp((1.0 - d + 0.30 * n * (0.4 + d)) / 0.75, 0.0, 1.0);
    let rim = min((1.0 - d) * 5.0, 1.0);
    return k * k * (3.0 - 2.0 * k) * rim * clamp(0.82 + 0.18 * n, 0.0, 1.0);
}

fn wrap(a: i32, n: i32) -> i32 {
    return ((a % n) + n) % n;
}

fn round_noise(p: vec3f, ry: i32, rz: i32) -> f32 {
    let i = vec3i(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let y0 = wrap(i.y, ry);
    let y1 = wrap(i.y + 1, ry);
    let z0 = wrap(i.z, rz);
    let z1 = wrap(i.z + 1, rz);
    let a = mix(lattice(vec3i(i.x, y0, z0)), lattice(vec3i(i.x + 1, y0, z0)), u.x);
    let b = mix(lattice(vec3i(i.x, y1, z0)), lattice(vec3i(i.x + 1, y1, z0)), u.x);
    let c = mix(lattice(vec3i(i.x, y0, z1)), lattice(vec3i(i.x + 1, y0, z1)), u.x);
    let d = mix(lattice(vec3i(i.x, y1, z1)), lattice(vec3i(i.x + 1, y1, z1)), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

fn ridge(v: f32) -> f32 {
    let k = 1.0 - abs(v);
    return k * k * k;
}

fn fade(v: f32) -> f32 {
    let k = clamp(v, 0.0, 1.0);
    return k * k * (3.0 - 2.0 * k);
}

fn steam(x: f32, y: f32, tall: f32, phase: f32, seed: f32) -> f32 {
    if y < 0.0 || y >= 1.0 { return 0.0; }
    let shift = seed * 13.7;
    let up = y * tall * 1.3 - phase * 8.0;
    let z = phase * 4.0;
    let sway = 0.30 * y * round_noise(vec3f(shift, up * 0.5, z), 4, 4);
    let wide = 0.30 + 0.60 * y;
    let q = (x - sway) / wide;
    let side = 1.0 - q * q;
    if side <= 0.0 { return 0.0; }
    let p = vec3f(q * 1.5 + shift, up, z);
    let bent = p + vec3f(0.75 * round_noise(p + vec3f(31.0, 0.0, 0.0), 8, 4), 0.35 * round_noise(p + vec3f(57.0, 0.0, 0.0), 8, 4), 0.0);
    let a = ridge(round_noise(bent, 8, 4) * 1.5);
    let b = ridge(round_noise(vec3f(bent.x * 2.0 + 9.0, bent.y * 2.0, bent.z), 16, 4) * 1.4);
    let n = (a * 0.72 + b * 0.28 + 0.10) * (0.55 + 0.75 * a);
    return clamp(n * side * sqrt(side) * fade(min(y / 0.18, 1.0)) * fade((1.0 - y) / 0.65), 0.0, 1.0);
}

// -------------------------------------------------------------- what a dot is

fn edge(d: f32, pitch: f32) -> f32 {
    return clamp(d / pitch + 0.5, 0.0, 1.0);
}

fn soft_cut(far: f32, depth: f32, soft: f32) -> f32 {
    return clamp((far - depth) / soft, 0.0, 1.0);
}

fn band(d: f32, w: f32) -> f32 {
    return exp(-(d / w) * (d / w));
}

struct Film { c: vec4f, light: f32 }

fn look(i: u32, x: f32, y: f32, far: f32) -> Film {
    let clear = Film(vec4f(0.0), 0.0);
    let s = &sheets[i];
    let at = vec3f(x, y, 1.0);
    let q = dot((*s).to2.xyz, at);
    if q <= 0.0 { return clear; }
    let u = dot((*s).to0.xyz, at) / q;
    let v = dot((*s).to1.xyz, at) / q;
    let depth = 1.0 / q;
    let h = (*s).half_;
    let color = (*s).color.rgb;
    let p = (*s).p;
    let glow = (*s).glow;
    var solid = (*s).color.a;
    let cut_ = select(0.0, 1.0, far > depth);
    switch (*s).kind {
        case 0u: {
            let cover = edge(h.x - abs(u), (*s).pitch.x) * edge(h.y - abs(v), (*s).pitch.y) * cut_ * solid;
            if cover <= 0.0 { return clear; }
            var c = picture((*s).tex, false, vec2f((u / h.x + 1.0) * 0.5, (1.0 - v / h.y) * 0.5), (*s).level);
            let shine = (*s).shine;
            if shine.z > 0.0 && c.w > 0.0 {
                let w = max(shine.y, 1e-4);
                let d = (u + v * 0.45) / h.x * 0.5 + 0.5 - shine.x;
                let bright = (c.x * 0.3 + c.y * 0.6 + c.z * 0.1) / c.w;
                let m = (band(d, w) + 0.5 * band(d + 2.4 * w, w * 0.4)) * clamp((bright - 0.2) / 0.45, 0.1, 1.0) * shine.z;
                c += (vec4f(c.w) - c) * min(m, 1.0);
            }
            c = min(c * vec4f(color * p, 1.0), vec4f(c.w)) * cover;
            return Film(c, glow);
        }
        case 1u: {
            let r = min(p, min(h.x, h.y));
            let e = abs(vec2f(u, v)) - h + r;
            let d = length(max(e, vec2f(0.0))) + min(max(e.x, e.y), 0.0) - r;
            var cover = 0.0;
            if (*s).seed > 0.0 {
                let k = clamp(0.5 - d / (4.0 * (*s).seed), 0.0, 1.0);
                cover = k * k * (3.0 - 2.0 * k);
            } else {
                cover = edge(-d, max((*s).pitch.x, (*s).pitch.y));
            }
            solid *= cover * cut_;
            return Film(vec4f(color * solid, solid), glow);
        }
        case 2u: {
            let o = vec2f(u, v) / h.x;
            let n = cloud(o, (*s).seed);
            if n <= 0.0 { return clear; }
            let m = cloud(o + vec2f(-0.16, 0.2), (*s).seed);
            let lit = clamp(1.0 + (n - m) * 0.55, 0.62, 1.12);
            solid *= n * soft_cut(far, depth, h.x * 0.5);
            return Film(vec4f(min(color * lit, vec3f(1.0)) * solid, solid), glow);
        }
        case 3u: {
            solid *= steam(u / h.x, v / h.y * 0.5 + 0.5, h.y / h.x, p, (*s).seed) * soft_cut(far, depth, h.x * 0.5);
            return Film(vec4f(color * solid, solid), glow);
        }
        case 4u: {
            let d = (u * u + v * v) / (h.x * h.x);
            solid *= max(exp(-3.5 * d) - 0.0302, 0.0) / 0.9698 * soft_cut(far, depth, h.x * 0.5);
            return Film(vec4f(color * solid, 0.0), glow);
        }
        case 5u: {
            let e = abs(vec2f(u, v)) / h.x;
            let d = length(e);
            let k = exp(-e.x * 3.4 - e.y * 36.0) + exp(-e.y * 3.4 - e.x * 36.0) + 0.9 * exp(-d * d * 70.0) + 0.22 * exp(-d * d * 7.0);
            solid = min(k * solid, 1.0) * clamp(1.0 - d, 0.0, 1.0) * cut_;
            let c = mix(color, vec3f(1.0), clamp(k - 0.5, 0.0, 1.0));
            return Film(vec4f(c * solid, solid * 0.6), glow);
        }
        case 6u: {
            let d = (length(vec2f(u, v)) - (h.x - 2.0 * p)) / max(p, 1e-6);
            let line = exp(-d * d * 2.0);
            solid *= select(line * 0.65 + exp(d * 0.45) * 0.35, line, d > 0.0) * cut_;
            return Film(vec4f(color * solid, 0.0), glow);
        }
        default: {
            let c = picture((*s).tex, true, vec2f((u / h.x + 1.0) * 0.5, (1.0 - v / h.y) * 0.5), (*s).level);
            return Film(vec4f(0.0, 0.0, 0.0, c.w * solid * cut_), 0.0);
        }
    }
}

struct Out { @location(0) paint: vec4f, @location(1) light: vec4f }

// Flat things that never change are already there, but not over solid ones that
// were drawn again.
@fragment
fn patch_(c: Corner) -> Out {
    if textureLoad(busy, vec2i(c.at.xy), 0).r == 0.0 { discard; }
    return over(c);
}

@fragment
fn film(c: Corner) -> Out {
    return over(c);
}

fn over(c: Corner) -> Out {
    let at = vec2i(c.at.xy);
    let solid = textureLoad(solid_depth, at, 0);
    var f = look(c.i, c.at.x, c.at.y, solid.x);
    let body = textureLoad(solid_body, at, 0);
    if body.w > 0.0 {
        // `through` in sheet.rs
        let far = look(c.i, c.at.x + solid.z, c.at.y + solid.w, solid.y);
        let near = look(c.i, c.at.x + solid.z, c.at.y + solid.w, solid.x);
        let b = far.c - near.c;
        f.c += vec4f(b.rgb * body.w + body.rgb * b.w, b.w);
        f.light = max(f.light, far.light * body.w);
    }
    return Out(f.c, vec4f(f.c.rgb * f.light, f.c.a));
}
