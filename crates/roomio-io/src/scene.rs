//! Turns a project into a list of things to draw.

use crate::{Library, Model3d, Surface};
use glam::{Mat4, Quat, Vec3};
use roomio_core::solid::{self, Mesh, Role};
use roomio_core::{
    Floor, Id, Item, Layout, Lighting, Material, Opening, Project, Pt, Sun, Surroundings,
};
use std::f32::consts::PI;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Shell(Role),
    Item,
}

#[derive(Debug, Clone)]
pub struct Draw {
    /// What this belongs to in the project.
    pub object: Id,
    pub floor: Id,
    pub kind: Kind,
    pub name: String,
    pub mesh: Arc<Mesh>,
    pub surface: Surface,
    pub transform: Mat4,
    /// It is what one sees of one of the lamps.
    pub lamp: bool,
}

/// Parts of a model with this name are a lampshade: glowing cloth around a bulb,
/// open at the top and bottom.
pub const SHADE: &str = "shade";

/// Parts of a hanging model with these names reach up to the ceiling when it is
/// let down: the cord gets longer, and the canopy stays at the top.
pub const CORD: &str = "cord";
pub const CANOPY: &str = "canopy";

/// A ball of light, or a line of it, such as an LED strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub center: Vec3,
    /// From the center to one end of a line; zero for a ball.
    pub half: Vec3,
    pub radius: f32,
    /// Linear light that leaves each spot of it.
    pub light: Vec3,
    /// How steep up or down light has to go to leave the shade freely, as the
    /// sine of the angle; 1 if there is no shade.
    pub opening: f32,
    /// The room it is in, and a box around that.
    pub room: Option<Id>,
    pub bounds: (Vec3, Vec3),
}

/// The space that an opening cuts out of a wall, which belongs to no room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub center: Vec3,
    /// Level unit vectors along the wall and through it, to its left side.
    pub along: Vec3,
    pub through: Vec3,
    /// Half its size along the wall, up, and through the wall.
    pub half: Vec3,
    /// The rooms to the left and right of the wall.
    pub rooms: [Option<Id>; 2],
}

/// Metres, y up. The plan's x and y become x and z.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub draws: Vec<Draw>,
    pub sun: Sun,
    /// Lamps have their strength from it already.
    pub lighting: Lighting,
    pub surroundings: Surroundings,
    /// Those that are on.
    pub lamps: Vec<Lamp>,
    pub gaps: Vec<Gap>,
    /// Box around everything; zero when there is nothing.
    pub min: Vec3,
    pub max: Vec3,
}

impl Scene {
    /// Builds the scene up to and including floor `top`, or all floors.
    pub fn build(
        project: &Project,
        top: Option<Id>,
        library: &mut Library,
        fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Self {
        let mut draws = Vec::new();
        let mut lamps = Vec::new();
        let mut gaps = Vec::new();
        for floor in &project.floors {
            let base = Vec3::Y * (project.floor_elevation(floor.id) / 1000.0) as f32;
            let layout = Layout::of(floor);
            for part in solid::floor_parts(project, floor, &layout) {
                let mut surface = surface(project.material(&part.material), library, fetch);
                if part.role == Role::Glass {
                    surface = Surface {
                        name: "glass".into(),
                        color: [0.9, 0.95, 0.95],
                        alpha: 0.12,
                        roughness: 0.02,
                        ..Default::default()
                    };
                }
                draws.push(Draw {
                    object: part.object,
                    floor: floor.id,
                    kind: Kind::Shell(part.role),
                    name: format!("{:?} {}", part.role, part.object).to_lowercase(),
                    mesh: Arc::new(part.mesh),
                    surface,
                    transform: Mat4::from_translation(base),
                    lamp: false,
                });
            }
            gaps.extend(floor.openings.iter().filter_map(|o| gap(floor, &layout, o, base)));
            let rooms: Vec<(Id, Vec3, Vec3)> = layout
                .rooms
                .iter()
                .map(|room| {
                    let corners =
                        room.outline.iter().map(|p| Vec3::new(p.x as f32, 0.0, p.y as f32) / 1e3);
                    let (low, high) = corners
                        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(l, h), p| {
                            (l.min(p), h.max(p))
                        });
                    let top = Vec3::Y * (floor.height / 1000.0) as f32;
                    let edge = Vec3::splat(0.03); // the surfaces of the room as well
                    (room.id, base + low - edge, base + high + top + edge)
                })
                .collect();
            for item in &floor.items {
                let asset = project.model(&item.model).map(|m| m.asset.clone());
                let model = asset.and_then(|a| match item.flipped {
                    true => library.flipped_model(&a, fetch),
                    false => library.model(&a, fetch),
                });
                let replaced = item
                    .material
                    .as_ref()
                    .map(|key| surface(project.material(key), library, fetch));
                let first = draws.len();
                let (height, drop) = match project.hangs(item) {
                    true => (floor.height - item.elevation - item.size[2], item.elevation),
                    false => (item.elevation, 0.0),
                };
                let base = base + Vec3::Y * (height.max(0.0) / 1000.0) as f32;
                let drop = (drop / 1000.0) as f32;
                item_draws(item, floor.id, base, drop, model.as_deref(), replaced, &mut draws);
                if let Some(lumens) = project.light(item) {
                    let on = if project.lamps_are_on() { project.lighting.lamplight } else { 0.0 };
                    lamps.extend(lamp(&mut draws[first..], lumens * on, &rooms));
                }
            }
            if Some(floor.id) == top {
                break;
            }
        }
        let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for d in draws.iter().filter(|d| d.kind != Kind::Shell(Role::Ceiling)) {
            for p in &d.mesh.positions {
                let p = d.transform.transform_point3((*p).into());
                (min, max) = (min.min(p), max.max(p));
            }
        }
        if draws.is_empty() {
            (min, max) = (Vec3::ZERO, Vec3::ZERO);
        }
        Self {
            draws,
            sun: project.sun,
            lighting: project.lighting,
            surroundings: project.surroundings,
            lamps,
            gaps,
            min,
            max,
        }
    }

    /// One model by itself, for its picture in the library.
    pub fn of_model(model: &Model3d) -> Self {
        let [w, h, d] = model.size;
        let draws = model.parts.iter().map(|p| Draw {
            object: 0,
            floor: 0,
            kind: Kind::Item,
            name: String::new(),
            mesh: p.mesh.clone(),
            surface: p.surface.clone(),
            transform: Mat4::IDENTITY,
            lamp: false,
        });
        Self {
            draws: draws.collect(),
            sun: Sun::default(),
            lighting: Lighting::default(),
            surroundings: Surroundings::default(),
            lamps: Vec::new(),
            gaps: Vec::new(),
            min: Vec3::new(-w / 2.0, 0.0, -d / 2.0),
            max: Vec3::new(w / 2.0, h, d / 2.0),
        }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) / 2.0
    }

    /// Radius of a ball around everything, at least a metre.
    pub fn radius(&self) -> f32 {
        self.radius_exact().max(1.0)
    }

    pub fn radius_exact(&self) -> f32 {
        ((self.max - self.min).length() / 2.0).max(0.01)
    }

    /// Unit vector pointing at the sun.
    pub fn sun_direction(&self) -> Vec3 {
        let (azimuth, altitude) =
            (self.sun.azimuth.to_radians() as f32, self.sun.altitude.to_radians() as f32);
        Vec3::new(azimuth.sin() * altitude.cos(), altitude.sin(), -azimuth.cos() * altitude.cos())
    }

    /// The nearest object a ray hits, with the distance. Surfaces seen from
    /// behind do not count, which is what makes dollhouse views clickable.
    /// Ceilings only count with a `roof`.
    pub fn pick(&self, origin: Vec3, direction: Vec3, roof: bool) -> Option<(Id, f32)> {
        let mut best: Option<(Id, f32)> = None;
        for d in &self.draws {
            if d.kind == Kind::Shell(Role::Ceiling) && !roof {
                continue;
            }
            let back = d.transform.inverse();
            let (o, v) = (back.transform_point3(origin), back.transform_vector3(direction));
            for t in d.mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| Vec3::from(d.mesh.positions[i as usize]));
                if let Some(t) = hit(o, v, a, b, c)
                    && best.is_none_or(|(_, s)| t < s)
                {
                    best = Some((d.object, t));
                }
            }
        }
        best
    }

    pub fn write_glb(&self) -> anyhow::Result<Vec<u8>> {
        let placed: Vec<_> = self
            .draws
            .iter()
            .map(|d| crate::glb::Placed {
                name: d.name.clone(),
                mesh: &d.mesh,
                surface: &d.surface,
                matrix: d.transform.to_cols_array_2d(),
            })
            .collect();
        crate::glb::write(&placed)
    }
}

/// Makes a lamp of the `lumens` given by the parts of a model that glow, or by
/// all of it. They glow just as much as its light. A long and thin one, like an
/// LED strip, becomes a line.
fn lamp(draws: &mut [Draw], lumens: f64, rooms: &[(Id, Vec3, Vec3)]) -> Option<Lamp> {
    let any = draws.iter().any(|d| d.surface.emissive != [0.0; 3]);
    // Measured along the sides of the model, however it is turned.
    let turn = draws.first()?.transform;
    let axes = [turn.x_axis, turn.y_axis, turn.z_axis].map(|a| a.truncate().normalize_or_zero());
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let mut color = Vec3::ZERO;
    let mut shaded = false;
    for d in draws.iter_mut().filter(|d| !any || d.surface.emissive != [0.0; 3]) {
        for p in &d.mesh.positions {
            let p = d.transform.transform_point3((*p).into());
            let p = Vec3::from(axes.map(|a| a.dot(p)));
            (low, high) = (low.min(p), high.max(p));
        }
        color = color.max(d.surface.emissive.into());
        shaded |= d.surface.name == SHADE;
        d.lamp = any;
    }
    let size = high - low;
    if lumens <= 0.0 || !size.is_finite() {
        draws.iter_mut().for_each(|d| d.surface.emissive = [0.0; 3]);
        return None;
    }
    let color = if any { color / color.max_element() } else { Vec3::new(1.0, 0.89, 0.76) };
    // A ball around the shade shines instead of a bulb in it: light that has to
    // find its way out of a shade would be noisy.
    let long = size.max_element();
    let along = size.to_array().iter().position(|s| *s == long)?;
    let mut across = size;
    across[along] = 0.0;
    let thin = !shaded && long > 4.0 * across.max_element();
    let (half, radius) = if thin {
        (axes[along] * long / 2.0, (across.length() / 2.0).clamp(0.004, 1.0))
    } else {
        (Vec3::ZERO, (size.length() / 2.0).clamp(0.02, 1.0))
    };
    // What one sees of it from the side.
    let area = PI * radius * radius + 4.0 * radius * half.length();
    let light = color * lumens as f32 / 100.0 / area;
    for d in draws.iter_mut().filter(|d| d.lamp) {
        // Most light leaves through the openings, so the shade is not as bright.
        // Cloth lets warm colours through best.
        let cloth = Vec3::new(0.035, 0.022, 0.011);
        d.surface.emissive = (light * if shaded { cloth } else { Vec3::ONE }).into();
    }
    let middle = (low + high) / 2.0;
    let center = axes[0] * middle.x + axes[1] * middle.y + axes[2] * middle.z;
    let opening = if shaded { size.y / size.y.hypot(size.x.max(size.z)) } else { 1.0 };
    let inside =
        |(_, low, high): &&(Id, Vec3, Vec3)| center.cmpge(*low).all() && center.cmple(*high).all();
    let all = (Vec3::splat(f32::MIN), Vec3::splat(f32::MAX));
    let (room, bounds) = match rooms.iter().find(inside) {
        Some(&(id, low, high)) => (Some(id), (low, high)),
        None => (None, all),
    };
    Some(Lamp { center, half, radius, light, opening, room, bounds })
}

fn gap(floor: &Floor, layout: &Layout, o: &Opening, base: Vec3) -> Option<Gap> {
    let wall = floor.wall(o.wall)?;
    let piece = layout
        .pieces
        .iter()
        .find(|p| p.wall == wall.id && p.from <= o.offset && o.offset <= p.to)?;
    let level = |p: Pt| Vec3::new(p.x as f32, 0.0, p.y as f32);
    let middle = Vec3::Y * (o.sill + o.height / 2.0) as f32;
    Some(Gap {
        center: base + (level(wall.at(o.offset)) + middle) / 1e3,
        along: level(wall.dir()),
        through: level(wall.dir().perp()),
        half: Vec3::new(o.width as f32, o.height as f32, wall.thickness as f32) / 2e3,
        rooms: [piece.left.room, piece.right.room],
    })
}

/// Distance along a ray to the front of a triangle (Möller and Trumbore).
fn hit(o: Vec3, v: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e, f) = (b - a, c - a);
    let p = v.cross(f);
    let det = e.dot(p);
    if det < 1e-9 {
        return None;
    }
    let s = o - a;
    let u = s.dot(p) / det;
    let q = s.cross(e);
    let w = v.dot(q) / det;
    let t = f.dot(q) / det;
    (u >= 0.0 && w >= 0.0 && u + w <= 1.0 && t > 1e-4).then_some(t)
}

fn surface(
    material: Option<&Material>,
    library: &mut Library,
    fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Surface {
    let Some(m) = material else { return Surface::default() };
    Surface {
        name: m.name.clone(),
        color: m.linear_color(),
        roughness: m.roughness as f32,
        metallic: m.metallic as f32,
        picture: m.texture.as_ref().and_then(|t| library.picture(t, fetch)),
        tile: (m.tile / 1000.0) as f32,
        ..Default::default()
    }
}

fn item_draws(
    item: &Item,
    floor: Id,
    base: Vec3,
    drop: f32,
    model: Option<&Model3d>,
    replaced: Option<Surface>,
    draws: &mut Vec<Draw>,
) {
    let m = |v: f64| (v / 1000.0) as f32;
    let [w, d, h] = item.size.map(m);
    let place = Mat4::from_rotation_translation(
        Quat::from_rotation_y(-(item.rotation as f32).to_radians()),
        base + Vec3::new(m(item.at.x), 0.0, m(item.at.y)),
    );
    let mut push = |mesh, surface, transform| {
        draws.push(Draw {
            object: item.id,
            floor,
            kind: Kind::Item,
            name: item.name.clone(),
            mesh,
            surface,
            transform,
            lamp: false,
        })
    };
    let Some(model) = model else {
        // The file is gone or broken: show the space it takes.
        let block = Mesh::block([item.size[0], item.size[2], item.size[1]]);
        push(Arc::new(block), replaced.unwrap_or_default(), place);
        return;
    };
    let [mw, mh, md] = model.size.map(|v| v.max(1e-4));
    let fit = place * Mat4::from_scale(Vec3::new(w / mw, h / mh, d / md));
    for part in &model.parts {
        // See-through parts stay as they are when an item is recoloured.
        let surface = match &replaced {
            Some(s) if part.surface.alpha >= 1.0 => {
                let own = &part.surface;
                let name = if own.name == SHADE { &own.name } else { &s.name };
                Surface { emissive: own.emissive, name: name.clone(), ..s.clone() }
            }
            _ => part.surface.clone(),
        };
        // How much higher than usual the ceiling is, in the size of the model.
        let extra = drop * mh / h;
        let reach = match part.surface.name.as_str() {
            CANOPY => Mat4::from_translation(Vec3::Y * extra),
            CORD => {
                let heights = || part.mesh.positions.iter().map(|p| p[1]);
                let low = heights().fold(f32::INFINITY, f32::min);
                let long = (heights().fold(low, f32::max) - low).max(1e-4);
                Mat4::from_translation(Vec3::Y * low)
                    * Mat4::from_scale(Vec3::new(1.0, 1.0 + extra / long, 1.0))
                    * Mat4::from_translation(Vec3::Y * -low)
            }
            _ => Mat4::IDENTITY,
        };
        push(part.mesh.clone(), surface, fit * reach);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomio_core::{Command, Time};

    #[test]
    fn long_lamps_shine_along_their_length() {
        for turn in [0.0f32, 30.0, 90.0] {
            let mut project = Project::new("x");
            let strip = serde_json::json!([
                {"op": "set_sun", "altitude": -10.0},
                {"op": "add_item", "model": "led-strip", "at": [0, 0], "rotation": turn},
            ]);
            let commands: Vec<Command> = serde_json::from_value(strip).unwrap();
            project.apply(&commands).unwrap();
            let lamps = Scene::build(&project, None, &mut Library::default(), &|_| None).lamps;
            let [l] = lamps[..] else { panic!("{lamps:?}") };
            let (sin, cos) = turn.to_radians().sin_cos();
            assert!((l.half.dot(Vec3::new(cos, 0.0, sin)).abs() - 0.3).abs() < 1e-3, "{l:?}");
            assert!(l.radius < 0.02 && l.center.x.abs() < 1e-3);
            let area = PI * l.radius * l.radius + 4.0 * l.radius * l.half.length();
            let lumens = l.light.z * area * 100.0;
            assert!((lumens - 150.0).abs() < 1.0, "{lumens}");
        }
    }

    #[test]
    fn flipped_furniture_is_a_mirror_image() {
        let mut project = Project::new("x");
        let add = serde_json::json!([
            {"op": "add_item", "model": "induction-hob", "at": [0, 0]},
            {"op": "add_item", "model": "kitchen-oven", "at": [0, 0]},
            {"op": "add_item", "model": "induction-hob", "at": [0, 0], "flipped": true},
            {"op": "add_item", "model": "kitchen-oven", "at": [0, 0], "flipped": true},
        ]);
        project.apply(&serde_json::from_value::<Vec<Command>>(add).unwrap()).unwrap();
        let scene = Scene::build(&project, None, &mut Library::default(), &|_| None);
        let (usual, flipped) = scene.draws.split_at(scene.draws.len() / 2);
        for (a, b) in usual.iter().zip(flipped) {
            assert!(b.transform.determinant() > 0.0, "no renderer has to care");
            for (p, q) in a.mesh.positions.iter().zip(&b.mesh.positions) {
                assert_eq!([-p[0], p[1], p[2]], *q);
            }
            for t in b.mesh.indices.as_chunks::<3>().0 {
                let [p, q, r] = t.map(|i| Vec3::from(b.mesh.positions[i as usize]));
                let n: Vec3 = t.iter().map(|i| Vec3::from(b.mesh.normals[*i as usize])).sum();
                assert!((q - p).cross(r - p).dot(n) > -1e-9, "the outside stays outside");
            }
        }
    }

    /// Lowest and highest point of the only item.
    fn heights(project: &Project) -> (f32, f32) {
        let scene = Scene::build(project, None, &mut Library::default(), &|_| None);
        let items = scene.draws.iter().filter(|d| d.kind == Kind::Item);
        items
            .flat_map(|d| {
                d.mesh.positions.iter().map(|p| d.transform.transform_point3((*p).into()))
            })
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)))
    }

    #[test]
    fn lamps_hang_from_the_ceiling() {
        let mut project = Project::new("Test");
        let mut run = |commands: serde_json::Value| {
            let commands: Vec<Command> = serde_json::from_value(commands).unwrap();
            project.apply(&commands).unwrap();
            heights(&project)
        };
        let close = |(a, b): (f32, f32), (c, d): (f32, f32)| {
            assert!((a - c).abs() < 2e-3 && (b - d).abs() < 2e-3, "{a} {b}, not {c} {d}");
        };
        let lamp = serde_json::json!([{"op": "add_item", "model": "pendant-lamp", "at": [0, 0]}]);
        close(run(lamp), (1.6, 2.6));
        // Let down, the cord still reaches the ceiling.
        close(
            run(serde_json::json!([{"op": "update_item", "id": 2, "elevation": 300}])),
            (1.3, 2.6),
        );
        // It moves together with the ceiling.
        close(
            run(serde_json::json!([{"op": "update_floor", "id": 1, "height": 3000}])),
            (1.7, 3.0),
        );
        let night = Some(Time::Night.altitude());
        project.apply(&[Command::SetSun { azimuth: None, altitude: night }]).unwrap();
        let scene = Scene::build(&project, None, &mut Library::default(), &|_| None);
        assert!((scene.lamps[0].center.y - 1.85).abs() < 0.01, "the globe shines");
    }
}
