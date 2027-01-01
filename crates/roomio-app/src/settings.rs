//! The settings dialog. Choices apply and are saved at once.

use crate::workspace::Workspace;
use gpui::{
    AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, div, prelude::FluentBuilder,
};
use gpui_component::WindowExt;
use roomio_core::{Command, UnitSystem};
use roomio_store::{Settings, Theme};
use roomio_ui::{Segmented, chrome, field, hint, space, switch, text};

/// Choices for the resolution of realistic light, in percent.
const RESOLUTIONS: [u32; 4] = [25, 50, 75, 100];

struct SettingsView {
    workspace: Entity<Workspace>,
    _changes: Subscription,
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let Settings { theme, grid, outlines, realistic, light_resolution } =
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
                    }),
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
        let view = cx.new(|cx| SettingsView {
            _changes: cx.observe(&workspace, |_, _, cx| cx.notify()),
            workspace,
        });
        // The window's root may not be changed while this view is.
        window.defer(cx, move |window, cx| {
            window
                .open_dialog(cx, move |dialog, _, _| dialog.title("Settings").child(view.clone()));
        });
    }
}
