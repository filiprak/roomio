struct Globals {
    view_proj: mat4x4f,
    inverse: mat4x4f,
    shadow: mat4x4f,
    eye: vec4f,
    // xyz direction to the sun; w: size of a shadow map texel in metres
    sun: vec4f,
    // w: brightness of the view from a window
    sun_color: vec4f,
    // x: brightness of the photo of the surroundings
    photo: vec4f,
    // rgb: colour behind the model; w: 1 shows a sky instead
    backdrop: vec4f,
    // Light arriving from above and below where the sun does not reach
    above: vec4f,
    below: vec4f,
    // Picture size and line width in pixels; w: 1 if there is a lightmap
    lines: vec4f,
}

struct Instance {
    model: mat4x4f,
    normal: mat4x4f,
    color: vec4f,
    // roughness, metallic, 1 / tile, selected
    params: vec4f,
    emissive: vec4f,
}

/// The space that an opening cuts out of a wall.
struct Gap {
    // w: half its height
    center: vec4f,
    // Level directions along the wall and through it, to its left side; w: half its size
    along: vec4f,
    through: vec4f,
    // Ids of the rooms to the left and right, -1 if there is none
    rooms: vec4f,
}

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> lamps: array<Lamp>;
@group(0) @binding(3) var<storage, read> gaps: array<Gap>;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
// Light that arrives at each spot, except straight from the sun
@group(1) @binding(2) var lightmap: texture_2d<f32>;
@group(1) @binding(3) var light_sampler: sampler;
@group(1) @binding(4) var outside_map: texture_2d<f32>;
@group(1) @binding(5) var outside_sampler: sampler;
@group(2) @binding(0) var picture: texture_2d<f32>;
@group(2) @binding(1) var picture_sampler: sampler;

const PI = 3.14159265;

struct Vertex {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    // Place in the lightmap, negative if it has none
    @location(3) spot: vec2f,
}

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) @interpolate(flat) instance: u32,
    @location(4) spot: vec2f,
    // Light to use where the lightmap has none
    @location(5) @interpolate(flat) average: vec3f,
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
    out.spot = v.spot;
    if g.lines.w > 0.5 && v.spot.x < 0.0 {
        out.average = average_light();
    }
    return out;
}

fn average_light() -> vec3f {
    let size = vec2f(textureDimensions(lightmap));
    var sum = vec4f(0.0);
    for (var i = 0; i < 256; i++) {
        let at = (vec2f(vec2i(i % 16, i / 16)) + 0.5) / 16.0;
        sum += textureLoad(lightmap, vec2i(at * size), 0);
    }
    return sum.rgb / max(sum.a, 1.0);
}

/// Light around a point, from the lightmap if there is one.
fn baked(in: Varying) -> vec3f {
    let here = textureSampleLevel(lightmap, light_sampler, in.spot, 0.0);
    return select(in.average, here.rgb / max(here.a, 0.01), in.spot.x >= 0.0 && here.a > 0.01);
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

fn ambient(d: vec3f, blur: f32) -> vec3f {
    let soft = 0.15 + blur;
    return mix(g.below.rgb, g.above.rgb, smoothstep(-soft, soft, d.y));
}

const NO_GAP = vec2f(-1.0, 0.0);

/// The opening a point is in, with how far it is through the wall: from 0 on
/// the right to 1 on the left. The index is negative if it is in none.
fn find_gap(p: vec3f) -> vec2f {
    for (var i = 0u; i < arrayLength(&gaps); i++) {
        let gap = gaps[i];
        let d = p - gap.center.xyz;
        let at = vec3f(dot(d, gap.along.xyz), d.y, dot(d, gap.through.xyz));
        // Its own surfaces count, and frames that stick out of the wall.
        let half = vec3f(gap.along.w, gap.center.w, gap.through.w) + vec3f(0.002, 0.002, 0.015);
        if all(abs(at) <= half) {
            return vec2f(f32(i), clamp(at.z / gap.through.w * 0.5 + 0.5, 0.0, 1.0));
        }
    }
    return NO_GAP;
}

/// How much of a lamp arrives in an opening. From one side to the other, the
/// lamps of one room make way for those of the next.
fn share_in_gap(l: Lamp, rooms: vec2f, left: f32) -> f32 {
    let room = l.low.w;
    if room < 0.0 {
        return 1.0;
    }
    let parts = select(vec2f(left, 1.0 - left), vec2f(1.0), rooms.yx < vec2f(0.0));
    return min(dot(parts, vec2f(rooms == vec2f(room))), 1.0);
}

/// Light of a line on a surface, like that of many small balls.
fn linelight(l: Lamp, p: vec3f, n: vec3f) -> vec3f {
    let line = line_from(l, p);
    // Only the part in front of the surface
    let rise = dot(n, line.along);
    let base = dot(n, line.nearest);
    var low = line.low;
    var high = line.high;
    if rise > 1e-5 {
        low = clamp(-base / rise, low, high);
    } else if rise < -1e-5 {
        high = clamp(-base / rise, low, high);
    } else if base <= 0.0 {
        high = low;
    }
    let a2 = line.away * line.away;
    let from_low = inverseSqrt(a2 + low * low);
    let from_high = inverseSqrt(a2 + high * high);
    let facing = base * (high * from_high - low * from_low) / a2 + rise * (from_low - from_high);
    return line.strength * (max(facing, 0.0) + 0.12 * line.angle / line.away) / 3.1415927;
}

/// Light of the lamps in the room, for a quick look without shadows. The `gap`
/// comes from `find_gap`.
fn lamplight(p: vec3f, n: vec3f, gap: vec2f) -> vec3f {
    var light = vec3f(0.0);
    for (var i = 0u; i < arrayLength(&lamps); i++) {
        let l = lamps[i];
        var share = 1.0;
        if gap.x >= 0.0 {
            share = share_in_gap(l, gaps[u32(gap.x)].rooms.xy, gap.y);
        } else if any(p < l.low.xyz) || any(p > l.high.xyz) {
            share = 0.0;
        }
        if share == 0.0 {
            continue;
        }
        if l.half.w > 0.0 {
            light += linelight(l, p, n) * share;
            continue;
        }
        let to = l.center.xyz - p;
        let distance = max(length(to), l.center.w);
        // Some light comes back from the other walls.
        let facing = max(dot(n, to) / distance, 0.0) + 0.12;
        let size = l.center.w * l.center.w / (distance * distance);
        light += l.light.rgb * lamp_spread(l, to / distance) * facing * size * share;
    }
    return light;
}

fn shade(in: Varying, base: vec3f, gap: vec2f) -> vec3f {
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
    let is_lit = g.lines.w > 0.5;
    let around = baked(in);
    var diffuse = around;
    if !is_lit {
        diffuse = ambient(n, 1.0) + lamplight(in.world, n, gap);
    }
    light += diffuse * base * (1.0 - metal);
    let a = vec4f(-1.0, -0.0275, -0.572, 0.022) * rough + vec4f(1.0, 0.0425, 1.04, -0.04);
    let b = min(a.x * a.x, exp2(-9.28 * nv)) * a.x + a.y;
    let ab = vec2f(-1.04, 1.04) * b + a.zw;
    let mirrored = select(ambient(reflect(-v, n), rough) * 0.6, around, is_lit);
    light += mirrored * (f0 * ab.x + ab.y);

    return light + inst.emissive.rgb;
}

/// The selection glows a little, strongest at its outline.
fn glow(in: Varying) -> f32 {
    let nv = max(dot(normalize(in.normal), normalize(g.eye.xyz - in.world)), 0.0);
    return instances[in.instance].params.w * (0.1 + 0.9 * pow(1.0 - nv, 2.5));
}

@fragment
fn fs_main(in: Varying) -> @location(0) vec4f {
    let inst = instances[in.instance];
    let texel = textureSample(picture, picture_sampler, in.uv);
    if inst.color.a == 1.0 && texel.a < 0.4 {
        discard;
    }
    let base = inst.color.rgb * texel.rgb;
    var gap = NO_GAP;
    if g.lines.w < 0.5 {
        gap = find_gap(in.world);
    }
    return vec4f(shade(in, base, gap), glow(in));
}

@fragment
fn fs_glass(in: Varying) -> @location(0) vec4f {
    let inst = instances[in.instance];
    let texel = textureSample(picture, picture_sampler, in.uv);
    let n = normalize(in.normal);
    let v = normalize(g.eye.xyz - in.world);
    let mirror = fresnel(abs(dot(n, v)), vec3f(0.04)).x;
    let alpha = clamp(inst.color.a * texel.a + mirror, 0.0, 1.0);
    // Smooth panes do not scatter light, and inside they mirror the room.
    let is_lit = g.lines.w > 0.5;
    let pane = is_lit && inst.params.x < 0.15;
    // Lamps would turn the panes of windows into fog, so no gap here.
    let own = select(shade(in, inst.color.rgb * texel.rgb, NO_GAP) * inst.color.a, vec3f(0.0), pane);
    let outside = outside(reflect(-v, n), g.sun.xyz, 3.0) * g.photo.x;
    let image = select(outside, in.average, is_lit && g.backdrop.w > 0.5);
    return vec4f(own + image * mirror, alpha);
}

struct Line {
    @location(0) a: vec3f,
    @location(1) b: vec3f,
    // Where the faces on both sides look; w: 0 if only the silhouette shows
    @location(2) n1: vec4f,
    @location(3) n2: vec4f,
}

struct LineVarying {
    @builtin(position) clip: vec4f,
    // w: glow of the selection
    @location(0) @interpolate(flat) color: vec4f,
}

/// An edge of an object as a rectangle that is equally wide at any distance.
@vertex
fn vs_line(l: Line, @builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> LineVarying {
    let inst = instances[i];
    var out: LineVarying;
    out.color = vec4f(vec3f(0.015 * (1.0 - inst.params.w)), inst.params.w);

    let world = inst.model * vec4f(l.a, 1.0);
    let to_eye = g.eye.xyz - world.xyz;
    let front1 = dot((inst.normal * vec4f(l.n1.xyz, 0.0)).xyz, to_eye) > 0.0;
    let front2 = dot((inst.normal * vec4f(l.n2.xyz, 0.0)).xyz, to_eye) > 0.0;
    let shows = select(front1 != front2, front1 || front2, l.n1.w > 0.5);

    // Cut off what is behind the eye, where projecting goes wrong.
    let p = g.view_proj * world;
    let q = g.view_proj * inst.model * vec4f(l.b, 1.0);
    let near = 0.05;
    if !shows || max(p.w, q.w) <= near {
        out.clip = vec4f(0.0, 0.0, -1.0, 1.0);
        return out;
    }
    let a = select(p, mix(p, q, (near - p.w) / (q.w - p.w)), p.w < near);
    let b = select(q, mix(q, p, (near - q.w) / (p.w - q.w)), q.w < near);

    let along = (b.xy / b.w - a.xy / a.w) * g.lines.xy;
    let way = select(vec2f(1.0, 0.0), normalize(along), length(along) > 1e-4);
    // Corners 0 and 1 are at the start, 2 and 3 at the end.
    let at_end = v % 4u >= 2u;
    let side = f32(v % 2u) * 2.0 - 1.0;
    // A little longer than the edge, so that lines meet at corners.
    let forward = select(-0.5, 0.5, at_end);
    let offset = (vec2f(-way.y, way.x) * side + way * forward) * g.lines.z / g.lines.xy;
    var clip = select(a, b, at_end);
    clip = vec4f(clip.xy + offset * clip.w, clip.zw);
    // Just in front of its faces: 3 mm at 10 m, or hidden lines shine through.
    clip.z *= 1.0003;
    out.clip = clip;
    return out;
}

@fragment
fn fs_line(in: LineVarying) -> @location(0) vec4f {
    return in.color;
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
        color = outside(d, g.sun.xyz, 0.0) * g.photo.x;
    }
    if d.y < -0.001 {
        let t = (g.eye.y + 0.02) / -d.y;
        let at = g.eye.xyz + d * t;
        let lit = sunlight(at, vec3f(0.0, 1.0, 0.0));
        let strength = select(0.22, 0.5 * min(g.sun_color.r, 1.0), show_sky);
        color *= 1.0 - strength * (1.0 - lit) * exp(-t * 0.012);
    }
    return vec4f(color * select(1.0, g.sun_color.w, show_sky), 0.0);
}
