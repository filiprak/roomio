//! Measures how long the pictures of the example apartment take.
//!
//! cargo run --release -p roomio-render --example speed

use glam::Vec3;
use roomio_core::{Command, Project, Time};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Gpu, Options, Renderer, Tracer};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAMES: u32 = 120;
const BAKED: u32 = 24;
const TRACED: u32 = 12;

fn main() -> anyhow::Result<()> {
    let gpu = Gpu::new()?;
    println!("{}", gpu.name);
    for time in [Time::Day, Time::Night] {
        let mut project = Project::new("Speed");
        let commands = include_str!("../../../examples/apartment.json");
        project.apply(&serde_json::from_str::<Vec<Command>>(commands)?)?;
        project.apply(&[Command::SetSun { azimuth: None, altitude: Some(time.altitude()) }])?;
        let scene = Arc::new(Scene::build(&project, None, &mut Library::default(), &|_| None));
        let eye = Vec3::new(5.5, 1.6, 4.0);
        let camera = Camera::new(eye, Vec3::new(1.0, 1.0, 0.5), 1.0);
        let (width, height) = (1600, 1000);
        let o = Options { width, height, roof: true, sky: true, lit: true, ..Default::default() };

        let mut tracer = Tracer::on(gpu.clone());
        let mut renderer = Renderer::on(gpu.clone())?;
        // The first sample includes getting ready.
        tracer.bake(&scene, true, 1, Duration::MAX)?;
        let start = Instant::now();
        tracer.bake(&scene, true, 1 + BAKED, Duration::MAX)?;
        let bake = start.elapsed() / BAKED;
        renderer.set_light(tracer.lightmap()?.expect("just made"));

        tracer.refine(&scene, &camera, &o, 1, Duration::MAX)?;
        let start = Instant::now();
        tracer.refine(&scene, &camera, &o, 1 + TRACED, Duration::MAX)?;
        let refine = start.elapsed() / TRACED;

        renderer.render(&scene, &camera, &o)?;
        let start = Instant::now();
        for i in 0..FRAMES {
            let turned = Camera { yaw: camera.yaw + i as f32 * 0.01, ..camera };
            renderer.render(&scene, &turned, &o)?;
        }
        let frame = start.elapsed() / FRAMES;
        println!("{time:?}: frame {frame:.1?}, bake {bake:.1?}, refine {refine:.1?} per sample");
    }
    Ok(())
}
