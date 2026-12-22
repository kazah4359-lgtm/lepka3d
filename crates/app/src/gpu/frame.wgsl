// What is done to the picture as a whole: moments are added up, waves bend it,
// what shines gets a halo. The twins are in film.rs of the core: change both.

struct Bend { at: vec2f, r: f32, width: f32, push: f32, phase: f32, water: f32, pad: f32 }
struct Frame {
    size: vec4f,     // w, h, strength of the halo, one over the number of its levels
    shake: vec4f,    // across, down, zoom, turn
    more: vec4u,     // number of bends, seed of the grain, 1 if shaken
    bends: array<Bend, 12>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var a: texture_2d<f32>;
@group(0) @binding(2) var b: texture_2d<f32>;

@vertex
fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn decode(v: vec3f) -> vec3f {
    let c = clamp(v, vec3f(0.0), vec3f(1.0));
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn encode(v: vec3f) -> vec3f {
    let c = clamp(v, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

fn weights(t: f32) -> vec4f {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4f(-t + 2.0 * t2 - t3, 2.0 - 5.0 * t2 + 3.0 * t3, t + 4.0 * t2 - 3.0 * t3, t3 - t2);
}

// How water moves what is seen through it (xy), and where it catches light (z).
fn water(d: vec2f, w: Bend) -> vec3f {
    let rim = clamp((w.r - length(d)) / (w.r * 0.15), 0.0, 1.0);
    if rim <= 0.0 { return vec3f(0.0); }
    let waves = array(
        array(0.1, 0.05, 1.0, 3.0, 1.0), array(-0.45, 0.5, 0.76, 4.0, 0.55), array(0.6, -0.4, 0.65, 5.0, 0.5),
        array(1.7, 1.2, 1.5, 1.0, 0.5), array(-1.6, -1.1, 1.8, 1.0, 0.5));
    var g = vec2f(0.0);
    for (var k = 0; k < 5; k++) {
        let q = waves[k];
        let e = d - vec2f(q[0], q[1]) * w.r;
        let far = max(length(e), 1e-3);
        g += e / far * cos(6.2831853 * (far / (q[2] * w.width) - q[3] * w.phase) + f32(k)) * q[4];
    }
    let shine = clamp(-g.x * 0.6 - g.y * 0.8 - 1.45, 0.0, 2.0);
    return vec3f(g * (w.push * 0.4 * rim), shine * rim * min(w.push * 0.05, 0.5));
}

fn mirrored(v: i32, n: i32) -> i32 {
    var k = v;
    if v < 0 { k = -1 - v; } else if v >= n { k = 2 * n - 1 - v; }
    return clamp(k, 0, n - 1);
}

struct Sum { @location(0) color: vec4f, @location(1) light: vec4f }

@fragment
fn bend(@builtin(position) at: vec4f) -> Sum {
    let p = at.xy;
    let here = vec2i(p);
    let light = textureLoad(b, here, 0).rgb;
    let size = frame.size.xy;
    var q = p;
    if frame.more.z > 0u {
        let s = sin(frame.shake.w);
        let c = cos(frame.shake.w);
        let d = (p - size * 0.5 - frame.shake.xy) / frame.shake.z;
        q = vec2f(c * d.x + s * d.y, c * d.y - s * d.x) + size * 0.5;
    }
    var glint = 0.0;
    for (var i = 0u; i < frame.more.x; i++) {
        let w = frame.bends[i];
        let d = q - w.at;
        if w.water > 0.0 {
            q += water(d, w).xy;
            glint += water(p - w.at, w).z;
        } else {
            let far = max(length(d), 1e-3);
            let x = (far - w.r) / w.width;
            q -= d / far * w.push * exp(-x * x);
        }
    }
    let moved = abs(q - p);
    if max(moved.x, moved.y) < 0.004 {
        return Sum(vec4f(decode(textureLoad(a, here, 0).rgb + glint), 1.0), vec4f(light, 1.0));
    }
    q -= 0.5;
    let i = floor(q);
    let n = vec2i(i);
    let wx = weights(q.x - i.x);
    let wy = weights(q.y - i.y);
    var c = vec3f(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let k = vec2i(mirrored(n.x + x - 1, i32(size.x)), mirrored(n.y + y - 1, i32(size.y)));
            c += textureLoad(a, k, 0).rgb * wx[x] * wy[y];
        }
    }
    return Sum(vec4f(decode(clamp(c, vec3f(0.0), vec3f(1.0)) + glint), 1.0), vec4f(light, 1.0));
}

// --------------------------------------------------------------------- halo

@fragment
fn smaller(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let tent = vec4f(0.125, 0.375, 0.375, 0.125);
    let size = vec2i(textureDimensions(a));
    let o = vec2i(at.xy) * 2 - 1;
    var c = vec3f(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let p = o + vec2i(x, y);
            if all(p >= vec2i(0)) && all(p < size) { c += textureLoad(a, p, 0).rgb * tent[x] * tent[y]; }
        }
    }
    return vec4f(c, 1.0);
}

fn up(t: texture_2d<f32>, p: vec2i) -> vec3f {
    let last = vec2i(textureDimensions(t)) - 1;
    let s = p / 2;
    let o = select(vec2i(1), vec2i(-1), p % 2 == vec2i(0));
    let far = clamp(s + o, vec2i(0), last);
    let near = clamp(s, vec2i(0), last);
    return textureLoad(t, near, 0).rgb * 0.5625 + (textureLoad(t, vec2i(far.x, near.y), 0).rgb + textureLoad(t, vec2i(near.x, far.y), 0).rgb) * 0.1875
        + textureLoad(t, far, 0).rgb * 0.0625;
}

@fragment
fn wider(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = vec2i(at.xy);
    return vec4f(textureLoad(a, p, 0).rgb + up(b, p), 1.0);
}

// ------------------------------------------------------------------- the end

@fragment
fn develop(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = vec2i(at.xy);
    var c = min(textureLoad(a, p, 0).rgb, vec3f(1.0));
    if frame.size.z > 0.0 {
        let g = up(b, p) * frame.size.w * frame.size.z;
        c += (1.0 - c) * (1.0 - exp(-g));
    }
    var grain = 0.0;
    let seed = frame.more.y;
    if seed != 0u {
        let u = vec2u(p);
        var h = (u.x * 0x8da6b343u) ^ (u.y * 0xd8163841u) ^ (seed * 0xcb1ab31fu);
        h = (h ^ (h >> 13u)) * 0x5bd1e995u;
        h = h ^ (h >> 15u);
        grain = (f32(h >> 8u) / 16777216.0 - 0.5) * 0.98;
    }
    // to whole steps ourselves: cards round in their own ways
    return vec4f(floor(clamp(encode(c) * 255.0 + 0.5 + grain, vec3f(0.0), vec3f(255.0))) / 255.0, 1.0);
}
