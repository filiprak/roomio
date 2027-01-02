// Follows light backwards from the eye: through glass, from surface to surface,
// until it ends at the sun or sky, or where the light is known already. Each run
// adds a sample to every pixel.

/// Up to eight boxes and what is in them; see `bvh.rs`.
struct Node {
    // Where the grid of the boxes starts. w: its steps, and which children are nodes
    grid: vec4u,
    // First child that is a node, first triangle, and a byte for each child
    first: vec4u,
    // The sides of the boxes, a byte for each child
    min_xy: vec4u,
    min_z_max_x: vec4u,
    max_yz: vec4u,
}

/// A corner and the two edges from it; a.w is the material, b.w its kind.
struct Triangle {
    a: vec4f,
    b: vec4f,
    c: vec4f,
}

/// Packed normals and texture coordinates of the three corners.
struct Look {
    n0: u32, n1: u32, n2: u32,
    u0: f32, v0: f32,
    u1: f32, v1: f32,
    u2: f32, v2: f32,
}

struct Material {
    color: vec4f,
    // w: 1 if selected
    emissive: vec4f,
    // roughness, metallic, 1 / tile, 1 if it is one of the lamps
    params: vec4f,
    // Where the picture starts, its width and height
    picture: vec4u,
}

/// A rectangle that daylight comes in through: a corner and two edges.
struct Window {
    corner: vec4f,
    u: vec4f,
    v: vec4f,
    // w: area
    normal: vec4f,
}

@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(3) var<storage, read> looks: array<Look>;
@group(0) @binding(4) var<storage, read> materials: array<Material>;
@group(0) @binding(5) var<storage, read> texels: array<u32>;
@group(0) @binding(6) var<storage, read> windows: array<Window>;
@group(0) @binding(7) var<storage, read> lamps: array<Lamp>;
@group(0) @binding(8) var outside_map: texture_2d<f32>;
@group(0) @binding(9) var outside_sampler: sampler;
// Seen from the sun: how far away the first solid thing is, and how much light
// gets there through glass
@group(0) @binding(10) var<storage, read_write> sun_map: array<vec2f>;

/// The point of a triangle that a pixel of the atlas is for.
struct Spot {
    triangle: u32,
    u: f32,
    v: f32,
}

/// Where the corners of a triangle are in the atlas, negative if it is not there.
struct Corners {
    a: vec2f,
    b: vec2f,
    c: vec2f,
}

@group(2) @binding(0) var<storage, read> spots: array<Spot>;
@group(2) @binding(1) var<storage, read> corners: array<Corners>;
// Light on the surfaces so far, except straight from the sun
@group(2) @binding(2) var atlas: texture_2d<f32>;

const PI = 3.14159265;
const FAR = 1e20;
/// Distance that keeps a new ray from hitting the surface it starts on.
const SKIN = 2e-4;
const SOLID = 0u;
/// Has holes where its picture is see-through.
const CUTOUT = 1u;
const CLEAR = 2u;
const MAX_BOUNCES = 10;
/// Surfaces that a path meets at most, including glass.
const MAX_STEPS = 32;
/// Width in pixels of the area that a path has to stand for to end in known light.
const KNOWN_AREA = 4.0;
/// Width of the map of sunlight in pixels; the same as in `tracer.rs`.
const SUN_MAP = 2048.0;
/// The disc of the sun, as the tangent of half its width.
const SUN_RADIUS = 0.00465;

var<private> pixel: u32;
/// Which sample of the pixel a path is for.
var<private> sample_number: u32;
/// Number of the next decision along a path.
var<private> decision: u32;

/// Two numbers from 0 to 1. Over the samples of a pixel they spread more evenly
/// than chance, so noise goes away sooner (Burley 2020, scrambled Sobol).
fn random2() -> vec2f {
    let s = hash(pixel + decision * 0x9e3779b9u);
    decision++;
    let i = scramble(sample_number, s);
    var y = i;
    y ^= y >> 16u;
    y ^= (y & 0xff00ff00u) >> 8u;
    y ^= (y & 0xf0f0f0f0u) >> 4u;
    y ^= (y & 0xccccccccu) >> 2u;
    y ^= (y & 0xaaaaaaaau) >> 1u;
    let p = vec2u(scramble(reverseBits(i), hash(s ^ 1u)), scramble(reverseBits(y), hash(s ^ 2u)));
    return vec2f(p >> vec2u(8u)) / 16777216.0;
}

fn random() -> f32 {
    return random2().x;
}

/// Shuffles numbers but keeps ranges of them together.
fn scramble(x: u32, s: u32) -> u32 {
    var v = reverseBits(x);
    v += s;
    v ^= v * 0x6c50b47cu;
    v ^= v * 0xb82f1e52u;
    v ^= v * 0xc7afe638u;
    v ^= v * 0x8d22f6e6u;
    return reverseBits(v);
}

fn hash(x: u32) -> u32 {
    var h = (x ^ 61u) ^ (x >> 16u);
    h *= 9u;
    h ^= h >> 4u;
    h *= 0x27d4eb2du;
    return h ^ (h >> 15u);
}

// --- Surfaces ---------------------------------------------------------------

fn texel(p: vec4u, at: vec2i) -> vec4f {
    let size = vec2i(p.yz);
    let q = ((at % size) + size) % size;
    return unpack4x8unorm(texels[p.x + u32(q.y * size.x + q.x)]);
}

fn picture(m: Material, uv: vec2f) -> vec4f {
    let p = m.picture;
    if p.y == 0u {
        return vec4f(1.0);
    }
    let at = fract(uv * m.params.z) * vec2f(p.yz) - 0.5;
    let low = vec2i(floor(at));
    let f = at - floor(at);
    let c = mix(
        mix(texel(p, low), texel(p, low + vec2i(1, 0)), f.x),
        mix(texel(p, low + vec2i(0, 1)), texel(p, low + vec2i(1, 1)), f.x),
        f.y,
    );
    let dark = c.rgb / 12.92;
    let bright = pow((c.rgb + 0.055) / 1.055, vec3f(2.4));
    return vec4f(select(bright, dark, c.rgb <= vec3f(0.04045)), c.a);
}

fn texture_at(triangle: u32, bary: vec2f) -> vec2f {
    let l = looks[triangle];
    return vec2f(l.u0, l.v0) * (1.0 - bary.x - bary.y)
        + vec2f(l.u1, l.v1) * bary.x + vec2f(l.u2, l.v2) * bary.y;
}

fn normal_at(triangle: u32, bary: vec2f) -> vec3f {
    let l = looks[triangle];
    return normalize(unpack_normal(l.n0) * (1.0 - bary.x - bary.y)
        + unpack_normal(l.n1) * bary.x + unpack_normal(l.n2) * bary.y);
}

fn unpack_normal(x: u32) -> vec3f {
    let p = unpack2x16snorm(x);
    var n = vec3f(p, 1.0 - abs(p.x) - abs(p.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// --- Rays -------------------------------------------------------------------

struct Hit {
    t: f32,
    triangle: u32,
    bary: vec2f,
}

/// Groups of nodes that a ray still has to visit. Not in the functions, as it
/// would be cleared for each ray there. As long as `STACK` in `bvh.rs`.
var<private> stack: array<vec2u, 24>;

fn inverse_of(d: vec3f) -> vec3f {
    let tiny = vec3f(1e-9);
    return 1.0 / select(d, select(-tiny, tiny, d >= vec3f(0.0)), abs(d) < tiny);
}

/// A ray on its way through the tree.
struct Walk {
    o: vec3f,
    inv: vec3f,
    // Which way the ray goes along each axis
    down: vec3<bool>,
    // Turns places of children into how soon they are visited, 7 for the first
    turn: u32,
}

/// A group of nodes is a vec2u. x is the first child of a node that is a node
/// itself. y has a bit from 24 on for each that the ray still has to visit, the
/// most urgent on top, and in its lowest 8 bits which children are nodes.
const ROOT = vec2u(0u, 0x80000000u);
const WAITING = 0xff000000u;

fn walk(o: vec3f, d: vec3f) -> Walk {
    let inv = inverse_of(d);
    let down = inv < vec3f(0.0);
    return Walk(o, inv, down, 7u - dot(vec3u(down), vec3u(1u, 2u, 4u)));
}

/// What the ray hits in a node.
struct Found {
    nodes: vec2u,
    // The first triangle, and a bit for each one to look at from there on
    triangles: vec2u,
}

/// Bits for those of four children that the ray hits.
fn hits4(w: Walk, near: vec3u, far: vec3u, meta4: u32, o: vec3f, step: vec3f, limit: f32) -> u32 {
    let ax = vec4f(unpack4xU8(near.x)) * step.x + o.x;
    let ay = vec4f(unpack4xU8(near.y)) * step.y + o.y;
    let az = vec4f(unpack4xU8(near.z)) * step.z + o.z;
    let bx = vec4f(unpack4xU8(far.x)) * step.x + o.x;
    let by = vec4f(unpack4xU8(far.y)) * step.y + o.y;
    let bz = vec4f(unpack4xU8(far.z)) * step.z + o.z;
    let enter = max(max(ax, ay), max(az, vec4f(0.0)));
    let leave = min(min(bx, by), min(bz, vec4f(limit)));
    // Only nodes have bits 3 and 4 both set.
    let is_node = ((meta4 & (meta4 << 1u)) & 0x10101010u) >> 4u;
    let places = unpack4xU8((meta4 ^ ((w.turn * 0x01010101u) & (is_node * 0xffu))) & 0x1f1f1f1fu);
    let bits = unpack4xU8((meta4 >> 5u) & 0x07070707u) << places;
    let hit = select(vec4u(0u), bits, enter <= leave * 1.000001);
    return hit.x | hit.y | hit.z | hit.w;
}

/// Looks at the children of the most urgent node of a group. The others wait.
fn visit(w: Walk, group: vec2u, top: ptr<function, i32>, limit: f32) -> Found {
    let bit = firstLeadingBit(group.y);
    let rest = group.y & ~(1u << bit);
    if (rest & WAITING) != 0u {
        stack[*top] = vec2u(group.x, rest);
        (*top)++;
    }
    let place = (bit - 24u) ^ w.turn;
    let at = group.x + countOneBits(group.y & 0xffu & ((1u << place) - 1u));
    let n = nodes[at];
    let steps = (vec3u(n.grid.w) << vec3u(23u, 15u, 7u)) & vec3u(0x7f800000u);
    // The ray in steps of the grid
    let step = bitcast<vec3f>(steps) * w.inv;
    let o = (bitcast<vec3f>(n.grid.xyz) - w.o) * w.inv;
    let min_a = vec3u(n.min_xy.x, n.min_xy.z, n.min_z_max_x.x);
    let min_b = vec3u(n.min_xy.y, n.min_xy.w, n.min_z_max_x.y);
    let max_a = vec3u(n.min_z_max_x.z, n.max_yz.x, n.max_yz.z);
    let max_b = vec3u(n.min_z_max_x.w, n.max_yz.y, n.max_yz.w);
    let hits = hits4(w, select(min_a, max_a, w.down), select(max_a, min_a, w.down), n.first.z, o, step, limit)
        | hits4(w, select(min_b, max_b, w.down), select(max_b, min_b, w.down), n.first.w, o, step, limit);
    return Found(
        vec2u(n.first.x, (hits & WAITING) | (n.grid.w >> 24u)),
        vec2u(n.first.y, hits & ~WAITING),
    );
}

/// Distance to a triangle, and where on it. Negative if it is missed; z > 0 if
/// it is seen from the front.
fn meet(i: u32, o: vec3f, d: vec3f) -> vec4f {
    let t = triangles[i];
    let p = cross(d, t.c.xyz);
    let det = dot(t.b.xyz, p);
    if abs(det) < 1e-14 {
        return vec4f(-1.0);
    }
    let s = o - t.a.xyz;
    let u = dot(s, p) / det;
    let q = cross(s, t.b.xyz);
    let v = dot(d, q) / det;
    if u < 0.0 || v < 0.0 || u + v > 1.0 {
        return vec4f(-1.0);
    }
    return vec4f(dot(t.c.xyz, q) / det, u, det, v);
}

/// Whether there is something at a point of a triangle, and not a hole.
fn present(i: u32, bary: vec2f) -> bool {
    if bitcast<u32>(triangles[i].b.w) != CUTOUT {
        return true;
    }
    let m = materials[bitcast<u32>(triangles[i].a.w)];
    return picture(m, texture_at(i, bary)).a >= 0.4;
}

/// How much light gets through a triangle where a ray meets it, 0 to 1.
fn through(i: u32, d: vec3f, m: vec4f) -> f32 {
    if bitcast<u32>(triangles[i].b.w) == CLEAR {
        // A pane has two sides, but counts once.
        if m.z <= 0.0 {
            return 1.0;
        }
        let cos_theta = abs(dot(d, normalize(cross(triangles[i].b.xyz, triangles[i].c.xyz))));
        let mat = materials[bitcast<u32>(triangles[i].a.w)];
        return (1.0 - mat.color.a) * (1.0 - fresnel(cos_theta, vec3f(0.04)).x);
    }
    return select(1.0, 0.0, present(i, m.yw));
}

/// Light that arrives if nothing is in the way.
struct Hope {
    o: vec3f,
    // How far away it comes from
    distance: f32,
    d: vec3f,
    // More than this is cut off, see `tame`
    most: f32,
    light: vec3f,
}

/// Light that `trace` still has to find the way for: at most from the sun, a
/// window and a lamp.
var<private> hopes: array<Hope, 3>;
var<private> hoped: u32;

fn hope(o: vec3f, d: vec3f, distance: f32, light: vec3f, most: f32) {
    hopes[hoped] = Hope(o, distance, d, most, light);
    hoped++;
}

/// What `trace` found: the nearest surface, and the light that arrived.
struct Traced {
    hit: Hit,
    light: vec3f,
}

/// Follows all rays that are due: to the light that was hoped for, and if
/// `go_on` is set, one to the nearest surface. They share a loop, in which each
/// pixel starts its next ray as soon as it is done with one. Pixels work in
/// groups, and would wait for the slowest at the end of each ray otherwise.
///
/// `cull` ignores surfaces seen from behind, like the other renderer does, so
/// that one can look into the model from outside.
fn trace(from_: vec3f, toward: vec3f, cull: bool, go_on: bool) -> Traced {
    var result = Traced(Hit(FAR, 0u, vec2f(0.0)), vec3f(0.0));
    var w: Walk;
    var d: vec3f;
    var limit: f32;
    // How much of the light gets through so far
    var open = 0.0;
    var for_light = false;
    var last = !go_on;
    var top = 0;
    var group = vec2u(0u);
    var left = vec2u(0u);
    loop {
        if left.y == 0u {
            if (group.y & WAITING) == 0u {
                if top > 0 {
                    top--;
                    group = stack[top];
                } else {
                    if for_light && open > 0.0 {
                        result.light += cut(hopes[hoped].light * open, hopes[hoped].most);
                    }
                    for_light = hoped > 0u;
                    if for_light {
                        hoped--;
                        d = hopes[hoped].d;
                        w = walk(hopes[hoped].o, d);
                        limit = hopes[hoped].distance;
                        open = 1.0;
                    } else if !last {
                        last = true;
                        d = toward;
                        w = walk(from_, d);
                        limit = FAR;
                    } else {
                        break;
                    }
                    group = ROOT;
                }
            }
            let found = visit(w, group, &top, limit);
            group = found.nodes;
            left = found.triangles;
        }
        while left.y != 0u {
            let i = left.x + firstTrailingBit(left.y);
            left.y &= left.y - 1u;
            let m = meet(i, w.o, d);
            if m.x > 0.0 && m.x < limit {
                if for_light {
                    open *= through(i, d, m);
                    if open <= 0.0 {
                        top = 0;
                        group.y = 0u;
                        left.y = 0u;
                    }
                } else if (!cull || m.z > 0.0) && present(i, m.yw) {
                    result.hit = Hit(m.x, i, m.yw);
                    limit = m.x;
                }
            }
        }
    }
    return result;
}

// --- Daylight ---------------------------------------------------------------

/// Light from outside, on the way to a surface. Blurred, or small bright things
/// would show as noise.
fn surroundings(d: vec3f) -> vec3f {
    let c = outside(d, view.sun.xyz, 5.0) * view.photo.x;
    // Eyes get used to a tint of everything, such as from a lawn.
    return mix(vec3f(brightness(c)), c, 0.25);
}

/// What the eye sees behind everything, except for the sunlight on the ground,
/// which is only hoped for.
fn background(o: vec3f, d: vec3f, weight: vec3f) -> vec3f {
    let show_sky = view.backdrop.w > 0.5;
    var color = view.backdrop.rgb;
    if show_sky {
        color = outside(d, view.sun.xyz, 0.0) * view.photo.x * view.sun_color.w;
    }
    color *= weight;
    if d.y >= -0.001 {
        return color;
    }
    let t = (o.y + 0.02) / -d.y;
    if t <= 0.0 {
        return color;
    }
    let strength = select(0.22, 0.5 * min(view.sun_color.r, 1.0), show_sky) * exp(-t * 0.012);
    hope(o + d * t + vec3f(0.0, SKIN, 0.0), sun_ray(), FAR, color * strength, FAR);
    return color * (1.0 - strength);
}

struct LampRay {
    d: vec3f,
    distance: f32,
    // What arrives, if nothing is in the way
    light: vec3f,
}

/// How much a lamp matters at a point, if nothing is in the way.
fn lamp_strength(i: u32, p: vec3f) -> f32 {
    let l = lamps[i];
    if l.half.w > 0.0 {
        let line = line_from(l, p);
        return line.strength.g * line.angle / (line.away * PI);
    }
    let to = l.center.xyz - p;
    let r2 = l.center.w * l.center.w;
    let d2 = dot(to, to) + 1e-6;
    return r2 * l.light.g * lamp_spread(l, to / sqrt(d2)) / max(d2, r2);
}

/// Towards a random point of a line. Equal angles are equally likely, so all of
/// them bring the same light (Kulla and Fajardo 2012).
fn line_ray(line: LampLine, radius: f32, r: vec2f, share: f32) -> LampRay {
    let turn = atan(line.low / line.away) + r.x * line.angle;
    let t = clamp(line.away * tan(turn), line.low, line.high);
    let straight = line.nearest + line.along * t + vec3f(0.0, 1e-5, 0.0);
    let far = length(straight);
    let side = (r.y * 2.0 - 1.0) * radius;
    let to = straight + cross(straight / far, line.along) * side;
    let distance = length(to);
    // What is in the line is not in the way: the ray enters through its side or
    // its end.
    let slant = max(length(line.nearest) / far, 1e-4);
    let past = select(min(line.high, 0.0) - t, t - max(line.low, 0.0), t > 0.0) + radius;
    let front = min(sqrt(radius * radius - side * side) / slant, past * far / max(abs(t), 1e-4));
    let light = line.strength * line.angle / (line.away * max(share, 1e-6));
    return LampRay(to / distance, max(distance - front, 0.0), light);
}

/// Towards a random point of a lamp.
fn lamp_ray(p: vec3f) -> LampRay {
    var total = 0.0;
    for (var i = 0u; i < view.counts.y; i++) {
        total += lamp_strength(i, p);
    }
    var left = random() * total;
    var pick = 0u;
    for (; pick < view.counts.y - 1u; pick++) {
        left -= lamp_strength(pick, p);
        if left <= 0.0 {
            break;
        }
    }
    let l = lamps[pick];
    let r = random2();
    let radius = l.center.w;
    let share = lamp_strength(pick, p) / max(total, 1e-20);
    if l.half.w > 0.0 {
        return line_ray(line_from(l, p), radius, r, share);
    }
    let turn = vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y)) * radius * sqrt(r.x);
    // From afar a ball looks like a disc. What is in the ball is not in the way.
    let straight = l.center.xyz - p + vec3f(0.0, 1e-4, 0.0);
    let to = straight + basis(normalize(straight)) * vec3f(turn, 0.0);
    let distance = length(to);
    let front = sqrt(max(radius * radius - dot(turn, turn), 0.0));
    let size = PI * radius * radius / max(dot(straight, straight), radius * radius);
    let light = l.light.rgb * lamp_spread(l, normalize(straight)) * size / max(share, 1e-6);
    return LampRay(to / distance, max(distance - front, 0.0), light);
}

/// Towards a random point of the sun.
fn sun_ray() -> vec3f {
    let r = random2();
    let disc = SUN_RADIUS * sqrt(r.x) * vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y));
    return normalize(basis(view.sun.xyz) * vec3f(disc, 1.0));
}

/// Fills in the map of where the sun shines.
@compute @workgroup_size(8, 8)
fn map_sun(@builtin(global_invocation_id) id: vec3u) {
    let at = vec2u(id.x, id.y + view.size.z);
    if any(at >= view.size.xy) {
        return;
    }
    let half_ = view.sun_map.w;
    let p = ((vec2f(at) + 0.5) / vec2f(view.size.xy) * 2.0 - 1.0) * half_;
    let o = view.sun_map.xyz + basis(view.sun.xyz) * vec3f(p, 2.0 * half_);
    let d = -view.sun.xyz;
    var travelled = 0.0;
    var light = 1.0;
    for (var i = 0; i < MAX_STEPS; i++) {
        let from_ = o + d * travelled;
        let hit = trace(from_, d, false, true).hit;
        if hit.t >= FAR {
            travelled = FAR;
            break;
        }
        let t = triangles[hit.triangle];
        travelled += hit.t;
        if bitcast<u32>(t.b.w) != CLEAR {
            break;
        }
        light *= through(hit.triangle, d, meet(hit.triangle, from_, d));
        travelled += SKIN;
    }
    sun_map[at.y * view.size.x + at.x] = vec2f(travelled, light);
}

/// How much sunlight reaches a point on something solid, 0 to 1. Only as exact
/// as the map, which is enough for light that bounces on from there.
fn mapped_sun(p: vec3f, side: vec3f) -> f32 {
    let half_ = view.sun_map.w;
    let pixel_size = 2.0 * half_ / SUN_MAP;
    let at = (p + side * pixel_size * 1.5 - view.sun_map.xyz) * basis(view.sun.xyz);
    let q = vec2i(floor((at.xy / half_ * 0.5 + 0.5) * SUN_MAP));
    if any(q < vec2i(0)) || any(q >= vec2i(i32(SUN_MAP))) {
        return 1.0;
    }
    let first = sun_map[u32(q.y) * u32(SUN_MAP) + u32(q.x)];
    return select(0.0, first.y, 2.0 * half_ - at.z <= first.x + pixel_size * 1.5);
}

/// Light that is known to arrive at a point of a triangle, except straight from
/// the sun; w is 0 if nothing is known.
fn known_light(triangle: u32, bary: vec2f) -> vec4f {
    let c = corners[triangle];
    if c.a.x < 0.0 {
        return vec4f(0.0);
    }
    let at = c.a * (1.0 - bary.x - bary.y) + c.b * bary.x + c.c * bary.y;
    let light = textureSampleLevel(atlas, outside_sampler, at, 0.0);
    return select(vec4f(0.0), vec4f(light.rgb / light.w, 1.0), light.w > 0.25);
}

/// How much a window matters at a point: about the part of the view it fills.
fn importance(i: u32, p: vec3f) -> f32 {
    let w = windows[i];
    let to = w.corner.xyz + (w.u.xyz + w.v.xyz) / 2.0 - p;
    let d2 = dot(to, to);
    let facing = max(abs(dot(w.normal.xyz, to)) / sqrt(max(d2, 1e-8)), 0.05);
    return w.normal.w * facing / (d2 + w.normal.w * 0.25);
}

/// Direction through a random point of a window.
fn toward_window(p: vec3f) -> vec3f {
    var total = 0.0;
    for (var i = 0u; i < view.counts.x; i++) {
        total += importance(i, p);
    }
    var left = random() * total;
    var pick = 0u;
    for (; pick < view.counts.x - 1u; pick++) {
        left -= importance(pick, p);
        if left <= 0.0 {
            break;
        }
    }
    let w = windows[pick];
    let r = random2();
    return normalize(w.corner.xyz + w.u.xyz * r.x + w.v.xyz * r.y - p);
}

/// How likely `toward_window` is to choose a direction, per steradian.
fn window_chance(p: vec3f, d: vec3f) -> f32 {
    var total = 0.0;
    var chance = 0.0;
    for (var i = 0u; i < view.counts.x; i++) {
        let w = windows[i];
        let weight = importance(i, p);
        total += weight;
        let facing = dot(w.normal.xyz, d);
        if abs(facing) < 1e-5 {
            continue;
        }
        let t = dot(w.normal.xyz, w.corner.xyz - p) / facing;
        let at = p + d * t - w.corner.xyz;
        let u = dot(at, w.u.xyz) / dot(w.u.xyz, w.u.xyz);
        let v = dot(at, w.v.xyz) / dot(w.v.xyz, w.v.xyz);
        if t > 0.0 && u >= 0.0 && u <= 1.0 && v >= 0.0 && v <= 1.0 {
            chance += weight * t * t / (abs(facing) * w.normal.w);
        }
    }
    return chance / max(total, 1e-8);
}

// --- Reflection (GGX and Lambert) -------------------------------------------

struct Surface {
    n: vec3f,
    base: vec3f,
    metal: f32,
    // Squared roughness
    a: f32,
}

/// Axes of a space where n points along z.
fn basis(n: vec3f) -> mat3x3f {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3f(
        vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        vec3f(b, s + n.y * n.y * a, -n.y),
        n,
    );
}

fn fresnel(cos_theta: f32, f0: vec3f) -> vec3f {
    return f0 + (1.0 - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

fn distribution(s: Surface, nh: f32) -> f32 {
    let d = nh * nh * (s.a * s.a - 1.0) + 1.0;
    return s.a * s.a / (PI * d * d);
}

/// Part of the light from l that goes to v, including the cosine.
fn reflected(s: Surface, v: vec3f, l: vec3f) -> vec3f {
    let nl = dot(s.n, l);
    let nv = max(dot(s.n, v), 1e-4);
    if nl <= 0.0 {
        return vec3f(0.0);
    }
    let h = normalize(v + l);
    let smith = 0.5 / mix(2.0 * nl * nv, nl + nv, s.a);
    let f = fresnel(max(dot(v, h), 0.0), mix(vec3f(0.04), s.base, s.metal));
    let diffuse = (1.0 - f) * (1.0 - s.metal) * s.base / PI;
    return (diffuse + f * distribution(s, max(dot(s.n, h), 0.0)) * smith) * nl;
}

/// How often to follow the mirror image instead of scattered light.
fn mirror_share(s: Surface, v: vec3f) -> f32 {
    let f0 = mix(vec3f(0.04), s.base, s.metal);
    let mirror = brightness(fresnel(max(dot(s.n, v), 0.0), f0));
    let diffuse = brightness(s.base) * (1.0 - s.metal);
    return clamp(mirror / max(mirror + diffuse, 1e-4), 0.1, 1.0);
}

fn scatter(s: Surface, v: vec3f) -> vec3f {
    let axes = basis(s.n);
    let mirror = random() < mirror_share(s, v);
    let r = random2();
    let turn = vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y));
    if !mirror {
        return axes * vec3f(turn * sqrt(r.x), sqrt(1.0 - r.x));
    }
    // Only microfacets that v can see (Dupuy and Benyoub 2023).
    let local = v * axes;
    let stretched = normalize(vec3f(local.xy * s.a, max(local.z, 1e-4)));
    let z = (1.0 - r.x) * (1.0 + stretched.z) - stretched.z;
    let cap = vec3f(turn * sqrt(clamp(1.0 - z * z, 0.0, 1.0)), z) + stretched;
    let h = normalize(vec3f(cap.xy * s.a, max(cap.z, 1e-6)));
    return reflect(-v, axes * h);
}

/// How likely `scatter` is to choose l, per steradian.
fn scatter_chance(s: Surface, v: vec3f, l: vec3f) -> f32 {
    let nl = dot(s.n, l);
    let nv = max(dot(s.n, v), 1e-4);
    let nh = max(dot(s.n, normalize(v + l)), 0.0);
    let visible = nv + sqrt(s.a * s.a + (1.0 - s.a * s.a) * nv * nv);
    let mirror = distribution(s, nh) / (2.0 * visible);
    return mix(max(nl, 0.0) / PI, mirror, mirror_share(s, v));
}

/// Weight of a way of sampling when another one could have found the same.
fn balance(mine: f32, other: f32) -> f32 {
    return mine * mine / max(mine * mine + other * other, 1e-20);
}

// --- Paths ------------------------------------------------------------------

struct Sample {
    light: vec3f,
    color: vec3f,
    selected: f32,
    normal: vec3f,
    distance: f32,
    // Starts inside something solid
    buried: bool,
    // Where the first thing behind any glass faces, and how far away it is, if
    // the path went there. All 0 for the sky.
    first: vec4f,
    has_first: bool,
}

/// Rare very bright samples would show as dots for a long time.
fn tame(c: vec3f, bounce: i32) -> vec3f {
    return cut(c, most_light(bounce));
}

fn most_light(bounce: i32) -> f32 {
    return select(4.0, 40.0, bounce == 0);
}

fn cut(c: vec3f, most: f32) -> vec3f {
    return c * min(1.0, most / max(brightness(c), 1e-6));
}

/// A way of light that is being followed, one step at a time.
struct Path {
    out: Sample,
    o: vec3f,
    d: vec3f,
    weight: vec3f,
    bounce: i32,
    steps: i32,
    // Nothing but glass so far
    direct: bool,
    // The same, or seen in the mirror image of a window.
    seen: bool,
    // Last place where light was scattered, and how likely this way was;
    // negative if windows were not sampled there.
    from_: vec3f,
    chance: f32,
    travelled: f32,
}

/// Starts to find out what arrives at a point from a direction. `likely` is how
/// likely it was to choose this direction for light scattered there, or negative
/// for an eye.
fn begin(eye: vec3f, ray: vec3f, likely: f32) -> Path {
    let out = Sample(vec3f(0.0), vec3f(1.0), 0.0, vec3f(0.0), FAR, false, vec4f(0.0), false);
    let bounce = select(0, 1, likely > 0.0);
    let direct = likely <= 0.0;
    return Path(out, eye, ray, vec3f(1.0), bounce, 0, direct, direct, eye, likely, 0.0);
}

/// Follows a path to its end.
fn follow(path: ptr<function, Path>) {
    // Paths into a surface are over before they start, but may hope for light.
    var go_on = path.steps < MAX_STEPS;
    loop {
        let traced = trace(path.o, path.d, path.direct, go_on);
        path.out.light += traced.light;
        if !go_on {
            break;
        }
        go_on = step_on(path, traced.hit);
        if !go_on && hoped == 0u {
            break;
        }
    }
}

/// Bounces off the next surface, and hopes for light there. Returns whether the
/// path goes on.
fn step_on(path: ptr<function, Path>, hit: Hit) -> bool {
    // The same decision has the same number in all samples.
    decision = u32(path.steps) * 8u + 1u;
    path.steps++;
    if hit.t >= FAR {
        if path.direct {
            path.out.has_first = true;
            path.out.light += background(path.o, path.d, path.weight);
        } else {
            var share = 1.0;
            if path.chance > 0.0 && view.counts.x > 0u {
                share = balance(path.chance, window_chance(path.from_, path.d));
            }
            path.out.light += tame(path.weight * surroundings(path.d) * share, path.bounce);
        }
        return false;
    }
    path.travelled += hit.t;
    let t = triangles[hit.triangle];
    let m = materials[bitcast<u32>(t.a.w)];
    let p = path.o + path.d * hit.t;
    let face = normalize(cross(t.b.xyz, t.c.xyz));
    let front = dot(face, path.d) < 0.0;
    let side = select(-face, face, front);
    let image = picture(m, texture_at(hit.triangle, hit.bary));
    let base = m.color.rgb * image.rgb;

    if path.direct && m.emissive.w > 0.0 {
        // Strongest at the outline.
        path.out.selected = max(path.out.selected, 0.1 + 0.9 * pow(1.0 - abs(dot(face, path.d)), 2.5));
    }
    if bitcast<u32>(t.b.w) == CLEAR {
        // Smooth panes are mirrors and tint what is behind them; rough ones,
        // such as curtains, scatter part of the light.
        let mirror = fresnel(abs(dot(face, path.d)), vec3f(0.04)).x;
        let alpha = m.color.a * image.a;
        let smooth_ = m.params.x < 0.15;
        if !front {
            path.o = p - side * SKIN;
            return path.steps < MAX_STEPS;
        }
        // Look at the faint mirror image in a window more often than it is
        // worth, or at night it would be a few bright dots.
        let often = select(mirror, max(mirror, 0.5), path.direct);
        let mirrored = random() < often;
        path.weight *= select((1.0 - mirror) / max(1.0 - often, 1e-4), mirror / often, mirrored);
        if mirrored {
            path.d = reflect(path.d, side);
            path.o = p + side * SKIN;
            path.direct = false;
            path.chance = -1.0;
            path.bounce++;
            return path.steps < MAX_STEPS;
        }
        if smooth_ {
            path.weight *= 1.0 - alpha;
        }
        if smooth_ || random() >= alpha {
            path.o = p - side * SKIN;
            return path.steps < MAX_STEPS;
        }
    }

    if path.direct && bitcast<u32>(t.b.w) != CLEAR {
        path.out.first = vec4f(side, path.travelled);
        path.out.has_first = true;
    }
    if path.steps == 1 && !front {
        path.out.buried = true;
        // It is dark in there, and a path would take long to find out.
        if path.bounce > 0 {
            return false;
        }
    }
    var n = normal_at(hit.triangle, hit.bary);
    n = select(-n, n, front);
    let v = -path.d;
    if dot(n, v) <= 0.01 {
        n = side;
    }
    let s = Surface(n, min(base, vec3f(0.95)), m.params.y, max(m.params.x * m.params.x, 0.002));
    if path.out.distance == FAR {
        path.out.color = s.base;
        path.out.normal = n;
        path.out.distance = path.travelled;
    }
    // Lamps are aimed at, so their light is counted already.
    if m.params.w == 0.0 || path.seen {
        path.out.light += path.weight * m.emissive.rgb;
    }

    let start = p + side * SKIN;
    if view.sun_color.r > 0.0 {
        let l = sun_ray();
        let part = path.weight * reflected(s, v, l) * view.sun_color.rgb;
        if dot(side, l) > 0.0 && brightness(part) > 1e-6 {
            // Indoors most of these rays only find a ceiling, so look it up
            // where nobody sees the edges of the shadows.
            if path.bounce == 0 || bitcast<u32>(t.b.w) == CLEAR {
                hope(start, l, FAR, part, most_light(path.bounce));
            } else {
                path.out.light += tame(part * mapped_sun(start, side), path.bounce);
            }
        }
    }
    // Paths end where the light is known already, as in SHaRC (Nvidia 2024), if
    // they stand for an area that is wide enough to hide the pixels of it: not
    // in corners, and not in mirrors. Mirror images in glass are too faint to
    // tell, and their chance is negative.
    if view.photo.y > 0.0 && path.bounce > 0 && front {
        let way = p - path.from_;
        let wide = KNOWN_AREA * view.photo.y;
        if dot(way, way) > wide * wide * path.chance * max(dot(side, v), 0.05) {
            let known = known_light(hit.triangle, hit.bary);
            if known.w > 0.0 {
                let all_ = mix(s.base, vec3f(1.0), 0.04 * (1.0 - s.metal));
                path.out.light += tame(path.weight * all_ * known.rgb, path.bounce);
                return false;
            }
        }
    }
    if view.counts.x > 0u {
        let l = toward_window(start);
        let likely = window_chance(start, l);
        let part = path.weight * reflected(s, v, l);
        if dot(side, l) > 0.0 && likely > 0.0 && brightness(part) > 1e-6 {
            let share = balance(likely, scatter_chance(s, v, l)) / likely;
            hope(start, l, FAR, part * surroundings(l) * share, most_light(path.bounce));
        }
    }

    if view.counts.y > 0u {
        let lamp = lamp_ray(start);
        let part = path.weight * reflected(s, v, lamp.d) * lamp.light;
        if dot(side, lamp.d) > 0.0 && brightness(part) > 1e-6 {
            hope(start, lamp.d, lamp.distance, part, most_light(path.bounce));
        }
    }

    if path.bounce >= MAX_BOUNCES {
        return false;
    }
    let l = scatter(s, v);
    path.chance = scatter_chance(s, v, l);
    if dot(side, l) <= 0.0 || dot(n, l) <= 0.0 || path.chance <= 0.0 {
        return false;
    }
    path.weight *= reflected(s, v, l) / path.chance;
    path.seen = false;
    // Dim paths end early, and the rest stands in for them.
    if path.bounce >= 2 {
        let go_on = min(max(path.weight.r, max(path.weight.g, path.weight.b)), 0.95);
        if random() >= go_on {
            return false;
        }
        path.weight /= go_on;
    }
    path.o = start;
    path.from_ = start;
    path.d = l;
    path.direct = false;
    path.bounce++;
    return path.steps < MAX_STEPS;
}

/// The first thing behind any glass, like `Sample.first`.
fn first_behind(eye: vec3f, d: vec3f) -> vec4f {
    var travelled = 0.0;
    for (var i = 0; i < MAX_STEPS; i++) {
        let hit = trace(eye + d * travelled, d, true, true).hit;
        if hit.t >= FAR {
            break;
        }
        let t = triangles[hit.triangle];
        travelled += hit.t;
        if bitcast<u32>(t.b.w) != CLEAR {
            let face = normalize(cross(t.b.xyz, t.c.xyz));
            return vec4f(select(-face, face, dot(face, d) < 0.0), travelled);
        }
        travelled += SKIN;
    }
    return vec4f(0.0);
}

/// Whether something goes on from the surface in the middle of a pixel, without
/// a gap or a sharp corner. Round things do.
fn goes_on(middle: vec4f, first: vec4f, ray: vec3f) -> bool {
    if first.w == 0.0 || all(middle == vec4f(0.0)) {
        return first.w == 0.0 && all(middle == vec4f(0.0));
    }
    let off = dot(middle.xyz, view.eye.xyz + ray * first.w) - middle.w;
    return dot(middle.xyz, first.xyz) > 0.8 && abs(off) < 0.003 * first.w + 1e-3;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let at = vec2u(id.x, id.y + view.size.z);
    if any(at >= view.size.xy) {
        return;
    }
    let i = at.y * view.size.x + at.x;
    pixel = hash(at.x ^ hash(at.y));
    sample_number = view.size.w;
    var path = look(at);
    let ray = path.d;
    // One sample at a time: pixels work in groups that wait for each other, and
    // wait least if all are at the same step of their paths.
    follow(&path);
    let s = path.out;
    // One broken sample must not blacken the pixel for good.
    let ok = all(s.light >= vec3f(0.0)) && all(s.light < vec3f(1e6));
    let new_light = select(vec3f(0.0), s.light, ok);
    let plain = brightness(new_light / max(s.color, vec3f(0.02)));
    let light = vec4f(new_light, plain * plain);
    // What is mirrored in glass belongs to what one sees through it.
    var first = s.first;
    if !s.has_first {
        first = first_behind(view.eye.xyz, ray);
    }
    if sample_number == 0u {
        shape[i] = vec4f(s.normal, min(s.distance, 1e4));
        let plane = dot(first.xyz, view.eye.xyz + ray * first.w);
        beside[i] = Beside(vec4f(first.xyz, plane), vec4f(0.0));
        light_sum[i] = light;
        color_sum[i] = vec4f(s.color, s.selected);
    } else if goes_on(beside[i].middle, first, ray) {
        light_sum[i] += light;
        color_sum[i] += vec4f(s.color, s.selected);
    } else {
        beside[i].rest += vec4f(new_light, 1.0);
        color_sum[i].w += s.selected;
    }
}

/// Starts a path from the eye through a pixel.
fn look(at: vec2u) -> Path {
    decision = 0u;
    // The first sample decides which surface the pixel shows, for the denoiser.
    let middle = select(random2(), vec2f(0.5), sample_number == 0u);
    return begin(view.eye.xyz, view_ray(vec2f(at) + middle), -1.0);
}

/// Finds out how bright the surfaces around the eye are, in every direction, so
/// that it makes no difference where the eye looks. w is 0 if there are none.
@compute @workgroup_size(8, 8)
fn meter(@builtin(global_invocation_id) id: vec3u) {
    let i = id.y * view.size.x + id.x;
    pixel = hash(id.x ^ hash(id.y));
    sample_number = 0u;
    let at = (vec2f(id.xy) + 0.5) / vec2f(view.size.xy);
    let y = 1.0 - 2.0 * at.y;
    let turn = 2.0 * PI * at.x;
    let d = vec3f(vec2f(cos(turn), sin(turn)) * sqrt(1.0 - y * y), y).xzy;
    var path = begin(view.eye.xyz, d, -1.0);
    // Like light on its way, not something to look at: known light will do, and
    // lamps do not dazzle.
    path.bounce = 1;
    path.direct = false;
    path.seen = false;
    follow(&path);
    light_sum[i] = vec4f(path.out.light, f32(path.out.distance < FAR));
}

// --- Lightmap ---------------------------------------------------------------


const NONE = 0xffffffffu;

/// A place to light.
struct Place {
    start: vec3f,
    n: vec3f,
    // Where the triangle faces, as `n` is smoothed
    side: vec3f,
}

/// Adds samples of the light that arrives at every spot, except straight from
/// the sun. The sums hold: light and its squared brightness; position and how
/// often the spot was inside something; normal and whether there is a spot.
@compute @workgroup_size(8, 8)
fn bake(@builtin(global_invocation_id) id: vec3u) {
    let at = vec2u(id.x, id.y + view.size.z);
    if any(at >= view.size.xy) {
        return;
    }
    let i = at.y * view.size.x + at.x;
    let spot = spots[i];
    let first = view.size.w == 0u;
    if spot.triangle == NONE {
        if first {
            light_sum[i] = vec4f(0.0);
            color_sum[i] = vec4f(0.0);
            shape[i] = vec4f(0.0);
        }
        return;
    }
    pixel = hash(at.x ^ hash(at.y));
    let t = triangles[spot.triangle];
    let p = t.a.xyz + t.b.xyz * spot.u + t.c.xyz * spot.v;
    let side = normalize(cross(t.b.xyz, t.c.xyz));
    var n = normal_at(spot.triangle, vec2f(spot.u, spot.v));
    if dot(n, side) <= 0.0 {
        n = side;
    }
    let place = Place(p + side * SKIN, n, side);

    var sum = vec4f(0.0);
    sample_number = view.size.w;
    var path = look_around(place);
    follow(&path);
    let light = path.out.light;
    if all(light >= vec3f(0.0)) && all(light < vec3f(1e6)) {
        let bright = brightness(light);
        sum = vec4f(light, bright * bright);
    }
    let buried = f32(path.out.buried);
    if first {
        light_sum[i] = sum;
        color_sum[i] = vec4f(p, buried);
        shape[i] = vec4f(n, 1.0);
    } else {
        light_sum[i] += sum;
        color_sum[i].w += buried;
    }
}

/// Starts a path from a place on a surface, with the light that it
/// hopes to get straight from a window and a lamp.
fn look_around(at: Place) -> Path {
    // Numbers that `step_on` does not get to.
    decision = 1000u;
    if view.counts.x > 0u {
        let l = toward_window(at.start);
        let likely = window_chance(at.start, l);
        let even = dot(at.n, l) / PI;
        if even > 0.0 && likely > 0.0 && dot(at.side, l) > 0.0 {
            let light = surroundings(l) * even * balance(likely, even) / likely;
            hope(at.start, l, FAR, light, FAR);
        }
    }
    if view.counts.y > 0u {
        let lamp = lamp_ray(at.start);
        let even = dot(at.n, lamp.d) / PI;
        if even > 0.0 && lamp.light.g > 0.0 && dot(at.side, lamp.d) > 0.0 {
            hope(at.start, lamp.d, lamp.distance, lamp.light * even, FAR);
        }
    }
    let r = random2();
    let turn = vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y));
    let l = basis(at.n) * vec3f(turn * sqrt(r.x), sqrt(1.0 - r.x));
    var path = begin(at.start, l, max(dot(at.n, l), 1e-4) / PI);
    if dot(at.side, l) <= 0.0 {
        path.steps = MAX_STEPS;
    }
    return path;
}
