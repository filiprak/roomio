// What is around a home and the lamps in it, for both renderers. They bind
// `outside_map` and `outside_sampler` themselves.

/// Light in a photo from a direction, blurred more at higher levels. Turned so
/// that its sun is where the sun is.
fn outside(d: vec3f, sun: vec3f, level: f32) -> vec3f {
    let around = atan2(d.x, -d.z) - atan2(sun.x, -sun.z);
    let uv = vec2f(around / 6.2831853 + 0.5, 0.5 - asin(clamp(d.y, -1.0, 1.0)) / 3.1415927);
    return textureSampleLevel(outside_map, outside_sampler, uv, level).rgb;
}

/// A ball that shines. The shade around it, if any, is inside.
struct Lamp {
    // w: radius
    center: vec4f,
    // w: how steep up or down light leaves the shade freely; 1 without a shade
    light: vec4f,
    // Box around the room it is in; low.w: id of the room, -1 if in none
    low: vec4f,
    high: vec4f,
}

/// How much light a lamp sends in a direction, compared to the average.
fn lamp_spread(l: Lamp, d: vec3f) -> f32 {
    if l.light.w >= 1.0 {
        return 1.0;
    }
    return mix(0.35, 1.85, smoothstep(l.light.w - 0.13, l.light.w + 0.13, abs(d.y)));
}
