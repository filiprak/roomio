// Follows light backwards from the eye: through glass, from surface to surface,
// until it ends at the sun or sky. Each run adds one sample to every pixel.

struct Node {
    min: vec3f,
    index: u32,
    max: vec3f,
    count: u32,
    min2: vec3f,
    index2: u32,
    max2: vec3f,
    count2: u32,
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

const PI = 3.14159265;
const FAR = 1e20;
/// Distance that keeps a new ray from hitting the surface it starts on.
const SKIN = 2e-4;
const SOLID = 0u;
/// Has holes where its picture is see-through.
const CUTOUT = 1u;
const CLEAR = 2u;
const MAX_BOUNCES = 10;
/// The disc of the sun, as the tangent of half its width.
const SUN_RADIUS = 0.00465;

var<private> pixel: u32;
/// Number of the next decision along a path.
var<private> decision: u32;

/// Two numbers from 0 to 1. Over the samples of a pixel they spread more evenly
/// than chance, so noise goes away sooner (Burley 2020, scrambled Sobol).
fn random2() -> vec2f {
    let s = hash(pixel + decision * 0x9e3779b9u);
    decision++;
    let i = scramble(view.size.w, s);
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

fn inverse_of(d: vec3f) -> vec3f {
    let tiny = vec3f(1e-9);
    return 1.0 / select(d, select(-tiny, tiny, d >= vec3f(0.0)), abs(d) < tiny);
}

/// Distance to a box, or FAR if the ray misses it.
fn reach(min_: vec3f, max_: vec3f, o: vec3f, inv: vec3f, limit: f32) -> f32 {
    let a = (min_ - o) * inv;
    let b = (max_ - o) * inv;
    let near = min(a, b);
    let far = max(a, b);
    let enter = max(max(near.x, near.y), max(near.z, 0.0));
    let leave = min(min(far.x, far.y), min(far.z, limit));
    return select(FAR, enter, enter <= leave * 1.000001);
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

/// The nearest surface. `cull` ignores those seen from behind, like the other
/// renderer does, so that one can look into the model from outside.
fn nearest(o: vec3f, d: vec3f, cull: bool) -> Hit {
    var hit = Hit(FAR, 0u, vec2f(0.0));
    let inv = inverse_of(d);
    var stack: array<u32, 48>;
    var top = 0;
    var at = 0u;
    loop {
        let n = nodes[at];
        var a = reach(n.min, n.max, o, inv, hit.t);
        var b = reach(n.min2, n.max2, o, inv, hit.t);
        if a < FAR && n.count > 0u {
            for (var i = n.index; i < n.index + n.count; i++) {
                let m = meet(i, o, d);
                if m.x > 0.0 && m.x < hit.t && (!cull || m.z > 0.0) && present(i, m.yw) {
                    hit = Hit(m.x, i, m.yw);
                }
            }
            a = FAR;
        }
        if b < hit.t && n.count2 > 0u {
            for (var i = n.index2; i < n.index2 + n.count2; i++) {
                let m = meet(i, o, d);
                if m.x > 0.0 && m.x < hit.t && (!cull || m.z > 0.0) && present(i, m.yw) {
                    hit = Hit(m.x, i, m.yw);
                }
            }
        }
        if n.count2 > 0u {
            b = FAR;
        }
        if a < FAR && b < FAR {
            stack[top] = select(n.index2, n.index, b < a);
            top++;
            at = select(n.index, n.index2, b < a);
        } else if a < FAR {
            at = n.index;
        } else if b < FAR {
            at = n.index2;
        } else {
            if top == 0 {
                break;
            }
            top--;
            at = stack[top];
        }
    }
    return hit;
}

/// Whether there is something at a point of a triangle, and not a hole.
fn present(i: u32, bary: vec2f) -> bool {
    if bitcast<u32>(triangles[i].b.w) != CUTOUT {
        return true;
    }
    let m = materials[bitcast<u32>(triangles[i].a.w)];
    return picture(m, texture_at(i, bary)).a >= 0.4;
}

/// How much light gets through the leaf of a tree.
fn through(first: u32, count: u32, o: vec3f, d: vec3f, limit: f32) -> f32 {
    var light = 1.0;
    for (var i = first; i < first + count; i++) {
        let m = meet(i, o, d);
        if m.x <= 0.0 || m.x >= limit {
            continue;
        }
        let kind = bitcast<u32>(triangles[i].b.w);
        if kind == CLEAR {
            // A pane has two sides, but counts once.
            if m.z > 0.0 {
                let cos_theta = abs(dot(d, normalize(cross(triangles[i].b.xyz, triangles[i].c.xyz))));
                let mat = materials[bitcast<u32>(triangles[i].a.w)];
                light *= (1.0 - mat.color.a) * (1.0 - fresnel(cos_theta, vec3f(0.04)).x);
            }
        } else if present(i, m.yw) {
            return 0.0;
        }
    }
    return light;
}

/// How much light arrives from outside in a direction, 0 to 1.
fn open_sky(o: vec3f, d: vec3f) -> f32 {
    return open_way(o, d, FAR);
}

/// How much light gets through up to a distance, 0 to 1.
fn open_way(o: vec3f, d: vec3f, limit: f32) -> f32 {
    let inv = inverse_of(d);
    var light = 1.0;
    var stack: array<u32, 48>;
    var top = 0;
    var at = 0u;
    loop {
        let n = nodes[at];
        let a = reach(n.min, n.max, o, inv, limit) < FAR;
        let b = reach(n.min2, n.max2, o, inv, limit) < FAR;
        if a && n.count > 0u {
            light *= through(n.index, n.count, o, d, limit);
        }
        if b && n.count2 > 0u {
            light *= through(n.index2, n.count2, o, d, limit);
        }
        if light <= 0.0 {
            return 0.0;
        }
        let go_a = a && n.count == 0u;
        let go_b = b && n.count2 == 0u;
        if go_a && go_b {
            stack[top] = n.index2;
            top++;
        }
        if go_a || go_b {
            at = select(n.index2, n.index, go_a);
        } else {
            if top == 0 {
                break;
            }
            top--;
            at = stack[top];
        }
    }
    return light;
}

// --- Daylight ---------------------------------------------------------------

/// Light from outside, on the way to a surface. Blurred, or small bright things
/// would show as noise.
fn surroundings(d: vec3f) -> vec3f {
    let c = outside(d, view.sun.xyz, 5.0) * view.photo.x;
    // Eyes get used to a tint of everything, such as from a lawn.
    return mix(vec3f(brightness(c)), c, 0.25);
}

/// What the eye sees behind everything, including the shadow on the ground.
fn background(o: vec3f, d: vec3f) -> vec3f {
    let show_sky = view.backdrop.w > 0.5;
    var color = view.backdrop.rgb;
    if show_sky {
        color = outside(d, view.sun.xyz, 0.0) * view.photo.x * view.sun_color.w;
    }
    if d.y >= -0.001 {
        return color;
    }
    let t = (o.y + 0.02) / -d.y;
    var lit = 1.0;
    if t > 0.0 {
        lit = open_sky(o + d * t + vec3f(0.0, SKIN, 0.0), sun_ray());
    }
    let strength = select(0.22, 0.5 * min(view.sun_color.r, 1.0), show_sky);
    return color * (1.0 - strength * (1.0 - lit) * exp(-max(t, 0.0) * 0.012));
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
    let to = l.center.xyz - p;
    let r2 = l.center.w * l.center.w;
    let d2 = dot(to, to) + 1e-6;
    return r2 * l.light.g * lamp_spread(l, to / sqrt(d2)) / max(d2, r2);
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
    let turn = vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y)) * radius * sqrt(r.x);
    // From afar a ball looks like a disc. What is in the ball is not in the way.
    let straight = l.center.xyz - p + vec3f(0.0, 1e-4, 0.0);
    let to = straight + basis(normalize(straight)) * vec3f(turn, 0.0);
    let distance = length(to);
    let front = sqrt(max(radius * radius - dot(turn, turn), 0.0));
    let share = lamp_strength(pick, p) / max(total, 1e-20);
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
}

/// Rare very bright samples would show as dots for a long time.
fn tame(c: vec3f, bounce: i32) -> vec3f {
    let limit = select(4.0, 40.0, bounce == 0);
    return c * min(1.0, limit / max(brightness(c), 1e-6));
}

/// What arrives at a point from a direction. `likely` is how likely it was to
/// choose this direction for light scattered there, or negative for an eye.
fn follow(eye: vec3f, ray: vec3f, likely: f32) -> Sample {
    var out = Sample(vec3f(0.0), vec3f(1.0), 0.0, vec3f(0.0), FAR, false);
    var o = eye;
    var d = ray;
    var weight = vec3f(1.0);
    var bounce = select(0, 1, likely > 0.0);
    // Nothing but glass so far
    var direct = likely <= 0.0;
    // The same, or seen in the mirror image of a window.
    var seen = direct;
    // Last place where light was scattered, and how likely this way was;
    // negative if windows were not sampled there.
    var from_ = eye;
    var chance = likely;
    var travelled = 0.0;
    for (var steps = 0; steps < 32; steps++) {
        // The same decision has the same number in all samples.
        decision = u32(steps) * 8u + 1u;
        let hit = nearest(o, d, direct);
        if hit.t >= FAR {
            if direct {
                out.light += weight * background(o, d);
            } else {
                var share = 1.0;
                if chance > 0.0 && view.counts.x > 0u {
                    share = balance(chance, window_chance(from_, d));
                }
                out.light += tame(weight * surroundings(d) * share, bounce);
            }
            break;
        }
        travelled += hit.t;
        let t = triangles[hit.triangle];
        let m = materials[bitcast<u32>(t.a.w)];
        let p = o + d * hit.t;
        let face = normalize(cross(t.b.xyz, t.c.xyz));
        let front = dot(face, d) < 0.0;
        let side = select(-face, face, front);
        let image = picture(m, texture_at(hit.triangle, hit.bary));
        let base = m.color.rgb * image.rgb;

        if direct && m.emissive.w > 0.0 {
            // Strongest at the outline.
            out.selected = max(out.selected, 0.1 + 0.9 * pow(1.0 - abs(dot(face, d)), 2.5));
        }
        if bitcast<u32>(t.b.w) == CLEAR {
            // Smooth panes are mirrors and tint what is behind them; rough ones,
            // such as curtains, scatter part of the light.
            let mirror = fresnel(abs(dot(face, d)), vec3f(0.04)).x;
            let alpha = m.color.a * image.a;
            let smooth_ = m.params.x < 0.15;
            if !front {
                o = p - side * SKIN;
                continue;
            }
            // Look at the faint mirror image in a window more often than it is
            // worth, or at night it would be a few bright dots.
            let often = select(mirror, max(mirror, 0.5), direct);
            let mirrored = random() < often;
            weight *= select((1.0 - mirror) / max(1.0 - often, 1e-4), mirror / often, mirrored);
            if mirrored {
                d = reflect(d, side);
                o = p + side * SKIN;
                direct = false;
                chance = -1.0;
                bounce++;
                continue;
            }
            if smooth_ {
                weight *= 1.0 - alpha;
            }
            if smooth_ || random() >= alpha {
                o = p - side * SKIN;
                continue;
            }
        }

        out.buried |= steps == 0 && !front;
        var n = normal_at(hit.triangle, hit.bary);
        n = select(-n, n, front);
        let v = -d;
        if dot(n, v) <= 0.01 {
            n = side;
        }
        let s = Surface(n, min(base, vec3f(0.95)), m.params.y, max(m.params.x * m.params.x, 0.002));
        if out.distance == FAR {
            out.color = s.base;
            out.normal = n;
            out.distance = travelled;
        }
        // Lamps are aimed at, so their light is counted already.
        if m.params.w == 0.0 || seen {
            out.light += weight * m.emissive.rgb;
        }

        let start = p + side * SKIN;
        if view.sun_color.r > 0.0 {
            let l = sun_ray();
            let part = weight * reflected(s, v, l) * view.sun_color.rgb;
            if dot(side, l) > 0.0 && brightness(part) > 1e-6 {
                out.light += tame(part * open_sky(start, l), bounce);
            }
        }
        if view.counts.x > 0u {
            let l = toward_window(start);
            let likely = window_chance(start, l);
            let part = weight * reflected(s, v, l);
            if dot(side, l) > 0.0 && likely > 0.0 && brightness(part) > 1e-6 {
                let share = balance(likely, scatter_chance(s, v, l)) / likely;
                out.light += tame(part * surroundings(l) * open_sky(start, l) * share, bounce);
            }
        }

        if view.counts.y > 0u {
            let lamp = lamp_ray(start);
            let part = weight * reflected(s, v, lamp.d) * lamp.light;
            if dot(side, lamp.d) > 0.0 && brightness(part) > 1e-6 {
                out.light += tame(part * open_way(start, lamp.d, lamp.distance), bounce);
            }
        }

        if bounce >= MAX_BOUNCES {
            break;
        }
        let l = scatter(s, v);
        chance = scatter_chance(s, v, l);
        if dot(side, l) <= 0.0 || dot(n, l) <= 0.0 || chance <= 0.0 {
            break;
        }
        weight *= reflected(s, v, l) / chance;
        seen = false;
        // Dim paths end early, and the rest stands in for them.
        if bounce >= 2 {
            let go_on = min(max(weight.r, max(weight.g, weight.b)), 0.95);
            if random() >= go_on {
                break;
            }
            weight /= go_on;
        }
        o = start;
        from_ = start;
        d = l;
        direct = false;
        bounce++;
    }
    return out;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let at = vec2u(id.x, id.y + view.size.z);
    if any(at >= view.size.xy) {
        return;
    }
    let i = at.y * view.size.x + at.x;
    pixel = hash(at.x ^ hash(at.y));
    let first = view.size.w == 0u;
    // The first sample decides which surface the pixel shows, for the denoiser.
    let middle = select(random2(), vec2f(0.5), first);
    let s = follow(view.eye.xyz, view_ray(vec2f(at) + middle), -1.0);
    // One broken sample must not blacken the pixel for good.
    let ok = all(s.light >= vec3f(0.0)) && all(s.light < vec3f(1e6));
    let light = select(vec3f(0.0), s.light, ok);
    let plain = brightness(light / max(s.color, vec3f(0.02)));
    let light_and_square = vec4f(light, plain * plain);
    let color = vec4f(s.color, s.selected);
    if first {
        light_sum[i] = light_and_square;
        color_sum[i] = color;
        shape[i] = vec4f(s.normal, min(s.distance, 1e4));
    } else {
        light_sum[i] += light_and_square;
        color_sum[i] += color;
    }
}

// --- Lightmap ---------------------------------------------------------------

/// The point of a triangle that a pixel of the atlas is for.
struct Spot {
    triangle: u32,
    u: f32,
    v: f32,
}

@group(2) @binding(0) var<storage, read> spots: array<Spot>;

const NONE = 0xffffffffu;

/// Adds a sample of the light that arrives at every spot, except straight from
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
    let start = p + side * SKIN;

    var light = vec3f(0.0);
    // Numbers that `follow` does not get to.
    decision = 1000u;
    if view.counts.x > 0u {
        let l = toward_window(start);
        let likely = window_chance(start, l);
        let even = dot(n, l) / PI;
        if even > 0.0 && likely > 0.0 && dot(side, l) > 0.0 {
            light += surroundings(l) * open_sky(start, l) * even * balance(likely, even) / likely;
        }
    }
    if view.counts.y > 0u {
        let lamp = lamp_ray(start);
        let even = dot(n, lamp.d) / PI;
        if even > 0.0 && lamp.light.g > 0.0 && dot(side, lamp.d) > 0.0 {
            light += lamp.light * even * open_way(start, lamp.d, lamp.distance);
        }
    }
    let r = random2();
    let turn = vec2f(cos(2.0 * PI * r.y), sin(2.0 * PI * r.y));
    let l = basis(n) * vec3f(turn * sqrt(r.x), sqrt(1.0 - r.x));
    var buried = 0.0;
    if dot(side, l) > 0.0 {
        let s = follow(start, l, max(dot(n, l), 1e-4) / PI);
        light += s.light;
        buried = f32(s.buried);
    }
    let ok = all(light >= vec3f(0.0)) && all(light < vec3f(1e6));
    light = select(vec3f(0.0), light, ok);
    let bright = brightness(light);
    let new_light = vec4f(light, bright * bright);
    if first {
        light_sum[i] = new_light;
        color_sum[i] = vec4f(p, buried);
        shape[i] = vec4f(n, 1.0);
    } else {
        light_sum[i] += new_light;
        color_sum[i].w += buried;
    }
}
