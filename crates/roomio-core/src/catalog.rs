//! What every project starts with: example furniture, surfaces and colours.

use crate::model::{Material, Model};
use std::sync::LazyLock;

/// Asset names with this prefix ship with the program (see `roomio-io`).
pub const BUILTIN: &str = "builtin:";

pub fn models() -> &'static [Model] {
    static MODELS: LazyLock<Vec<Model>> = LazyLock::new(|| {
        let m = |key: &str, name: &str, category: &str, size| Model {
            key: key.into(),
            name: name.into(),
            category: category.into(),
            size,
            asset: format!("{BUILTIN}{key}.glb"),
            light: None,
            hangs: false,
        };
        vec![
            m("sofa", "Three-seat sofa", "Seating", [2100.0, 900.0, 800.0]),
            m("table", "Dining table", "Tables", [1600.0, 900.0, 750.0]),
            Model {
                light: Some(1000.0),
                ..m("floor-lamp", "Floor lamp", "Lamps", [440.0, 440.0, 1600.0])
            },
            Model {
                light: Some(1500.0),
                hangs: true,
                ..m("ceiling-lamp", "Ceiling lamp", "Lamps", [410.0, 410.0, 70.0])
            },
            Model {
                light: Some(1000.0),
                hangs: true,
                ..m("pendant-lamp", "Pendant lamp", "Lamps", [300.0, 300.0, 1000.0])
            },
        ]
    });
    &MODELS
}

pub fn materials() -> &'static [Material] {
    static MATERIALS: LazyLock<Vec<Material>> = LazyLock::new(|| {
        let m = |key: &str, name: &str, color: &str, roughness, metallic| Material {
            key: key.into(),
            name: name.into(),
            color: color.into(),
            texture: None,
            tile: 1000.0,
            roughness,
            metallic,
        };
        let textured = |key: &str, name: &str, tile, roughness| Material {
            texture: Some(format!("{BUILTIN}{key}.png")),
            tile,
            ..m(key, name, "#ffffff", roughness, 0.0)
        };
        vec![
            textured("oak", "Oak boards", 1600.0, 0.45),
            textured("tile", "Stone tiles", 1200.0, 0.3),
            m("plaster", "White plaster", "#f1f1ee", 0.92, 0.0),
            m("ceiling", "Ceiling white", "#fafaf8", 0.95, 0.0),
            m("paint-sand", "Sand paint", "#dccfb8", 0.9, 0.0),
            m("paint-sage", "Sage paint", "#a9b8a0", 0.9, 0.0),
            m("paint-slate", "Slate paint", "#56646d", 0.9, 0.0),
            m("paint-clay", "Clay paint", "#b9765c", 0.9, 0.0),
            m("concrete", "Concrete", "#a3a5a3", 0.75, 0.0),
            m("fabric-grey", "Grey fabric", "#858b8d", 1.0, 0.0),
            m("fabric-blue", "Blue fabric", "#3f5870", 1.0, 0.0),
            m("wood-dark", "Dark wood", "#4f3626", 0.5, 0.0),
            m("lacquer-white", "White lacquer", "#f4f4f2", 0.25, 0.0),
            m("steel", "Brushed steel", "#c2c5c7", 0.35, 1.0),
            m("black-metal", "Black metal", "#202224", 0.45, 0.6),
        ]
    });
    &MATERIALS
}
