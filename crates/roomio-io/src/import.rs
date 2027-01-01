//! Turns files into library entries. The app and the CLI both go through here,
//! so a file gets the same name, size and key either way.

use crate::{Picture, Up, import_model, import_picture};
use anyhow::{Context, Result};
use roomio_core::{Material, Model, Project, Pt, Underlay};
use std::path::Path;

/// A file to store in the project, and the entry that refers to it. The
/// entry's asset name is filled in once the file is stored.
pub struct Import<T> {
    pub entry: T,
    pub data: Vec<u8>,
    pub extension: &'static str,
}

pub fn model(project: &Project, path: &Path, up: Up, scale: Option<f32>) -> Result<Import<Model>> {
    let (model, data) = import_model(path, up, scale)?;
    let name = title(path);
    let [w, h, d] = model.size.map(|v| (v as f64 * 1000.0).round().max(1.0));
    let taken = |key: &str| project.all_models().any(|m| m.key == key);
    let entry = Model {
        key: free_key(&name, taken),
        name,
        category: "Imported".into(),
        size: [w, d, h],
        asset: String::new(),
        light: model.glows().then_some(Model::LIGHT),
        hangs: false,
    };
    Ok(Import { entry, data, extension: "glb" })
}

/// A material showing a picture that covers `tile` millimetres.
pub fn texture(project: &Project, path: &Path, tile: f64) -> Result<Import<Material>> {
    let (_, data, extension) = import_picture(path)?;
    let name = title(path);
    let taken = |key: &str| project.all_materials().any(|m| m.key == key);
    let entry = Material {
        key: free_key(&name, taken),
        name,
        color: "#ffffff".into(),
        texture: None,
        tile,
        roughness: 0.7,
        metallic: 0.0,
    };
    Ok(Import { entry, data, extension })
}

/// A plan to trace over. Until it is scaled it is taken to be `width` wide.
pub fn underlay(path: &Path, at: Pt, width: f64) -> Result<Import<Underlay>> {
    let (_, data, extension) = import_picture(path)?;
    let pixels = Picture::dimensions(&data).context("the image has no size")?;
    let entry = Underlay {
        asset: String::new(),
        pixels,
        at,
        mm_per_px: width / pixels[0].max(1) as f64,
        opacity: 0.5,
    };
    Ok(Import { entry, data, extension })
}

/// "oak_table-02.glb" becomes "Oak table 02".
fn title(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let words: Vec<&str> = stem.split(['_', '-', ' ']).filter(|w| !w.is_empty()).collect();
    let text: String = words.join(" ").chars().take(80).collect();
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Imported".into(),
    }
}

pub fn free_key(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let plain: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let words: Vec<&str> = plain.split('-').filter(|w| !w.is_empty()).collect();
    let key: String = words.join("-").chars().take(48).collect();
    let key = if key.is_empty() { "imported".to_string() } else { key };
    if !taken(&key) {
        return key;
    }
    (2..).map(|i| format!("{key}-{i}")).find(|k| !taken(k)).expect("numbers do not run out")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_keys() {
        assert_eq!(title(Path::new("/x/oak_table-02.glb")), "Oak table 02");
        assert_eq!(free_key("Łóżko 160", |_| false), "ko-160");
        assert_eq!(free_key("żółć", |_| false), "imported");
        assert_eq!(free_key("Sofa", |k| k == "sofa" || k == "sofa-2"), "sofa-3");
    }

    #[test]
    fn obj_files_get_sensible_units_and_keep_their_shape() {
        let dir = tempfile::tempdir().unwrap();
        // A box 1200 × 800 × 400 (z up), as a program working in mm writes it.
        let corners = [(0, 0), (1200, 0), (1200, 800), (0, 800)];
        let mut text = String::new();
        for z in [0, 400] {
            for (x, y) in corners {
                text += &format!("v {x} {y} {z}\n");
            }
        }
        text += "f 4 3 2 1\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
        let path = dir.path().join("low_bench.obj");
        std::fs::write(&path, text).unwrap();
        let i = model(&Project::new("x"), &path, Up::Z, None).unwrap();
        assert_eq!((i.entry.key.as_str(), i.entry.name.as_str()), ("low-bench", "Low bench"));
        assert_eq!(i.entry.size, [1200.0, 800.0, 400.0]);
        // What is stored reads back the same.
        let back = crate::load_glb(&i.data).unwrap();
        assert_eq!(back.triangles(), 12);
        assert!((back.size[0] - 1.2).abs() < 1e-4, "{:?}", back.size);
    }

    #[test]
    fn bundled_models_match_the_catalog() {
        let mut library = crate::Library::default();
        for m in roomio_core::catalog::models() {
            let model = library.model(&m.asset, &|_| None).expect("it is bundled");
            let [w, h, d] = model.size.map(|v| v as f64 * 1000.0);
            for (a, b) in m.size.iter().zip([w, d, h]) {
                assert!((a - b).abs() < 2.0, "{}: {a} {b}", m.key);
            }
        }
        for m in roomio_core::catalog::materials() {
            if let Some(t) = &m.texture {
                assert!(library.picture(t, &|_| None).is_some(), "{t}");
            }
        }
    }

    #[test]
    fn broken_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.glb", "a.gltf", "a.obj", "a.fbx"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"this is not a model").unwrap();
            assert!(model(&Project::new("x"), &path, Up::Y, None).is_err(), "{name}");
        }
        let path = dir.path().join("a.png");
        std::fs::write(&path, b"nor a picture").unwrap();
        assert!(texture(&Project::new("x"), &path, 1000.0).is_err());
    }
}
