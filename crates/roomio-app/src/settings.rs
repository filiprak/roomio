//! The settings dialog. Choices apply and are saved at once.

use crate::workspace::Workspace;
use gpui::{
    AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, div,
};
use gpui_component::WindowExt;
use roomio_core::{Command, UnitSystem};
use roomio_store::{Settings, Theme};
use roomio_ui::{Segmented, chrome, field, hint, space, switch, text};

struct SettingsView {
    workspace: Entity<Workspace>,
    _changes: Subscription,
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let Settings { theme, grid, outlines, realistic } = workspace.settings.clone();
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
        let realistic = switch("realistic").checked(realistic).on_click(move |on, window, cx| {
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
                    .child(field("Realistic light", realistic, cx)),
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
