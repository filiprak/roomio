// What the path tracer and the denoiser both know about the picture.

struct View {
    eye: vec4f,
    // From the middle of the picture to its right and upper edge, one metre away
    right: vec4f,
    up: vec4f,
    forward: vec4f,
    sun: vec4f,
    // w: brightness of the view from a window
    sun_color: vec4f,
    // x: brightness of the photo of the surroundings; y: size in metres of a pixel
    // of the light on the surfaces, 0 if there is none yet
    photo: vec4f,
    // rgb: colour behind the model; w: 1 shows a sky instead
    backdrop: vec4f,
    // Middle of the map of sunlight, and half its width in metres
    sun_map: vec4f,
    // Picture width and height, first row to work on, number of the first sample
    // or of all there are
    size: vec4u,
    // Number of windows and of lamps
    counts: vec4u,
}

@group(0) @binding(0) var<uniform> view: View;

// Sums over all samples of a pixel: light, and its squared brightness without the colour of the surface
@group(1) @binding(0) var<storage, read_write> light_sum: array<vec4f>;
// Colour of the surface, and how much it is selected
@group(1) @binding(1) var<storage, read_write> color_sum: array<vec4f>;
// Where the surface in the middle of the pixel faces, and how far away it is
@group(1) @binding(2) var<storage, read_write> shape: array<vec4f>;

fn brightness(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

/// Direction through a point of the picture, in pixels.
fn view_ray(at: vec2f) -> vec3f {
    let p = at / vec2f(view.size.xy) * 2.0 - 1.0;
    return normalize(view.forward.xyz + view.right.xyz * p.x - view.up.xyz * p.y);
}
