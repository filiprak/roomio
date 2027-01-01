//! Shows every token and component. `gallery --dark` starts in the dark theme,
//! `gallery --shot out.png` renders it offscreen instead of opening a window.
use gpui::*;
use gpui_component::{
    ActiveTheme, Root, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    slider::{Slider, SliderState},
    switch::Switch,
};
use roomio_ui::*;

struct Gallery {
    dark: bool,
    tool: usize,
    view: usize,
    on: bool,
    width: Entity<InputState>,
    sun: Entity<SliderState>,
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let swatches = [
            ("surface", p.surface),
            ("sunken", p.sunken),
            ("line", p.line),
            ("ink", p.ink),
            ("ink soft", p.ink_soft),
            ("accent", p.accent),
            ("accent line", p.accent_line),
            ("danger", p.danger),
            ("ok", p.ok),
            ("paper", p.paper),
            ("wall", p.wall),
            ("room", p.room),
            ("selected", p.room_selected),
            ("furniture", p.furniture),
            ("glass", p.glass),
        ];
        let tools = [
            (IconName::MousePointer2, "Select", "V"),
            (IconName::Square, "Draw room", "R"),
            (IconName::PenLine, "Draw wall", "W"),
            (IconName::DoorOpen, "Add door", "D"),
            (IconName::AppWindow, "Add window", "N"),
            (IconName::Ruler, "Measure", "M"),
        ];
        div()
            .size_full()
            .flex()
            .bg(p.paper)
            .text_color(p.ink)
            .font_family(cx.theme().font_family.clone())
            .text_size(text::BODY)
            .child(div().flex().flex_col().gap(space::XS).p(space::XS).bg(p.surface).children(
                tools.into_iter().enumerate().map(|(i, (icon, label, key))| {
                    ToolButton::new(("tool", i), icon, label)
                        .shortcut(key)
                        .active(self.tool == i)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.tool = i;
                            cx.notify();
                        }))
                }),
            ))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(space::XL)
                    .p(space::XL)
                    .child(
                        div()
                            .flex()
                            .gap(space::L)
                            .items_center()
                            .child(
                                Segmented::new("view", ["Plan", "Split", "3D"], self.view)
                                    .on_select(
                                        cx.listener(|this, i: &usize, _, cx| {
                                            this.view = *i;
                                            cx.notify();
                                        })
                                        .into_select(),
                                    ),
                            )
                            .child(Button::new("dark").small().label("Switch theme").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.dark = !this.dark;
                                    set_dark(this.dark, cx);
                                }),
                            )),
                    )
                    .child(div().flex().flex_wrap().gap(space::M).children(swatches.map(
                        |(name, color)| {
                            div()
                                .w(px(84.0))
                                .text_size(text::LABEL)
                                .text_color(p.ink_soft)
                                .child(
                                    div()
                                        .h(px(44.0))
                                        .mb(space::XS)
                                        .rounded(chrome::RADIUS)
                                        .border_1()
                                        .border_color(p.line)
                                        .bg(color),
                                )
                                .child(name)
                        },
                    )))
                    .child(div().text_size(text::TITLE).child("Title: Living room, 24.6 m²"))
                    .child("Body: Wall length 3.50 m")
                    .child(hint("Label: Click to place the first corner.", cx)),
            )
            .child(
                div()
                    .w(chrome::PANEL_WIDTH)
                    .bg(p.surface)
                    .border_l_1()
                    .border_color(p.line)
                    .child(
                        Section::new("Wall")
                            .child(field("Thickness", Input::new(&self.width).small(), cx))
                            .child(field("Sun height", Slider::new(&self.sun), cx))
                            .child(field(
                                "Load-bearing",
                                Switch::new("on").small().checked(self.on).on_click(cx.listener(
                                    |this, v: &bool, _, cx| {
                                        this.on = *v;
                                        cx.notify();
                                    },
                                )),
                                cx,
                            )),
                    )
                    .child(
                        Section::new("Buttons").child(
                            div()
                                .flex()
                                .gap(space::S)
                                .child(Button::new("a").small().primary().label("Save version"))
                                .child(Button::new("b").small().label("Cancel"))
                                .child(Button::new("c").small().danger().label("Delete")),
                        ),
                    ),
            )
    }
}

/// Adapts `cx.listener` (which passes `&T`) to `Segmented` (which passes `usize`).
trait IntoSelect {
    fn into_select(self) -> impl Fn(usize, &mut Window, &mut App) + 'static;
}
impl<F: Fn(&usize, &mut Window, &mut App) + 'static> IntoSelect for F {
    fn into_select(self) -> impl Fn(usize, &mut Window, &mut App) + 'static {
        move |i, w, cx| self(&i, w, cx)
    }
}

fn build(dark: bool, window: &mut Window, cx: &mut App) -> Entity<Root> {
    let view = cx.new(|cx| Gallery {
        dark,
        tool: 1,
        view: 1,
        on: true,
        width: cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            s.set_value("12 cm", window, cx);
            s
        }),
        sun: cx.new(|_| SliderState::new().min(0.0).max(90.0).default_value(40.0)),
    });
    cx.new(|cx| Root::new(view, window, cx))
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dark = args.iter().any(|a| a == "--dark");
    let window_size = size(px(1000.0), px(560.0));
    if let Some(i) = args.iter().position(|a| a == "--shot") {
        let mut shot = testing::Offscreen::open(window_size, move |window, cx| {
            set_dark(dark, cx);
            build(dark, window, cx)
        })?;
        shot.screenshot()?.save(&args[i + 1])?;
        return Ok(());
    }
    gpui_platform::application().with_assets(Assets).run(move |cx| {
        roomio_ui::init(cx);
        set_dark(dark, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, window_size, cx)),
            titlebar: Some(TitlebarOptions {
                title: Some("Roomio gallery".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| build(dark, window, cx)).detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
