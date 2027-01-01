//! Lamps the way the shaders want them.

use bytemuck::{Pod, Zeroable};
use glam::Vec4;
use roomio_io::Scene;

/// `Lamp` in `outside.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuLamp {
    center: Vec4,
    light: Vec4,
    low: Vec4,
    high: Vec4,
}

/// All lamps, or a dark one if there are none, as buffers cannot be empty.
pub(crate) fn lamps(scene: &Scene) -> Vec<GpuLamp> {
    if scene.lamps.is_empty() {
        return vec![GpuLamp::zeroed()];
    }
    let lamp = |l: &roomio_io::Lamp| GpuLamp {
        center: l.center.extend(l.radius),
        light: l.light.extend(l.opening),
        low: l.room.0.extend(0.0),
        high: l.room.1.extend(0.0),
    };
    scene.lamps.iter().map(lamp).collect()
}
