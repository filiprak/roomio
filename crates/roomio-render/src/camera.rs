//! Where the picture is taken from.

use glam::{Mat4, Vec2, Vec3};
use std::f32::consts::{FRAC_PI_2, PI};

/// Keeps the camera from flipping over at the poles.
const MAX_PITCH: f32 = FRAC_PI_2 - 0.01;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    /// Direction on the ground; 0 looks up the plan, growing clockwise.
    pub yaw: f32,
    /// Up is positive.
    pub pitch: f32,
    /// Vertical field of view.
    pub fov: f32,
}

/// Unit vector for a direction.
fn look(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos())
}

impl Camera {
    pub fn new(eye: Vec3, toward: Vec3, fov: f32) -> Self {
        let d = (toward - eye).normalize_or(Vec3::NEG_Z);
        let pitch = d.y.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH);
        Self { eye, yaw: d.x.atan2(-d.z), pitch, fov }
    }

    pub fn forward(&self) -> Vec3 {
        look(self.yaw, self.pitch)
    }

    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    /// World to clip space, with depth 1 at the near plane and 0 far away.
    pub fn matrix(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_infinite_reverse_rh(self.fov, aspect, 0.05)
            * Mat4::look_to_rh(self.eye, self.forward(), Vec3::Y)
    }

    /// Direction through a point of the picture; (0, 0) is the top left.
    pub fn ray(&self, at: Vec2, aspect: f32) -> Vec3 {
        let t = (self.fov / 2.0).tan();
        let (x, y) = ((at.x * 2.0 - 1.0) * t * aspect, (1.0 - at.y * 2.0) * t);
        let up = self.right().cross(self.forward());
        (self.forward() + self.right() * x + up * y).normalize()
    }
}

/// Circles around a point, for looking at the model from outside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Orbit {
    pub const FOV: f32 = 0.61;

    /// Looks at a ball around `center` from above, far enough away to fit a
    /// picture of this width to height ratio.
    pub fn around(center: Vec3, radius: f32, aspect: f32) -> Self {
        let half = ((Self::FOV / 2.0).tan() * aspect.clamp(0.1, 1.0)).atan();
        let distance = radius / half.sin() * 0.95;
        Self { target: center, yaw: -0.5, pitch: -0.95, distance }
    }

    pub fn camera(&self) -> Camera {
        let forward = look(self.yaw, self.pitch);
        Camera {
            eye: self.target - forward * self.distance,
            yaw: self.yaw,
            pitch: self.pitch,
            fov: Self::FOV,
        }
    }

    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw).rem_euclid(2.0 * PI);
        // Staying above the ground: there is nothing to see below.
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, 0.0);
    }

    /// Moves the target with the pointer, `by` in picture heights.
    pub fn pan(&mut self, by: Vec2) {
        let c = self.camera();
        let k = 2.0 * self.distance * (self.camera().fov / 2.0).tan();
        let up = c.right().cross(c.forward());
        self.target += (up * by.y - c.right() * by.x) * k;
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(0.5, 300.0);
    }
}

impl Camera {
    /// Wide enough for a room without bending it.
    pub const INDOOR_FOV: f32 = 60.0 * PI / 180.0;
    /// Stands in the corner of a room with the best view of it. `base` is the
    /// height of the floor and `up` that of the eyes above it, in metres.
    pub fn in_room(
        room: &roomio_core::RoomShape,
        base: f32,
        up: f32,
        scene: &roomio_io::Scene,
    ) -> Self {
        let m = |p: roomio_core::Pt, y: f32| {
            Vec3::new((p.x / 1000.0) as f32, base + y, (p.y / 1000.0) as f32)
        };
        let center = m(room.center, up * 0.72);
        // Open doors and tall furniture can block a corner.
        let view = |c: &Self| -> f32 {
            (-3..=3)
                .map(|i| {
                    let aside = Self { yaw: c.yaw + i as f32 * 0.17, pitch: 0.0, ..*c };
                    let seen = scene.pick(c.eye, aside.forward(), true);
                    seen.map_or(8.0, |(_, d)| d.min(8.0))
                })
                .sum()
        };
        room.outline
            .iter()
            .map(|p| *p + (room.center - *p).unit() * 450.0)
            .filter(|p| room.contains(*p))
            .map(|p| Self::new(m(p, up), center, Self::INDOOR_FOV))
            .max_by(|a, b| view(a).total_cmp(&view(b)))
            .unwrap_or_else(|| {
                let eye = m(room.center, up);
                Self::new(eye, eye + Vec3::NEG_Z, Self::INDOOR_FOV)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_match_the_projection() {
        let c = Camera::new(Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 0.5, -2.0), 0.8);
        for at in [Vec2::new(0.5, 0.5), Vec2::new(0.1, 0.9), Vec2::new(0.8, 0.2)] {
            let p = c.eye + c.ray(at, 1.6) * 7.0;
            let clip = c.matrix(1.6).project_point3(p);
            let back = Vec2::new(clip.x * 0.5 + 0.5, 0.5 - clip.y * 0.5);
            assert!((back - at).length() < 1e-4, "{at} {back}");
        }
    }

    #[test]
    fn orbit_looks_at_its_target() {
        let mut o = Orbit::around(Vec3::new(3.0, 1.0, 2.0), 5.0, 1.5);
        o.turn(1.0, 0.2);
        let c = o.camera();
        assert!((c.eye + c.forward() * o.distance - o.target).length() < 1e-4);
        assert!(c.eye.y > o.target.y);
    }
}
