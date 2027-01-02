// Parts of a pixel are the surface in its middle, and all others.

@group(0) @binding(0) var light: texture_2d<f32>;
// a: share of the area
@group(0) @binding(2) var rest: texture_2d<f32>;

@fragment
fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let middle = textureLoad(light, vec2i(at.xy), 0);
    let other = textureLoad(rest, vec2i(at.xy), 0);
    let color = mix(develop(middle), develop(vec4f(other.rgb, middle.a)), other.a);
    return vec4f(color, 1.0);
}
