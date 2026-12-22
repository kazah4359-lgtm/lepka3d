// Flat things: pictures, smoke, spots of light. Every function has a twin in
// sheet.rs of the core: change both.

struct Sheet {
    to0: vec4f, to1: vec4f, to2: vec4f,
    edge: vec4f,
    color: vec4f,
    half_: vec2f, pitch: vec2f,
    p: f32, seed: f32, glow: f32, level: f32,
    shine: vec3f, kind: u32,
    tex: u32, item: u32, over: u32, pad: u32,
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

// Weights of a cubic B-spline.
fn smooth_weights(f: vec2f) -> array<vec2f, 4> {
    let f2 = f * f;
    let f3 = f2 * f;
    return array((1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0, (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0, (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0, f3 / 6.0);
}

fn dim_level(head: u32, k: u32, at: vec2f) -> vec4f {
    let h = images[head];
    let n = min(k, h.z - 1u);
    let l = images[head + 1u + n];
    let q = at * vec2f(h.xy) / exp2(f32(n)) - 0.5;
    let i = floor(q);
    let f = q - i;
    let w = smooth_weights(f);
    var out = vec4f(0.0);
    for (var k = 0; k < 16; k++) {
        let c = vec2i(i) + vec2i(k & 3, k >> 2u) - 1;
        if all(c >= vec2i(0)) && all(c < vec2i(l.yz)) { out += one(l, c.x, c.y) * w[k & 3].x * w[k >> 2u].y; }
    }
    return out;
}

// Without anything sharp in it: beyond its edge a picture is clear.
fn dimmed(head: u32, at: vec2f, l: f32) -> vec4f {
    let k = floor(l);
    let a = dim_level(head, u32(k), at);
    if l - k < 0.004 { return a; }
    return mix(a, dim_level(head, u32(k) + 1u, at), l - k);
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

// How the steam lies in its picture: width, height, columns, moments.
const STEAM = vec4i(144, 184, 6, 96);

fn steam(head: u32, o: vec2f, phase: f32, seed: f32) -> f32 {
    if any(o < vec2f(0.0)) || any(o >= vec2f(1.0)) { return 0.0; }
    let half_ = abs(seed * 0.5);
    let x = select(o.x, 1.0 - o.x, half_ - floor(half_) >= 0.5);
    let turn = phase + seed * 0.381966;
    let t = (turn - floor(turn)) * f32(STEAM.w);
    let a = i32(t) % STEAM.w;
    let k = t - floor(t);
    let b = (a + 1) % STEAM.w;
    let start = images[head + 1u].xy;
    let p = vec2f(x, o.y) * vec2f(STEAM.xy) - 0.5;
    let i = floor(p);
    let f = p - i;
    let w = smooth_weights(f);
    var out = 0.0;
    for (var n = 0; n < 16; n++) {
        let q = vec2i(i) + vec2i(n & 3, n >> 2u) - 1;
        if any(q < vec2i(0)) || any(q >= STEAM.xy) { continue; }
        let one_ = dots[start.x + u32((a / 4) / STEAM.z * STEAM.y + q.y) * start.y + u32((a / 4) % STEAM.z * STEAM.x + q.x)];
        let two = dots[start.x + u32((b / 4) / STEAM.z * STEAM.y + q.y) * start.y + u32((b / 4) % STEAM.z * STEAM.x + q.x)];
        out += mix(unpack4x8unorm(one_)[a % 4], unpack4x8unorm(two)[b % 4], k) * w[n & 3].x * w[n >> 2u].y;
    }
    // wisps rather than fog
    return out * min(out * 1.9, 1.25);
}

// ------------------------------------------------------- liquid after a blow

const NO_PICTURE = 0xffffffffu;
// dots along a side of one moment, moments in a row, moments
const SPLASH = vec3i(232, 8, 64);
const SPLASH_EARLY = 1.3;
const POOL_REACH = 2.0;
const POOL_LONG = 1.75;

fn ramp(x: f32) -> f32 {
    let k = clamp(x, 0.0, 1.0);
    return k * k * (3.0 - 2.0 * k);
}

fn wet(start: vec2u, f: i32, q: vec2i) -> vec4f {
    let c = unpack4x8unorm(dots[start.x + u32(f / SPLASH.y * SPLASH.x + q.y) * start.y + u32(f % SPLASH.y * SPLASH.x + q.x)]);
    return vec4f(c.xy * 2.0 - 1.0, c.z * 2.0, 1.0) * c.w;
}

// Lean, height, presence.
fn splash(head: u32, o: vec2f, t: f32) -> vec4f {
    let f = pow(max(t / POOL_LONG, 0.0), 1.0 / SPLASH_EARLY) * f32(SPLASH.z - 1);
    let a = min(i32(f), SPLASH.z - 1);
    let k = f - f32(a);
    let b = min(a + 1, SPLASH.z - 1);
    let start = images[head + 1u].xy;
    let p = vec2f(o.x / POOL_REACH + 1.0, 1.0 - o.y / POOL_REACH) * (0.5 * f32(SPLASH.x)) - 0.5;
    let i = floor(p);
    let w = smooth_weights(p - i);
    var sum = vec4f(0.0);
    for (var n = 0; n < 16; n++) {
        let q = vec2i(i) + vec2i(n & 3, n >> 2u) - 1;
        if any(q < vec2i(0)) || any(q >= SPLASH.xx) { continue; }
        sum += mix(wet(start, a, q), wet(start, b, q), k) * w[n & 3].x * w[n >> 2u].y;
    }
    if sum.w <= 1e-3 { return vec4f(0.0); }
    return vec4f(sum.xyz / sum.w, sum.w);
}

fn carried(head: u32, o: vec2f, l: f32) -> vec3f {
    let c = picture(head, false, vec2f(o.x + 1.0, 1.0 - o.y) * 0.5, l);
    return c.rgb / max(c.w, 0.02);
}

fn pool(i: u32, place: vec2f, color: vec3f) -> vec4f {
    let s = &sheets[i];
    let r = (*s).half_.x / POOL_REACH;
    let at = place / r;
    let d = length(at);
    let t = (*s).p;
    let pitch = max((*s).pitch.x, (*s).pitch.y) / r;
    let inside = edge(1.0 - d, pitch);
    let rough = select(ramp(t / 0.05) * ramp((POOL_LONG - t) / 0.6), 0.0, t < 0.0);
    var lean = vec2f(0.0);
    var high = 0.0;
    var there = 0.0;
    var dark = 0.0;
    if t >= 0.0 {
        let sn = sin((*s).seed * 2.4);
        let cs = cos((*s).seed * 2.4);
        let own = mat2x2f(cs, -sn, sn, cs);
        let q = splash((*s).tex, own * at, t);
        high = q.z;
        lean = vec2f(q.x * cs - q.y * sn, q.y * cs + q.x * sn) * rough;
        let gone = (1.0 - ramp((1.3 - t) / 0.55)) * clamp((d - 0.98) * 10.0, 0.0, 1.0);
        let wide = clamp(pitch * f32(SPLASH.x) / (4.0 * POOL_REACH), 0.3, 1.0);
        there = clamp((q.w - 0.42 - gone) / wide + 0.5, 0.0, 1.0);
        if d > 0.9 {
            dark = clamp((splash((*s).tex, own * (at + vec2f(-0.05, 0.09)), t).w - 0.2) / 0.6, 0.0, 1.0) * 0.36 * max(1.0 - 2.0 * gone, 0.0);
        }
    }
    let all_ = max(inside, there);
    if max(all_, dark) <= 0.0 { return vec4f(0.0); }
    var c = color;
    let nz = sqrt(max(1.0 - dot(lean, lean), 0.04));
    let fly = clamp(max((high - 0.62) / 0.7, (d - 0.95) * 4.0), 0.0, 1.0) * rough;
    if (*s).over != NO_PICTURE {
        var p = at - lean * min(0.45 * high, 0.5);
        let m = max(length(p), 1e-6);
        let wall = 1.0 - 0.13 * rough;
        if m > wall { p *= max(2.0 * wall - m, 0.0) / m; }
        c = mix(carried((*s).over, p, (*s).level + fly), color, 0.75 * fly);
    }
    let x = normalize(vec2f((*s).to0.x, -(*s).to0.y));
    let y = normalize(vec2f((*s).to1.x, -(*s).to1.y));
    let n = vec3f(x * lean.x + y * lean.y, nz);
    let lit = dot(n, vec3f(-0.501, 0.602, 0.622));
    let back = dot(n, vec3f(0.62, -0.18, 0.764));
    let side = (1.0 - nz) * (1.0 - nz) * (1.0 - nz);
    c *= 1.0 + 0.42 * (max(lit, 0.2) - 0.622) + 0.25 * fly * ramp((lit - 0.78) / 0.18) + 0.3 * side;
    c += 0.75 * ramp((lit - 0.964) / 0.03) + 0.5 * ramp((back - 0.984) / 0.014) + 0.06 * side;
    if inside > 0.0 && there < 1.0 && rough > 0.0 {
        var b = color;
        if (*s).over != NO_PICTURE { b = carried((*s).over, at, (*s).level + 1.5 * rough); }
        c = mix(b * (1.0 - 0.25 * rough), c, there);
    }
    let solid = all_ * (1.0 - 0.4 * fly * (1.0 - inside) * clamp((nz - 0.55) / 0.4, 0.0, 1.0));
    return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), 1.0) * solid + vec4f(0.0, 0.0, 0.0, (1.0 - solid) * dark);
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
            let dim = (*s).seed > 0.0;
            var cover = cut_ * solid;
            if !dim { cover *= edge(h.x - abs(u), (*s).pitch.x) * edge(h.y - abs(v), (*s).pitch.y); }
            if cover <= 0.0 { return clear; }
            let o = vec2f((u / h.x + 1.0) * 0.5, (1.0 - v / h.y) * 0.5);
            var c = vec4f(0.0);
            if dim { c = dimmed((*s).tex, o, (*s).level); } else { c = picture((*s).tex, false, o, (*s).level); }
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
            solid *= steam((*s).tex, vec2f((u / h.x + 1.0) * 0.5, (1.0 - v / h.y) * 0.5), p, (*s).seed) * soft_cut(far, depth, h.x * 0.5);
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
        case 8u: {
            return Film(pool(i, vec2f(u, v), color) * (solid * cut_), glow);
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
