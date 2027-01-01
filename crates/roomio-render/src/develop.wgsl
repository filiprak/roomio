// Turns measured light into a displayable picture.

@group(0) @binding(0) var light: texture_2d<f32>;
@group(0) @binding(1) var<uniform> exposure: vec4f;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

/// Khronos PBR Neutral: keeps material colours true and only bends highlights.
fn neutral(c: vec3f) -> vec3f {
    let x = min(c.r, min(c.g, c.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var color = c - offset;
    let peak = max(color.r, max(color.g, color.b));
    let start = 0.8 - 0.04;
    if peak < start {
        return color;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    color *= new_peak / peak;
    let gray = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
    return mix(color, vec3f(new_peak), gray);
}

@fragment
fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let c = textureLoad(light, vec2i(at.xy), 0).rgb * exposure.x;
    return vec4f(neutral(max(c, vec3f(0.0))), 1.0);
}
