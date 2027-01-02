//! Lamps the way the shaders want them.

use bytemuck::{Pod, Zeroable};
use glam::Vec4;
use roomio_core::Id;
use roomio_io::Scene;

/// `Lamp` in `outside.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuLamp {
    center: Vec4,
    light: Vec4,
    low: Vec4,
    high: Vec4,
    half: Vec4,
}

/// `Gap` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuGap {
    center: Vec4,
    along: Vec4,
    through: Vec4,
    rooms: Vec4,
}

fn room_id(room: Option<Id>) -> f32 {
    room.map_or(-1.0, |id| id as f32)
}

/// All openings in walls, or one without a size if there are none.
pub(crate) fn gaps(scene: &Scene) -> Vec<GpuGap> {
    if scene.gaps.is_empty() {
        return vec![GpuGap { along: Vec4::NEG_W, ..GpuGap::zeroed() }];
    }
    let gap = |g: &roomio_io::Gap| GpuGap {
        center: g.center.extend(g.half.y),
        along: g.along.extend(g.half.x),
        through: g.through.extend(g.half.z),
        rooms: Vec4::new(room_id(g.rooms[0]), room_id(g.rooms[1]), 0.0, 0.0),
    };
    scene.gaps.iter().map(gap).collect()
}

/// All lamps, or a dark one if there are none, as buffers cannot be empty.
pub(crate) fn lamps(scene: &Scene) -> Vec<GpuLamp> {
    if scene.lamps.is_empty() {
        return vec![GpuLamp::zeroed()];
    }
    let lamp = |l: &roomio_io::Lamp| GpuLamp {
        center: l.center.extend(l.radius),
        light: l.light.extend(l.opening),
        low: l.bounds.0.extend(room_id(l.room)),
        high: l.bounds.1.extend(0.0),
        half: l.half.extend(l.half.length()),
    };
    scene.lamps.iter().map(lamp).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, Options, Renderer};
    use roomio_core::{Command, Project, Time};
    use roomio_io::Library;

    /// Light does not stop halfway through a wall, whichever way that runs.
    #[test]
    fn lamps_light_all_of_an_opening() {
        for end in [[0, 4000], [2500, 4000]] {
            let mut project = Project::new("Test");
            let mut run = |commands: serde_json::Value| {
                let commands: Vec<Command> = serde_json::from_value(commands).unwrap();
                project.apply(&commands).unwrap()
            };
            let corners = [[0, 0], [4000, 0], [4000, 4000], [-4000, 4000], [-4000, 0], [0, 0]];
            let mut walls: Vec<_> = corners
                .windows(2)
                .map(|c| serde_json::json!({"op": "add_wall", "a": c[0], "b": c[1]}))
                .collect();
            walls.push(serde_json::json!({"op": "add_wall", "a": [0, 0], "b": end}));
            let wall = *run(walls.into()).last().unwrap();
            run(serde_json::json!([
                {"op": "add_opening", "wall": wall, "kind": "opening"},
                {"op": "add_item", "model": "ceiling-lamp", "at": [-1500, 2000]},
                {"op": "add_item", "model": "ceiling-lamp", "at": [2800, 2000]},
                {"op": "set_sun", "altitude": Time::Night.altitude()},
            ]));
            let scene = Scene::build(&project, None, &mut Library::default(), &|_| None);
            assert_eq!(scene.lamps.len(), 2);
            let gap = scene.gaps[0];
            assert!(gap.rooms.iter().all(|r| r.is_some()), "{gap:?}");

            let mut renderer = Renderer::new().unwrap();
            let o = Options { width: 16, height: 16, roof: true, ..Default::default() };
            // A spot on the side of the opening, from -1 to 1 through the wall.
            let mut spot = |through: f32| {
                let at = gap.center + gap.through * gap.half.z * through;
                let camera = Camera::new(at, at + gap.along, 0.01);
                let frame = renderer.render(&scene, &camera, &o).unwrap();
                frame.bgra[16 * 8 * 4 + 8 * 4 + 1] as f32
            };
            let (right, middle, left) = (spot(-0.95), spot(0.0), spot(0.95));
            let (low, high) = (right.min(left), right.max(left));
            assert!(middle > low - 3.0 && middle < high + 3.0, "{right} {middle} {left}");
        }
    }

    /// A strip close to a surface lights it evenly, not in patches.
    #[test]
    fn strips_shine_evenly() {
        let mut project = Project::new("Test");
        let commands = serde_json::json!([
            {"op": "add_wall", "a": [0, 0], "b": [4000, 0]},
            {"op": "add_wall", "a": [4000, 0], "b": [4000, 4000]},
            {"op": "add_wall", "a": [4000, 4000], "b": [0, 4000]},
            {"op": "add_wall", "a": [0, 4000], "b": [0, 0]},
            {"op": "add_item", "model": "led-strip", "at": [2000, 2000],
             "size": [2400, 18, 10], "elevation": 40},
            {"op": "set_sun", "altitude": Time::Night.altitude()},
        ]);
        let commands: Vec<Command> = serde_json::from_value(commands).unwrap();
        project.apply(&commands).unwrap();
        let mut scene = Scene::build(&project, None, &mut Library::default(), &|_| None);
        assert_eq!(scene.lamps.len(), 1);
        // Dim enough to stay within what a picture can show.
        scene.lamps[0].light *= 0.1;
        // No pattern on the floor
        scene.draws.iter_mut().for_each(|d| d.surface.picture = None);
        let mut renderer = Renderer::new().unwrap();
        let o = Options { width: 16, height: 16, roof: true, ..Default::default() };
        let mut spot = |x: f32| {
            let at = glam::Vec3::new(x, 0.0, 2.05);
            let eye = at + glam::Vec3::new(0.0, 0.5, 0.5);
            let frame = renderer.render(&scene, &Camera::new(eye, at, 0.01), &o).unwrap();
            frame.bgra[16 * 8 * 4 + 8 * 4 + 1] as f32
        };
        let far = spot(0.1);
        let spots: Vec<f32> = (0..16).map(|i| spot(1.8 + i as f32 * 0.025)).collect();
        let (low, high) = spots.iter().fold((255.0f32, 0.0f32), |(l, h), s| (l.min(*s), h.max(*s)));
        assert!(high > far + 10.0 && high < 250.0, "{far} {spots:?}");
        assert!(high - low < 4.0, "{far} {spots:?}");
    }
}
