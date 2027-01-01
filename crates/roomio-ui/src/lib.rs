//! Roomio's design system: tokens, theme and the few components the app needs
//! on top of `gpui-component`. See `docs/design.md` and the `gallery` example.

mod components;
#[cfg(feature = "testing")]
pub mod testing;
mod tokens;

pub use components::*;
pub use gpui_kit_assets::{AllAssets as Assets, IconName};
pub use tokens::*;

/// The application icon, 128 px PNG.
pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon-128.png");

/// Installs components and the Roomio theme. Call once at startup.
pub fn init(cx: &mut gpui::App) {
    gpui_component::init(cx);
    set_dark(false, cx);
}
