//! Finds and remembers decoded models and pictures.

use crate::{Model3d, Picture, load_glb};
use std::collections::HashMap;
use std::sync::Arc;

/// Files that ship with the program.
fn builtin(name: &str) -> Option<&'static [u8]> {
    Some(match name.strip_prefix(roomio_core::catalog::BUILTIN)? {
        "sofa.glb" => include_bytes!("../assets/sofa.glb"),
        "table.glb" => include_bytes!("../assets/table.glb"),
        "floor-lamp.glb" => include_bytes!("../assets/floor-lamp.glb"),
        "ceiling-lamp.glb" => include_bytes!("../assets/ceiling-lamp.glb"),
        "pendant-lamp.glb" => include_bytes!("../assets/pendant-lamp.glb"),
        "led-strip.glb" => include_bytes!("../assets/led-strip.glb"),
        "kitchen-base.glb" => include_bytes!("../assets/kitchen-base.glb"),
        "kitchen-drawers.glb" => include_bytes!("../assets/kitchen-drawers.glb"),
        "kitchen-hob-drawers.glb" => include_bytes!("../assets/kitchen-hob-drawers.glb"),
        "kitchen-sink.glb" => include_bytes!("../assets/kitchen-sink.glb"),
        "kitchen-wall.glb" => include_bytes!("../assets/kitchen-wall.glb"),
        "kitchen-top.glb" => include_bytes!("../assets/kitchen-top.glb"),
        "kitchen-top-vent.glb" => include_bytes!("../assets/kitchen-top-vent.glb"),
        "kitchen-fridge-top.glb" => include_bytes!("../assets/kitchen-fridge-top.glb"),
        "kitchen-pantry.glb" => include_bytes!("../assets/kitchen-pantry.glb"),
        "kitchen-oven.glb" => include_bytes!("../assets/kitchen-oven.glb"),
        "kitchen-backsplash.glb" => include_bytes!("../assets/kitchen-backsplash.glb"),
        "kitchen-island.glb" => include_bytes!("../assets/kitchen-island.glb"),
        "fridge.glb" => include_bytes!("../assets/fridge.glb"),
        "induction-hob.glb" => include_bytes!("../assets/induction-hob.glb"),
        "oak.png" => include_bytes!("../assets/oak.png"),
        "tile.png" => include_bytes!("../assets/tile.png"),
        _ => return None,
    })
}

/// Decoded assets by name. Assets never change, so entries stay valid; an
/// asset that cannot be read is remembered as missing.
#[derive(Default, Clone)]
pub struct Library {
    models: HashMap<String, Option<Arc<Model3d>>>,
    flipped: HashMap<String, Option<Arc<Model3d>>>,
    pictures: HashMap<String, Option<Arc<Picture>>>,
}

impl Library {
    /// `fetch` gets the bytes of an asset stored in the project.
    pub fn model(
        &mut self,
        name: &str,
        fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<Arc<Model3d>> {
        self.models
            .entry(name.into())
            .or_insert_with(|| {
                let model = match builtin(name) {
                    Some(data) => load_glb(data),
                    None => load_glb(&fetch(name)?),
                };
                model.ok().map(Arc::new)
            })
            .clone()
    }

    /// The model with left and right swapped.
    pub fn flipped_model(
        &mut self,
        name: &str,
        fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<Arc<Model3d>> {
        if let Some(known) = self.flipped.get(name) {
            return known.clone();
        }
        let model = self.model(name, fetch).map(|m| Arc::new(m.flipped()));
        self.flipped.insert(name.into(), model.clone());
        model
    }

    pub fn picture(
        &mut self,
        name: &str,
        fetch: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<Arc<Picture>> {
        self.pictures
            .entry(name.into())
            .or_insert_with(|| {
                let picture = match builtin(name) {
                    Some(data) => Picture::decode(data),
                    None => Picture::decode(&fetch(name)?),
                };
                picture.ok().map(Arc::new)
            })
            .clone()
    }
}
