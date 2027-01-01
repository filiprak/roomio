//! Runs the 3D renderer on its own thread, so the interface never waits for it.

use roomio_core::{Id, Project};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Frame, Gpu, Options, Orbit, Renderer, Tracer};
use roomio_store::Store;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long nothing must change before light is followed. Starting sooner would
/// make the view stutter while it is turned.
const PAUSE: Duration = Duration::from_millis(200);
/// Longest time that something new has to wait for the light.
const TURN: Duration = Duration::from_millis(30);
/// Light paths per pixel after which a picture is finished.
const ENOUGH: u32 = 512;
/// The same for each spot on the surfaces.
const BAKED: u32 = 64;

/// Everything that decides what a picture looks like.
#[derive(Clone)]
pub struct Job {
    pub project: Arc<Project>,
    pub file: PathBuf,
    /// Floors above this one are left out.
    pub floor: Id,
    pub camera: Camera,
    pub options: Options,
    /// Percent of the width and height at which light is followed through a
    /// view that is still.
    pub light_resolution: u32,
}

impl PartialEq for Job {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.project, &o.project)
            && (self.floor, self.camera) == (o.floor, o.camera)
            && (&self.options, self.light_resolution) == (&o.options, o.light_resolution)
    }
}

/// A small picture of a model or texture for the library.
pub struct Preview {
    pub asset: String,
    pub file: PathBuf,
    /// Linear light.
    pub backdrop: [f32; 3],
    /// It is a model that one sees from below.
    pub hangs: bool,
}

pub enum Picture {
    View {
        frame: Frame,
        /// What the picture shows, for finding out what was clicked.
        scene: Arc<Scene>,
    },
    Preview {
        asset: String,
        frame: Frame,
    },
}

#[derive(Default)]
struct Mailbox {
    job: Option<Job>,
    previews: VecDeque<Preview>,
    closed: bool,
}

/// Only the newest job matters: one that was not started yet is replaced.
pub struct Engine {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
    pictures: async_channel::Receiver<Result<Picture, String>>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Starts the thread. Pictures, or the reason there are none, arrive on
    /// the receiver.
    ///
    /// Call this on the thread that paints the interface. Opening a device makes
    /// the Vulkan loader unload drivers, which crashes if another thread is
    /// using Vulkan at that moment, so it happens here and not on the new thread.
    pub fn start() -> (Self, async_channel::Receiver<Result<Picture, String>>) {
        let mailbox = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        // One waiting picture is enough; the engine pauses until it is taken.
        let (send, receive) = async_channel::bounded(1);
        let shared = mailbox.clone();
        let gpu = Gpu::new();
        let thread = std::thread::Builder::new()
            .name("3d".into())
            .spawn(move || {
                let opened = gpu.and_then(|gpu| Ok((gpu.clone(), Renderer::on(gpu)?)));
                let (gpu, mut renderer) = match opened {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = send.send_blocking(Err(format!("3D is not available: {e:#}")));
                        return;
                    }
                };
                let mut library = Library::default();
                let mut built: Option<(Arc<Project>, Id, Arc<Scene>)> = None;
                // Made when first needed: most of its cost is compiling shaders.
                let mut tracer: Option<Tracer> = None;
                let mut light: Option<Light> = None;
                while let Some(task) = next(&shared, light.as_ref().map(Light::pause)) {
                    let job = match task {
                        Task::Idle => {
                            let Some(now) = light.take() else { continue };
                            let tracer = tracer.get_or_insert_with(|| Tracer::on(gpu.clone()));
                            let scene = now.scene.clone();
                            let picture = match now.follow(tracer, &mut renderer) {
                                Ok((frame, rest)) => {
                                    light = rest;
                                    frame.map(|frame| Ok(Picture::View { frame, scene }))
                                }
                                Err(e) => Some(Err(format!("No realistic light: {e:#}"))),
                            };
                            if picture.is_some_and(|p| send.send_blocking(p).is_err()) {
                                return;
                            }
                            continue;
                        }
                        Task::View(job) => job,
                        Task::Preview(p) => {
                            let Some(frame) = preview(&p, &mut renderer, &mut library) else {
                                continue;
                            };
                            let picture = Picture::Preview { asset: p.asset, frame };
                            if send.send_blocking(Ok(picture)).is_err() {
                                return;
                            }
                            continue;
                        }
                    };
                    let scene = match &built {
                        Some((p, f, scene)) if Arc::ptr_eq(p, &job.project) && *f == job.floor => {
                            scene.clone()
                        }
                        _ => {
                            let fetch = |name: &str| Store::open(&job.file).ok()?.asset(name).ok();
                            let scene =
                                Scene::build(&job.project, Some(job.floor), &mut library, &fetch);
                            let scene = Arc::new(scene);
                            built = Some((job.project.clone(), job.floor, scene.clone()));
                            scene
                        }
                    };
                    light = job.options.lit.then(|| Light {
                        scene: scene.clone(),
                        camera: job.camera,
                        options: job.options.clone(),
                        resolution: job.light_resolution,
                        started: false,
                        shown: 0,
                    });
                    let picture = renderer
                        .render(&scene, &job.camera, &job.options)
                        .map(|frame| Picture::View { frame, scene })
                        .map_err(|e| format!("3D stopped working: {e:#}"));
                    if send.send_blocking(picture).is_err() {
                        return;
                    }
                }
            })
            .expect("the system can start a thread");
        (Self { mailbox, pictures: receive.clone(), thread: Some(thread) }, receive)
    }

    pub fn preview(&self, preview: Preview) {
        self.mailbox.0.lock().unwrap().previews.push_back(preview);
        self.mailbox.1.notify_one();
    }

    pub fn request(&self, job: Job) {
        self.mailbox.0.lock().unwrap().job = Some(job);
        self.mailbox.1.notify_one();
    }
}

enum Task {
    View(Job),
    Preview(Preview),
    /// Nothing came in for a while.
    Idle,
}

/// A view whose light is still being worked on: first on the surfaces, so that
/// one can walk around in it, then for exactly this view.
struct Light {
    scene: Arc<Scene>,
    camera: Camera,
    options: Options,
    /// Percent of the width and height for the picture of exactly this view.
    resolution: u32,
    started: bool,
    /// Light paths per pixel in the last picture that was sent.
    shown: u32,
}

impl Light {
    fn pause(&self) -> Duration {
        if self.started { Duration::ZERO } else { PAUSE }
    }

    /// Works for a moment. Returns a picture if it got clearly better, and what
    /// is left to do.
    fn follow(
        mut self,
        tracer: &mut Tracer,
        renderer: &mut Renderer,
    ) -> anyhow::Result<(Option<Frame>, Option<Self>)> {
        self.started = true;
        let (scene, o) = (&self.scene, &self.options);
        let light = renderer.light(o.roof);
        let baked = light.filter(|l| l.is_of(scene, o.roof)).map_or(0, |l| l.samples);
        if baked < BAKED {
            let samples = tracer.bake(scene, o.roof, BAKED, TURN)?;
            // Old light is better than none, and than very noisy new light.
            let wanted = if light.is_none() { 4 } else { 16 }.max(baked * 2);
            if samples < wanted.min(BAKED) {
                return Ok((None, Some(self)));
            }
            if let Some(light) = tracer.lightmap()? {
                renderer.set_light(light);
            }
            let frame = renderer.render(scene, &self.camera, o)?;
            return Ok((Some(frame), Some(self)));
        }
        // Only here: light on the surfaces does not depend on the size of the view.
        let part = |pixels: u32| (pixels * self.resolution.clamp(10, 100) / 100).max(1);
        let small = Options { width: part(o.width), height: part(o.height), ..o.clone() };
        let samples = tracer.refine(scene, &self.camera, &small, ENOUGH, TURN)?;
        // The first few are noisier than what is there already.
        if samples < (self.shown + self.shown / 2).clamp(16, ENOUGH) {
            return Ok((None, Some(self)));
        }
        self.shown = samples;
        Ok((Some(tracer.picture()?), (samples < ENOUGH).then_some(self)))
    }
}

fn preview(p: &Preview, renderer: &mut Renderer, library: &mut Library) -> Option<Frame> {
    let fetch = |name: &str| Store::open(&p.file).ok()?.asset(name).ok();
    if !p.asset.ends_with(".glb") {
        // Enough for a close-up on a screen with twice the pixels.
        let small = library.picture(&p.asset, &fetch)?.thumbnail(480);
        let mut bgra = small.rgba;
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        return Some(Frame { width: small.width, height: small.height, bgra });
    }
    let scene = Scene::of_model(&*library.model(&p.asset, &fetch)?);
    let (width, height) = (384, 256);
    let mut orbit = Orbit::around(scene.center(), scene.radius_exact(), 1.5);
    (orbit.yaw, orbit.pitch) = (-0.6, if p.hangs { 0.4 } else { -0.4 });
    // The library cuts off a little at the edges, which tall things reach.
    orbit.distance *= 1.12;
    let options = Options { width, height, backdrop: p.backdrop, ..Default::default() };
    renderer.render(&scene, &orbit.camera(), &options).ok()
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.mailbox.0.lock().unwrap().closed = true;
        self.mailbox.1.notify_one();
        // The thread may be waiting for someone to take its last picture.
        self.pictures.close();
        // Graphics drivers crash if the program ends, or another window starts,
        // while the thread still closes its device.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Waits for something to do, or if there is a `pause`, not longer than that.
fn next((mailbox, bell): &(Mutex<Mailbox>, Condvar), pause: Option<Duration>) -> Option<Task> {
    let mut m = mailbox.lock().unwrap();
    let end = pause.map(|p| Instant::now() + p);
    loop {
        if m.closed {
            return None;
        }
        if let Some(job) = m.job.take() {
            return Some(Task::View(job));
        }
        if let Some(preview) = m.previews.pop_front() {
            return Some(Task::Preview(preview));
        }
        m = match end.map(|end| end.saturating_duration_since(Instant::now())) {
            None => bell.wait(m).unwrap(),
            Some(Duration::ZERO) => return Some(Task::Idle),
            Some(left) => bell.wait_timeout(m, left).unwrap().0,
        };
    }
}
