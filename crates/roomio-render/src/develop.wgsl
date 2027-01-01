// Turns measured light into a displayable picture.

// Alpha says how much a pixel glows because it is selected.
@group(0) @binding(0) var light: texture_2d<f32>;
// Brightness, whether to adapt to the picture
@group(0) @binding(1) var<uniform> settings: vec4f;

struct Screen {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) exposure: f32,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Screen {
    let at = vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
    var exposure = settings.x;
    if settings.y > 0.5 {
        exposure *= adapted();
    }
    return Screen(at, exposure);
}

/// Brightness at which the picture is neither too dark nor too bright. Goes by
/// averages of blocks, so that noise makes no difference.
fn adapted() -> f32 {
    let size = vec2f(textureDimensions(light));
    let blocks = vec2i(16, 12);
    let steps = 6;
    var sum = 0.0;
    for (var b = 0; b < blocks.x * blocks.y; b++) {
        var block = 0.0;
        for (var s = 0; s < steps * steps; s++) {
            let cell = vec2i(b % blocks.x, b / blocks.x) * steps + vec2i(s % steps, s / steps);
            let at = (vec2f(cell) + 0.5) / vec2f(blocks * steps);
            let c = textureLoad(light, vec2i(at * size), 0).rgb;
            block += dot(c, vec3f(0.2126, 0.7152, 0.0722));
        }
        sum += log(max(block / f32(steps * steps), 1e-4));
    }
    return clamp(0.42 / exp(sum / f32(blocks.x * blocks.y)), 0.5, 24.0);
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
fn fs(in: Screen) -> @location(0) vec4f {
    let c = textureLoad(light, vec2i(in.at.xy), 0);
    let glow = vec3f(1.0, 0.56, 0.02) * c.a;
    return vec4f(neutral(max(c.rgb * in.exposure + glow, vec3f(0.0))), 1.0);
}
