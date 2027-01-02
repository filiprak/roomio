// What is around a home and the lamps in it, for both renderers. They bind
// `outside_map` and `outside_sampler` themselves.

/// Light in a photo from a direction, blurred more at higher levels. Turned so
/// that its sun is where the sun is.
fn outside(d: vec3f, sun: vec3f, level: f32) -> vec3f {
    let around = atan2(d.x, -d.z) - atan2(sun.x, -sun.z);
    let uv = vec2f(around / 6.2831853 + 0.5, 0.5 - asin(clamp(d.y, -1.0, 1.0)) / 3.1415927);
    return textureSampleLevel(outside_map, outside_sampler, uv, level).rgb;
}

/// A ball that shines, or a line. The shade around it, if any, is inside.
struct Lamp {
    // w: radius
    center: vec4f,
    // w: how steep up or down light leaves the shade freely; 1 without a shade
    light: vec4f,
    // Box around the room it is in; low.w: id of the room, -1 if in none
    low: vec4f,
    high: vec4f,
    // From the center to an end of a line, and how long that is; 0 for a ball
    half: vec4f,
}

/// A line that shines, seen from a point.
struct LampLine {
    along: vec3f,
    // The shortest way to the endless line, and its length, at least the radius
    nearest: vec3f,
    away: f32,
    // Where it starts and ends, from there
    low: f32,
    high: f32,
    // The angle it fills
    angle: f32,
    // Its light, for each metre of it
    strength: vec3f,
}

fn line_from(l: Lamp, p: vec3f) -> LampLine {
    let along = l.half.xyz / l.half.w;
    let to = l.center.xyz - p;
    let middle = dot(to, along);
    let nearest = to - along * middle;
    let away = max(length(nearest), l.center.w);
    let low = middle - l.half.w;
    let high = middle + l.half.w;
    let angle = atan2(away * (high - low), away * away + low * high);
    let area = l.center.w * (3.1415927 * l.center.w + 4.0 * l.half.w);
    return LampLine(along, nearest, away, low, high, angle, l.light.rgb * area / (2.0 * l.half.w));
}

/// How much light a lamp sends in a direction, compared to the average.
fn lamp_spread(l: Lamp, d: vec3f) -> f32 {
    if l.light.w >= 1.0 {
        return 1.0;
    }
    return mix(0.35, 1.85, smoothstep(l.light.w - 0.13, l.light.w + 0.13, abs(d.y)));
}
