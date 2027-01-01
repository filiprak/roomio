//! Shows pictures from the 3D engine inside GPUI.

use gpui::{App, Bounds, Corners, Pixels, RenderImage, Window};
use roomio_render::Frame;
use std::sync::Arc;

/// The latest 3D picture. GPUI caches every image it paints on the GPU, so the
/// previous one has to be released whenever a new one arrives.
#[derive(Default)]
pub struct FrameImage {
    current: Option<Arc<RenderImage>>,
}

impl FrameImage {
    pub fn set(&mut self, frame: Frame, cx: &mut App) {
        let Some(next) = render_image(frame.width, frame.height, frame.bgra) else { return };
        if let Some(old) = self.current.replace(next) {
            cx.drop_image(old, None);
        }
    }

    pub fn get(&self) -> Option<Arc<RenderImage>> {
        self.current.clone()
    }
}

/// Wraps pixels, in the blue-green-red-alpha order GPUI wants.
pub fn render_image(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Paints an image stretched over `bounds`.
pub fn paint(image: Arc<RenderImage>, bounds: Bounds<Pixels>, window: &mut Window) {
    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
}
