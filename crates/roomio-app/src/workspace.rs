//! The main window: toolbars, the plan, side panels and keyboard handling.

use crate::editor::{Editor, Tool};
use crate::inspector::Fields;
use crate::plan;
use gpui::{
    AnyElement, AppContext, Bounds, Context, CursorStyle, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathPromptOptions, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Root, Sizable, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    notification::Notification,
    scroll::ScrollableElement,
};
use roomio_core::{Command, OpeningKind, Project, Pt, pt};
use roomio_store::{Entry, Store};
use roomio_ui::{IconName, Section, Segmented, ToolButton, chrome, hint, palette, space, text};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Design,
    History,
}

pub struct Workspace {
    pub(crate) editor: Editor,
    pub(crate) focus: FocusHandle,
    pub(crate) fields: Fields,
    panel: Panel,
    library: bool,
    dark: bool,
    /// Where the plan is in the window.
    plan_bounds: Bounds<Pixels>,
    /// The first time the plan gets its size it also gets a sensible view.
    fitted: bool,
    space: bool,
    version_name: Entity<InputState>,
    _events: Vec<gpui::Subscription>,
}

impl Workspace {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let version_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name, e.g. Open kitchen"));
        let enter = cx.subscribe_in(&version_name, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_version(window, cx);
            }
        });
        // Edits made by the CLI, or another window, show up by themselves.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.editor.refresh() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            editor: Editor::new(store),
            focus,
            fields: Fields::default(),
            panel: Panel::Design,
            library: false,
            dark: false,
            plan_bounds: Bounds::default(),
            fitted: false,
            space: false,
            version_name,
            _events: vec![enter],
        }
    }

    /// Applies one command, as from a button.
    pub(crate) fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        self.editor.commit(vec![command]);
        cx.notify();
    }

    fn tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.set_tool(tool);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        self.editor.with_store(Store::undo);
        cx.notify();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        self.editor.with_store(Store::redo);
        cx.notify();
    }

    fn save_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.version_name.read(cx).value().to_string();
        if self.editor.with_store(|s| s.save_version(&name)).is_some() {
            self.version_name.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    // Files

    fn open_store(&mut self, store: Store, cx: &mut Context<Self>) {
        crate::recent::remember(store.path());
        self.editor = Editor::new(store);
        self.fields = Fields::default();
        self.fitted = false;
        cx.notify();
    }

    fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.editor.store.path().parent().unwrap_or(Path::new(".")).to_path_buf();
        let answer = cx.prompt_for_new_path(&dir, Some("home.roomio"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = answer.await else { return };
            if path.extension().is_none() {
                path.set_extension("roomio");
            }
            let name = crate::recent::project_name(&path);
            let store = Store::create(&path, Project::new(name));
            let _ = this.update_in(cx, |this, window, cx| this.show_store(store, window, cx));
        })
        .detach();
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this
                .update_in(cx, |this, window, cx| this.show_store(Store::open(path), window, cx));
        })
        .detach();
    }

    fn show_store(
        &mut self,
        store: roomio_store::Result<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match store {
            Ok(store) => self.open_store(store, cx),
            Err(e) => window.push_notification(Notification::error(e.to_string()), cx),
        }
    }

    // Input on the plan

    fn on_plan(&self, p: Point<Pixels>) -> Pt {
        let p = p - self.plan_bounds.origin;
        pt(f32::from(p.x) as f64, f32::from(p.y) as f64)
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let pan = e.button == MouseButton::Middle || self.space;
        self.editor.pointer_down(self.on_plan(e.position), pan);
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let busy = e.pressed_button.is_some();
        // Selecting shows nothing until something is dragged.
        if busy || (self.editor.tool != Tool::Select && self.plan_bounds.contains(&e.position)) {
            self.editor.pointer_move(self.on_plan(e.position));
            cx.notify();
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.pointer_up(self.on_plan(e.position));
        self.report(window, cx);
        cx.notify();
    }

    /// Problems while drawing live in the status bar; one that stopped a
    /// finished edit deserves more attention.
    fn report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(problem) = self.editor.problem.take() {
            window.push_notification(Notification::warning(problem), cx);
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let at = self.on_plan(e.position);
        match e.delta {
            // A wheel zooms; two fingers on a touchpad move, or zoom with Ctrl.
            ScrollDelta::Lines(d) => self.editor.view.zoom(1.15f64.powf(d.y as f64), at),
            ScrollDelta::Pixels(d) if e.modifiers.secondary(cx) => {
                self.editor.view.zoom(1.005f64.powf(f32::from(d.y) as f64), at)
            }
            ScrollDelta::Pixels(d) => {
                self.editor.view.pan(pt(f32::from(d.x) as f64, f32::from(d.y) as f64))
            }
        }
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let arrow = match key {
            "left" => Some(pt(-1.0, 0.0)),
            "right" => Some(pt(1.0, 0.0)),
            "up" => Some(pt(0.0, -1.0)),
            "down" => Some(pt(0.0, 1.0)),
            _ => None,
        };
        if m.secondary(cx) {
            match key {
                "z" if m.shift => self.redo(cx),
                "z" => self.undo(cx),
                "y" => self.redo(cx),
                "d" => self.editor.duplicate_selection(),
                "n" => self.new_file(window, cx),
                "o" => self.open_file(window, cx),
                _ => return,
            }
        } else if let Some(direction) = arrow {
            self.editor.nudge(direction, m.shift);
            self.report(window, cx);
        } else {
            let typed = e.keystroke.key_char.as_deref().and_then(|s| s.chars().next());
            match key {
                "escape" => self.editor.escape(),
                "enter" => self.editor.enter(),
                "backspace" if self.editor.backspace() => {}
                "delete" | "backspace" => self.editor.delete_selection(),
                "space" if self.editor.typed.is_empty() => self.space = true,
                _ if typed.is_some_and(|c| self.editor.type_char(c)) => {}
                "v" => self.editor.set_tool(Tool::Select),
                "r" => self.editor.set_tool(Tool::Room),
                "w" => self.editor.set_tool(Tool::Wall),
                "d" => self.editor.set_tool(Tool::Opening(OpeningKind::Door)),
                "n" => self.editor.set_tool(Tool::Opening(OpeningKind::Window)),
                "o" => self.editor.set_tool(Tool::Opening(OpeningKind::Opening)),
                "f" => self.library = !self.library,
                "t" => self.editor.turn_selection(),
                "g" => self.editor.grid = !self.editor.grid,
                "0" => self.editor.zoom_to_fit(),
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    // Parts of the window

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (can_undo, can_redo) = self.editor.store.can_step().unwrap_or_default();
        let project = self.editor.project();
        let floors: Vec<_> = project.floors.iter().map(|f| (f.id, f.name.clone())).collect();
        let this = cx.entity();
        let menu = Button::new("menu")
            .ghost()
            .small()
            .label(project.name.clone())
            .dropdown_caret(true)
            .dropdown_menu({
                let this = this.clone();
                move |menu, _, _| {
                    let item =
                        |label: &'static str, f: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                            let this = this.clone();
                            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                this.update(cx, |t, cx| f(t, window, cx))
                            })
                        };
                    menu.item(item("New project…", Self::new_file))
                        .item(item("Open project…", Self::open_file))
                        .separator()
                        .item(item("Switch light and dark", |this, _, cx| {
                            this.dark = !this.dark;
                            roomio_ui::set_dark(this.dark, cx);
                        }))
                }
            });
        let current = self.editor.floor().id;
        let floor_menu = Button::new("floors")
            .ghost()
            .small()
            .label(self.editor.floor().name.clone())
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                for (id, name) in floors.iter().rev().cloned() {
                    let this = this.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(id == current).on_click(
                        move |_, _, cx| {
                            this.update(cx, |t, cx| {
                                t.editor.set_floor(id);
                                cx.notify();
                            })
                        },
                    ));
                }
                let this = this.clone();
                menu.separator().item(PopupMenuItem::new("Add floor").on_click(move |_, _, cx| {
                    this.update(cx, |t, cx| {
                        let add = Command::AddFloor { name: None, height: None };
                        if let Some(id) = t.editor.commit(vec![add]).first() {
                            t.editor.set_floor(*id);
                        }
                        cx.notify();
                    })
                }))
            });
        TitleBar::new().h(chrome::BAR).bg(p.surface).child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap(space::XS)
                .child(menu)
                .child(floor_menu)
                .child(
                    ToolButton::new("undo", IconName::Undo2, "Undo")
                        .shortcut("Ctrl+Z")
                        .disabled(!can_undo)
                        .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                )
                .child(
                    ToolButton::new("redo", IconName::Redo2, "Redo")
                        .shortcut("Ctrl+Shift+Z")
                        .disabled(!can_redo)
                        .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                ),
        )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let door = Tool::Opening(OpeningKind::Door);
        let window = Tool::Opening(OpeningKind::Window);
        let opening = Tool::Opening(OpeningKind::Opening);
        let tools = [
            (IconName::MousePointer2, "Select and move", "V", Tool::Select),
            (IconName::SquareDashed, "Draw room", "R", Tool::Room),
            (IconName::PenLine, "Draw walls", "W", Tool::Wall),
            (IconName::DoorOpen, "Add door", "D", door),
            (IconName::Grid2x2, "Add window", "N", window),
            (IconName::RectangleVertical, "Add opening", "O", opening),
        ];
        let buttons = tools.into_iter().enumerate().map(|(i, (icon, label, key, tool))| {
            ToolButton::new(("tool", i), icon, label)
                .shortcut(key)
                .active(self.editor.tool == tool)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.tool(tool.clone(), window, cx)),
                )
        });
        let buttons: Vec<_> = buttons.collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(space::XS)
            .p(space::XS)
            .bg(p.surface)
            .border_r_1()
            .border_color(p.line)
            .children(buttons)
            .child(
                ToolButton::new("furniture", IconName::Sofa, "Furniture")
                    .shortcut("F")
                    .active(self.library || matches!(self.editor.tool, Tool::Place(_)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.library = !this.library;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                ToolButton::new("fit", IconName::Maximize, "Show everything")
                    .shortcut("0")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor.zoom_to_fit();
                        cx.notify();
                    })),
            )
    }

    fn library_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let units = self.editor.project().units;
        let models: Vec<_> = self.editor.project().all_models().cloned().collect();
        let rows = models.into_iter().enumerate().map(|(i, m)| {
            let active = self.editor.tool == Tool::Place(m.key.clone());
            let [w, d, h] = m.size.map(|v| units.length(v));
            div()
                .id(("model", i))
                .p(space::S)
                .rounded(chrome::RADIUS)
                .cursor_pointer()
                .when(active, |d| d.bg(p.accent).text_color(p.on_accent))
                .when(!active, |d| d.hover(|s| s.bg(p.sunken)))
                .child(div().child(m.name))
                .child(
                    div()
                        .text_size(text::LABEL)
                        .when(!active, |d| d.text_color(p.ink_soft))
                        .child(format!("{w} × {d} × {h}")),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.tool(Tool::Place(m.key.clone()), window, cx)
                }))
        });
        let rows: Vec<_> = rows.collect();
        div()
            .w(px(220.0))
            .flex_none()
            .bg(p.surface)
            .border_r_1()
            .border_color(p.line)
            .child(
                Section::new("Furniture")
                    .child(hint("Choose a piece, then click on the plan to place it.", cx))
                    .children(rows),
            )
            .into_any_element()
    }

    fn plan_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let shapes = plan::draw(&self.editor, p);
        let this = cx.entity();
        let cursor = match &self.editor.tool {
            _ if self.editor.is_panning() => CursorStyle::ClosedHand,
            _ if self.space => CursorStyle::OpenHand,
            Tool::Select => CursorStyle::Arrow,
            _ => CursorStyle::Crosshair,
        };
        let empty = self.editor.floor().walls.is_empty() && self.editor.tool == Tool::Select;
        div()
            .id("plan")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(|this, e, _, cx| this.scroll(e, cx)))
            .child(
                canvas(
                    {
                        let this = this.clone();
                        move |bounds, window, cx| {
                            if this.read(cx).plan_bounds != bounds || !this.read(cx).fitted {
                                window.defer(cx, move |_, cx| {
                                    this.update(cx, |this, cx| this.plan_resized(bounds, cx))
                                });
                            }
                        }
                    },
                    move |bounds, _, window, cx| {
                        plan::paint(&shapes, p.paper, bounds, window, cx);
                        // Dragging continues outside the plan, so listen window-wide.
                        window.on_mouse_event({
                            let this = this.clone();
                            move |e: &MouseMoveEvent, phase, _, cx| {
                                if phase.bubble() {
                                    this.update(cx, |this, cx| this.mouse_move(e, cx));
                                }
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                            if phase.bubble() {
                                this.update(cx, |this, cx| this.mouse_up(e, window, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(empty, |d| {
                d.child(
                    div().absolute().size_full().flex().items_center().justify_center().child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(space::M)
                            .p(space::XL)
                            .rounded(px(10.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.line)
                            .child(div().text_size(text::TITLE).child("Start with a room"))
                            .child(hint("Drag out its walls, then add doors and windows.", cx))
                            .child(Button::new("start").primary().label("Draw room").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.tool(Tool::Room, window, cx)
                                }),
                            )),
                    ),
                )
            })
    }

    fn plan_resized(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        // Opening a panel must not move the plan under the pointer.
        let middle = |b: Bounds<Pixels>| {
            let c = b.center();
            pt(f32::from(c.x) as f64, f32::from(c.y) as f64)
        };
        self.editor.view.pan(middle(self.plan_bounds) - middle(bounds));
        self.plan_bounds = bounds;
        let size = bounds.size;
        self.editor.resize(pt(f32::from(size.width) as f64, f32::from(size.height) as f64));
        if !self.fitted {
            self.fitted = true;
            self.editor.zoom_to_fit();
        }
        cx.notify();
    }

    fn side_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let this = cx.entity();
        let tabs = Segmented::new("panel", ["Design", "History"], self.panel as usize)
            .fill()
            .on_select(move |i, _, cx| {
                this.update(cx, |this, cx| {
                    this.panel = if i == 0 { Panel::Design } else { Panel::History };
                    cx.notify();
                })
            });
        let content = match self.panel {
            Panel::Design => self.inspector(cx),
            Panel::History => self.history_panel(cx),
        };
        div()
            .w(chrome::PANEL_WIDTH)
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.line)
            .child(div().p(space::M).pb_0().child(tabs))
            .child(div().flex_1().min_h_0().overflow_y_scrollbar().child(content))
    }

    fn history_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.editor.store;
        let versions = store.history(true, 100).unwrap_or_default();
        let edits = store.history(false, 60).unwrap_or_default();
        let none = versions.is_empty();
        div()
            .child(
                Section::new("Versions")
                    .child(Input::new(&self.version_name).small())
                    .child(Button::new("save").small().primary().label("Save version").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.save_version(window, cx);
                            this.report(window, cx);
                        }),
                    ))
                    .when(none, |s| {
                        s.child(hint(
                            "Everything is saved as you go. Name a version to find it again later.",
                            cx,
                        ))
                    })
                    .children(versions.into_iter().map(|e| self.history_row("version", e, cx))),
            )
            .child(
                Section::new("Recent edits")
                    .children(edits.into_iter().map(|e| self.history_row("edit", e, cx))),
            )
            .into_any_element()
    }

    fn history_row(&self, kind: &'static str, e: Entry, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let id = e.id;
        let title = if kind == "version" { e.name.unwrap_or(e.label) } else { e.label };
        div()
            .flex()
            .items_center()
            .gap(space::S)
            .min_h(px(34.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(title))
                    .child(hint(age(e.time), cx)),
            )
            .child(if e.is_current {
                div().text_size(text::LABEL).text_color(p.ok).child("Current").into_any_element()
            } else {
                Button::new((kind, id as usize))
                    .small()
                    .ghost()
                    .label("Restore")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.editor.with_store(|s| s.restore(id));
                        this.report(window, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let drawing = self.editor.start.is_some();
        let help = match &self.editor.tool {
            Tool::Select if self.editor.selection.is_some() => {
                "Drag to move. Arrow keys nudge, Delete removes, Ctrl+Z undoes."
            }
            Tool::Select => {
                "Click something to change it. Scroll to zoom, hold Space to move around."
            }
            Tool::Room if drawing => "Click the opposite corner, or type a size like 400x350.",
            Tool::Room => "Click the first corner of the room.",
            Tool::Wall if drawing => "Click where the wall ends, or type its length. Esc stops.",
            Tool::Wall => "Click where the wall starts.",
            Tool::Opening(_) => "Click on a wall to place it.",
            Tool::Place(_) => "Click where it should stand. Near a wall it turns its back to it.",
        };
        let (message, color) = match &self.editor.problem {
            Some(problem) => (problem.clone(), p.danger),
            None => (help.to_string(), p.ink_soft),
        };
        let zoom = self.editor.view.scale * 1000.0;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(space::L)
            .h(chrome::STATUS)
            .px(space::M)
            .bg(p.surface)
            .border_t_1()
            .border_color(p.line)
            .text_size(text::LABEL)
            .text_color(color)
            .child(div().truncate().child(message))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(space::L)
                    .text_color(p.ink_soft)
                    .child(if self.editor.grid { "Grid on (G)" } else { "Grid off (G)" })
                    .child(format!("{zoom:.0} px/m"))
                    .child("All changes saved"),
            )
    }
}

fn age(time: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match now - time {
        s if s < 60 => "Just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_fields(window, cx);
        let p = palette(cx);
        let library = self.library.then(|| self.library_panel(cx));
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, e: &gpui::KeyUpEvent, _, cx| {
                if e.keystroke.key == "space" {
                    this.space = false;
                    cx.notify();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.paper)
            .text_color(p.ink)
            .text_size(text::BODY)
            .font_family(cx.theme().font_family.clone())
            .child(self.title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.toolbar(cx))
                    .children(library)
                    .child(self.plan_view(cx))
                    .child(self.side_panel(cx)),
            )
            .child(self.status_bar(cx))
    }
}

/// Builds the window content around a project file.
pub fn open(store: Store, window: &mut Window, cx: &mut gpui::App) -> Entity<Root> {
    crate::recent::remember(store.path());
    let view = cx.new(|cx| Workspace::new(store, window, cx));
    cx.new(|cx| Root::new(view, window, cx))
}

/// Opens `path`, creating the project if there is none yet.
pub fn open_or_create(path: PathBuf) -> roomio_store::Result<Store> {
    if path.exists() {
        Store::open(path)
    } else {
        let name = crate::recent::project_name(&path);
        Store::create(path, Project::new(name))
    }
}
