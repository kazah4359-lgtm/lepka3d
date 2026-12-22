// Where one ray is not enough: along edges, and as far around the edges of what
// moves as it goes while the shutter is open. The twin is `edges` in film.rs.

struct Mark {
    size: vec4u,      // w, h, the farthest in squares, number of items
}

@group(0) @binding(0) var<uniform> mark: Mark;
// how many dots each item moves, then boxes to draw in full, four numbers each
@group(0) @binding(1) var<storage, read> far: array<f32>;
@group(0) @binding(2) var paint: texture_2d<f32>;
@group(0) @binding(3) var light: texture_2d<f32>;
@group(0) @binding(4) var squares: texture_2d<f32>;

const S = 4;

@vertex
fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn way(item: vec2f) -> f32 {
    let i = u32(item.x + 0.5) + u32(item.y + 0.5) * 2048u;
    if i < 2u || i - 2u >= mark.size.w { return 0.0; }
    return min(far[i - 2u], 200.0);
}

// 0 inside of things, on an edge 1 and how far it moves.
fn edge(at: vec2i) -> f32 {
    let a = textureLoad(paint, at, 0);
    let b = textureLoad(light, at, 0);
    var out = 0.0;
    for (var k = 0; k < 4; k++) {
        let q = at + array(vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1))[k];
        if q.x < 0 || q.y < 0 || q.x >= i32(mark.size.x) || q.y >= i32(mark.size.y) { continue; }
        let c = textureLoad(paint, q, 0);
        let d = textureLoad(light, q, 0);
        let off = max(abs(a.rgb - c.rgb), abs(b.rgb - d.rgb));
        if a.w != c.w || b.w != d.w || max(off.x, max(off.y, off.z)) > 0.03 {
            out = max(out, 1.0 + max(way(vec2f(a.w, b.w)), way(vec2f(c.w, d.w))));
        }
    }
    return out;
}

// The widest edge in a square, in squares.
@fragment
fn widest(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let start = vec2i(at.xy) * S;
    var most = 0.0;
    for (var y = 0; y < S; y++) {
        for (var x = 0; x < S; x++) {
            let q = start + vec2i(x, y);
            if q.x < i32(mark.size.x) && q.y < i32(mark.size.y) { most = max(most, edge(q)); }
        }
    }
    return vec4f(select(0.0, ceil(most / f32(S)), most > 1.5), 0.0, 0.0, 0.0);
}

fn spread(at: vec2i, step: vec2i) -> f32 {
    let n = i32(mark.size.z);
    let size = vec2i(textureDimensions(squares));
    var most = 0.0;
    for (var k = -n; k <= n; k++) {
        let q = at + step * k;
        if any(q < vec2i(0)) || any(q >= size) { continue; }
        let r = textureLoad(squares, q, 0).r;
        if r >= f32(abs(k)) { most = max(most, r); }
    }
    return most;
}

@fragment
fn across(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(spread(vec2i(at.xy), vec2i(1, 0)), 0.0, 0.0, 0.0);
}

@fragment
fn down(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(spread(vec2i(at.xy), vec2i(0, 1)), 0.0, 0.0, 0.0);
}

@fragment
fn busy(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let here = vec2i(at.xy);
    if mark.size.z > 0u && textureLoad(squares, here / S, 0).r > 0.0 { return vec4f(1.0); }
    return vec4f(select(0.0, 1.0, edge(here) > 0.0));
}

// What is not there yet at the first moment has no edges in it.
@vertex
fn frame_of(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> @builtin(position) vec4f {
    let k = mark.size.w + i * 4u;
    let c = array(vec2u(0u, 1u), vec2u(2u, 1u), vec2u(0u, 3u), vec2u(0u, 3u), vec2u(2u, 1u), vec2u(2u, 3u))[v];
    let p = vec2f(far[k + c.x], far[k + c.y]) / vec2f(mark.size.xy);
    return vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}

@fragment
fn fill() -> @location(0) vec4f {
    return vec4f(1.0);
}

// Lay a group of flat things that never change over the rest, see `Runs` in mod.rs.
struct Two { @location(0) paint: vec4f, @location(1) light: vec4f }

@fragment
fn lay(@builtin(position) at: vec4f) -> Two {
    let here = vec2i(at.xy);
    if textureLoad(squares, here, 0).r > 0.0 { discard; }
    return Two(textureLoad(paint, here, 0), textureLoad(light, here, 0));
}
