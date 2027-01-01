//! Writes binary glTF, the format furniture is kept in and scenes export to.

use crate::{Model3d, Picture, Surface};
use anyhow::Result;
use roomio_core::solid::Mesh;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// One mesh placed in the world. The matrix is column-major.
pub struct Placed<'a> {
    pub name: String,
    pub mesh: &'a Arc<Mesh>,
    pub surface: &'a Surface,
    pub matrix: [[f32; 4]; 4],
}

pub fn write_model(model: &Model3d) -> Result<Vec<u8>> {
    let placed: Vec<Placed> = model
        .parts
        .iter()
        .map(|p| Placed {
            name: p.surface.name.clone(),
            mesh: &p.mesh,
            surface: &p.surface,
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        })
        .collect();
    write(&placed)
}

#[derive(Default)]
struct Writer {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Writer {
    fn view(&mut self, data: &[u8], target: Option<u32>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut view = json!({
            "buffer": 0, "byteOffset": self.bin.len(), "byteLength": data.len(),
        });
        if let Some(t) = target {
            view["target"] = t.into();
        }
        self.bin.extend_from_slice(data);
        self.views.push(view);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, data: &[[f32; N]], bounds: bool) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34962));
        let mut accessor = json!({
            "bufferView": view, "componentType": 5126, "count": data.len(),
            "type": if N == 2 { "VEC2" } else { "VEC3" },
        });
        if bounds {
            let fold = |f: fn(f32, f32) -> f32, from: f32| -> Vec<f32> {
                (0..N).map(|i| data.iter().map(|v| v[i]).fold(from, f)).collect()
            };
            accessor["min"] = json!(fold(f32::min, f32::INFINITY));
            accessor["max"] = json!(fold(f32::max, f32::NEG_INFINITY));
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    fn indices(&mut self, data: &[u32]) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessors.push(json!({
            "bufferView": view, "componentType": 5125, "count": data.len(), "type": "SCALAR",
        }));
        self.accessors.len() - 1
    }
}

pub fn write(placed: &[Placed]) -> Result<Vec<u8>> {
    let mut w = Writer::default();
    let mut images: Vec<Value> = Vec::new();
    let mut image_of: HashMap<*const Picture, usize> = HashMap::new();
    let mut materials: Vec<Value> = Vec::new();
    let mut material_of: HashMap<String, usize> = HashMap::new();
    let mut attributes_of: HashMap<(*const Mesh, u32), Value> = HashMap::new();
    let mut meshes: Vec<Value> = Vec::new();
    let mut mesh_of: HashMap<(*const Mesh, usize), usize> = HashMap::new();
    let mut nodes: Vec<Value> = Vec::new();

    for p in placed {
        let s = p.surface;
        let image = match &s.picture {
            Some(picture) => Some(match image_of.get(&Arc::as_ptr(picture)) {
                Some(i) => *i,
                None => {
                    let view = w.view(&picture.png()?, None);
                    images.push(json!({ "bufferView": view, "mimeType": "image/png" }));
                    image_of.insert(Arc::as_ptr(picture), images.len() - 1);
                    images.len() - 1
                }
            }),
            None => None,
        };
        let [r, g, b] = s.color;
        let mut material = json!({
            "name": s.name,
            "pbrMetallicRoughness": {
                "baseColorFactor": [r, g, b, s.alpha],
                "roughnessFactor": s.roughness,
                "metallicFactor": s.metallic,
            },
        });
        if let Some(i) = image {
            material["pbrMetallicRoughness"]["baseColorTexture"] = json!({ "index": i });
        }
        if s.alpha < 1.0 {
            material["alphaMode"] = "BLEND".into();
        }
        let strength = s.emissive.iter().copied().fold(1.0, f32::max);
        if s.emissive != [0.0; 3] {
            material["emissiveFactor"] = json!(s.emissive.map(|e| e / strength));
            if strength > 1.0 {
                material["extensions"] =
                    json!({ "KHR_materials_emissive_strength": { "emissiveStrength": strength } });
            }
        }
        let material = *material_of.entry(material.to_string()).or_insert_with(|| {
            materials.push(material);
            materials.len() - 1
        });
        // glTF pictures cover one texture unit, so the tile size goes into the
        // coordinates.
        let key = Arc::as_ptr(p.mesh);
        let attributes = attributes_of
            .entry((key, s.tile.to_bits()))
            .or_insert_with(|| {
                let uvs: Vec<_> = p.mesh.uvs.iter().map(|uv| uv.map(|v| v / s.tile)).collect();
                json!({
                    "attributes": {
                        "POSITION": w.floats(&p.mesh.positions, true),
                        "NORMAL": w.floats(&p.mesh.normals, false),
                        "TEXCOORD_0": w.floats(&uvs, false),
                    },
                    "indices": w.indices(&p.mesh.indices),
                })
            })
            .clone();
        let mesh = *mesh_of.entry((key, material)).or_insert_with(|| {
            let mut primitive = attributes;
            primitive["material"] = material.into();
            meshes.push(json!({ "primitives": [primitive] }));
            meshes.len() - 1
        });
        let matrix: Vec<f32> = p.matrix.iter().flatten().copied().collect();
        nodes.push(json!({ "name": p.name, "mesh": mesh, "matrix": matrix }));
    }

    while !w.bin.len().is_multiple_of(4) {
        w.bin.push(0);
    }
    let mut doc = json!({
        "asset": { "version": "2.0", "generator": "Roomio" },
        "scene": 0,
        "scenes": [{ "nodes": (0..nodes.len()).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": w.accessors,
        "bufferViews": w.views,
        "buffers": [{ "byteLength": w.bin.len() }],
    });
    if !images.is_empty() {
        let textures: Vec<_> =
            (0..images.len()).map(|i| json!({ "source": i, "sampler": 0 })).collect();
        doc["textures"] = textures.into();
        doc["samplers"] = json!([{ "wrapS": 10497, "wrapT": 10497 }]);
        doc["images"] = images.into();
    }
    if doc["materials"].to_string().contains("KHR_materials_emissive_strength") {
        doc["extensionsUsed"] = json!(["KHR_materials_emissive_strength"]);
    }

    let mut text = doc.to_string().into_bytes();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + w.bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    for v in [2, total as u32, text.len() as u32] {
        out.extend(v.to_le_bytes());
    }
    out.extend(b"JSON");
    out.extend(text);
    out.extend((w.bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(w.bin);
    Ok(out)
}
