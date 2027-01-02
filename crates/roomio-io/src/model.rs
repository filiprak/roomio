//! Reading furniture models and pictures.

use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec3};
use roomio_core::solid::Mesh;
use std::path::Path;
use std::sync::Arc;

/// Largest texture kept in memory and on the GPU.
const MAX_PICTURE: u32 = 2048;

/// An sRGB image, 8 bits per channel with alpha.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    pub fn decode(data: &[u8]) -> Result<Self> {
        let image = image::load_from_memory(data).context("this is not a PNG or JPEG image")?;
        Ok(Self::shrink(image))
    }

    /// A small square version for showing in the interface.
    pub fn thumbnail(&self, size: u32) -> Self {
        let image = image::RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .expect("pictures have all their pixels");
        let small = image::DynamicImage::from(image).resize_to_fill(
            size,
            size,
            image::imageops::FilterType::Triangle,
        );
        Self { width: size, height: size, rgba: small.into_rgba8().into_raw() }
    }

    /// Width and height as stored, before any shrinking.
    pub fn dimensions(data: &[u8]) -> Result<[u32; 2]> {
        let reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
        let (w, h) = reader.into_dimensions()?;
        Ok([w, h])
    }

    fn shrink(image: image::DynamicImage) -> Self {
        let image = if image.width().max(image.height()) > MAX_PICTURE {
            image.resize(MAX_PICTURE, MAX_PICTURE, image::imageops::FilterType::Triangle)
        } else {
            image
        };
        let rgba = image.into_rgba8();
        Self { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
    }

    pub fn png(&self) -> Result<Vec<u8>> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut out,
            &self.rgba,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )?;
        Ok(out.into_inner())
    }
}

/// How a surface looks. Colours are linear light.
#[derive(Debug, Clone)]
pub struct Surface {
    pub name: String,
    pub color: [f32; 3],
    pub alpha: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: [f32; 3],
    pub picture: Option<Arc<Picture>>,
    /// Width of one picture repeat in texture coordinate units.
    pub tile: f32,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: [0.8; 3],
            alpha: 1.0,
            roughness: 0.8,
            metallic: 0.0,
            emissive: [0.0; 3],
            picture: None,
            tile: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Part3d {
    pub mesh: Arc<Mesh>,
    pub surface: Surface,
}

/// A furniture model standing on the origin: metres, y up, front towards +z.
#[derive(Debug, Clone)]
pub struct Model3d {
    pub parts: Vec<Part3d>,
    /// Width, height, depth in metres.
    pub size: [f32; 3],
}

/// Which way is up in a file that does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Up {
    #[default]
    Y,
    Z,
}

impl Model3d {
    /// Whether it has parts that give light, like a lamp does.
    pub fn glows(&self) -> bool {
        self.parts.iter().any(|p| p.surface.emissive != [0.0; 3])
    }

    /// Centres the parts on the origin and stands them on the ground.
    pub fn new(parts: Vec<(Mesh, Surface)>) -> Result<Self> {
        let mut parts: Vec<_> = parts.into_iter().filter(|(m, _)| !m.indices.is_empty()).collect();
        let points = || parts.iter().flat_map(|(m, _)| &m.positions).map(|p| Vec3::from(*p));
        let (lo, hi) = points()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        if !(lo.is_finite() && hi.is_finite()) {
            bail!("the model contains no surfaces");
        }
        let origin = Vec3::new((lo.x + hi.x) / 2.0, lo.y, (lo.z + hi.z) / 2.0);
        for (mesh, _) in &mut parts {
            for p in &mut mesh.positions {
                *p = (Vec3::from(*p) - origin).into();
            }
        }
        Ok(Self {
            parts: parts
                .into_iter()
                .map(|(mesh, surface)| Part3d { mesh: Arc::new(mesh), surface })
                .collect(),
            size: (hi - lo).into(),
        })
    }

    /// The same with left and right swapped.
    pub fn flipped(&self) -> Self {
        let parts = self.parts.iter().map(|part| {
            let mut mesh = Mesh::clone(&part.mesh);
            mesh.positions.iter_mut().chain(&mut mesh.normals).for_each(|v| v[0] = -v[0]);
            // Otherwise it would show its inside.
            mesh.indices.as_chunks_mut::<3>().0.iter_mut().for_each(|t| t.swap(1, 2));
            Part3d { mesh: Arc::new(mesh), surface: part.surface.clone() }
        });
        Self { parts: parts.collect(), size: self.size }
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.indices.len() / 3).sum()
    }
}

/// Reads binary glTF.
pub fn load_glb(data: &[u8]) -> Result<Model3d> {
    let (doc, buffers, images) = gltf::import_slice(data).context("cannot read the glTF model")?;
    read_gltf(&doc, &buffers, &images)
}

fn read_gltf(
    doc: &gltf::Document,
    buffers: &[gltf::buffer::Data],
    images: &[gltf::image::Data],
) -> Result<Model3d> {
    let pictures: Vec<Option<Arc<Picture>>> =
        images.iter().map(|i| picture(i).map(Arc::new)).collect();
    let mut parts = Vec::new();
    let scene = doc.default_scene().or_else(|| doc.scenes().next());
    let roots: Vec<gltf::Node> = match scene {
        Some(s) => s.nodes().collect(),
        None => doc.nodes().collect(),
    };
    let mut stack: Vec<(gltf::Node, Mat4)> =
        roots.into_iter().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        stack.extend(node.children().map(|c| (c, world)));
        for p in node.mesh().iter().flat_map(|m| m.primitives()) {
            if p.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let reader = p.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
            let Some(positions) = reader.read_positions() else { continue };
            let positions: Vec<[f32; 3]> = positions.collect();
            let indices: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            if indices.iter().any(|i| *i as usize >= positions.len()) {
                bail!("the model is damaged: a triangle refers to a missing point");
            }
            let normals = reader.read_normals().map(|n| n.collect());
            let material = p.material();
            let pbr = material.pbr_metallic_roughness();
            let texture = pbr.base_color_texture();
            let set = texture.as_ref().map_or(0, |t| t.tex_coord());
            let uvs = reader.read_tex_coords(set).map(|t| t.into_f32().collect());
            let mesh = bake(positions, normals, uvs, indices, world);
            let [r, g, b, a] = pbr.base_color_factor();
            let strength = material.emissive_strength().unwrap_or(1.0);
            parts.push((
                mesh,
                Surface {
                    name: material.name().unwrap_or_default().into(),
                    color: [r, g, b],
                    alpha: if material.alpha_mode() == gltf::material::AlphaMode::Blend {
                        a
                    } else {
                        1.0
                    },
                    roughness: pbr.roughness_factor(),
                    metallic: pbr.metallic_factor(),
                    emissive: material.emissive_factor().map(|e| e * strength),
                    picture: texture.and_then(|t| {
                        pictures.get(t.texture().source().index()).cloned().flatten()
                    }),
                    tile: 1.0,
                },
            ));
        }
    }
    Model3d::new(parts)
}

/// Applies a transform and fills in whatever the file left out.
fn bake(
    mut positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    uvs: Option<Vec<[f32; 2]>>,
    mut indices: Vec<u32>,
    world: Mat4,
) -> Mesh {
    for p in &mut positions {
        *p = world.transform_point3((*p).into()).into();
    }
    // Mirrored parts would otherwise show their inside.
    if world.determinant() < 0.0 {
        indices.as_chunks_mut::<3>().0.iter_mut().for_each(|t| t.swap(1, 2));
    }
    let n = positions.len();
    let normals = match normals.filter(|v| v.len() == n) {
        Some(mut normals) => {
            let turn = world.inverse().transpose();
            for v in &mut normals {
                *v = turn.transform_vector3((*v).into()).normalize_or(Vec3::Y).into();
            }
            normals
        }
        None => smooth_normals(&positions, &indices),
    };
    let uvs = uvs.filter(|v| v.len() == n).unwrap_or_else(|| vec![[0.0; 2]; n]);
    Mesh { positions, normals, uvs, indices }
}

fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut sum = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| Vec3::from(positions[i as usize]));
        let n = (b - a).cross(c - a);
        t.iter().for_each(|i| sum[*i as usize] += n);
    }
    sum.into_iter().map(|n| n.normalize_or(Vec3::Y).into()).collect()
}

fn picture(data: &gltf::image::Data) -> Option<Picture> {
    use gltf::image::Format;
    let (w, h, px) = (data.width, data.height, data.pixels.clone());
    let image = match data.format {
        Format::R8 => image::GrayImage::from_raw(w, h, px)?.into(),
        Format::R8G8 => image::GrayAlphaImage::from_raw(w, h, px)?.into(),
        Format::R8G8B8 => image::RgbImage::from_raw(w, h, px)?.into(),
        Format::R8G8B8A8 => image::RgbaImage::from_raw(w, h, px)?.into(),
        _ => return None,
    };
    Some(Picture::shrink(image))
}

/// Reads a model file and returns it with the bytes to keep in the project.
/// `scale` converts file units to metres; without it OBJ files are guessed.
pub fn import_model(path: &Path, up: Up, scale: Option<f32>) -> Result<(Model3d, Vec<u8>)> {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let model = match extension.as_str() {
        "glb" | "gltf" => {
            let (doc, buffers, images) =
                gltf::import(path).with_context(|| format!("cannot read {}", path.display()))?;
            read_gltf(&doc, &buffers, &images)?
        }
        "obj" => load_obj(path)?,
        _ => bail!("'{extension}' models are not supported; use GLB, glTF or OBJ"),
    };
    let guess = match model.size.iter().copied().fold(0.0, f32::max) {
        // OBJ files carry no unit. Furniture is between 1 cm and 10 m.
        _ if extension != "obj" => 1.0,
        m if m > 200.0 => 0.001,
        m if m > 10.0 => 0.01,
        _ => 1.0,
    };
    let scale = scale.unwrap_or(guess);
    if extension == "glb" && up == Up::Y && scale == 1.0 {
        return Ok((model, std::fs::read(path)?));
    }
    let turn = match up {
        Up::Y => Mat4::IDENTITY,
        Up::Z => Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
    };
    let world = Mat4::from_scale(Vec3::splat(scale)) * turn;
    let parts = model.parts.into_iter().map(|p| {
        let m = Arc::unwrap_or_clone(p.mesh);
        (bake(m.positions, Some(m.normals), Some(m.uvs), m.indices, world), p.surface)
    });
    let model = Model3d::new(parts.collect())?;
    let bytes = crate::glb::write_model(&model)?;
    Ok((model, bytes))
}

fn load_obj(path: &Path) -> Result<Model3d> {
    let options = tobj::LoadOptions { triangulate: true, single_index: true, ..Default::default() };
    let (models, materials) = tobj::load_obj(path, &options)
        .with_context(|| format!("cannot read {}", path.display()))?;
    // A missing .mtl is common and only costs the colours.
    let materials = materials.unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    let gamma = |c: f32| c.powf(2.2);
    let surfaces: Vec<Surface> = materials
        .iter()
        .map(|m| {
            let file = m.diffuse_texture.as_ref().map(|t| dir.join(t.replace('\\', "/")));
            let picture = file.and_then(|f| std::fs::read(f).ok());
            let picture = picture.and_then(|d| Picture::decode(&d).ok()).map(Arc::new);
            let shine = m.shininess.unwrap_or(10.0).max(0.0);
            Surface {
                name: m.name.clone(),
                color: if picture.is_some() {
                    [1.0; 3]
                } else {
                    m.diffuse.unwrap_or([0.8; 3]).map(gamma)
                },
                alpha: m.dissolve.unwrap_or(1.0),
                roughness: (2.0 / (shine + 2.0)).sqrt().clamp(0.05, 1.0),
                picture,
                ..Default::default()
            }
        })
        .collect();
    let parts = models.into_iter().map(|m| {
        let m3 = |v: &[f32]| v.as_chunks::<3>().0.to_vec();
        let normals = (!m.mesh.normals.is_empty()).then(|| m3(&m.mesh.normals));
        let uvs = m.mesh.texcoords.as_chunks::<2>().0.iter().map(|[u, v]| [*u, 1.0 - v]).collect();
        let surface = m.mesh.material_id.and_then(|i| surfaces.get(i)).cloned().unwrap_or_default();
        let positions = m3(&m.mesh.positions);
        (bake(positions, normals, Some(uvs), m.mesh.indices, Mat4::IDENTITY), surface)
    });
    Model3d::new(parts.collect())
}

/// Reads a picture file and returns it with the bytes to keep in the project
/// and their file extension.
pub fn import_picture(path: &Path) -> Result<(Picture, Vec<u8>, &'static str)> {
    let data = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let extension = match image::guess_format(&data) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        _ => bail!("{} is not a PNG or JPEG image", path.display()),
    };
    Ok((Picture::decode(&data)?, data, extension))
}
