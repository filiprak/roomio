//! `roomio render`.

use crate::args::Action;
use crate::{Output, Reader, say};
use anyhow::{Context, Result, bail};
use glam::Vec3;
use roomio_core::{Id, Layout, Pt};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Gpu, Options, Orbit, Renderer, Tracer};
use roomio_store::Store;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Light paths to follow from each spot on the surfaces before a picture is made.
const BAKED: u32 = 64;

pub fn render(action: Action) -> Result<Output> {
    let Action::Render {
        file,
        output,
        size,
        room,
        eye,
        toward,
        eye_height,
        fov,
        direction,
        down,
        exposure,
        outlines,
        realistic,
        baked,
        samples,
        floor,
    } = action
    else {
        bail!("not a render action")
    };
    let store = Store::open(&file)?;
    let project = store.project();
    let read = Reader(project);
    let (width, height) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|(w, h): &(u32, u32)| (16..=8192).contains(w) && (16..=8192).contains(h))
        .with_context(|| format!("'{size}' is not a picture size like 1600x1000"))?;
    let top: Option<Id> = floor.map(|f| read.floor_named(&f)).transpose()?;
    let fetch = |name: &str| store.asset(name).ok();
    let scene = Scene::build(project, top, &mut Library::default(), &fetch);
    if scene.draws.is_empty() {
        bail!("there is nothing to show yet; add a room first");
    }

    let base = |id: Id| (project.floor_elevation(id) / 1000.0) as f32;
    let up = (read.length(&eye_height)? / 1e3) as f32;
    let fov = (fov as f32).to_radians();
    let inside = match (&room, &eye) {
        (Some(room), _) => {
            let id = read.room(room)?;
            let floor = project.floors.iter().find(|f| f.room(id).is_some());
            let floor = floor.context("the room is gone")?;
            let layout = Layout::of(floor);
            let room = layout.room(id).context("the room is gone")?;
            Some(Camera { fov, ..Camera::in_room(room, base(floor.id), up, &scene) })
        }
        (_, Some(eye)) => {
            let base = base(top.unwrap_or(project.floors[0].id));
            let at = |p: Pt, y: f32| Vec3::new((p.x / 1e3) as f32, base + y, (p.y / 1e3) as f32);
            let toward = read.point(toward.as_deref().unwrap_or_default())?;
            let (eye, toward) = (at(read.point(eye)?, up), at(toward, (up - 0.35).max(0.0)));
            Some(Camera::new(eye, toward, fov))
        }
        _ => None,
    };
    let camera = inside.unwrap_or_else(|| {
        let mut orbit = Orbit::around(scene.center(), scene.radius(), width as f32 / height as f32);
        orbit.yaw = direction.to_radians();
        orbit.pitch = 0.0;
        orbit.turn(0.0, -down.to_radians());
        orbit.camera()
    });
    let options = Options {
        width,
        height,
        roof: inside.is_some(),
        sky: inside.is_some(),
        exposure,
        // As wide in proportion to a large picture as to a small one.
        outlines: if outlines { (height as f32 / 600.0).max(1.25) } else { 0.0 },
        ..Default::default()
    }
    .developed(&project.lighting);
    let gpu = Gpu::new()?;
    let device = gpu.name.clone();
    let start = Instant::now();
    let frame = if baked {
        let (scene, mut tracer) = (Arc::new(scene), Tracer::on(gpu.clone()));
        tracer.bake(&scene, options.roof, samples, Duration::MAX)?;
        let mut renderer = Renderer::on(gpu)?;
        renderer.set_light(tracer.lightmap()?.context("there is no light")?);
        let exposure = options.exposure + tracer.meter(camera.eye)?.unwrap_or(0.0);
        renderer.render(&scene, &camera, &Options { lit: true, exposure, ..options })?
    } else if realistic {
        let (scene, mut tracer) = (Arc::new(scene), Tracer::on(gpu));
        // Indoors, paths that can end at surfaces whose light is known save more
        // than it costs to find that out. Seen from above, most are short anyway.
        if options.roof {
            tracer.bake(&scene, options.roof, BAKED, Duration::MAX)?;
            tracer.lightmap()?;
        }
        let exposure = options.exposure + tracer.meter(camera.eye)?.unwrap_or(0.0);
        let options = Options { exposure, ..options };
        tracer.refine(&scene, &camera, &options, samples, Duration::MAX)?;
        tracer.picture()?
    } else {
        Renderer::on(gpu)?.render(&scene, &camera, &options)?
    };
    let seconds = start.elapsed().as_secs_f32();
    image::save_buffer(&output, &frame.to_rgba(), width, height, image::ColorType::Rgba8)
        .with_context(|| format!("cannot write {}", output.display()))?;
    say(
        format!("Wrote {} ({width} × {height}) in {seconds:.1} s on {device}", output.display()),
        json!({
            "file": output, "width": width, "height": height,
            "seconds": seconds, "device": device,
        }),
    )
}
