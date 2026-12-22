// Used by several shaders. The twins are in field.rs of the core.

fn lattice(c: vec3i) -> f32 {
    let u = bitcast<vec3u>(c);
    var h = (u.x * 0x8da6b343u) ^ (u.y * 0xd8163841u) ^ (u.z * 0xcb1ab31fu);
    h = (h ^ (h >> 13u)) * 0x5bd1e995u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) / 8388608.0 - 1.0;
}

fn noise1(p: vec3f) -> f32 {
    let i = vec3i(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let e = vec2i(0, 1);
    let a = mix(lattice(i + e.xxx), lattice(i + e.yxx), u.x);
    let b = mix(lattice(i + e.xyx), lattice(i + e.yyx), u.x);
    let c = mix(lattice(i + e.xxy), lattice(i + e.yxy), u.x);
    let d = mix(lattice(i + e.xyy), lattice(i + e.yyy), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}
