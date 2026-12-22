// The moments of a frame after the first one: added to field.wgsl.

// What a moment after the first one knows about the first.
struct Since {
    origin: vec4f,       // the first moment's camera, as in View
    right: vec4f,        // w: number of items that can be found there
    up: vec4f,
    ahead: vec4f,
}
@group(1) @binding(0) var<uniform> since: Since;
// from where an item is now back to where it was: three rows for each
@group(1) @binding(1) var<storage, read> back: array<vec4f>;
// the solid shapes of the first moment; the item is in the last numbers
@group(1) @binding(2) var base_paint: texture_2d<f32>;
@group(1) @binding(3) var base_light: texture_2d<f32>;
@group(1) @binding(4) var base_depth: texture_2d<f32>;
@group(1) @binding(5) var base_body: texture_2d<f32>;
// the same with the flat things that never change
@group(1) @binding(6) var under_paint: texture_2d<f32>;
@group(1) @binding(7) var under_light: texture_2d<f32>;
// where one ray is not enough
@group(1) @binding(8) var busy: texture_2d<f32>;

// The look of a thing around a point of the first moment, from the dots that
// show it there: the light on it hardly changes while the shutter is open.
// The twin is `borrow` in film.rs.
fn borrow(p: vec3f, item: u32, out: ptr<function, Seen>) -> bool {
    var then = p;
    if item > 1u {
        let i = item - 2u;
        if i >= u32(since.right.w) { return false; }
        let q = vec4f(p, 1.0);
        then = vec3f(dot(back[i * 3u], q), dot(back[i * 3u + 1u], q), dot(back[i * 3u + 2u], q));
    }
    let v = then - since.origin.xyz;
    let z = dot(v, since.ahead.xyz);
    if z <= 0.0 { return false; }
    let at = vec2f(dot(v, since.right.xyz), -dot(v, since.up.xyz)) / (z * since.origin.w)
        + vec2f(view.right.w, view.up.w) * 0.5 - 0.5;
    let i = floor(at);
    let f = at - i;
    var paint = vec3f(0.0);
    var light = vec3f(0.0);
    var sum = 0.0;
    for (var k = 0; k < 4; k++) {
        let c = vec2i(i) + vec2i(k & 1, k >> 1u);
        if c.x < 0 || c.y < 0 || c.x >= i32(view.right.w) || c.y >= i32(view.up.w) { continue; }
        let a = textureLoad(base_paint, c, 0);
        let b = textureLoad(base_light, c, 0);
        if number(a.w, b.w) != item { continue; }
        // what is behind a clear thing moves by itself
        if textureLoad(base_body, c, 0).w > 0.0 { return false; }
        let w = select(1.0 - f.x, f.x, (k & 1) == 1) * select(1.0 - f.y, f.y, k > 1) + 1e-3;
        paint += a.rgb * w;
        light += b.rgb * w;
        sum += w;
    }
    if sum <= 0.1 { return false; }
    (*out).paint = paint / sum;
    (*out).glow = light / sum;
    return true;
}

// Which item it is, in two numbers that a half float holds.
fn number(a: f32, b: f32) -> u32 {
    return u32(a + 0.5) + u32(b + 0.5) * 2048u;
}

// A moment after the first: rays go only where something may have changed.
@fragment
fn again(@builtin(position) at: vec4f) -> Out {
    let here = vec2i(at.xy);
    if textureLoad(busy, here, 0).r == 0.0 {
        return Out(
            textureLoad(under_paint, here, 0), textureLoad(under_light, here, 0),
            textureLoad(base_depth, here, 0), textureLoad(base_body, here, 0));
    }
    if odd() || back[0].x == 7.3e11 { return Out(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0)); }
    return put(look_along(ray(at.xy), start(at.xy)));
}
