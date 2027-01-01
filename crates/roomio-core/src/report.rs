//! A measured summary of a project, for people reading and agents checking.

use crate::{Floor, Id, Layout, Project, Pt, RoomShape, UnitSystem};
use serde::Serialize;

/// Lengths are millimetres and areas square metres, whatever the project units.
#[derive(Debug, Serialize)]
pub struct Report {
    pub name: String,
    pub units: UnitSystem,
    pub total_area_m2: f64,
    pub floors: Vec<FloorReport>,
}

#[derive(Debug, Serialize)]
pub struct FloorReport {
    pub id: Id,
    pub name: String,
    pub height: f64,
    pub area_m2: f64,
    pub rooms: Vec<RoomReport>,
    pub walls: Vec<WallReport>,
    pub openings: Vec<crate::Opening>,
    pub items: Vec<ItemReport>,
}

#[derive(Debug, Serialize)]
pub struct RoomReport {
    pub id: Id,
    pub name: String,
    pub area_m2: f64,
    pub perimeter: f64,
    /// Inside width and depth of the bounding box.
    pub size: [f64; 2],
    pub rectangular: bool,
    pub center: Pt,
    /// Corners between wall surfaces.
    pub outline: Vec<Pt>,
    pub walls: Vec<RoomWall>,
    pub floor_material: String,
    pub wall_material: String,
    pub ceiling_material: String,
    /// Parts of the floor with another surface.
    pub patches: Vec<PatchReport>,
}

#[derive(Debug, Serialize)]
pub struct PatchReport {
    #[serde(flatten)]
    pub patch: crate::Patch,
    /// What is visible of it.
    pub area_m2: f64,
}

#[derive(Debug, Serialize)]
pub struct RoomWall {
    pub id: Id,
    /// Where the wall is as seen from the middle of the room on the plan.
    pub side: &'static str,
}

#[derive(Debug, Serialize)]
pub struct WallReport {
    pub id: Id,
    pub a: Pt,
    pub b: Pt,
    pub length: f64,
    pub thickness: f64,
    pub height: f64,
}

#[derive(Debug, Serialize)]
pub struct ItemReport {
    #[serde(flatten)]
    pub item: crate::Item,
    pub room: Option<Id>,
}

fn m2(mm2: f64) -> f64 {
    (mm2 / 1e3).round() / 1e3
}

impl Report {
    pub fn of(project: &Project) -> Self {
        let floors: Vec<FloorReport> = project.floors.iter().map(FloorReport::of).collect();
        Self {
            name: project.name.clone(),
            units: project.units,
            total_area_m2: floors.iter().map(|f| f.area_m2).sum(),
            floors,
        }
    }
}

impl FloorReport {
    fn of(floor: &Floor) -> Self {
        let layout = Layout::of(floor);
        let rooms = floor.rooms.iter().filter_map(|room| {
            let shape = layout.room(room.id)?;
            let size = shape.extent();
            Some(RoomReport {
                id: room.id,
                name: room.name.clone(),
                area_m2: m2(shape.area),
                perimeter: shape.perimeter.round(),
                size: [crate::geom::tidy(size.x), crate::geom::tidy(size.y)],
                rectangular: shape.is_rectangle(),
                center: shape.center.tidy(),
                outline: shape.outline.iter().map(|p| p.tidy()).collect(),
                walls: shape
                    .walls
                    .iter()
                    .filter_map(|id| Some(RoomWall { id: *id, side: side(floor, shape, *id)? }))
                    .collect(),
                floor_material: room.floor_material.clone(),
                wall_material: room.wall_material.clone(),
                ceiling_material: room.ceiling_material.clone(),
                patches: room
                    .patches
                    .iter()
                    .zip(shape.surfaces(room).iter().skip(1))
                    .map(|(p, s)| PatchReport { patch: p.clone(), area_m2: m2(s.area()) })
                    .collect(),
            })
        });
        Self {
            id: floor.id,
            name: floor.name.clone(),
            height: floor.height,
            area_m2: m2(layout.rooms.iter().map(|r| r.area).sum()),
            rooms: rooms.collect(),
            walls: floor
                .walls
                .iter()
                .map(|w| WallReport {
                    id: w.id,
                    a: w.a,
                    b: w.b,
                    length: crate::geom::tidy(w.len()),
                    thickness: w.thickness,
                    height: w.height.unwrap_or(floor.height),
                })
                .collect(),
            openings: floor.openings.clone(),
            items: floor
                .items
                .iter()
                .map(|i| ItemReport {
                    item: i.clone(),
                    room: layout.room_at(i.at).map(|r| r.id).filter(|id| *id != 0),
                })
                .collect(),
        }
    }
}

fn side(floor: &Floor, shape: &RoomShape, wall: Id) -> Option<&'static str> {
    let w = floor.wall(wall)?;
    let normal = w.dir().perp();
    let d = normal * (w.a - shape.center).dot(normal);
    Some(match (d.x.abs() > d.y.abs(), d.x > 0.0, d.y > 0.0) {
        (true, true, _) => "right",
        (true, false, _) => "left",
        (false, _, true) => "bottom",
        (false, _, false) => "top",
    })
}
