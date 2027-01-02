//! Roomio's 3D engine. It knows nothing about windows: a scene and a camera go
//! in, a [`Frame`] of pixels comes out, for the app and the CLI alike.

mod baker;
mod bvh;
mod camera;
mod develop;
mod gpu;
mod lamp;
mod meter;
mod outline;
mod outside;
mod renderer;
mod tracer;
mod unwrap;

pub use baker::Lightmap;
pub use camera::{Camera, Orbit};
pub use gpu::{Frame, Gpu, OUTPUT_FORMAT, Target};
pub use renderer::{Look, Options, Renderer};
pub use tracer::Tracer;
