//! Roomio's 3D engine. It knows nothing about windows: a scene and a camera go
//! in, a [`Frame`] of pixels comes out, for the app and the CLI alike.

mod camera;
mod gpu;
mod outline;
mod renderer;

pub use camera::{Camera, Orbit};
pub use gpu::{Frame, Gpu, OUTPUT_FORMAT, Target};
pub use renderer::{Options, Renderer};
