// Smooths out the noise that is left, but not across edges, and the less the
// more certain a pixel is (the spatial half of SVGF, Schied et al. 2017).

/// rgb: light without the colour of the surface; w: variance of its brightness
@group(2) @binding(0) var<storage, read_write> before: array<vec4f>;
@group(2) @binding(1) var<storage, read_write> after: array<vec4f>;
@group(2) @binding(2) var<uniform> spacing: vec4u;
/// The surface in the middle of each pixel. a: how much it is selected
@group(2) @binding(3) var picture: texture_storage_2d<rgba16float, write>;
/// What else is in the pixel. a: its share of the area
@group(2) @binding(4) var rest: texture_storage_2d<rgba16float, write>;

fn index(p: vec2i) -> u32 {
    return u32(p.y) * view.size.x + u32(p.x);
}

fn inside(p: vec2i) -> bool {
    return all(p >= vec2i(0)) && all(p < vec2i(view.size.xy));
}

/// Number of samples of the surface in the middle of a pixel.
fn samples_of(i: u32) -> f32 {
    return f32(view.size.w) - beside[i].rest.w;
}

fn surface_color(i: u32) -> vec3f {
    return max(color_sum[i].rgb / samples_of(i), vec3f(0.02));
}

fn plain_light(i: u32) -> vec3f {
    return light_sum[i].rgb / samples_of(i) / surface_color(i);
}

@compute @workgroup_size(8, 8)
fn prepare(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if !inside(p) {
        return;
    }
    let i = index(p);
    let samples = samples_of(i);
    let light = plain_light(i);
    let mean = brightness(light);
    var variance = max(light_sum[i].w / samples - mean * mean, 0.0) / samples;
    // A few samples say little about their spread; neighbours help.
    if samples < 16.0 {
        var sums = vec3f(0.0);
        for (var y = -2; y <= 2; y++) {
            for (var x = -2; x <= 2; x++) {
                let q = p + vec2i(x, y);
                if inside(q) && dot(shape[index(q)].xyz, shape[i].xyz) > 0.0 {
                    let b = brightness(plain_light(index(q)));
                    sums += vec3f(b, b * b, 1.0);
                }
            }
        }
        if sums.z > 1.0 {
            let m = sums.x / sums.z;
            variance = max(variance, sums.y / sums.z - m * m);
        }
    }
    after[i] = vec4f(light, variance);
}

@compute @workgroup_size(8, 8)
fn smooth_out(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if !inside(p) {
        return;
    }
    let i = index(p);
    let middle = before[i];
    let here = shape[i];
    if dot(here.xyz, here.xyz) == 0.0 {
        after[i] = middle; // sky has no noise
        return;
    }
    let n = here.xyz;
    let distance = here.w;
    let at = view_ray(vec2f(p) + 0.5) * distance;

    var spread = 0.0;
    var total = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            if inside(p + vec2i(x, y)) {
                let w = f32((2 - abs(x)) * (2 - abs(y)));
                spread += before[index(p + vec2i(x, y))].w * w;
                total += w;
            }
        }
    }
    let tolerance = 3.0 * sqrt(spread / total) + 1e-5;

    var kernel = array(0.375, 0.25, 0.0625);
    var sum = vec4f(0.0);
    var weights = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let q = p + vec2i(x, y) * i32(spacing.x);
            if !inside(q) {
                continue;
            }
            let j = index(q);
            let other = before[j];
            let other_shape = shape[j];
            var w = kernel[abs(x)] * kernel[abs(y)];
            if x != 0 || y != 0 {
                let there = view_ray(vec2f(q) + 0.5) * other_shape.w;
                let off = abs(dot(n, there - at));
                let same_way = max(dot(n, other_shape.xyz), 0.0);
                let contrast = abs(brightness(other.rgb) - brightness(middle.rgb));
                w *= pow(same_way, 64.0)
                    * exp(-off / (0.004 * distance + 1e-4) - contrast / tolerance);
            }
            sum += vec4f(other.rgb * w, other.w * w * w);
            weights += w;
        }
    }
    after[i] = vec4f(sum.rgb / weights, sum.w / (weights * weights));
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if inside(p) {
        let i = index(p);
        let light = before[i].rgb * surface_color(i);
        textureStore(picture, p, vec4f(light, color_sum[i].w / f32(view.size.w)));
        let other = beside[i].rest;
        textureStore(rest, p, vec4f(other.rgb / max(other.w, 1.0), other.w / f32(view.size.w)));
    }
}
