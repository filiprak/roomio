//! Roomio-specific components. Anything generic (buttons, inputs, menus,
//! dialogs) comes from `gpui-component`, themed by our tokens.

use crate::{chrome, palette, space, text};
use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, FontWeight, Image, ImageFormat,
    InteractiveElement, IntoElement, ParentElement, Rems, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, rems,
};
use gpui_component::{
    Icon, IconNamed, Sizable,
    button::Button,
    input::{Input, InputState},
    menu::PopupMenuItem,
    slider::{Slider, SliderState},
    switch::Switch,
    tooltip::Tooltip,
};
use std::{
    rc::Rc,
    sync::{Arc, LazyLock},
};

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The program's icon, for the title bar.
pub fn app_icon(window: &Window) -> impl IntoElement {
    type Png = LazyLock<Arc<Image>>;
    fn png(bytes: &[u8]) -> Arc<Image> {
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    }
    static SMALL: Png = LazyLock::new(|| png(include_bytes!("../assets/icon-32.png")));
    static LARGE: Png = LazyLock::new(|| png(include_bytes!("../assets/icon-64.png")));
    // Shrinking an image by more than half makes its edges ragged.
    let icon = if window.scale_factor() > 1.25 { &LARGE } else { &SMALL };
    img((*icon).clone()).size(chrome::APP_ICON).flex_none()
}

/// A button of the height all controls share.
pub fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id).h(chrome::CONTROL).px(space::M).cursor_pointer()
}

/// An on/off switch.
pub fn switch(id: impl Into<ElementId>) -> Switch {
    Switch::new(id).cursor_pointer()
}

/// A bar with a knob, to choose a number by eye.
pub fn slider(state: &Entity<SliderState>) -> Slider {
    Slider::new(state).cursor_pointer()
}

/// A row of a dropdown menu.
pub fn menu_item(label: impl Into<SharedString>) -> PopupMenuItem {
    menu_row(label.into(), rems(0.5))
}

/// A row of a dropdown menu in which some row is checked, which leaves room for
/// the check mark in front of all of them.
pub fn check_item(label: impl Into<SharedString>, checked: bool) -> PopupMenuItem {
    menu_row(label.into(), rems(1.5)).checked(checked)
}

/// `gpui-component` has no way to set the cursor of a menu row, only to fill it.
/// So the content carries the cursor, `before` and behind itself to the row's edges.
fn menu_row(label: SharedString, before: Rems) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |_, _| {
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h(rems(1.625))
            .items_center()
            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(-before)
                    .right(rems(-0.5))
                    .cursor_pointer(),
            )
    })
    .accessibility_label(name)
}

/// A text field of the height all controls share.
pub fn input(state: &Entity<InputState>) -> Input {
    // `Input::h` is something else: it only works on fields with several lines.
    Styled::h(Input::new(state), chrome::CONTROL)
}

/// A square icon button that can be held down, for tool palettes and toolbars.
#[derive(IntoElement)]
pub struct ToolButton {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    shortcut: Option<SharedString>,
    active: bool,
    disabled: bool,
    on_click: Option<Click>,
}

impl ToolButton {
    /// `label` names the action: it is the tooltip and the accessible name.
    pub fn new(
        id: impl Into<ElementId>,
        icon: impl IconNamed,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon: Icon::empty().path(icon.path()),
            label: label.into(),
            shortcut: None,
            active: false,
            disabled: false,
            on_click: None,
        }
    }
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ToolButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let tip: SharedString = match &self.shortcut {
            Some(keys) => format!("{}  ({keys})", self.label).into(),
            None => self.label.clone(),
        };
        div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_center()
            .size(chrome::TOOL)
            .rounded(chrome::RADIUS)
            .text_color(p.ink)
            .aria_label(self.label)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .when(self.active, |d| d.bg(p.accent).text_color(p.on_accent))
            .when(self.disabled, |d| d.opacity(0.35))
            .when(!self.active && !self.disabled, |d| {
                d.hover(|s| s.bg(p.sunken)).active(|s| s.bg(p.line))
            })
            .when_some(self.on_click.filter(|_| !self.disabled), |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
            .child(self.icon.with_size(gpui::px(18.0)))
    }
}

/// A row of mutually exclusive options, e.g. 2D / Split / 3D.
#[derive(IntoElement)]
pub struct Segmented {
    id: SharedString,
    options: Vec<SharedString>,
    selected: usize,
    fill: bool,
    on_select: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Segmented {
    pub fn new<S: Into<SharedString>>(
        id: impl Into<SharedString>,
        options: impl IntoIterator<Item = S>,
        selected: usize,
    ) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(Into::into).collect(),
            selected,
            fill: false,
            on_select: None,
        }
    }
    /// Stretches to the container, sharing the width equally.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
    pub fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        div()
            .flex()
            .h(chrome::CONTROL)
            .p(gpui::px(2.0))
            .gap(gpui::px(2.0))
            .rounded(chrome::RADIUS)
            .bg(p.sunken)
            .text_size(text::LABEL)
            .when(self.fill, |d| d.w_full())
            .children(self.options.into_iter().enumerate().map(|(i, label)| {
                let on_select = self.on_select.clone();
                div()
                    .id(ElementId::NamedInteger(self.id.clone(), i as u64))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(space::M)
                    .rounded(gpui::px(4.0))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .when(self.fill, |d| d.flex_1().px(space::XS))
                    .map(|d| {
                        if i == self.selected {
                            d.bg(p.accent).text_color(p.on_accent).font_weight(FontWeight::MEDIUM)
                        } else {
                            d.text_color(p.ink_soft).hover(|s| s.text_color(p.ink))
                        }
                    })
                    .child(label)
                    .when_some(on_select, |d, f| d.on_click(move |_, w, cx| f(i, w, cx)))
            }))
    }
}

/// A titled block inside a side panel.
#[derive(IntoElement)]
pub struct Section {
    title: SharedString,
    action: Option<AnyElement>,
    children: Vec<AnyElement>,
}

impl Section {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), action: None, children: Vec::new() }
    }
    /// A control at the right of the title.
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.action = Some(el.into_any_element());
        self
    }
}

impl ParentElement for Section {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Section {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(space::S)
            .p(space::M)
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(chrome::CONTROL)
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title)
                    .children(self.action),
            )
            .children(self.children)
    }
}

/// A label with its control on one line.
pub fn field(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(space::S)
        .child(
            div()
                .w(gpui::px(96.0))
                .flex_none()
                .text_size(text::LABEL)
                .text_color(palette(cx).ink_soft)
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// Quiet explanatory text, e.g. what to do in an empty panel.
pub fn hint(message: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div().text_size(text::LABEL).text_color(palette(cx).ink_soft).child(message.into())
}
