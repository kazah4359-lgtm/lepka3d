// Flat things: pictures, smoke, spots of light. Every function has a twin in
// sheet.rs of the core: change both.

struct Sheet {
    to0: vec4f, to1: vec4f, to2: vec4f,
    edge: vec4f,
    color: vec4f,
    half_: vec2f, pitch: vec2f,
    p: f32, seed: f32, glow: f32, level: f32,
    shine: vec3f, kind: u32,
    tex: u32, item: u32, over: u32,
    // how far beyond its half sizes it shows; below 0 anywhere in its frame
    room: f32,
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
    let s = &sheets[i];
    let e = (*s).edge;
    let right = v == 1u || v == 2u || v == 4u;
    let down = v == 2u || v == 4u || v == 5u;
    var x = select(e.x, e.z, right);
    var y = select(e.y, e.w, down);
    if (*s).room >= 0.0 {
        // its own corners: a turned sheet fills only a part of the frame around it
        let h = (*s).half_ + (*s).room + max((*s).pitch.x, (*s).pitch.y);
        let a = (*s).to0.xyz;
        let b = (*s).to1.xyz;
        let c = (*s).to2.xyz;
        let p = cross(b, c) * select(-h.x, h.x, right) + cross(c, a) * select(h.y, -h.y, down) + cross(a, b);
        x = p.x / p.z;
        y = p.y / p.z;
    }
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
    // four moments to a dot
    let c = vec2i(a, b) >> vec2u(2u);
    let here = start.x + vec2u(c / STEAM.z * STEAM.y) * start.y + vec2u(c % STEAM.z * STEAM.x);
    var out = 0.0;
    for (var n = 0; n < 16; n++) {
        let q = vec2i(i) + vec2i(n & 3, n >> 2u) - 1;
        if any(q < vec2i(0)) || any(q >= STEAM.xy) { continue; }
        let at = u32(q.y) * start.y + u32(q.x);
        let one_ = unpack4x8unorm(dots[here.x + at]);
        let two = unpack4x8unorm(dots[here.y + at]);
        out += mix(one_[a & 3], two[b & 3], k) * w[n & 3].x * w[n >> 2u].y;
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

// Where a moment begins in the picture of all of them.
fn moment(start: vec2u, f: i32) -> u32 {
    return start.x + u32((f / SPLASH.y) * SPLASH.x) * start.y + u32((f % SPLASH.y) * SPLASH.x);
}

fn splash_place(o: vec2f) -> vec2f {
    return vec2f(o.x / POOL_REACH + 1.0, 1.0 - o.y / POOL_REACH) * (0.5 * f32(SPLASH.x)) - 0.5;
}

fn wet(at: u32) -> vec4f {
    let c = unpack4x8unorm(dots[at]);
    return vec4f(c.xy * 2.0 - 1.0, c.z * 2.0, 1.0) * c.w;
}

// Whether there is any liquid, roughly.
fn wet_at(start: vec2u, base: u32, o: vec2f) -> f32 {
    let p = splash_place(o);
    let i = vec2i(floor(p));
    if any(i < vec2i(0)) || any(i >= SPLASH.xx - 1) { return 0.0; }
    let f = p - floor(p);
    let at = base + u32(i.y) * start.y + u32(i.x);
    let a = vec2f(unpack4x8unorm(dots[at]).w, unpack4x8unorm(dots[at + start.y]).w);
    let b = vec2f(unpack4x8unorm(dots[at + 1u]).w, unpack4x8unorm(dots[at + start.y + 1u]).w);
    let c = mix(a, b, f.x);
    return mix(c.x, c.y, f.y);
}

// A place of a pool before its colour is known.
struct Wave {
    // where to look the picture up and at which of its sizes
    from_: vec2f, level: f32,
    lean: vec2f, nz: f32, fly: f32,
    inside: f32, there: f32, dark: f32, under: f32,
}

fn wave(i: u32, place: vec2f) -> Wave {
    let s = &sheets[i];
    let r = (*s).half_.x / POOL_REACH;
    let at = place / r;
    let d = length(at);
    let t = (*s).p;
    let pitch = max((*s).pitch.x, (*s).pitch.y) / r;
    var w = Wave(at, (*s).level, vec2f(0.0), 1.0, 0.0, edge(1.0 - d, pitch), 1.0, 0.0, 1.0);
    if t < 0.0 {
        w.there = w.inside;
        return w;
    }
    let rough = ramp(t / 0.05) * ramp((POOL_LONG - t) / 0.6);
    let turn_ = (*s).seed * 2.4;
    let own = mat2x2f(cos(turn_), -sin(turn_), sin(turn_), cos(turn_));
    let f = pow(t / POOL_LONG, 1.0 / SPLASH_EARLY) * f32(SPLASH.z - 1);
    let a = min(i32(f), SPLASH.z - 1);
    let k = f - f32(a);
    let start = images[(*s).tex + 1u].xy;
    let one_ = moment(start, a);
    let two = moment(start, min(a + 1, SPLASH.z - 1));
    let p = splash_place(own * at);
    let n0 = floor(p);
    let g = smooth_weights(p - n0);
    var sum = vec4f(0.0);
    for (var n = 0; n < 16; n++) {
        let q = vec2i(n0) + vec2i(n & 3, n >> 2u) - 1;
        if any(q < vec2i(0)) || any(q >= SPLASH.xx) { continue; }
        let to = u32(q.y) * start.y + u32(q.x);
        sum += mix(wet(one_ + to), wet(two + to), k) * g[n & 3].x * g[n >> 2u].y;
    }
    var high = 0.0;
    if sum.w > 1e-3 {
        w.lean = (sum.xy / sum.w) * own * rough;
        high = sum.z / sum.w;
    }
    let gone = (1.0 - ramp((1.3 - t) / 0.55)) * clamp((d - 0.98) * 10.0, 0.0, 1.0);
    let wide = clamp(pitch * f32(SPLASH.x) / (4.0 * POOL_REACH), 0.3, 1.0);
    // the last dots before the wall are partly behind it: what little they hold fills
    // all that is on this side
    // a small pool is drawn softly, but where there is nothing, nothing is drawn
    let much = sum.w * vec2f(1.0, 1.0 + 9.0 * ramp((d - 0.86) / 0.1));
    let any_ = clamp((much - 0.42 - gone) / wide + 0.5, vec2f(0.0), vec2f(1.0)) * min(much * 8.0, vec2f(1.0));
    w.there = mix(any_.x, any_.y, w.inside);
    if d > 0.9 {
        let near = 0.9 * 2.0 * POOL_REACH / f32(SPLASH.x);
        var above = 0.0;
        for (var n = 0; n < 4; n++) {
            above += wet_at(start, one_, own * (at + vec2f(-0.05, 0.09) + (vec2f(f32(n & 1), f32(n >> 1u)) * 2.0 - 1.0) * near));
        }
        w.dark = clamp((above * 0.25 - 0.06) / 0.6, 0.0, 1.0) * 0.36 * max(1.0 - 2.0 * gone, 0.0);
    }
    w.nz = sqrt(max(1.0 - dot(w.lean, w.lean), 0.04));
    w.fly = clamp(max((high - 0.62) / 0.7, (d - 0.95) * 4.0), 0.0, 1.0) * rough;
    // under a hole in the liquid is the bottom, blurred and in shadow
    let seen = max(w.there, 1.0 - w.inside);
    w.under = 1.0 - 0.25 * rough * (1.0 - seen);
    var from_ = at - w.lean * min(0.45 * high, 0.5) * seen;
    let m = max(length(from_), 1e-6);
    let wall = 1.0 - 0.13 * rough * seen;
    if m > wall { from_ *= max(2.0 * wall - m, 0.0) / m; }
    w.from_ = from_;
    w.level += mix(1.5 * rough, w.fly, seen);
    return w;
}

// `c` is what the picture shows at `from_`.
fn dress(i: u32, w: Wave, c_: vec3f, color: vec3f) -> vec4f {
    let s = &sheets[i];
    let all_ = max(w.inside, w.there);
    var c = mix(c_, color, 0.75 * w.fly) * w.under;
    let x = normalize(vec2f((*s).to0.x, -(*s).to0.y));
    let y = normalize(vec2f((*s).to1.x, -(*s).to1.y));
    let n = vec3f(x * w.lean.x + y * w.lean.y, w.nz);
    let lit = dot(n, vec3f(-0.501, 0.602, 0.622));
    let back = dot(n, vec3f(0.62, -0.18, 0.764));
    let side = (1.0 - w.nz) * (1.0 - w.nz) * (1.0 - w.nz);
    c *= 1.0 + 0.42 * (max(lit, 0.2) - 0.622) + 0.25 * w.fly * ramp((lit - 0.78) / 0.18) + 0.3 * side;
    c += max(w.there, 1.0 - w.inside) * (0.75 * ramp((lit - 0.964) / 0.03) + 0.5 * ramp((back - 0.984) / 0.014) + 0.06 * side);
    let solid = all_ * (1.0 - 0.4 * w.fly * (1.0 - w.inside) * clamp((w.nz - 0.55) / 0.4, 0.0, 1.0));
    return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), 1.0) * solid + vec4f(0.0, 0.0, 0.0, (1.0 - solid) * w.dark);
}

// -------------------------------------------------------------- what a dot is

fn edge(d: f32, pitch: f32) -> f32 {
    return clamp(d / pitch + 0.5, 0.0, 1.0);
}

// What share of a bell curve lies below each `x` of its widths.
fn bell(x: vec4f) -> vec4f {
    let a = abs(x) * 0.70710678;
    let d = 1.0 + (0.278393 + (0.230389 + (0.000972 + 0.078108 * a) * a) * a) * a;
    let far = 0.5 / (d * d * d * d);
    return select(far, 1.0 - far, x > vec4f(0.0));
}

// A rectangle with corners rounded by `r`, blurred by a bell curve `soft` wide.
// `d` is how far from its edge the place is.
fn soft_card(at: vec2f, h: vec2f, r: f32, d: f32, soft: f32) -> f32 {
    let round_ = ramp((soft - 0.12 * r) / (0.13 * r + 1e-9));
    let line = bell(vec4f(-d / soft)).x;
    if round_ <= 0.0 { return line; }
    // the middle is a plain rectangle, the round ends are a few narrower ones
    let m = bell(vec4f(at.x + h.x, at.x - h.x, at.y + h.y - r, at.y - h.y + r) / soft);
    var sum = (m.x - m.y) * (m.z - m.w);
    if r > 0.0 {
        const STEPS = 8;
        let turn_ = 1.57079633 / f32(STEPS);
        var a = m.wz;
        for (var k = 0; k < STEPS; k++) {
            let y = h.y - r + r * sin(f32(k + 1) * turn_);
            let x = h.x - r + r * cos((f32(k) + 0.5) * turn_);
            let b = bell(vec4f(at.x + x, at.x - x, at.y - y, at.y + y) / soft);
            sum += (b.x - b.y) * (a.x - b.z + b.w - a.y);
            a = b.zw;
        }
    }
    return mix(line, sum, round_);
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
    let kind = (*s).kind;
    // pictures are looked up in one place for all kinds: compilers copy the whole of it
    // wherever it is called, and some of them take minutes over that
    var o = vec2f((u / h.x + 1.0) * 0.5, (1.0 - v / h.y) * 0.5);
    var head = (*s).tex;
    var l = (*s).level;
    var cover = cut_ * solid;
    var w: Wave;
    switch kind {
        case 0u: {
            if (*s).seed == 0.0 { cover *= edge(h.x - abs(u), (*s).pitch.x) * edge(h.y - abs(v), (*s).pitch.y); }
        }
        case 1u: {
            let r = min(p, min(h.x, h.y));
            let e = abs(vec2f(u, v)) - h + r;
            let d = length(max(e, vec2f(0.0))) + min(max(e.x, e.y), 0.0) - r;
            var cover = 0.0;
            let pitch = max((*s).pitch.x, (*s).pitch.y);
            if (*s).seed > 0.0 {
                cover = soft_card(vec2f(u, v), h, r, d, length(vec2f((*s).seed, 0.3 * pitch)));
            } else {
                cover = edge(-d, pitch);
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
            w = wave(i, vec2f(u, v));
            if max(max(w.inside, w.there), w.dark) <= 0.0 { return clear; }
            o = vec2f(w.from_.x + 1.0, 1.0 - w.from_.y) * 0.5;
            head = (*s).over;
            l = w.level;
        }
        default: {}
    }
    if cover <= 0.0 { return clear; }
    var c = vec4f(color, 1.0);
    if kind == 0u && (*s).seed > 0.0 { c = dimmed(head, o, l); }
    else if head != NO_PICTURE { c = picture(head, kind == 7u, o, l); }
    if kind == 8u { return Film(dress(i, w, c.rgb / max(c.w, 0.02), color) * cover, glow); }
    if kind == 7u { return Film(vec4f(0.0, 0.0, 0.0, c.w * cover), 0.0); }
    let shine = (*s).shine;
    if shine.z > 0.0 && c.w > 0.0 {
        let w = max(shine.y, 1e-4);
        let d = (u + v * 0.45) / h.x * 0.5 + 0.5 - shine.x;
        let bright = (c.x * 0.3 + c.y * 0.6 + c.z * 0.1) / c.w;
        let m = (band(d, w) + 0.5 * band(d + 2.4 * w, w * 0.4)) * clamp((bright - 0.2) / 0.45, 0.1, 1.0) * shine.z;
        c += (vec4f(c.w) - c) * min(m, 1.0);
    }
    return Film(min(c * vec4f(color * p, 1.0), vec4f(c.w)) * cover, glow);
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
    let body = textureLoad(solid_body, at, 0);
    // here; then, as `through` in sheet.rs, behind a clear thing without what is in front of it
    var f = Film(vec4f(0.0), 0.0);
    var b = vec4f(0.0);
    let times = select(1, 3, body.w > 0.0);
    for (var k = 0; k < times; k++) {
        let aside = select(vec2f(0.0), solid.zw, k > 0);
        let g = look(c.i, c.at.x + aside.x, c.at.y + aside.y, select(solid.x, solid.y, k == 1));
        if k == 0 { f = g; }
        else if k == 1 {
            b = g.c;
            f.light = max(f.light, g.light * body.w);
        }
        else { b -= g.c; }
    }
    if body.w > 0.0 { f.c += vec4f(b.rgb * body.w + body.rgb * b.w, b.w); }
    return Out(f.c, vec4f(f.c.rgb * f.light, f.c.a));
}
