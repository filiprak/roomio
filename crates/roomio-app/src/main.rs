use gpui::{TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_component::TitleBar;
use roomio_app::{last_project, workspace};
use roomio_store::{SettingsFile, Shelf};
use std::path::PathBuf;

const USAGE: &str = "Usage: roomio-app [PROJECT.roomio]

Opens a project, creating the file if it does not exist. Without an argument
the last project is opened. See `roomio --help` for the command line tool.";

fn main() -> anyhow::Result<()> {
    let arg = std::env::args().nth(1);
    if arg.as_deref().is_some_and(|a| a.starts_with('-')) {
        println!("{USAGE}");
        return Ok(());
    }
    // Without one GPUI would run on, invisibly. Its X11 backend is not built in.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if gpui::guess_compositor() != "Wayland" {
        anyhow::bail!(
            "Roomio needs a Wayland desktop session; the `roomio` command works without one"
        );
    }
    let store = workspace::open_or_create(arg.map_or_else(last_project, PathBuf::from))?;
    gpui_platform::application().with_assets(roomio_ui::Assets).run(move |cx| {
        roomio_ui::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1360.0), px(860.0)), cx)),
            window_min_size: Some(size(px(900.0), px(560.0))),
            app_id: Some("roomio".into()),
            ..TitleBar::window_options()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Roomio");
            workspace::open(store, SettingsFile::user(), Shelf::user(), window, cx)
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}
