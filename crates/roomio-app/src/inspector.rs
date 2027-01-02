//! The right-hand panel: properties of whatever is selected.

use crate::imports::material_picture;
use crate::workspace::Workspace;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    RenderImage, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    WindowExt,
    button::ButtonVariants,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    tooltip::Tooltip,
};
use roomio_core::{
    Command, Id, Lamps, Lighting, Look, Material, Model, OpeningKind, Surroundings, Time,
    UnitSystem,
};
use roomio_ui::{Section, Segmented, button, chrome, field, hint, input, palette, space};
use std::{rc::Rc, sync::Arc};

type Pick = Rc<dyn Fn(&str, &mut App)>;

/// A number of the [`Lighting`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dial {
    Lamplight,
    Sunlight,
    Skylight,
    View,
    Exposure,
    Contrast,
    Highlights,
    Warmth,
    Saturation,
}

impl Dial {
    const ALL: [(Self, &str); 9] = [
        (Self::Lamplight, "Lamps"),
        (Self::Sunlight, "Sun"),
        (Self::Skylight, "Sky"),
        (Self::View, "View outside"),
        (Self::Exposure, "Exposure"),
        (Self::Contrast, "Contrast"),
        (Self::Highlights, "Highlights"),
        (Self::Warmth, "Warmth"),
        (Self::Saturation, "Saturation"),
    ];

    fn show(self, l: &Lighting) -> String {
        let percent = |v: f64| format!("{}%", roomio_core::geom::tidy(v * 100.0));
        match self {
            Self::Exposure => format!("{} stops", roomio_core::geom::tidy(l.exposure)),
            Self::Lamplight => percent(l.lamplight),
            Self::Sunlight => percent(l.sunlight),
            Self::Skylight => percent(l.skylight),
            Self::View => percent(l.view),
            Self::Contrast => percent(l.contrast),
            Self::Highlights => percent(l.highlights),
            Self::Warmth => percent(l.warmth),
            Self::Saturation => percent(l.saturation),
        }
    }

    fn command(self, text: &str) -> Result<Command, String> {
        let number = text.trim().trim_end_matches(['%', '°']).trim_end_matches("stops").trim();
        let number: f64 =
            number.replace(',', ".").parse().map_err(|_| format!("'{text}' is not a number"))?;
        let set = |dial, v| (self == dial).then_some(v);
        let part = |dial| set(dial, number / 100.0);
        Ok(Command::SetLighting {
            look: None,
            lamps: None,
            exposure: set(Self::Exposure, number),
            lamplight: part(Self::Lamplight),
            sunlight: part(Self::Sunlight),
            skylight: part(Self::Skylight),
            view: part(Self::View),
            contrast: part(Self::Contrast),
            highlights: part(Self::Highlights),
            warmth: part(Self::Warmth),
            saturation: part(Self::Saturation),
        })
    }
}

/// Changes the look or when lamps are on.
fn set_lighting(look: Option<Look>, lamps: Option<Lamps>) -> Command {
    Command::SetLighting {
        look,
        lamps,
        lamplight: None,
        sunlight: None,
        skylight: None,
        view: None,
        exposure: None,
        contrast: None,
        highlights: None,
        warmth: None,
        saturation: None,
    }
}

/// What a text field edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Prop {
    ProjectName,
    FloorName,
    CeilingHeight,
    SunAzimuth,
    SunAltitude,
    Light(Dial),
    RoomName,
    RoomWidth,
    RoomDepth,
    WallLength,
    WallThickness,
    WallHeight,
    OpeningOffset,
    OpeningWidth,
    OpeningHeight,
    OpeningSill,
    ItemName,
    ItemWidth,
    ItemDepth,
    ItemHeight,
    ItemRotation,
    ItemElevation,
    ItemLight,
}

struct Field {
    prop: Prop,
    input: Entity<InputState>,
    /// The value last put into the input by us.
    shown: String,
    _events: Subscription,
}

/// Text fields for the current selection, kept alive between frames.
#[derive(Default)]
pub struct Fields {
    target: Option<Id>,
    list: Vec<Field>,
}

impl Fields {
    fn input(&self, prop: Prop) -> Option<Input> {
        let f = self.list.iter().find(|f| f.prop == prop)?;
        Some(input(&f.input))
    }
}

impl Workspace {
    /// The editable properties of the selection, as text.
    fn properties(&self) -> Vec<(Prop, String)> {
        let e = &self.editor;
        let project = e.project();
        let u = project.units;
        let floor = e.floor();
        let degrees = |v: f64| format!("{}°", roomio_core::geom::tidy(v));
        if e.selection().len() > 1 {
            return Vec::new();
        }
        let Some(id) = e.selected() else {
            let mut list = vec![
                (Prop::ProjectName, project.name.clone()),
                (Prop::FloorName, floor.name.clone()),
                (Prop::CeilingHeight, u.length(floor.height)),
                (Prop::SunAzimuth, degrees(project.sun.azimuth)),
                (Prop::SunAltitude, degrees(project.sun.altitude)),
            ];
            let dials = Dial::ALL.iter().map(|(d, _)| (Prop::Light(*d), d.show(&project.lighting)));
            list.extend(dials);
            return list;
        };
        if let Some(w) = floor.wall(id) {
            vec![
                (Prop::WallLength, u.length(w.len())),
                (Prop::WallThickness, u.length(w.thickness)),
                (Prop::WallHeight, u.length(w.height.unwrap_or(floor.height))),
            ]
        } else if let Some(o) = floor.opening(id) {
            vec![
                (Prop::OpeningWidth, u.length(o.width)),
                (Prop::OpeningHeight, u.length(o.height)),
                (Prop::OpeningSill, u.length(o.sill)),
                (Prop::OpeningOffset, u.length(o.offset - o.width / 2.0)),
            ]
        } else if let Some(i) = floor.item(id) {
            let mut list = vec![
                (Prop::ItemName, i.name.clone()),
                (Prop::ItemWidth, u.length(i.size[0])),
                (Prop::ItemDepth, u.length(i.size[1])),
                (Prop::ItemHeight, u.length(i.size[2])),
                (Prop::ItemRotation, degrees(i.rotation)),
                (Prop::ItemElevation, u.length(i.elevation)),
            ];
            if let Some(light) = project.light(i) {
                list.push((Prop::ItemLight, format!("{} lm", light.round())));
            }
            list
        } else if let Some(r) = floor.room(id) {
            let extent = e.layout().room(id).map(|s| s.extent()).unwrap_or_default();
            vec![
                (Prop::RoomName, r.name.clone()),
                (Prop::RoomWidth, u.length(extent.x)),
                (Prop::RoomDepth, u.length(extent.y)),
            ]
        } else {
            Vec::new()
        }
    }

    /// Brings the text fields in line with the selection and the project.
    pub(crate) fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.properties();
        let same = self.fields.target == self.editor.selected()
            && self.fields.list.iter().map(|f| f.prop).eq(wanted.iter().map(|(p, _)| *p));
        if same {
            for (f, (_, value)) in self.fields.list.iter_mut().zip(wanted) {
                let typing = gpui::Focusable::focus_handle(f.input.read(cx), cx).is_focused(window);
                if f.shown != value && !typing {
                    f.input.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
                    f.shown = value;
                }
            }
            return;
        }
        self.fields.target = self.editor.selected();
        self.fields.list = wanted
            .into_iter()
            .map(|(prop, value)| {
                let text = value.clone();
                let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                let events =
                    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                        match event {
                            InputEvent::PressEnter { .. } => {
                                // Leaving the field commits it, see below.
                                window.focus(&this.focus, cx);
                            }
                            InputEvent::Blur => {
                                let text = input.read(cx).value().to_string();
                                this.field_done(prop, text, window, cx);
                            }
                            _ => {}
                        }
                    });
                Field { prop, input, shown: value, _events: events }
            })
            .collect();
    }

    fn field_done(
        &mut self,
        prop: Prop,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.fields.target;
        let Some(f) = self.fields.list.iter_mut().find(|f| f.prop == prop) else { return };
        if f.shown == text {
            return;
        }
        // Whatever happens, show the resulting value next time.
        f.shown = text.clone();
        match self.command_for(prop, target, &text) {
            Ok(command) => {
                self.editor.commit(vec![command]);
            }
            Err(message) => self.editor.problem = Some(message),
        }
        if let Some(problem) = self.editor.problem.take() {
            window.push_notification(Notification::error(problem), cx);
        }
        cx.notify();
    }

    fn command_for(&self, prop: Prop, id: Option<Id>, text: &str) -> Result<Command, String> {
        let units = self.editor.project().units;
        let length = || units.parse_length(text).map(Some).map_err(|e| e.to_string());
        let degrees = || {
            text.trim_end_matches('°')
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .map(Some)
                .map_err(|_| format!("'{text}' is not an angle"))
        };
        let name = || Some(text.to_string());
        let floor = self.editor.floor();
        let id = id.unwrap_or(floor.id);
        let room = |width, depth| Command::ResizeRoom { id, width, depth };
        let wall =
            |length, thickness, height| Command::UpdateWall { id, thickness, height, length };
        let opening = |offset, width, height, sill| Command::UpdateOpening {
            id,
            wall: None,
            offset,
            width,
            height,
            sill,
            flip_hinge: None,
            flip_side: None,
            closed: None,
            frame: None,
            leaf: None,
            strip: None,
        };
        let item = |name, size, rotation, elevation| Command::UpdateItem {
            id,
            at: None,
            rotation,
            flipped: None,
            size,
            elevation,
            name,
            material: None,
            light: None,
        };
        let resized = |axis: usize| -> Result<_, String> {
            let mut size = floor.item(id).ok_or("it was deleted")?.size;
            size[axis] = length()?.unwrap_or(size[axis]);
            Ok(Some(size))
        };
        Ok(match prop {
            Prop::ProjectName => Command::SetProject { name: name(), units: None, facade: None },
            Prop::FloorName => Command::UpdateFloor { id, name: name(), height: None },
            Prop::CeilingHeight => Command::UpdateFloor { id, name: None, height: length()? },
            Prop::SunAzimuth => Command::SetSun { azimuth: degrees()?, altitude: None },
            Prop::SunAltitude => Command::SetSun { azimuth: None, altitude: degrees()? },
            Prop::Light(dial) => dial.command(text)?,
            Prop::RoomName => Command::UpdateRoom {
                id,
                name: name(),
                floor_material: None,
                wall_material: None,
                ceiling_material: None,
            },
            Prop::RoomWidth => room(length()?, None),
            Prop::RoomDepth => room(None, length()?),
            Prop::WallLength => wall(length()?, None, None),
            Prop::WallThickness => wall(None, length()?, None),
            Prop::WallHeight => {
                // Full height means "up to the ceiling", also when that changes.
                let h = length()?.filter(|h| (h - floor.height).abs() > 1.0);
                wall(None, None, Some(h.unwrap_or(0.0)))
            }
            Prop::OpeningOffset => {
                let half = floor.opening(id).ok_or("it was deleted")?.width / 2.0;
                opening(length()?.map(|l| l + half), None, None, None)
            }
            Prop::OpeningWidth => opening(None, length()?, None, None),
            Prop::OpeningHeight => opening(None, None, length()?, None),
            Prop::OpeningSill => opening(None, None, None, length()?),
            Prop::ItemName => item(name(), None, None, None),
            Prop::ItemWidth => item(None, resized(0)?, None, None),
            Prop::ItemDepth => item(None, resized(1)?, None, None),
            Prop::ItemHeight => item(None, resized(2)?, None, None),
            Prop::ItemRotation => item(None, None, degrees()?, None),
            Prop::ItemElevation => item(None, None, None, length()?),
            Prop::ItemLight => {
                let lumens = text.trim().trim_end_matches("lm").trim().replace(',', ".");
                let lumens = lumens.parse().map_err(|_| format!("'{text}' is not a brightness"))?;
                set_light(id, lumens)
            }
        })
    }

    fn row(&self, label: &'static str, prop: Prop, cx: &App) -> AnyElement {
        match self.fields.input(prop) {
            Some(input) => field(label, input, cx).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(crate) fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let floor = self.editor.floor();
        if self.editor.selection().len() > 1 {
            return self.group_panel(cx);
        }
        let Some(id) = self.editor.selected() else {
            return self.project_panel(cx).into_any_element();
        };
        if floor.room(id).is_some() {
            self.room_panel(id, cx)
        } else if let Some(patch) = floor.patch(id) {
            self.patch_panel(patch.clone(), cx)
        } else if floor.wall(id).is_some() {
            self.wall_panel(id, cx)
        } else if let Some(o) = floor.opening(id) {
            self.opening_panel(o.clone(), cx)
        } else {
            self.item_panel(id, cx)
        }
    }

    fn project_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.editor.project();
        let units = project.units;
        let area: f64 = self.editor.layout().rooms.iter().map(|r| r.area).sum();
        let pick = Self::picker(cx, |facade| Command::SetProject {
            name: None,
            units: None,
            facade: Some(facade),
        });
        let (now, outside) = (project.sun.time(), project.surroundings);
        let this = cx.entity();
        let time = Segmented::new("time", ["Day", "Evening", "Night"], now as usize)
            .fill()
            .on_select(move |i, window, cx| {
                let altitude = Some(Time::ALL[i].altitude());
                this.update(cx, |w, cx| {
                    w.run(Command::SetSun { azimuth: None, altitude }, cx);
                    w.report(window, cx);
                });
            });
        let this = cx.entity();
        let names = ["Open", "Garden", "City", "Sea", "Hills"];
        let outside = Segmented::new("surroundings", names, outside as usize).fill().on_select(
            move |i, window, cx| {
                let surroundings = Surroundings::ALL[i];
                this.update(cx, |w, cx| {
                    w.run(Command::SetSurroundings { surroundings }, cx);
                    w.report(window, cx);
                });
            },
        );
        div()
            .child(Section::new("Project").child(self.row("Name", Prop::ProjectName, cx)))
            .child(
                Section::new("Floor")
                    .child(self.row("Name", Prop::FloorName, cx))
                    .child(self.row("Ceiling height", Prop::CeilingHeight, cx))
                    .child(field("Floor area", units.area(area), cx)),
            )
            .child(self.plan_image_section(cx))
            .child(
                Section::new("Surroundings")
                    .child(outside)
                    .child(hint("Seen through the windows while walking.", cx)),
            )
            .child(
                Section::new("Sunlight")
                    .child(time)
                    .child(self.row("Direction", Prop::SunAzimuth, cx))
                    .child(self.row("Height", Prop::SunAltitude, cx))
                    .child(hint(
                        "Direction 0° is the top of the plan, 90° the right. \
                         Place lamps from Furniture.",
                        cx,
                    )),
            )
            .child(self.lighting_section(cx))
            .child(Section::new("Outside walls").child(self.swatches(
                "facade",
                Some(&project.facade),
                pick,
                cx,
            )))
            .child(self.materials_section(cx))
    }

    fn lighting_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lighting = self.editor.project().lighting;
        // None is marked once something was changed.
        let now = lighting.look().map_or(Look::ALL.len(), |l| l as usize);
        let this = cx.entity();
        let look = Segmented::new("look", ["Natural", "Studio"], now).fill().on_select(
            move |i, window, cx| {
                this.update(cx, |w, cx| {
                    w.run(set_lighting(Some(Look::ALL[i]), None), cx);
                    w.report(window, cx);
                });
            },
        );
        let this = cx.entity();
        let lamps = Segmented::new("lamps", ["When dark", "On", "Off"], lighting.lamps as usize)
            .fill()
            .on_select(move |i, window, cx| {
                this.update(cx, |w, cx| {
                    w.run(set_lighting(None, Some(Lamps::ALL[i])), cx);
                    w.report(window, cx);
                });
            });
        Section::new("Lighting")
            .child(look)
            .child(hint("Natural is what one would see, Studio like in a magazine.", cx))
            .child(field("Lamps are on", div(), cx))
            .child(lamps)
            .children(Dial::ALL.map(|(dial, name)| self.row(name, Prop::Light(dial), cx)))
            .child(hint("Exposure and the rows below it only count while walking.", cx))
    }

    fn room_panel(&self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        let (Some(room), Some(shape)) =
            (self.editor.floor().room(id).cloned(), self.editor.layout().room(id).cloned())
        else {
            return div().into_any_element();
        };
        let units = self.editor.project().units;
        let set = |part: usize| {
            Self::picker(cx, move |key| {
                let pick = |i| (part == i).then(|| key.clone());
                Command::UpdateRoom {
                    id,
                    name: None,
                    floor_material: pick(0),
                    wall_material: pick(1),
                    ceiling_material: pick(2),
                }
            })
        };
        let (floors, walls, ceilings) = (set(0), set(1), set(2));
        div()
            .child(
                Section::new("Room")
                    .child(self.row("Name", Prop::RoomName, cx))
                    .child(self.row("Width", Prop::RoomWidth, cx))
                    .child(self.row("Depth", Prop::RoomDepth, cx))
                    .child(field("Floor area", units.area(shape.area), cx))
                    .child(field("Perimeter", units.length(shape.perimeter), cx)),
            )
            .child(Section::new("Floor").child(self.swatches(
                "floor",
                Some(&room.floor_material),
                floors,
                cx,
            )))
            .child(Section::new("Walls").child(self.swatches(
                "walls",
                Some(&room.wall_material),
                walls,
                cx,
            )))
            .child(Section::new("Ceiling").child(self.swatches(
                "ceiling",
                Some(&room.ceiling_material),
                ceilings,
                cx,
            )))
            .child(self.delete_section("Delete room", cx))
            .into_any_element()
    }

    fn patch_panel(&self, patch: roomio_core::Patch, cx: &mut Context<Self>) -> AnyElement {
        let id = patch.id;
        let layout = self.editor.layout();
        let rooms = self.editor.floor().rooms.iter();
        let area: f64 = rooms
            .filter_map(|r| Some(layout.room(r.id)?.surfaces(r)))
            .flatten()
            .filter(|s| s.patch == Some(id))
            .map(|s| s.area())
            .sum();
        let pick = Self::picker(cx, move |key| Command::UpdatePatch {
            id,
            outline: None,
            material: Some(key),
        });
        div()
            .child(Section::new("Floor patch").child(field(
                "Floor area",
                self.editor.project().units.area(area),
                cx,
            )))
            .child(Section::new("Surface").child(self.swatches(
                "patch",
                Some(&patch.material),
                pick,
                cx,
            )))
            .child(self.delete_section("Delete floor patch", cx))
            .into_any_element()
    }

    fn wall_panel(&self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        div()
            .child(
                Section::new("Wall")
                    .child(self.row("Length", Prop::WallLength, cx))
                    .child(self.row("Thickness", Prop::WallThickness, cx))
                    .child(self.row("Height", Prop::WallHeight, cx))
                    .child(button("split").label("Add corner in the middle").on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(w) = this.editor.floor().wall(id) {
                                let at = w.at(w.len() / 2.0);
                                this.run(Command::SplitWall { id, at }, cx);
                            }
                        },
                    )))
                    .child(hint("Hold Shift and drag a round handle to move a corner.", cx)),
            )
            .child(self.delete_section("Delete wall", cx))
            .into_any_element()
    }

    /// Closes an open door and opens a closed one. Returns whether it is a door.
    pub(crate) fn swing_door(&mut self, id: Id, cx: &mut Context<Self>) -> bool {
        let door = self.editor.floor().opening(id).filter(|o| o.kind == OpeningKind::Door);
        let Some(closed) = door.map(|o| !o.closed) else { return false };
        let command = Command::UpdateOpening {
            id,
            wall: None,
            offset: None,
            width: None,
            height: None,
            sill: None,
            flip_hinge: None,
            flip_side: None,
            closed: Some(closed),
            frame: None,
            leaf: None,
            strip: None,
        };
        self.run(command, cx);
        true
    }

    /// Materials of a door or window.
    fn finish_sections(&self, o: &roomio_core::Opening, cx: &mut Context<Self>) -> Vec<Section> {
        let id = o.id;
        let change = move |part: usize, key: String| {
            let pick = |i| (part == i).then(|| key.clone());
            Command::UpdateOpening {
                id,
                wall: None,
                offset: None,
                width: None,
                height: None,
                sill: None,
                flip_hinge: None,
                flip_side: None,
                closed: None,
                frame: pick(0),
                leaf: pick(1),
                strip: pick(2),
            }
        };
        let standard = roomio_core::Opening::FINISH.to_string();
        let frame = ("Frame", "frame", 0, o.frame.as_ref().or(Some(&standard)));
        let leaf = ("Door leaf", "leaf", 1, o.leaf.as_ref().or(Some(&standard)));
        let strip = ("Strip beside the handle", "strip", 2, o.strip.as_ref());
        let parts = match o.kind {
            OpeningKind::Door => vec![leaf, frame, strip],
            OpeningKind::Window => vec![frame],
            OpeningKind::Opening => vec![],
        };
        let sections = parts.into_iter().map(|(title, key, part, now)| {
            let pick = Self::picker(cx, move |key| change(part, key));
            Section::new(title).child(self.swatches(key, now, pick, cx)).when(
                part == 2 && now.is_some(),
                |s| {
                    s.child(button("no-strip").label("Remove strip").on_click(
                        cx.listener(move |this, _, _, cx| this.run(change(2, String::new()), cx)),
                    ))
                },
            )
        });
        sections.collect()
    }

    fn opening_panel(&self, o: roomio_core::Opening, cx: &mut Context<Self>) -> AnyElement {
        let title = match o.kind {
            OpeningKind::Door => "Door",
            OpeningKind::Window => "Window",
            OpeningKind::Opening => "Opening",
        };
        let flip = move |hinge: bool, side: bool| Command::UpdateOpening {
            id: o.id,
            wall: None,
            offset: None,
            width: None,
            height: None,
            sill: None,
            flip_hinge: hinge.then_some(!o.flip_hinge),
            flip_side: side.then_some(!o.flip_side),
            closed: None,
            frame: None,
            leaf: None,
            strip: None,
        };
        let swing = if o.closed { "Open door" } else { "Close door" };
        div()
            .child(
                Section::new(title)
                    .child(self.row("Width", Prop::OpeningWidth, cx))
                    .child(self.row("Height", Prop::OpeningHeight, cx))
                    .child(self.row("Above floor", Prop::OpeningSill, cx))
                    .child(self.row("From wall end", Prop::OpeningOffset, cx))
                    .when(o.kind == OpeningKind::Door, |s| {
                        s.child(button("swing").label(swing).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.swing_door(o.id, cx);
                            },
                        )))
                        .child(
                            div()
                                .flex()
                                .gap(space::S)
                                .child(button("hinge").label("Swap hinge").on_click(cx.listener(
                                    move |this, _, _, cx| this.run(flip(true, false), cx),
                                )))
                                .child(button("side").label("Swap side").on_click(cx.listener(
                                    move |this, _, _, cx| this.run(flip(false, true), cx),
                                ))),
                        )
                    }),
            )
            .children(self.finish_sections(&o, cx))
            .child(self.delete_section(format!("Delete {}", title.to_lowercase()), cx))
            .into_any_element()
    }

    fn item_panel(&self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.editor.floor().item(id).cloned() else {
            return div().into_any_element();
        };
        let set = Self::picker(cx, move |key| Command::UpdateItem {
            id,
            at: None,
            rotation: None,
            flipped: None,
            size: None,
            elevation: None,
            name: None,
            material: Some(key),
            light: None,
        });
        let original = set.clone();
        let has_override = item.material.is_some();
        let project = self.editor.project();
        let light = project.light(&item);
        let elevation = if project.hangs(&item) { "Below ceiling" } else { "Above floor" };
        let usual = project.model(&item.model).and_then(|m| m.light).unwrap_or(Model::LIGHT);
        div()
            .child(
                Section::new("Furniture")
                    .child(self.row("Name", Prop::ItemName, cx))
                    .child(self.row("Width", Prop::ItemWidth, cx))
                    .child(self.row("Depth", Prop::ItemDepth, cx))
                    .child(self.row("Height", Prop::ItemHeight, cx))
                    .child(self.row("Rotation", Prop::ItemRotation, cx))
                    .child(self.row(elevation, Prop::ItemElevation, cx))
                    .child(self.item_buttons(cx)),
            )
            .child(
                Section::new("Material")
                    .when(has_override, |s| {
                        s.action(
                            button("original")
                                .ghost()
                                .label("Use original")
                                .on_click(move |_, _, cx| original("", cx)),
                        )
                    })
                    .child(self.swatches("item", item.material.as_ref(), set, cx)),
            )
            .children(light.map(|light| {
                let (label, other) = match light {
                    l if l > 0.0 => ("Switch off", 0.0),
                    _ => ("Switch on", usual),
                };
                Section::new("Light")
                    .child(self.row("Brightness", Prop::ItemLight, cx))
                    .child(button("switch").label(label).on_click(
                        cx.listener(move |this, _, _, cx| this.run(set_light(id, other), cx)),
                    ))
                    .child(hint("Lamps shine in the evening and at night.", cx))
            }))
            .child(self.delete_section("Delete furniture", cx))
            .into_any_element()
    }

    fn item_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap(space::S)
            .child(button("turn").label("Turn 90°").on_click(cx.listener(|this, _, _, cx| {
                this.editor.turn_selection();
                cx.notify();
            })))
            .child(button("flip").label("Flip").on_click(cx.listener(|this, _, _, cx| {
                this.editor.flip_selection();
                cx.notify();
            })))
            .child(button("copy").label("Duplicate").on_click(cx.listener(|this, _, _, cx| {
                this.editor.duplicate_selection();
                cx.notify();
            })))
    }

    /// For several things at once.
    fn group_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let floor = self.editor.floor();
        let ids = self.editor.selection();
        let items: Vec<_> = ids.iter().filter_map(|id| floor.item(*id)).collect();
        // Shown as picked only when all of them have it.
        let material = items.first().and_then(|i| i.material.as_ref());
        let material = material.filter(|m| items.iter().all(|i| i.material.as_ref() == Some(m)));
        let this = cx.entity();
        let set: Pick = Rc::new(move |key, cx| {
            this.update(cx, |this, cx| {
                this.editor.set_material(key);
                cx.notify();
            })
        });
        let original = set.clone();
        div()
            .child(
                Section::new(format!("{} selected", ids.len()))
                    .when(!items.is_empty(), |s| s.child(self.item_buttons(cx)))
                    .child(hint("Ctrl+click adds something or takes it out again.", cx)),
            )
            .when(!items.is_empty(), |d| {
                let changed = items.iter().any(|i| i.material.is_some());
                d.child(
                    Section::new("Material of the furniture")
                        .when(changed, |s| {
                            s.action(
                                button("original")
                                    .ghost()
                                    .label("Use original")
                                    .on_click(move |_, _, cx| original("", cx)),
                            )
                        })
                        .child(self.swatches("group", material, set, cx)),
                )
            })
            .child(self.delete_section("Delete all of these", cx))
            .into_any_element()
    }

    fn delete_section(
        &self,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().p(space::M).child(button("delete").danger().outline().label(label).on_click(
            cx.listener(|this, _, _, cx| {
                this.editor.delete_selection();
                cx.notify();
            }),
        ))
    }

    /// Turns a picked material key into a command and runs it.
    fn picker(cx: &Context<Self>, build: impl Fn(String) -> Command + 'static) -> Pick {
        let this = cx.entity();
        Rc::new(move |key, cx| this.update(cx, |this, cx| this.run(build(key.to_string()), cx)))
    }

    /// A grid of material chips.
    fn swatches(
        &self,
        id: &'static str,
        selected: Option<&String>,
        on_pick: Pick,
        cx: &App,
    ) -> gpui::Div {
        let p = palette(cx);
        let units = self.editor.project().units;
        let materials: Vec<Material> = self.editor.project().all_materials().cloned().collect();
        let name = materials.iter().find(|m| Some(&m.key) == selected).map(|m| m.name.clone());
        div()
            .flex()
            .flex_col()
            .gap(space::S)
            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                materials.into_iter().enumerate().map(|(i, m)| {
                    let chosen = Some(&m.key) == selected;
                    let on_pick = on_pick.clone();
                    let label: SharedString = m.name.clone().into();
                    let (shown, texture) = (m.clone(), self.texture(&m));
                    div()
                        .id((id, i))
                        .size(chrome::SWATCH)
                        .rounded(chrome::RADIUS)
                        .border_1()
                        .border_color(p.line)
                        .when(chosen, |d| d.border_2().border_color(p.accent_line))
                        .cursor_pointer()
                        .overflow_hidden()
                        .aria_label(label)
                        .tooltip(move |w, cx| {
                            let (m, texture) = (shown.clone(), texture.clone());
                            Tooltip::element(move |_, cx| close_up(&m, texture.clone(), units, cx))
                                .build(w, cx)
                        })
                        .child(self.chip(&m))
                        .on_click(move |_, _, cx| on_pick(&m.key, cx))
                }),
            ))
            .children(name.map(|n| hint(n, cx)))
    }
}

/// A material large enough to judge it, shown over the one pointed at.
fn close_up(
    m: &Material,
    texture: Option<Arc<RenderImage>>,
    units: UnitSystem,
    cx: &App,
) -> AnyElement {
    let covers = texture.is_some().then(|| format!("{} wide", units.length(m.tile)));
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .py(space::XS)
        .child(
            div()
                .size(chrome::CLOSE_UP)
                .rounded(chrome::RADIUS)
                .overflow_hidden()
                .border_1()
                .border_color(palette(cx).line)
                .child(material_picture(m, texture, 1.0)),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .gap(space::S)
                .child(m.name.clone())
                .children(covers.map(|c| hint(c, cx))),
        )
        .into_any_element()
}

fn set_light(id: Id, lumens: f64) -> Command {
    Command::UpdateItem {
        id,
        at: None,
        rotation: None,
        flipped: None,
        size: None,
        elevation: None,
        name: None,
        material: None,
        light: Some(lumens),
    }
}
