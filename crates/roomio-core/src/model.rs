//! The project document. Plain data: all edits go through [`crate::Command`].

use crate::{geom::Pt, units::UnitSystem};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Identifies anything in a project. Unique across kinds and never reused.
pub type Id = u32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub units: UnitSystem,
    /// Ground floor first, each next floor stands on the previous one.
    pub floors: Vec<Floor>,
    /// Models imported into this project, next to the built-in catalog.
    #[serde(default)]
    pub models: Vec<Model>,
    /// Materials added to this project, next to the built-in catalog.
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub sun: Sun,
    #[serde(default)]
    pub lighting: Lighting,
    /// What is outside the windows.
    #[serde(default)]
    pub surroundings: Surroundings,
    #[serde(default = "default_facade")]
    pub facade: String,
    pub next_id: Id,
}

fn default_facade() -> String {
    "plaster".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Floor {
    pub id: Id,
    pub name: String,
    /// Floor to ceiling.
    pub height: f64,
    #[serde(default)]
    pub walls: Vec<Wall>,
    #[serde(default)]
    pub openings: Vec<Opening>,
    #[serde(default)]
    pub rooms: Vec<Room>,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underlay: Option<Underlay>,
}

/// A straight wall, located by its centre line. Walls that touch are joined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub id: Id,
    pub a: Pt,
    pub b: Pt,
    pub thickness: f64,
    /// Lower than the ceiling when set, for half-height walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}

impl Wall {
    pub fn len(&self) -> f64 {
        self.a.dist(self.b)
    }
    pub fn is_empty(&self) -> bool {
        self.len() < crate::geom::EPS
    }
    pub fn dir(&self) -> Pt {
        (self.b - self.a).unit()
    }
    /// The centre-line point at a distance from `a`.
    pub fn at(&self, distance: f64) -> Pt {
        self.a + self.dir() * distance
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningKind {
    Door,
    Window,
    /// A hole in the wall with nothing in it.
    Opening,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    pub id: Id,
    pub wall: Id,
    pub kind: OpeningKind,
    /// Distance of the centre from the wall's `a` end.
    pub offset: f64,
    pub width: f64,
    pub height: f64,
    /// Height of the bottom edge above the floor.
    #[serde(default)]
    pub sill: f64,
    /// Doors: hinge at the other end.
    #[serde(default)]
    pub flip_hinge: bool,
    /// Doors: swing to the other side of the wall.
    #[serde(default)]
    pub flip_side: bool,
    /// Doors: the leaf is shut. They stand open unless told otherwise.
    #[serde(default)]
    pub closed: bool,
    /// Material of the frame of a door or window, white lacquer if not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    /// Doors: material of the leaf, white lacquer if not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf: Option<String>,
    /// Doors: material of an upright strip beside the handle, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strip: Option<String>,
}

impl Opening {
    /// What doors and windows are made of unless told otherwise.
    pub const FINISH: &str = "lacquer-white";
}

/// What the user decided about a room. Its shape is derived from the walls by
/// [`crate::layout::Layout`]; `anchor` is a point inside that ties the two.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub id: Id,
    pub name: String,
    pub anchor: Pt,
    pub floor_material: String,
    pub wall_material: String,
    pub ceiling_material: String,
    /// Parts of the floor with another surface. Later ones lie on top.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<Patch>,
}

/// Part of a room's floor with a surface of its own. What reaches into the
/// walls is cut off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub id: Id,
    pub outline: Vec<Pt>,
    pub material: String,
}

/// A placed piece of furniture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    /// Key of a [`Model`] in the project or the built-in catalog.
    pub model: String,
    pub name: String,
    /// Centre of the footprint.
    pub at: Pt,
    /// Degrees, clockwise on the plan.
    #[serde(default)]
    pub rotation: f64,
    /// Left and right of the model are swapped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flipped: bool,
    /// Width, depth, height.
    pub size: [f64; 3],
    /// Height of its base above the floor. For what hangs, how far it is let
    /// down from the ceiling.
    #[serde(default)]
    pub elevation: f64,
    /// Replaces the model's own materials when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Brightness in lumens, if not that of the model. 0 is switched off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<f64>,
}

impl Item {
    /// Footprint corners on the plan.
    pub fn footprint(&self) -> [Pt; 4] {
        let (w, d) = (self.size[0] / 2.0, self.size[1] / 2.0);
        [(-w, -d), (w, -d), (w, d), (-w, d)]
            .map(|(x, y)| self.at + crate::geom::pt(x, y).rotated(self.rotation))
    }
}

/// A furniture model that can be placed any number of times.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Model {
    pub key: String,
    pub name: String,
    pub category: String,
    /// Natural width, depth, height.
    pub size: [f64; 3],
    /// Asset holding the geometry (binary glTF).
    pub asset: String,
    /// Brightness in lumens, for lamps. The light comes from the glowing parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<f64>,
    /// Hangs from the ceiling instead of standing on the floor.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hangs: bool,
}

impl Model {
    /// Lumens of an ordinary lamp.
    pub const LIGHT: f64 = 800.0;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Material {
    pub key: String,
    pub name: String,
    /// `#rrggbb`; tints the texture when there is one.
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Real width covered by one repeat of the texture.
    #[serde(default = "default_tile")]
    pub tile: f64,
    /// 0 is a mirror, 1 is chalk.
    #[serde(default = "default_roughness")]
    pub roughness: f64,
    #[serde(default)]
    pub metallic: f64,
}

fn default_tile() -> f64 {
    1000.0
}
fn default_roughness() -> f64 {
    0.8
}

impl Material {
    /// Linear-light colour for rendering.
    pub fn linear_color(&self) -> [f32; 3] {
        parse_color(&self.color)
            .unwrap_or([0.8; 3])
            .map(|c| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) })
    }
}

/// Parses `#rrggbb` into 0..1 sRGB components.
pub fn parse_color(text: &str) -> Option<[f32; 3]> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([16, 8, 0].map(|s| (v >> s & 255) as f32 / 255.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sun {
    /// Compass direction the sunlight comes from, degrees clockwise from the
    /// top of the plan.
    pub azimuth: f64,
    /// Degrees above the horizon.
    pub altitude: f64,
}

impl Default for Sun {
    fn default() -> Self {
        Self { azimuth: 215.0, altitude: 42.0 }
    }
}

impl Sun {
    /// It gets dark when the sun is lower than this.
    const LOW: f64 = 8.0;

    pub fn is_low(&self) -> bool {
        self.altitude < Self::LOW
    }

    pub fn time(&self) -> Time {
        match self.altitude {
            a if a >= Self::LOW => Time::Day,
            a if a > -6.0 => Time::Evening,
            _ => Time::Night,
        }
    }
}

/// How light is balanced and pictures are developed, like a photographer does.
/// The strengths are factors, 1 is as in nature.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lighting {
    pub lamps: Lamps,
    /// Strength of all lamps.
    pub lamplight: f64,
    /// Strength of light straight from the sun.
    pub sunlight: f64,
    /// Strength of light from the rest of the sky.
    pub skylight: f64,
    /// How bright the view from a window looks. Lights nothing.
    pub view: f64,
    /// Photographic stops brighter or darker than eyes would see it.
    pub exposure: f64,
    /// From 0 to 1: how much darker dark things get, and brighter bright ones.
    pub contrast: f64,
    /// From 0 to 1: how much bright things are held back, so that white walls
    /// keep their shades.
    pub highlights: f64,
    /// From -1, bluish, to 1, yellowish.
    pub warmth: f64,
    /// How strong colours are; 0 is black and white.
    pub saturation: f64,
}

impl Default for Lighting {
    /// Chosen by eye to suit dark and white rooms, by day and at night.
    fn default() -> Self {
        Self {
            lamps: Lamps::Auto,
            lamplight: 1.0,
            sunlight: 0.7,
            skylight: 1.0,
            view: 1.5,
            exposure: 0.2,
            contrast: 0.15,
            highlights: 0.5,
            warmth: -0.05,
            saturation: 0.9,
        }
    }
}

impl Lighting {
    /// The look this is, unless something was changed since it was chosen.
    pub fn look(&self) -> Option<Look> {
        Look::ALL.into_iter().find(|l| l.lighting() == *self)
    }
}

/// When lamps are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lamps {
    /// While the sun is low.
    #[default]
    Auto,
    On,
    Off,
}

impl Lamps {
    pub const ALL: [Self; 3] = [Self::Auto, Self::On, Self::Off];
}

/// Lightings to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// As one would see it.
    Natural,
    /// Like in a magazine: soft daylight, all lamps on, deep shadows.
    Studio,
}

impl Look {
    pub const ALL: [Self; 2] = [Self::Natural, Self::Studio];

    pub fn lighting(self) -> Lighting {
        match self {
            Self::Natural => Lighting::default(),
            // Lamps next to daylight, as a camera sees them, would be too faint or
            // drown it if either was much stronger.
            Self::Studio => Lighting {
                lamps: Lamps::On,
                lamplight: 0.12,
                sunlight: 0.2,
                skylight: 1.0,
                view: 4.0,
                exposure: -0.55,
                contrast: 0.1,
                highlights: 1.0,
                warmth: -0.1,
                saturation: 0.75,
            },
        }
    }
}

/// Times of the day to choose from, instead of setting the height of the sun.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Time {
    Day,
    Evening,
    Night,
}

impl Time {
    pub const ALL: [Self; 3] = [Self::Day, Self::Evening, Self::Night];

    /// Height of the sun in degrees.
    pub fn altitude(self) -> f64 {
        match self {
            Self::Day => Sun::default().altitude,
            Self::Evening => 3.0,
            Self::Night => -20.0,
        }
    }
}

/// What a home stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Surroundings {
    /// Nothing but ground and sky.
    #[default]
    Open,
    Garden,
    City,
    Sea,
    Hills,
}

impl Surroundings {
    pub const ALL: [Self; 5] = [Self::Open, Self::Garden, Self::City, Self::Sea, Self::Hills];
}

/// An image of an existing plan to trace over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Underlay {
    pub asset: String,
    /// Pixel dimensions of the image.
    pub pixels: [u32; 2],
    /// Plan position of the image's top left corner.
    pub at: Pt,
    pub mm_per_px: f64,
    pub opacity: f64,
}

impl Project {
    pub const DEFAULT_HEIGHT: f64 = 2600.0;
    /// Structure between one floor's ceiling and the next floor.
    pub const SLAB: f64 = 300.0;

    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            units: UnitSystem::default(),
            floors: vec![Floor::new(1, "Ground floor", Self::DEFAULT_HEIGHT)],
            models: Vec::new(),
            materials: Vec::new(),
            sun: Sun::default(),
            lighting: Lighting::default(),
            surroundings: Surroundings::default(),
            facade: default_facade(),
            next_id: 2,
        }
    }

    pub(crate) fn fresh_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn floor(&self, id: Id) -> Option<&Floor> {
        self.floors.iter().find(|f| f.id == id)
    }

    /// Height of a floor's surface above the ground floor's.
    pub fn floor_elevation(&self, id: Id) -> f64 {
        self.floors.iter().take_while(|f| f.id != id).map(|f| f.height + Self::SLAB).sum()
    }

    /// Looks a model up in the project, then in the catalog.
    pub fn model(&self, key: &str) -> Option<&Model> {
        self.models.iter().chain(crate::catalog::models()).find(|m| m.key == key)
    }

    pub fn material(&self, key: &str) -> Option<&Material> {
        self.materials.iter().chain(crate::catalog::materials()).find(|m| m.key == key)
    }

    pub fn lamps_are_on(&self) -> bool {
        match self.lighting.lamps {
            Lamps::Auto => self.sun.is_low(),
            Lamps::On => true,
            Lamps::Off => false,
        }
    }

    /// Whether an item hangs from the ceiling.
    pub fn hangs(&self, item: &Item) -> bool {
        self.model(&item.model).is_some_and(|m| m.hangs)
    }

    /// Brightness of a placed lamp in lumens; `None` if it is not a lamp.
    pub fn light(&self, item: &Item) -> Option<f64> {
        item.light.or_else(|| self.model(&item.model)?.light)
    }

    pub fn all_models(&self) -> impl Iterator<Item = &Model> {
        crate::catalog::models().iter().chain(&self.models)
    }

    pub fn all_materials(&self) -> impl Iterator<Item = &Material> {
        crate::catalog::materials().iter().chain(&self.materials)
    }

    /// Every asset the project needs, for garbage collection and export.
    pub fn assets(&self) -> Vec<&str> {
        let models = self.models.iter().map(|m| m.asset.as_str());
        let textures = self.materials.iter().filter_map(|m| m.texture.as_deref());
        let underlays = self.floors.iter().filter_map(|f| f.underlay.as_ref()).map(|u| &*u.asset);
        models.chain(textures).chain(underlays).collect()
    }

    /// What each id is, for messages and selection.
    pub fn kinds(&self) -> BTreeMap<Id, &'static str> {
        let mut out = BTreeMap::new();
        for f in &self.floors {
            out.insert(f.id, "floor");
            out.extend(f.walls.iter().map(|w| (w.id, "wall")));
            out.extend(f.rooms.iter().map(|r| (r.id, "room")));
            let patches = f.rooms.iter().flat_map(|r| &r.patches);
            out.extend(patches.map(|p| (p.id, "floor patch")));
            out.extend(f.items.iter().map(|i| (i.id, "item")));
            out.extend(f.openings.iter().map(|o| {
                let kind = match o.kind {
                    OpeningKind::Door => "door",
                    OpeningKind::Window => "window",
                    OpeningKind::Opening => "opening",
                };
                (o.id, kind)
            }));
        }
        out
    }
}

impl Floor {
    pub(crate) fn new(id: Id, name: impl Into<String>, height: f64) -> Self {
        Self {
            id,
            name: name.into(),
            height,
            walls: Vec::new(),
            openings: Vec::new(),
            rooms: Vec::new(),
            items: Vec::new(),
            underlay: None,
        }
    }
    pub fn wall(&self, id: Id) -> Option<&Wall> {
        self.walls.iter().find(|w| w.id == id)
    }
    pub fn patch(&self, id: Id) -> Option<&Patch> {
        self.rooms.iter().flat_map(|r| &r.patches).find(|p| p.id == id)
    }
    pub fn opening(&self, id: Id) -> Option<&Opening> {
        self.openings.iter().find(|o| o.id == id)
    }
    pub fn room(&self, id: Id) -> Option<&Room> {
        self.rooms.iter().find(|r| r.id == id)
    }
    pub fn item(&self, id: Id) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_come_back_from_the_sun() {
        for time in Time::ALL {
            let sun = Sun { altitude: time.altitude(), ..Sun::default() };
            assert_eq!(sun.time(), time);
            assert_eq!(sun.is_low(), time != Time::Day);
        }
    }

    #[test]
    fn lamps_can_be_on_by_day() {
        let mut project = Project::new("Test");
        assert!(!project.lamps_are_on());
        project.lighting.lamps = Lamps::On;
        assert!(project.lamps_are_on());
        project.sun.altitude = Time::Night.altitude();
        project.lighting.lamps = Lamps::Off;
        assert!(!project.lamps_are_on());
    }
}
