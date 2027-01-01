//! Measures the cost of getting 3D frames into GPUI: GPU read-back, then
//! painting a new image every frame. Checks that no frame gets lost on the way.
use gpui::*;
use roomio_app::frame::{self, FrameImage};
use roomio_render::{Frame, Gpu, Target};
use roomio_ui::testing::Offscreen;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Viewer(FrameImage);

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let image = self.0.get();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if let Some(image) = image {
                    frame::paint(image, bounds, window);
                }
            },
        )
        .size_full()
    }
}

fn solid(gpu: &Gpu, target: &Target, blue: f64) -> anyhow::Result<Frame> {
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r: 1.0, g: 0.0, b: blue, a: 1.0 }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    target.finish(gpu, encoder)
}

fn main() -> anyhow::Result<()> {
    const N: u32 = 60;
    let gpu = Gpu::new()?;
    println!("3D on {}", gpu.name);
    for (w, h) in [(960u32, 600u32), (1920, 1080), (2560, 1440)] {
        let target = Target::new(&gpu, w, h);
        // The offscreen window has a scale factor of 2.
        let window_size = size(px(w as f32 / 2.0), px(h as f32 / 2.0));
        let mut view = None;
        let mut off = Offscreen::open(window_size, |_, cx| {
            let v = cx.new(|_| Viewer::default());
            view = Some(v.clone());
            v
        })?;
        let view = view.expect("window was built");
        let mut times = [Duration::ZERO; 3];
        for i in 0..N {
            let t = Instant::now();
            let picture = solid(&gpu, &target, (i % 2) as f64)?;
            times[0] += t.elapsed();
            let t = Instant::now();
            off.cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.0.set(picture, cx);
                    cx.notify();
                })
            });
            let shot = off.screenshot()?;
            times[1] += t.elapsed();
            let p = shot.get_pixel(shot.width() / 2, shot.height() / 2);
            assert_eq!([p[0], p[2]], [255, (i % 2) as u8 * 255], "frame {i} shows stale pixels");
            // The same again with no new image: what the screenshot itself costs.
            let t = Instant::now();
            off.screenshot()?;
            times[2] += t.elapsed();
        }
        let ms = times.map(|t| t.as_secs_f64() * 1000.0 / N as f64);
        let paint = (ms[1] - ms[2]).max(0.0);
        println!(
            "{w}x{h}: read-back {:.1} ms, paint {paint:.1} ms, together {:.1} ms",
            ms[0],
            ms[0] + paint
        );
    }
    Ok(())
}
