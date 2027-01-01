//! Turns a project into a list of things to draw.

use crate::{Library, Model3d, Surface};
use glam::{Mat4, Quat, Vec3};
use roomio_core::solid::{self, Mesh, Role};
use roomio_core::{Id, Item, Layout, Material, Project, Sun, Surroundings};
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
}

/// A round ceiling lamp that shines down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub center: Vec3,
    pub radius: f32,
    /// Linear light that leaves each spot of it.
    pub light: Vec3,
}

/// Metres, y up. The plan's x and y become x and z.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub draws: Vec<Draw>,
    pub sun: Sun,
    pub surroundings: Surroundings,
    /// Those that are on.
    pub lamps: Vec<Lamp>,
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
                });
            }
            for room in layout.rooms.iter().filter(|_| project.sun.lamps_are_on()) {
                let ceiling = base + Vec3::Y * (floor.height / 1000.0) as f32;
                let at = Vec3::new(room.center.x as f32, 0.0, room.center.y as f32) / 1000.0;
                let (lamp, draw) = ceiling_lamp(ceiling + at, room.area, room.id, floor.id);
                lamps.push(lamp);
                draws.push(draw);
            }
            for item in &floor.items {
                let asset = project.model(&item.model).map(|m| m.asset.clone());
                let model = asset.and_then(|a| library.model(&a, fetch));
                let replaced = item
                    .material
                    .as_ref()
                    .map(|key| surface(project.material(key), library, fetch));
                item_draws(item, floor.id, base, model.as_deref(), replaced, &mut draws);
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
        Self { draws, sun: project.sun, surroundings: project.surroundings, lamps, min, max }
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
        });
        Self {
            draws: draws.collect(),
            sun: Sun::default(),
            surroundings: Surroundings::default(),
            lamps: Vec::new(),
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

/// A flat lamp under a point of the ceiling, strong enough for a room of an area
/// in square millimetres. Belongs to the ceiling, so it hides together with it.
fn ceiling_lamp(at: Vec3, area: f64, room: Id, floor: Id) -> (Lamp, Draw) {
    const RADIUS: f32 = 0.18;
    const HEIGHT: f32 = 0.05;
    const SIDES: u32 = 32;
    let power = (area as f32 / 1e6 * 0.75).clamp(4.0, 30.0);
    let light = Vec3::new(1.0, 0.89, 0.76) * power / (PI * RADIUS * RADIUS);
    let mut mesh = Mesh::default();
    let mut corner = |x: f32, y: f32, z: f32, normal: [f32; 3]| {
        mesh.positions.push([x, y, z]);
        mesh.normals.push(normal);
        mesh.uvs.push([x, z]);
    };
    corner(0.0, -HEIGHT, 0.0, [0.0, -1.0, 0.0]);
    for i in 0..=SIDES {
        let (s, c) = (i as f32 / SIDES as f32 * 2.0 * PI).sin_cos();
        let (x, z) = (c * RADIUS, s * RADIUS);
        corner(x, -HEIGHT, z, [0.0, -1.0, 0.0]);
        corner(x, -HEIGHT, z, [c, 0.0, s]);
        corner(x, 0.0, z, [c, 0.0, s]);
    }
    for i in 0..SIDES {
        let (a, b) = (1 + i * 3, 4 + i * 3);
        mesh.indices.extend([0, a, b, a + 1, a + 2, b + 2, a + 1, b + 2, b + 1]);
    }
    let surface = Surface {
        name: "lamp".into(),
        color: [0.9; 3],
        emissive: light.into(),
        ..Default::default()
    };
    let draw = Draw {
        object: room,
        floor,
        kind: Kind::Shell(Role::Ceiling),
        name: format!("lamp {room}"),
        mesh: Arc::new(mesh),
        surface,
        transform: Mat4::from_translation(at),
    };
    // A little lower than the mesh, or that would be in the way.
    (Lamp { center: at - Vec3::Y * (HEIGHT + 0.002), radius: RADIUS, light }, draw)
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
    model: Option<&Model3d>,
    replaced: Option<Surface>,
    draws: &mut Vec<Draw>,
) {
    let m = |v: f64| (v / 1000.0) as f32;
    let [w, d, h] = item.size.map(m);
    let place = Mat4::from_rotation_translation(
        Quat::from_rotation_y(-(item.rotation as f32).to_radians()),
        base + Vec3::new(m(item.at.x), m(item.elevation), m(item.at.y)),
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
            Some(s) if part.surface.alpha >= 1.0 => s.clone(),
            _ => part.surface.clone(),
        };
        push(part.mesh.clone(), surface, fit);
    }
}
