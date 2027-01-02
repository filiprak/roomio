// Parts of a pixel are the samples of the renderer.

@group(0) @binding(0) var light: texture_multisampled_2d<f32>;

@fragment
fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let samples = textureNumSamples(light);
    var sum = vec3f(0.0);
    for (var i = 0u; i < samples; i++) {
        sum += develop(textureLoad(light, vec2i(at.xy), i));
    }
    return vec4f(sum / f32(samples), 1.0);
}
