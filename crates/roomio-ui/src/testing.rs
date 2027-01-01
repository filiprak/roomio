//! Drives a real window offscreen: full layout, text and GPU painting, without
//! touching the desktop.

use gpui::{
    AnyWindowHandle, App, Entity, HeadlessAppContext, InputEvent, Keystroke, Pixels, Render, Size,
    Window,
};
use image::RgbaImage;
use std::sync::Arc;

pub struct Offscreen {
    pub cx: HeadlessAppContext,
    pub window: AnyWindowHandle,
}

impl Offscreen {
    pub fn open<V: Render + 'static>(
        size: Size<Pixels>,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
    ) -> anyhow::Result<Self> {
        let text = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("DejaVu Sans"));
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::Assets), || {
            gpui_platform::current_headless_renderer()
        });
        cx.update(crate::init);
        // Time stands still here, so nothing would ever finish fading in.
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.open_window(size, build)?.into();
        cx.run_until_parked();
        Ok(Self { cx, window })
    }

    /// Sends a mouse or key event, then lets everything it started finish.
    pub fn input(&mut self, event: impl InputEvent) -> anyhow::Result<()> {
        let event = event.to_platform_input();
        self.cx.update_window(self.window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_event(event, cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    /// Presses a key. Unlike [`Self::input`], this also types into text fields.
    pub fn key(&mut self, keystroke: Keystroke) -> anyhow::Result<()> {
        self.cx.update_window(self.window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_keystroke(keystroke, cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    /// The name of the cursor over whatever the mouse was last moved to.
    pub fn cursor(&mut self) -> anyhow::Result<String> {
        self.screenshot()?;
        let state = self.cx.update(|cx| cx.debug_state());
        Ok(state["windows"][0]["cursor_style"].as_str().unwrap_or("Arrow").to_string())
    }

    pub fn screenshot(&mut self) -> anyhow::Result<RgbaImage> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx))?;
        self.cx.capture_screenshot(self.window)
    }
}
