// The live picture. Every function here has a twin in the core (field.rs and
// render.rs, `draft`): change both. The test in gpu.rs compares the pictures.

struct Prim {
    inv0: vec4f, inv1: vec4f, inv2: vec4f,
    p: vec4f,
    kind: u32, scale: f32, mat_: u32, item: u32,
    outline: vec2u,
    picked: u32, pad: u32,
}
struct Join { op: u32, k: f32 }
struct Post {
    inv0: vec4f, inv1: vec4f, inv2: vec4f,
    kind: u32, a: f32, freq: f32, lip: f32,
}
struct Warp {
    inv0: vec4f, inv1: vec4f, inv2: vec4f,
    twist: f32, bend: f32, scale: f32, lip: f32,
    ball: vec4f,
}
struct Mat { color: vec3f, rough: f32, metal: f32, glow: f32, clear: f32, pad: f32 }
struct Cell { start: u32, len: u32, bound: f32, empty: u32 }
const FAR_OFF = 2u;
struct Lamp { at: vec4f, light: vec4f }
struct View {
    origin: vec4f,       // w: size of one dot at distance 1
    right: vec4f,        // w: picture width
    up: vec4f,           // w: picture height
    ahead: vec4f,        // w: number of lamps
    sky_top: vec4f,      // w: where in the dot the ray goes, across
    sky_bottom: vec4f,   // w: and down
    sun_dir: vec4f,      // w: softness
    sun_light: vec4f,    // w: 1 when metal has a studio to mirror
    ground: vec4f,       // w: roughness
    ground_y: vec4f,     // height, 1 if there is ground or -1 for a backdrop, size of the scene, light fill
    grid: vec4f,         // corner, cell size
    middle: vec4f,       // of the scene; w: cells along one side
    sky_kind: vec4f,     // x: 1 or 2 for black or white in place of the sky
    lamps: array<Lamp, 8>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> prims: array<Prim>;
@group(0) @binding(2) var<storage, read> joins: array<Join>;
@group(0) @binding(3) var<storage, read> posts: array<Post>;
@group(0) @binding(4) var<storage, read> warps: array<Warp>;
@group(0) @binding(5) var<storage, read> mats: array<Mat>;
@group(0) @binding(6) var<storage, read> outline: array<vec2f>;
@group(0) @binding(7) var<storage, read> cells: array<Cell>;
@group(0) @binding(8) var<storage, read> code: array<u32>;

const FAR = 1e6;
const STACK = 24u;
const WARPS = 6u;

// ---------------------------------------------------------------- the shapes

fn egg(p: vec3f, r: vec3f) -> f32 {
    let k = length(p / r);
    if k < 1.0 { return (k - 1.0) * min(r.x, min(r.y, r.z)); }
    let r2 = r * r;
    let ry = (r * p) * (r * p);
    var s = 0.0;
    for (var i = 0; i < 3; i++) {
        let q = s + r2;
        let a = ry / (q * q);
        let f = a.x + a.y + a.z;
        let g = dot(a / q, vec3f(1.0));
        s = max(s + f * (sqrt(f) - 1.0) / max(g, 1e-20), 0.0);
    }
    return length(p - r2 * p / (s + r2));
}

fn cone(p: vec3f, a: f32, b: f32, c: f32, e: f32) -> f32 {
    let r1 = max(a - e, 0.0);
    let r2 = max(b - e, 0.0);
    let h = c - e;
    let q = vec2f(length(p.xz), p.y);
    let k2 = vec2f(r2 - r1, 2.0 * h);
    let ca = vec2f(q.x - min(q.x, select(r2, r1, q.y < 0.0)), abs(q.y) - h);
    let cb = q - vec2f(r2, h) + k2 * clamp(dot(vec2f(r2, h) - q, k2) / dot(k2, k2), 0.0, 1.0);
    let s = select(1.0, -1.0, cb.x < 0.0 && ca.y < 0.0);
    return s * sqrt(min(dot(ca, ca), dot(cb, cb))) - e;
}

fn limb(p: vec3f, r1: f32, r2: f32, h: f32) -> f32 {
    if abs(r1 - r2) >= h {
        if r1 >= r2 { return length(p) - r1; }
        return length(p - vec3f(0.0, h, 0.0)) - r2;
    }
    let q = vec2f(length(p.xz), p.y);
    let b = (r1 - r2) / h;
    let a = sqrt(1.0 - b * b);
    let k = dot(q, vec2f(-b, a));
    if k < 0.0 { return length(q) - r1; }
    if k > a * h { return length(q - vec2f(0.0, h)) - r2; }
    return dot(q, vec2f(a, b)) - r1;
}

fn flat_outline(r: vec2u, p: vec2f, axis: bool) -> f32 {
    var best = 1e30;
    var inside = false;
    var a = outline[r.x + r.y - 1u];
    for (var i = 0u; i < r.y; i++) {
        let b = outline[r.x + i];
        let e = b - a;
        let w = p - a;
        let d = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-12), 0.0, 1.0);
        if !(axis && a.x <= 1e-6 && b.x <= 1e-6) { best = min(best, dot(d, d)); }
        if (a.y > p.y) != (b.y > p.y) {
            if p.x < e.x * (p.y - a.y) / e.y + a.x { inside = !inside; }
        }
        a = b;
    }
    return select(sqrt(best), -sqrt(best), inside);
}

fn pushed(x: f32, y: f32, e: f32) -> f32 {
    return length(max(vec2f(x, y), vec2f(0.0))) + min(max(x, y), 0.0) - e;
}

fn prim(i: u32, w: vec3f) -> f32 {
    let q = &prims[i];
    let h = vec4f(w, 1.0);
    let p = vec3f(dot((*q).inv0, h), dot((*q).inv1, h), dot((*q).inv2, h));
    let v = (*q).p;
    var d = 0.0;
    switch (*q).kind {
        case 0u: { d = length(p) - v.x; }
        case 1u: { d = egg(p, v.xyz); }
        case 2u: {
            let b = abs(p) - v.xyz + v.w;
            d = length(max(b, vec3f(0.0))) + min(max(b.x, max(b.y, b.z)), 0.0) - v.w;
        }
        case 3u: { d = pushed(length(p.xz) - v.x + v.z, abs(p.y) - v.y + v.z, v.z); }
        case 4u: { d = cone(p, v.x, v.y, v.z, v.w); }
        case 5u: { d = length(vec2f(length(p.xz) - v.x, p.y)) - v.y; }
        case 6u: { d = limb(p, v.x, v.y, v.z); }
        case 7u: { d = pushed(flat_outline((*q).outline, p.xy, false) + v.y, abs(p.z) - v.x + v.y, v.y); }
        default: { d = flat_outline((*q).outline, vec2f(length(p.xz), p.y), true) - v.y; }
    }
    return d * (*q).scale;
}

// ---------------------------------------------------------------- the joints

fn soft_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 { return min(a, b); }
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn join_dist(j: Join, a: f32, b: f32) -> f32 {
    switch j.op {
        case 0u: { return soft_min(a, b, j.k); }
        case 1u: { return -soft_min(-a, b, j.k); }
        case 2u: { return -soft_min(-a, -b, j.k); }
        default: { return a; }
    }
}

fn side(a: f32, b: f32, k: f32) -> f32 {
    if k > 0.0 { return clamp(0.5 + 0.5 * (a - b) / k, 0.0, 1.0); }
    return select(0.0, 1.0, b < a);
}

fn join_weight(j: Join, a: f32, b: f32) -> f32 {
    switch j.op {
        case 0u: { return side(a, b, j.k); }
        case 1u: { return side(-a, b, j.k); }
        case 2u: { return 0.0; }
        default: {
            let x = clamp(0.5 - b / max(j.k, 1e-4), 0.0, 1.0);
            return x * x * (3.0 - 2.0 * x);
        }
    }
}

fn post(i: u32, d: f32, w: vec3f) -> f32 {
    let q = &posts[i];
    switch (*q).kind {
        case 0u: { return d - (*q).a; }
        case 1u: { return max(d, -d - (*q).a); }
        default: {
            let h = vec4f(w, 1.0);
            let p = vec3f(dot((*q).inv0, h), dot((*q).inv1, h), dot((*q).inv2, h)) * (*q).freq;
            let n = noise1(p) + 0.5 * noise1(p * 2.03 + 17.3);
            return (d - (*q).a * n) / (*q).lip;
        }
    }
}

fn warp(i: u32, w: vec3f) -> vec3f {
    let q = &warps[i];
    let h = vec4f(w, 1.0);
    var l = vec3f(dot((*q).inv0, h), dot((*q).inv1, h), dot((*q).inv2, h));
    if (*q).bend != 0.0 {
        let s = sin((*q).bend * l.y);
        let c = cos((*q).bend * l.y);
        l = vec3f(c * l.x - s * l.y, s * l.x + c * l.y, l.z);
    }
    if (*q).twist != 0.0 {
        let s = sin((*q).twist * l.y);
        let c = cos((*q).twist * l.y);
        l = vec3f(c * l.x - s * l.z, l.y, s * l.x + c * l.z);
    }
    return l;
}

fn unwarp(i: u32, d: f32, p: vec3f) -> f32 {
    let q = &warps[i];
    let ball = length(p - (*q).ball.xyz) - (*q).ball.w;
    return max(min(d * (*q).scale / (*q).lip, max(ball, 0.0) + (*q).ball.w * 0.5), ball);
}

// ------------------------------------------------------------- the programs

fn cell_of(p: vec3f) -> vec3u {
    let q = (p - view.grid.xyz) / view.grid.w;
    return vec3u(clamp(q, vec3f(0.0), vec3f(view.middle.w - 1.0)));
}

fn cell_index(c: vec3u) -> u32 {
    let n = u32(view.middle.w);
    return c.x + n * (c.y + n * c.z);
}

fn run(start: u32, len: u32, at: vec3f) -> f32 {
    var st: array<f32, STACK>;
    var ps: array<vec3f, WARPS>;
    st[0] = FAR;
    var n = 0u;
    var np = 0u;
    var p = at;
    for (var pc = start; pc < start + len; pc++) {
        let c = code[pc];
        let i = c & 0x1fffffffu;
        switch c >> 29u {
            case 0u: { st[n] = prim(i, p); n++; }
            case 1u: { n--; st[n - 1u] = join_dist(joins[i], st[n - 1u], st[n]); }
            case 2u: { st[n - 1u] = post(i, st[n - 1u], p); }
            case 3u: { ps[np] = p; np++; p = warp(i, p); }
            default: { np--; p = ps[np]; st[n - 1u] = unwarp(i, st[n - 1u], p); }
        }
    }
    return st[0];
}

// look: rough, metal, glow, clear
struct Surf { d: f32, color: vec3f, look: vec4f, picked: f32, item: u32 }

fn surface(start: u32, len: u32, at: vec3f) -> Surf {
    var st: array<Surf, STACK>;
    var ps: array<vec3f, WARPS>;
    st[0] = Surf(FAR, vec3f(0.5), vec4f(0.6, 0.0, 0.0, 0.0), 0.0, 0u);
    var n = 0u;
    var np = 0u;
    var p = at;
    for (var pc = start; pc < start + len; pc++) {
        let c = code[pc];
        let i = c & 0x1fffffffu;
        switch c >> 29u {
            case 0u: {
                let m = mats[prims[i].mat_];
                st[n] = Surf(prim(i, p), m.color, vec4f(m.rough, m.metal, m.glow, m.clear), f32(prims[i].picked), prims[i].item);
                n++;
            }
            case 1u: {
                n--;
                let a = st[n - 1u];
                let b = st[n];
                let w = join_weight(joins[i], a.d, b.d);
                st[n - 1u] = Surf(join_dist(joins[i], a.d, b.d), mix(a.color, b.color, w), mix(a.look, b.look, w), mix(a.picked, b.picked, w), select(a.item, b.item, w > 0.5));
            }
            case 2u: { st[n - 1u].d = post(i, st[n - 1u].d, p); }
            case 3u: { ps[np] = p; np++; p = warp(i, p); }
            default: { np--; p = ps[np]; st[n - 1u].d = unwarp(i, st[n - 1u].d, p); }
        }
    }
    return st[0];
}

// The distance, or less than that but at least `enough`: in empty space the
// cell often knows without running its program.
fn free(p: vec3f, enough: f32) -> f32 {
    let lo = view.grid.xyz;
    let q = clamp(p, lo, lo + view.grid.w * view.middle.w);
    let out = distance(p, q);
    let at = cell_of(q);
    let c = cells[cell_index(at)];
    if c.empty != 0u {
        let off = q - (lo + (vec3f(at) + 0.5) * view.grid.w);
        let known = c.bound - length(off) + out;
        if known >= enough { return known; }
        if c.empty == FAR_OFF {
            // everything is so far that the distance changes evenly, see `Cell`
            let grows = vec3f(f32(c.start & 1023u), f32(c.start >> 10u & 1023u), f32(c.start >> 20u & 1023u)) / 511.5 - 1.0;
            return max(bitcast<f32>(c.len) + dot(grows, off) + out, known);
        }
    }
    let d = run(c.start, c.len, q);
    return select(d, max(d, 0.0) + out, out > 0.0);
}

// How far a bundle of rays around `d` surely meets nothing. `wide` is how far
// from its middle the bundle reaches at distance 1.
fn clear_way(o: vec3f, d: vec3f, wide: f32) -> f32 {
    let side = view.grid.w;
    let lo = view.grid.xyz;
    let hi = lo + side * view.middle.w;
    let inv = 1.0 / d;
    let last = max((lo - o) * inv, (hi - o) * inv);
    // the middle ray may miss the box while others hit it: go up to it first
    var t = max(distance(o, clamp(o, lo, hi)) - 1e-3 * side, 0.0) / (1.0 + wide);
    let end = max(min(last.x, min(last.y, last.z)), t) + side * view.middle.w * 2.0;
    for (var i = 0; i < 64; i++) {
        if t >= end { break; }
        let r = wide * t;
        let f = free(o + d * t, r * 2.0 + side) - r;
        if f < r * 0.25 + side * 0.05 { break; }
        t += f / (1.0 + wide);
    }
    return t;
}

fn trace(o: vec3f, d: vec3f, from_: f32, far: f32, cone: f32) -> f32 {
    let side = view.grid.w;
    let inv = 1.0 / d;
    let a = (view.grid.xyz - o) * inv;
    let b = (view.grid.xyz + side * view.middle.w - o) * inv;
    let near = min(a, b);
    let last = max(a, b);
    var t = max(max(near.x, max(near.y, near.z)), from_);
    let end = min(min(last.x, min(last.y, last.z)), far);
    let tiny = side * 1e-3;
    for (var i = 0; i < 320; i++) {
        if !(t < end) { return -1.0; }
        let p = o + d * t;
        let c = cell_of(p);
        let cell = cells[cell_index(c)];
        if cell.empty != 0u {
            let lo = view.grid.xyz + vec3f(c) * side;
            let e = max((lo - o) * inv, (lo + side - o) * inv);
            let exit = min(e.x, min(e.y, e.z));
            let free = cell.bound - distance(p, lo + side * 0.5);
            t = max(max(exit + tiny * 0.1, t + free), t + tiny * 0.1);
            continue;
        }
        let f = run(cell.start, cell.len, p);
        let eps = max(cone * t * 0.5, tiny * 0.2);
        if f < eps { return t; }
        t += max(f, eps);
    }
    return -1.0;
}

// ---------------------------------------------------------------- the light

fn sky(d: vec3f) -> vec3f {
    let x = clamp((d.y + 0.08) / 0.75, 0.0, 1.0);
    return mix(view.sky_bottom.rgb, view.sky_top.rgb, x * x * (3.0 - 2.0 * x));
}

// What is seen where there is nothing, as a picture file has it.
fn empty(d: vec3f) -> vec3f {
    if view.sky_kind.x > 0.0 { return vec3f(view.sky_kind.x - 1.0); }
    if view.ground_y.y >= 0.0 { return tone(sky(d)); }
    let down = 0.5 - dot(d, view.up.xyz) / (dot(d, view.ahead.xyz) * view.origin.w * view.up.w);
    return mix(encode(view.sky_top.rgb), encode(view.sky_bottom.rgb), clamp(down, 0.0, 1.0));
}

fn soft(a: f32, b: f32, rough: f32, v: f32) -> f32 {
    let x = clamp((v - a + rough * 0.5) / (b - a + rough), 0.0, 1.0);
    return x * x * (3.0 - 2.0 * x);
}

// What metal mirrors on a screen, where there is nothing around it.
fn studio(r: vec3f, rough: f32) -> vec3f {
    return view.sun_light.rgb * view.sun_light.w
        * (0.7 * soft(0.1, 0.55, rough, r.y) + 0.4 * soft(0.55, 1.0, rough, r.z) + 0.2 * soft(0.25, 0.8, rough, -r.y));
}

fn shadow(o: vec3f, l: vec3f, soft: f32, far: f32) -> f32 {
    let side = view.grid.w;
    let inv = 1.0 / l;
    let a = (view.grid.xyz - o) * inv;
    let b = (view.grid.xyz + side * view.middle.w - o) * inv;
    let near = min(a, b);
    let last = max(a, b);
    var t = max(max(near.x, max(near.y, near.z)), side * 0.05);
    let end = min(min(last.x, min(last.y, last.z)), far);
    // most points of the ground never meet the scene's box on their way to the sun
    if !(t < end) { return 1.0; }
    var lit = 1.0;
    for (var i = 0; i < 96; i++) {
        if t >= end { break; }
        let wide = max(soft, 0.004) * t;
        let d = free(o + l * t, wide);
        lit = min(lit, 0.5 + 0.5 * d / wide);
        if lit <= 0.0 { return 0.0; }
        // small steps where the edge of the shadow is, or it comes out in stripes
        t += max(abs(d) * select(1.0, 0.5, d < wide * 2.0), side * 0.12);
    }
    return lit * lit * (3.0 - 2.0 * lit);
}

fn openness(p: vec3f, n: vec3f) -> f32 {
    let reach = view.ground_y.z * 0.09;
    var shut = 0.0;
    var w = 1.0;
    for (var i = 1; i <= 5; i++) {
        let h = reach * f32(i) / 5.0;
        shut += max(h - free(p + n * h, h), 0.0) * w;
        w *= 0.72;
    }
    var ground = 1.0;
    if view.ground_y.y > 0.0 && n.y < 0.0 {
        ground = 1.0 + n.y * 0.5 * (1.0 - clamp((p.y - view.ground_y.x) / reach / 3.0, 0.0, 1.0));
    }
    return ground / (1.0 + 1.5 * shut / reach);
}

fn gloss(n: vec3f, v: vec3f, l: vec3f, rough: f32, f0: vec3f) -> vec3f {
    let h = normalize(v + l);
    let a = max(rough * rough, 0.002);
    let nh = max(dot(n, h), 0.0);
    let nv = max(dot(n, v), 1e-3);
    let nl = max(dot(n, l), 1e-3);
    let q = nh * nh * (a * a - 1.0) + 1.0;
    let k = a * 0.5;
    let g = 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k));
    return (f0 + (1.0 - f0) * pow(1.0 - max(dot(v, h), 0.0), 5.0)) * a * a / (q * q) * g;
}

// Light from inside the surface, light thrown back at once, and how much the
// surface throws back of what comes head on.
struct Lit { inside: vec3f, shine: vec3f, edge: f32 }

fn shade(d: vec3f, p: vec3f, n: vec3f, color: vec3f, look: vec4f) -> Lit {
    let fill = view.ground_y.w;
    let rough = look.x;
    let v = -d;
    let o = p + n * view.grid.w * 0.05;
    let open = openness(p, n);
    let nv = max(dot(n, v), 0.0);
    let f0 = mix(vec3f(0.04), color, look.y);
    let diffuse = color * (1.0 - look.y);
    let floor_ = select(view.sky_bottom.rgb, view.ground.rgb * 0.75, view.ground_y.y > 0.0);
    let around = mix(floor_, mix(view.sky_top.rgb, view.sky_bottom.rgb, 0.5), 0.5 + 0.5 * n.y) * fill;
    var out = diffuse * around * open;
    let r = reflect(d, n);
    let f = f0 + (1.0 - f0) * pow(1.0 - nv, 5.0) * (1.0 - rough);
    var mirror = sky(r);
    if r.y < 0.0 { mirror = mix(floor_, mirror, max(1.0 + r.y * 4.0, 0.0)); }
    var shine = f * (mix(mirror, around / fill, rough) + studio(r, rough) * look.y) * fill * open;
    for (var i = -1; i < i32(view.ahead.w); i++) {
        var l = view.sun_dir.xyz;
        var light = view.sun_light.rgb;
        var soft = view.sun_dir.w;
        var far = 1e30;
        if i >= 0 {
            let lamp = view.lamps[i];
            let to = lamp.at.xyz - p;
            far = max(length(to), 1e-4);
            l = to / far;
            light = lamp.light.rgb / max(far * far, lamp.at.w * lamp.at.w);
            soft = lamp.at.w / far;
        }
        let nl = dot(n, l);
        if nl > 0.0 && max(light.r, max(light.g, light.b)) > 0.0 {
            let s = shadow(o, l, soft, far);
            if s > 0.0 {
                out += diffuse * light * nl * s;
                shine += gloss(n, v, l, rough, f0) * light * nl * s;
            }
        }
    }
    return Lit(out + color * look.z, shine, max(f.r, max(f.g, f.b)));
}

fn tone(light: vec3f) -> vec3f {
    var c = max(light, vec3f(0.0));
    let x = min(c.r, min(c.g, c.b));
    c -= select(0.04, x - 6.25 * x * x, x < 0.08);
    let peak = max(c.r, max(c.g, c.b));
    let start = 0.76;
    if peak >= start {
        let d = 1.0 - start;
        let new_ = 1.0 - d * d / (peak + d - start);
        c = mix(c * new_ / peak, vec3f(new_), 1.0 - 1.0 / (0.15 * (peak - new_) + 1.0));
    }
    return encode(c);
}

fn encode(light: vec3f) -> vec3f {
    let c = clamp(light, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

struct Seen {
    // as a picture file has it
    paint: vec3f,
    // light for the halo
    glow: vec3f,
    // how far away the surface is, and the next one behind a clear thing
    depth: f32,
    deep: f32,
    // from how many dots aside flat things between the two are seen
    off: vec2f,
    // `paint` without what is behind, and how much shows through
    body: vec3f,
    clear: f32,
    // 0 for nothing, 1 for the ground, then the items
    item: u32,
}

const LENS = 0.35;

// How far a ray goes inside a body, from a little before its surface.
fn leave(o: vec3f, d: vec3f, n: vec3f, dot_size: f32) -> f32 {
    let tiny = view.grid.w * 1e-3;
    var t = dot_size / max(dot(n, -d), 0.2) + tiny;
    for (var i = 0; i < 64; i++) {
        let f = -free(o + d * t, 1e30);
        if f < tiny { break; }
        t += max(f, tiny * 4.0);
    }
    return t;
}

// Another moment of the frame may take the light from the first, see `borrow` in
// again.wgsl. For the first one it is a function that never does.
fn look_along(d: vec3f, start: f32) -> Seen {
    let eye = view.origin.xyz;
    let cone = view.origin.w;
    var o = eye;
    var out = Seen(vec3f(0.0), vec3f(0.0), 1e30, 1e30, vec2f(0.0), vec3f(0.0), 0.0, 0u);
    // how much of this surface is seen through the clear ones before it
    var part = 1.0;
    for (var layer = 0; layer < 3; layer++) {
        var far = 1e30;
        if view.ground_y.y > 0.0 {
            let t = (view.ground_y.x - o.y) / d.y;
            if t > 0.0 { far = t; }
        }
        // One surface to light, whether it is a shape or the ground: lighting in two
        // places would double the shader.
        var p = o + d * min(far, 1e6);
        var n = vec3f(0.0, 1.0, 0.0);
        var color = view.ground.rgb;
        var look = vec4f(view.ground.w, 0.0, 0.0, 0.0);
        var picked = 0.0;
        var haze = 0.0;
        let t = trace(o, d, select(0.0, start, layer == 0), far, cone);
        if t >= 0.0 {
            p = o + d * t;
            let c = cells[cell_index(cell_of(p))];
            let s = surface(c.start, c.len, p);
            color = s.color;
            look = s.look;
            picked = s.picked;
            if layer == 0 {
                out.item = s.item + 2u;
                if borrow(p, out.item, &out) {
                    out.depth = dot(p - eye, view.ahead.xyz);
                    return out;
                }
            }
            let e = min(max(cone * t * 0.7, view.grid.w * 0.01), view.grid.w * 0.08);
            n = vec3f(0.0);
            for (var i = 0; i < 4; i++) {
                let s = array(vec3f(1.0, -1.0, -1.0), vec3f(-1.0, -1.0, 1.0), vec3f(-1.0, 1.0, -1.0), vec3f(1.0, 1.0, 1.0))[i];
                n += s * run(c.start, c.len, p + s * e);
            }
            n = normalize(n);
        } else if far < 1e29 {
            if layer == 0 {
                out.item = 1u;
                if borrow(p, 1u, &out) {
                    out.depth = dot(p - eye, view.ahead.xyz);
                    return out;
                }
            }
            let r = distance(p.xz, view.middle.xz) / view.ground_y.z;
            let x = clamp((r - 1.5) / 7.0, 0.0, 1.0);
            haze = x * x * (3.0 - 2.0 * x);
        } else {
            out.paint += empty(d) * part;
            break;
        }
        let depth = dot(p - eye, view.ahead.xyz);
        if layer == 0 { out.depth = depth; }
        if layer == 1 { out.deep = depth; }
        let back = sky(normalize(vec3f(d.x, 0.0, d.z)));
        if haze >= 1.0 {
            out.paint += tone(back) * part;
            break;
        }
        let lit = shade(d, p, n, color, look);
        // what is taken in hand gets a warm edge
        let rim = pow(1.0 - max(dot(n, -d), 0.0), 2.5);
        let whole = mix(mix(lit.inside + lit.shine, back, haze), vec3f(1.0, 0.45, 0.05), picked * (0.12 + 0.88 * rim));
        var paint = tone(whole);
        out.glow += color * look.z * (1.0 - haze) * part;
        let clear = look.w * (1.0 - look.y) * (1.0 - lit.edge) * (1.0 - haze);
        if clear <= 0.004 {
            out.paint += paint * part;
            break;
        }
        // what it throws back stays, the rest gives way to what is behind
        paint -= tone(lit.inside) * clear;
        out.paint += paint * part;
        part *= clear;
        // a clear thing bends the view as a lens does, see `behind` in render.rs
        let dot_size = cone * depth;
        let thick = leave(p, d, n, dot_size);
        let shift = (n - view.ahead.xyz * dot(n, view.ahead.xyz)) * (thick * -LENS);
        if layer == 0 {
            out.body = paint;
            out.clear = clear;
            out.off = vec2f(dot(shift, view.right.xyz), -dot(shift, view.up.xyz)) / max(dot_size, 1e-6);
        }
        if layer == 2 {
            out.paint += empty(d) * part;
            break;
        }
        o = p + d * thick + shift;
        o += d * (leave(o, d, n, dot_size) + dot_size);
    }
    return out;
}

@vertex
fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

struct Out {
    @location(0) paint: vec4f,
    @location(1) light: vec4f,
    // how far, how far behind a clear thing, dots aside
    @location(2) depth: vec4f,
    @location(3) body: vec4f,
}

// Touch every buffer once, up front. Mesa's software driver (llvmpipe 25.2)
// otherwise crashes in loops that no dot of a group enters. It costs nothing,
// and the value it compares with never comes up.
fn odd() -> bool {
    let all = prims[0].kind ^ joins[0].op ^ posts[0].kind ^ bitcast<u32>(warps[0].lip)
        ^ bitcast<u32>(mats[0].rough) ^ bitcast<u32>(outline[0].x) ^ cells[0].len ^ code[0];
    return all == 0x7b3c91e5u;
}

fn ray(at: vec2f) -> vec3f {
    let x = (at.x - 0.5 + view.sky_top.w - view.right.w * 0.5) * view.origin.w;
    let y = (at.y - 0.5 + view.sky_bottom.w - view.up.w * 0.5) * view.origin.w;
    return normalize(view.ahead.xyz + view.right.xyz * x - view.up.xyz * y);
}

// Rays of a small square go through the empty space in front of the scene together.
const SQUARE = 8.0;
@group(0) @binding(9) var starts: texture_2d<f32>;

@fragment
fn way(@builtin(position) at: vec4f) -> @location(0) vec4f {
    if odd() { return vec4f(0.0); }
    return vec4f(clear_way(view.origin.xyz, ray(at.xy * SQUARE), view.origin.w * SQUARE * 0.8));
}

fn start(at: vec2f) -> f32 {
    return textureLoad(starts, vec2i(at / SQUARE), 0).r;
}

fn put(s: Seen) -> Out {
    return Out(
        vec4f(s.paint, f32(s.item % 2048u)), vec4f(s.glow, f32(s.item / 2048u)),
        vec4f(s.depth, s.deep, s.off), vec4f(s.body, s.clear));
}

@fragment
fn dot_(@builtin(position) at: vec4f) -> Out {
    if odd() { return Out(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0)); }
    return put(look_along(ray(at.xy), start(at.xy)));
}
