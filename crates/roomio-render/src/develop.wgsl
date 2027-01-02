// Turns measured light into a displayable picture.

// A pixel can show the edge of something bright in front of something dark. Each
// part is developed on its own before they are mixed, or the bright one would
// outshine the other however little there is of it, and edges look like stairs.

struct Settings {
    brightness: f32,
    contrast: f32,
    warmth: f32,
    saturation: f32,
    highlights: f32,
}

@group(0) @binding(1) var<uniform> settings: Settings;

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

/// Brightness that contrast leaves as it is. Between that of walls and wood.
const PIVOT: f32 = 0.35;

/// Changes brightness and colours apart from each other, so that contrast does
/// not make colours gaudy.
fn look(c: vec3f) -> vec3f {
    let weights = vec3f(0.2126, 0.7152, 0.0722);
    let tint = exp2(settings.warmth * vec3f(0.5, 0.0, -0.9));
    let tinted = c * tint / dot(tint, weights);
    let bright = max(dot(tinted, weights), 1e-5);
    let steep = PIVOT * pow(bright / PIVOT, 1.0 + settings.contrast);
    // Nears 1 / highlights, and leaves dark things as they are.
    let held = settings.highlights * steep;
    let wanted = steep / sqrt(1.0 + held * held);
    return max(mix(vec3f(bright), tinted, settings.saturation), vec3f(0.0)) * wanted / bright;
}

/// Alpha says how much a pixel glows because it is selected.
fn develop(c: vec4f) -> vec3f {
    let glow = vec3f(1.0, 0.56, 0.02) * c.a;
    return neutral(max(look(c.rgb * settings.brightness) + glow, vec3f(0.0)));
}
