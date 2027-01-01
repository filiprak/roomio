//! Renders `assets/icon.svg` to the PNG sizes desktops ask for.
use resvg::{tiny_skia, usvg};

fn main() -> anyhow::Result<()> {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let tree =
        usvg::Tree::from_data(&std::fs::read(assets.join("icon.svg"))?, &Default::default())?;
    for px in [32u32, 64, 128, 256, 512] {
        let mut pixmap = tiny_skia::Pixmap::new(px, px).expect("icon size is not zero");
        let scale = px as f32 / tree.size().width();
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
        pixmap.save_png(assets.join(format!("icon-{px}.png")))?;
    }
    Ok(())
}
