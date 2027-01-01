// Smooths the noise in a lightmap, like `denoise.wgsl` does for a picture, and
// fills in spots that are inside something.

/// rgb: light; w: variance of its brightness, negative if nothing is known
@group(2) @binding(0) var<storage, read_write> before: array<vec4f>;
@group(2) @binding(1) var<storage, read_write> after: array<vec4f>;
/// x: distance between the pixels to compare; y: size of a pixel in metres, as bits
@group(2) @binding(2) var<uniform> spacing: vec4u;
@group(2) @binding(3) var atlas: texture_storage_2d<rgba16float, write>;

fn inside(p: vec2i) -> bool {
    return all(p >= vec2i(0)) && all(p < vec2i(view.size.xy));
}

fn index(p: vec2i) -> u32 {
    return u32(p.y) * view.size.x + u32(p.x);
}

@compute @workgroup_size(8, 8)
fn prepare(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if !inside(p) {
        return;
    }
    let i = index(p);
    let samples = f32(view.size.w);
    if shape[i].w == 0.0 || color_sum[i].w > samples * 0.5 {
        after[i] = vec4f(0.0, 0.0, 0.0, -1.0);
        return;
    }
    let light = light_sum[i].rgb / samples;
    let mean = brightness(light);
    // A few samples can agree by chance, so never be quite sure of them.
    let floor_ = mean * mean * 0.5 / (samples * samples);
    var variance = max(light_sum[i].w / samples - mean * mean, 0.0) / samples;
    // A few samples say little about their spread; neighbours on the same
    // surface help. Else a spot that missed all light would look certain.
    if samples < 32.0 {
        let n = shape[i].xyz;
        let at = color_sum[i].xyz;
        let reach = bitcast<f32>(spacing.y) * 6.0;
        var sums = vec3f(0.0);
        for (var y = -3; y <= 3; y++) {
            for (var x = -3; x <= 3; x++) {
                let q = p + vec2i(x, y);
                if !inside(q) {
                    continue;
                }
                let j = index(q);
                let way = color_sum[j].xyz - at;
                if shape[j].w == 0.0 || color_sum[j].w > samples * 0.5
                    || dot(n, shape[j].xyz) < 0.9 || dot(way, way) > reach * reach {
                    continue;
                }
                sums += vec3f(brightness(light_sum[j].rgb), light_sum[j].w, samples);
            }
        }
        let m = sums.x / sums.z;
        variance = max(variance, (sums.y / sums.z - m * m) / samples);
    }
    after[i] = vec4f(light, max(variance, floor_));
}

@compute @workgroup_size(8, 8)
fn smooth_out(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if !inside(p) {
        return;
    }
    let i = index(p);
    let middle = before[i];
    if shape[i].w == 0.0 {
        after[i] = middle;
        return;
    }
    let known = middle.w >= 0.0;
    let n = shape[i].xyz;
    let at = color_sum[i].xyz;
    let reach = f32(spacing.x) * bitcast<f32>(spacing.y) * 4.5;

    var spread = 0.0;
    var total = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = p + vec2i(x, y);
            if inside(q) && before[index(q)].w >= 0.0 {
                let w = f32((2 - abs(x)) * (2 - abs(y)));
                spread += before[index(q)].w * w;
                total += w;
            }
        }
    }
    let tolerance = 3.0 * sqrt(spread / max(total, 1.0)) + 1e-5;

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
            // Next to each other in the atlas is not always next to each other.
            let way = color_sum[j].xyz - at;
            if other.w < 0.0 || dot(way, way) > reach * reach {
                continue;
            }
            var w = kernel[abs(x)] * kernel[abs(y)];
            w *= pow(max(dot(n, shape[j].xyz), 0.0), 16.0);
            w *= exp(-abs(dot(n, way)) / (reach * 0.2));
            if known {
                w *= exp(-abs(brightness(other.rgb) - brightness(middle.rgb)) / tolerance);
            }
            sum += vec4f(other.rgb * w, other.w * w * w);
            weights += w;
        }
    }
    if weights < 1e-6 {
        after[i] = middle;
        return;
    }
    after[i] = vec4f(sum.rgb / weights, sum.w / (weights * weights));
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    if inside(p) {
        let light = before[index(p)];
        // Alpha says whether there is light here, for blending at the edges.
        textureStore(atlas, p, select(vec4f(0.0), vec4f(light.rgb, 1.0), light.w >= 0.0));
    }
}
