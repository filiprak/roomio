//! Bringing in files (models, textures, plan images) and showing them.

use crate::editor::Tool;
use crate::engine::Preview;
use crate::frame::render_image;
use crate::workspace::Workspace;
use gpui::{
    AnyElement, App, Context, IntoElement, ObjectFit, ParentElement, PathPromptOptions,
    RenderImage, Styled, StyledImage, Window, div, img, px, relative,
};
use gpui_component::button::ButtonVariants;
use roomio_core::{Command, Material, Project, Underlay};
use roomio_io::{Picture, Up, import};
use roomio_store::Store;
use roomio_ui::{Section, button, field, hint, input, palette, space};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Small pictures by asset name; `None` while one is being made.
pub(crate) type Previews = HashMap<String, Option<Arc<RenderImage>>>;

/// The image under the plan, once it is decoded.
#[derive(Default)]
pub(crate) struct UnderlayImage {
    asset: String,
    image: Option<Arc<RenderImage>>,
}

/// A material filling its parent, with its texture enlarged `zoom` times.
pub(crate) fn material_picture(
    m: &Material,
    texture: Option<Arc<RenderImage>>,
    zoom: f32,
) -> AnyElement {
    if let Some(image) = texture {
        let image = img(image).flex_none().size(relative(zoom)).object_fit(ObjectFit::Cover);
        return div().size_full().overflow_hidden().child(image).into_any_element();
    }
    let [r, g, b] = roomio_core::parse_color(&m.color).unwrap_or([0.5; 3]);
    div().size_full().rounded(px(4.0)).bg(gpui::Rgba { r, g, b, a: 1.0 }).into_any_element()
}

impl Workspace {
    /// Orders the small pictures that the open panels need.
    pub(crate) fn update_previews(&mut self, cx: &mut Context<Self>) {
        let project = self.editor.project();
        let textures = project.all_materials().filter_map(|m| m.texture.clone());
        let models: Vec<_> = match self.library {
            true => project.all_models().chain(self.on_shelf()).collect(),
            false => Vec::new(),
        };
        let hanging: Vec<String> =
            models.iter().filter(|m| m.hangs).map(|m| m.asset.clone()).collect();
        let models = models.iter().map(|m| m.asset.clone());
        let missing: Vec<String> =
            textures.chain(models).filter(|a| !self.previews.contains_key(a)).collect();
        if missing.is_empty() {
            return;
        }
        self.start_engine(cx);
        let backdrop = crate::viewport::backdrop(palette(cx).sunken);
        for asset in missing {
            let hangs = hanging.contains(&asset);
            self.previews.insert(asset.clone(), None);
            let file = self.editor.store.path().to_path_buf();
            self.viewport.order(Preview {
                asset,
                file,
                shelf: self.shelf.clone(),
                backdrop,
                hangs,
            });
        }
    }

    pub(crate) fn preview(&self, asset: &str) -> Option<AnyElement> {
        let image = self.previews.get(asset)?.clone()?;
        Some(img(image).size_full().object_fit(ObjectFit::Cover).into_any_element())
    }

    /// Loads the plan image of the current floor if it is not there yet.
    pub(crate) fn update_underlay(&mut self, cx: &mut Context<Self>) {
        let asset = self.editor.floor().underlay.as_ref().map(|u| u.asset.clone());
        let asset = asset.unwrap_or_default();
        if self.underlay.asset == asset {
            return;
        }
        if let Some(old) = self.underlay.image.take() {
            cx.drop_image(old, None);
        }
        self.underlay.asset = asset.clone();
        let Ok(data) = self.editor.store.asset(&asset) else { return };
        let decode = cx.background_executor().spawn(async move {
            let mut p = Picture::decode(&data).ok()?;
            for c in p.rgba.as_chunks_mut::<4>().0 {
                // Transparent drawings are meant for white paper.
                let [r, g, b, a] = c.map(u32::from);
                let on_white = |v: u32| ((v * a + 255 * (255 - a)) / 255) as u8;
                *c = [on_white(b), on_white(g), on_white(r), 255];
            }
            render_image(p.width, p.height, p.rgba)
        });
        cx.spawn(async move |this, cx| {
            let image = decode.await;
            let _ = this.update(cx, |this, cx| {
                if this.underlay.asset == asset {
                    this.underlay.image = image;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn underlay_image(&self) -> Option<Arc<RenderImage>> {
        self.underlay.image.clone()
    }

    /// Asks for a file, reads it in the background, then hands over the result.
    fn import<T: Send + 'static>(
        &mut self,
        title: &'static str,
        project: Project,
        read: impl FnOnce(&Project, PathBuf) -> anyhow::Result<import::Import<T>> + Send + 'static,
        done: impl FnOnce(&mut Self, import::Import<T>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let found = cx.background_executor().spawn(async move { read(&project, path) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match found {
                    Ok(found) => done(this, found),
                    Err(e) => this.editor.problem = Some(format!("{e:#}")),
                }
                this.report(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Stores an imported file in the project.
    fn store_file<T>(&mut self, found: &import::Import<T>) -> Option<String> {
        self.editor.with_store(|s: &mut Store| s.add_asset(&found.data, found.extension))
    }

    /// Adds a model to the person's own, for this and every other project.
    pub(crate) fn import_model(&mut self, up: Up, window: &mut Window, cx: &mut Context<Self>) {
        self.import(
            "Import model",
            self.shelf.project(),
            move |project, path| import::model(project, &path, up, None),
            |this, found| match this.shelf.add(found.entry, &found.data, found.extension) {
                Ok(model) => {
                    this.read_shelf();
                    this.place_from_shelf(&model);
                }
                Err(e) => this.editor.problem = Some(e.to_string()),
            },
            window,
            cx,
        );
    }

    fn import_texture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.tile_input.read(cx).value().to_string();
        let tile = match self.editor.project().units.parse_length(&text) {
            Ok(tile) => tile,
            Err(e) => {
                self.editor.problem = Some(e.to_string());
                self.report(window, cx);
                return;
            }
        };
        self.import(
            "Import texture",
            self.editor.store.project().clone(),
            move |project, path| import::texture(project, &path, tile),
            |this, found| {
                let Some(asset) = this.store_file(&found) else { return };
                let material = Material { texture: Some(asset), ..found.entry };
                this.editor.commit(vec![Command::SetMaterial { material }]);
            },
            window,
            cx,
        );
    }

    pub(crate) fn import_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.import(
            "Import plan image",
            self.editor.store.project().clone(),
            |_, path| import::underlay(&path, roomio_core::pt(0.0, 0.0), 10_000.0),
            |this, found| {
                let Some(asset) = this.store_file(&found) else { return };
                let underlay = Underlay { asset, ..found.entry };
                let floor = Some(this.editor.floor);
                this.editor.commit(vec![Command::SetUnderlay { floor, underlay: Some(underlay) }]);
                this.show_plan();
                this.editor.zoom_to_fit();
                this.editor.set_tool(Tool::Scale);
            },
            window,
            cx,
        );
    }

    fn add_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.color_input.read(cx).value().trim().to_lowercase();
        let digits = text.trim_start_matches('#').to_string();
        let taken = |key: &str| self.editor.project().all_materials().any(|m| m.key == key);
        let material = Material {
            key: import::free_key(&format!("color {digits}"), taken),
            name: format!("Colour #{digits}"),
            color: format!("#{digits}"),
            texture: None,
            tile: 1000.0,
            roughness: 0.9,
            metallic: 0.0,
        };
        self.editor.commit(vec![Command::SetMaterial { material }]);
        if self.editor.problem.is_none() {
            self.color_input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.report(window, cx);
        cx.notify();
    }

    /// The project's own colours and textures.
    pub(crate) fn materials_section(&self, cx: &mut Context<Self>) -> Section {
        let p = palette(cx);
        let own = self.editor.project().materials.clone();
        let rows: Vec<_> = own
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                let key = m.key.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(space::S)
                    .child(
                        div()
                            .size(px(26.0))
                            .flex_none()
                            .rounded(roomio_ui::chrome::RADIUS)
                            .border_1()
                            .border_color(p.line)
                            .overflow_hidden()
                            .child(self.chip(&m)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(m.name))
                    .child(button(("remove-material", i)).ghost().label("Remove").on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.run(Command::RemoveMaterial { key: key.clone() }, cx);
                            this.report(window, cx);
                        }),
                    ))
            })
            .collect();
        Section::new("Own materials")
            .children(rows)
            .child(field("Colour", input(&self.color_input), cx))
            .child(
                button("add-color")
                    .label("Add colour")
                    .on_click(cx.listener(|this, _, window, cx| this.add_color(window, cx))),
            )
            .child(field("Image width", input(&self.tile_input), cx))
            .child(
                button("add-texture")
                    .label("Add texture…")
                    .on_click(cx.listener(|this, _, window, cx| this.import_texture(window, cx))),
            )
            .child(hint("Image width is how much floor or wall one image covers.", cx))
    }

    pub(crate) fn plan_image_section(&self, cx: &mut Context<Self>) -> Section {
        let section = Section::new("Plan image");
        if self.editor.floor().underlay.is_none() {
            return section
                .child(hint("Have a drawing of your home? Put it underneath and trace it.", cx))
                .child(
                    button("plan-image")
                        .label("Add image…")
                        .on_click(cx.listener(|this, _, window, cx| this.import_plan(window, cx))),
                );
        }
        section.child(
            div()
                .flex()
                .gap(space::S)
                .child(button("scale").label("Set scale").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.show_plan();
                        window.focus(&this.focus, cx);
                        this.editor.set_tool(Tool::Scale);
                        cx.notify();
                    },
                )))
                .child(button("no-plan-image").label("Remove").on_click(cx.listener(
                    |this, _, _, cx| {
                        let floor = Some(this.editor.floor);
                        this.run(Command::SetUnderlay { floor, underlay: None }, cx);
                    },
                ))),
        )
    }

    /// How a material looks, filling its parent. Of a texture it is a part, as
    /// all of it would be too small to make out.
    pub(crate) fn chip(&self, m: &Material) -> AnyElement {
        material_picture(m, self.texture(m), 3.0)
    }

    /// The picture of a material, if it has one and that is ready.
    pub(crate) fn texture(&self, m: &Material) -> Option<Arc<RenderImage>> {
        self.previews.get(m.texture.as_ref()?)?.clone()
    }

    pub(crate) fn clear_previews(&mut self, cx: &mut App) {
        for (_, image) in self.previews.drain() {
            if let Some(image) = image {
                cx.drop_image(image, None);
            }
        }
    }
}
