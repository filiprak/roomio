struct Globals {
    view_proj: mat4x4f,
    inverse: mat4x4f,
    shadow: mat4x4f,
    eye: vec4f,
    // xyz direction to the sun; w: size of a shadow map texel in metres
    sun: vec4f,
    sun_color: vec4f,
    sky: vec4f,
    ground: vec4f,
    // rgb: colour behind the model; w: 1 shows a sky instead
    backdrop: vec4f,
    // Light arriving from above and below where the sun does not reach
    above: vec4f,
    below: vec4f,
}

struct Instance {
    model: mat4x4f,
    normal: mat4x4f,
    color: vec4f,
    // roughness, metallic, 1 / tile, selected
    params: vec4f,
    emissive: vec4f,
}

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
@group(2) @binding(0) var picture: texture_2d<f32>;
@group(2) @binding(1) var picture_sampler: sampler;

const PI = 3.14159265;

struct Vertex {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
}

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) @interpolate(flat) instance: u32,
}

@vertex
fn vs_main(v: Vertex, @builtin(instance_index) i: u32) -> Varying {
    let inst = instances[i];
    let world = inst.model * vec4f(v.position, 1.0);
    var out: Varying;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    out.normal = (inst.normal * vec4f(v.normal, 0.0)).xyz;
    out.uv = v.uv * inst.params.z;
    out.instance = i;
    return out;
}

@vertex
fn vs_shadow(v: Vertex, @builtin(instance_index) i: u32) -> @builtin(position) vec4f {
    return g.shadow * instances[i].model * vec4f(v.position, 1.0);
}

/// How much sunlight reaches a point, 0 to 1.
fn sunlight(world: vec3f, n: vec3f) -> f32 {
    let p = g.shadow * vec4f(world + n * g.sun.w * 2.0, 1.0);
    let uv = p.xy * vec2f(0.5, -0.5) + 0.5;
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) || p.z > 1.0 {
        return 1.0;
    }
    let texel = 1.0 / vec2f(textureDimensions(shadow_map));
    var sum = 0.0;
    for (var x = -2; x <= 2; x++) {
        for (var y = -2; y <= 2; y++) {
            let at = uv + vec2f(f32(x), f32(y)) * texel;
            sum += textureSampleCompareLevel(shadow_map, shadow_sampler, at, p.z - 0.0004);
        }
    }
    return sum / 25.0;
}

fn fresnel(cos_theta: f32, f0: vec3f) -> vec3f {
    return f0 + (1.0 - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

/// Light from one direction reflected towards the eye (GGX and Lambert).
fn reflect_light(n: vec3f, v: vec3f, l: vec3f, color: vec3f, rough: f32, metal: f32) -> vec3f {
    let nl = max(dot(n, l), 0.0);
    if nl == 0.0 {
        return vec3f(0.0);
    }
    let h = normalize(v + l);
    let nv = max(dot(n, v), 1e-4);
    let nh = max(dot(n, h), 0.0);
    let a = max(rough * rough, 0.002);
    let d = nh * nh * (a * a - 1.0) + 1.0;
    let ggx = a * a / (PI * d * d);
    let smith = 0.5 / mix(2.0 * nl * nv, nl + nv, a);
    let f = fresnel(max(dot(v, h), 0.0), mix(vec3f(0.04), color, metal));
    let diffuse = (1.0 - f) * (1.0 - metal) * color / PI;
    return (diffuse + f * ggx * smith) * nl;
}

/// What the surroundings look like in a direction: sky above, ground below.
fn surroundings(d: vec3f, blur: f32) -> vec3f {
    let soft = 0.15 + blur;
    return mix(g.ground.rgb, g.sky.rgb, smoothstep(-soft, soft, d.y));
}

fn ambient(d: vec3f, blur: f32) -> vec3f {
    let soft = 0.15 + blur;
    return mix(g.below.rgb, g.above.rgb, smoothstep(-soft, soft, d.y));
}

fn shade(in: Varying, base: vec3f) -> vec3f {
    let inst = instances[in.instance];
    let n = normalize(in.normal);
    let v = normalize(g.eye.xyz - in.world);
    let rough = inst.params.x;
    let metal = inst.params.y;
    let nv = max(dot(n, v), 0.0);

    var light = reflect_light(n, v, g.sun.xyz, base, rough, metal)
        * g.sun_color.rgb * sunlight(in.world, n);

    // Ambient: diffuse from all over, and a blurry mirror image.
    let f0 = mix(vec3f(0.04), base, metal);
    light += ambient(n, 1.0) * base * (1.0 - metal);
    let a = vec4f(-1.0, -0.0275, -0.572, 0.022) * rough + vec4f(1.0, 0.0425, 1.04, -0.04);
    let b = min(a.x * a.x, exp2(-9.28 * nv)) * a.x + a.y;
    let ab = vec2f(-1.04, 1.04) * b + a.zw;
    light += ambient(reflect(-v, n), rough) * (f0 * ab.x + ab.y) * 0.6;

    light += inst.emissive.rgb;
    // The selection glows a little, strongest at its outline.
    let glow = vec3f(1.0, 0.56, 0.02) * (0.10 + 0.9 * pow(1.0 - nv, 2.5));
    return light + glow * inst.params.w;
}

@fragment
fn fs_main(in: Varying) -> @location(0) vec4f {
    let inst = instances[in.instance];
    let texel = textureSample(picture, picture_sampler, in.uv);
    if inst.color.a == 1.0 && texel.a < 0.4 {
        discard;
    }
    let base = inst.color.rgb * texel.rgb;
    return vec4f(shade(in, base), 1.0);
}

@fragment
fn fs_glass(in: Varying) -> @location(0) vec4f {
    let inst = instances[in.instance];
    let texel = textureSample(picture, picture_sampler, in.uv);
    let n = normalize(in.normal);
    let v = normalize(g.eye.xyz - in.world);
    let mirror = fresnel(abs(dot(n, v)), vec3f(0.04)).x;
    let alpha = clamp(inst.color.a * texel.a + mirror, 0.0, 1.0);
    return vec4f(shade(in, inst.color.rgb * texel.rgb) * inst.color.a + surroundings(reflect(-v, n), 0.1) * mirror, alpha);
}

struct Screen {
    @builtin(position) clip: vec4f,
    @location(0) ndc: vec2f,
}

@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> Screen {
    let p = vec2f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
    return Screen(vec4f(p, 0.0, 1.0), p);
}

/// Everything behind the model, including the shadow it throws on the ground.
@fragment
fn fs_backdrop(in: Screen) -> @location(0) vec4f {
    let near = g.inverse * vec4f(in.ndc, 1.0, 1.0);
    let d = normalize(near.xyz / near.w - g.eye.xyz);
    let show_sky = g.backdrop.w > 0.5;
    var color = g.backdrop.rgb;
    if show_sky {
        let horizon = mix(g.sky.rgb, vec3f(dot(g.sky.rgb, vec3f(0.33))), 0.5) * 1.5;
        color = mix(horizon, g.sky.rgb * 1.3, smoothstep(0.0, 0.5, d.y));
    }
    if d.y < -0.001 {
        let t = (g.eye.y + 0.02) / -d.y;
        let at = g.eye.xyz + d * t;
        let lit = sunlight(at, vec3f(0.0, 1.0, 0.0));
        let far = exp(-t * 0.012);
        if show_sky {
            let ground = g.ground.rgb * (0.7 + 0.5 * lit);
            color = mix(color, ground, far);
        } else {
            color *= 1.0 - 0.22 * (1.0 - lit) * far;
        }
    }
    return vec4f(color, 1.0);
}
