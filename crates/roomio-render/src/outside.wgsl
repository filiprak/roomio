// What is around a home, for both renderers. They bind `outside_map` and
// `outside_sampler` themselves.

/// Painted light from a direction, blurred more at higher levels.
fn outside(d: vec3f, level: f32) -> vec3f {
    let up = asin(clamp(d.y, -1.0, 1.0));
    let v = 0.5 - 0.5 * sign(up) * sqrt(abs(up) / 1.5707963);
    let u = atan2(d.x, -d.z) / 6.2831853 + 0.5;
    return textureSampleLevel(outside_map, outside_sampler, vec2f(u, v), level).rgb;
}

fn grain_hash(p: vec2i) -> f32 {
    var h = u32(p.x) * 0x8da6b343u ^ u32(p.y) * 0xd8163841u;
    h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
    h = (h ^ (h >> 12u)) * 0x297a2d39u;
    return f32((h ^ (h >> 15u)) >> 8u) / 16777216.0;
}

fn grain_noise(p: vec2f) -> f32 {
    let low = vec2i(floor(p));
    let f = smoothstep(vec2f(0.0), vec2f(1.0), fract(p));
    return mix(
        mix(grain_hash(low), grain_hash(low + vec2i(1, 0)), f.x),
        mix(grain_hash(low + vec2i(0, 1)), grain_hash(low + vec2i(1, 1)), f.x),
        f.y,
    );
}

/// How bright a point of the ground is, seen from a distance.
fn grain(p: vec2f, distance: f32, strength: f32) -> f32 {
    let fine = grain_noise(p * 45.0) * exp(-distance * 0.15) + grain_noise(p * 9.0) * exp(-distance * 0.05);
    let coarse = grain_noise(p * 1.1) + grain_noise(p * 0.3);
    return 1.0 + strength * (0.45 * fine + 0.25 * (coarse - 1.0)
        - 0.225 * (exp(-distance * 0.15) + exp(-distance * 0.05)));
}
