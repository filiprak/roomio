//! Roomio's domain layer: everything that is true about an interior project
//! regardless of how it is displayed, stored or driven.

pub mod catalog;
mod command;
pub mod geom;
pub mod layout;
mod model;
pub mod units;

pub use command::{Command, CommandError, WALL_THICKNESS};
pub use geom::{Pt, pt};
pub use layout::Layout;
pub use model::*;
pub use units::UnitSystem;
