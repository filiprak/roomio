//! The settings dialog. Choices apply and are saved at once.

use crate::workspace::Workspace;
use gpui::{
    AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, div, prelude::FluentBuilder,
};
use gpui_component::{
    WindowExt,
    input::{InputEvent, InputState},
    notification::Notification,
    slider::{SliderEvent, SliderState},
};
use roomio_core::{Command, UnitSystem};
use roomio_store::{Settings, Theme};
use roomio_ui::{Segmented, chrome, field, hint, input, slider, space, switch, text};

/// Choices for the resolution of realistic light, in percent.
const RESOLUTIONS: [u32; 4] = [25, 50, 75, 100];

struct SettingsView {
    workspace: Entity<Workspace>,
    eye_height: Entity<InputState>,
    /// The height last put into the input by us.
    shown: String,
    fov: Entity<SliderState>,
    _events: [Subscription; 3],
}

impl SettingsView {
    fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let eye_height = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.show_height(window, cx);
            this.show_fov(window, cx);
            cx.notify();
        });
        let typed = cx.subscribe_in(&eye_height, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.height_done(window, cx);
            }
        });
        let (low, high) = Settings::FOVS.into_inner();
        let fov = cx.new(|_| SliderState::new().min(low as f32).max(high as f32).step(1.0));
        let slid = cx.subscribe_in(&fov, window, |this, _, event, window, cx| {
            let SliderEvent::Change(value) = event else { return };
            let fov = value.end().round() as u32;
            this.workspace.update(cx, |w, cx| {
                if w.settings.fov != fov {
                    w.change_settings(|s| s.fov = fov, window, cx);
                }
            });
        });
        let _events = [changes, typed, slid];
        Self { workspace, eye_height, shown: String::new(), fov, _events }
    }

    /// Brings the slider in line with the settings.
    fn show_fov(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fov = self.workspace.read(cx).settings.fov as f32;
        if self.fov.read(cx).value().end() != fov {
            self.fov.update(cx, |s, cx| s.set_value(fov, window, cx));
        }
    }

    /// Brings the text field in line with the settings and units.
    fn show_height(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let units = workspace.editor.project().units;
        let text = units.length(workspace.settings.eye_height);
        if self.shown != text {
            self.eye_height.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
            self.shown = text;
        }
    }

    fn height_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.eye_height.read(cx).value().to_string();
        if text == self.shown {
            return;
        }
        let units = self.workspace.read(cx).editor.project().units;
        let (low, high) = Settings::EYE_HEIGHTS.into_inner();
        let height = units.parse_length(&text).map_err(|e| e.to_string()).and_then(|h| {
            let range =
                || format!("Choose between {} and {}", units.length(low), units.length(high));
            Settings::EYE_HEIGHTS.contains(&h).then_some(h).ok_or_else(range)
        });
        match height {
            Ok(h) => self
                .workspace
                .update(cx, |w, cx| w.change_settings(|s| s.eye_height = h, window, cx)),
            Err(problem) => window.push_notification(Notification::error(problem), cx),
        }
        // Whatever happened, show what counts now.
        self.shown.clear();
        self.show_height(window, cx);
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let Settings { theme, grid, outlines, realistic, light_resolution, fov, .. } =
            workspace.settings.clone();
        let units = workspace.editor.project().units;
        let this = self.workspace.clone();
        let theme = Segmented::new("theme", ["Light", "Dark"], theme as usize).fill().on_select(
            move |i, window, cx| {
                let theme = [Theme::Light, Theme::Dark][i];
                this.update(cx, |w, cx| w.change_settings(|s| s.theme = theme, window, cx));
            },
        );
        let this = self.workspace.clone();
        let grid = switch("grid").checked(grid).on_click(move |on, window, cx| {
            this.update(cx, |w, cx| w.change_settings(|s| s.grid = *on, window, cx));
        });
        let this = self.workspace.clone();
        let outlines = switch("outlines").checked(outlines).on_click(move |on, window, cx| {
            this.update(cx, |w, cx| w.change_settings(|s| s.outlines = *on, window, cx));
        });
        let this = self.workspace.clone();
        // The command line also takes values in between, which select nothing here.
        let chosen = RESOLUTIONS.iter().position(|r| *r == light_resolution);
        let resolution = Segmented::new(
            "light-resolution",
            RESOLUTIONS.map(|r| format!("{r}%")),
            chosen.unwrap_or(usize::MAX),
        )
        .fill()
        .on_select(move |i, window, cx| {
            let change = |s: &mut Settings| s.light_resolution = RESOLUTIONS[i];
            this.update(cx, |w, cx| w.change_settings(change, window, cx));
        });
        let this = self.workspace.clone();
        let realistic_light =
            switch("realistic").checked(realistic).on_click(move |on, window, cx| {
                this.update(cx, |w, cx| w.change_settings(|s| s.realistic = *on, window, cx));
            });
        let this = self.workspace.clone();
        let units = Segmented::new("units", ["Metric", "Imperial"], units as usize)
            .fill()
            .on_select(move |i, window, cx| {
                let units = Some([UnitSystem::Metric, UnitSystem::Imperial][i]);
                this.update(cx, |w, cx| {
                    w.run(Command::SetProject { name: None, units, facade: None }, cx);
                    w.report(window, cx);
                });
            });
        let fov_row = div()
            .flex()
            .items_center()
            .gap(space::M)
            .child(slider(&self.fov))
            .child(div().flex_none().child(format!("{fov}°")));
        div()
            .flex()
            .flex_col()
            .gap(space::L)
            .text_size(text::BODY)
            .child(
                group("Program")
                    .child(field("Theme", theme, cx))
                    .child(field("Snap to grid", grid, cx))
                    .child(field("3D outlines", outlines, cx))
                    .child(field("Realistic light", realistic_light, cx))
                    .when(realistic, |d| {
                        d.child(field("Light resolution", resolution, cx)).child(hint(
                            "Lower is faster, but still views in 3D are less sharp.",
                            cx,
                        ))
                    })
                    .child(field("Eye height", input(&self.eye_height), cx))
                    .child(hint("When you start to walk in 3D. Q and E change it on the way.", cx))
                    .child(field("Field of view", fov_row, cx))
                    .child(hint("While walking in 3D. Wider shows more of a room.", cx)),
            )
            .child(
                group("This project")
                    .child(field("Units", units, cx))
                    .child(hint("Saved in the project file, and can be undone.", cx)),
            )
    }
}

fn group(title: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(space::S).child(
        div()
            .flex()
            .items_center()
            .h(chrome::CONTROL)
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    )
}

impl Workspace {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dialog gives the focus back to whatever had it before.
        window.focus(&self.focus, cx);
        let workspace = cx.entity();
        let view = cx.new(|cx| SettingsView::new(workspace, window, cx));
        // The window's root may not be changed while this view is.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                view.show_height(window, cx);
                view.show_fov(window, cx);
            });
            window.open_dialog(cx, move |dialog, _, _| {
                // Enter is for the text field, there is nothing to confirm.
                dialog.title("Settings").on_ok(|_, _, _| false).child(view.clone())
            });
        });
    }
}
