//! Runs the 3D renderer on its own thread, so the interface never waits for it.

use roomio_core::{Id, Lighting, Project};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Frame, Gpu, Options, Orbit, Renderer, Tracer};
use roomio_store::{Shelf, Store};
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
/// Time between frames while the view changes by itself.
const FRAME: Duration = Duration::from_millis(10);
/// How long it takes to get used to two thirds of a change of the light.
const ADAPT: Duration = Duration::from_millis(170);
/// Difference in photographic stops that nobody sees.
const SAME: f32 = 0.01;
/// How long the first picture with exact light takes to replace the quick one.
const FADE: Duration = Duration::from_millis(250);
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
    /// Where it is if the project does not have it.
    pub shelf: Shelf,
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
                let mut eyes = Eyes::default();
                while let Some(task) = next(&shared, light.as_ref().map(|l| l.pause(&eyes))) {
                    let job = match task {
                        Task::Idle => {
                            let Some(now) = light.take() else { continue };
                            let tracer = tracer.get_or_insert_with(|| Tracer::on(gpu.clone()));
                            let scene = now.scene.clone();
                            let picture = match now.follow(tracer, &mut renderer, &mut eyes) {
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
                        Some((p, f, scene)) if *f == job.floor && same_light(p, &job.project) => {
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
                        since: Instant::now(),
                        shown: 0,
                        fade: None,
                    });
                    let mut options = job.options;
                    if light.is_some() && renderer.light(options.roof).is_some() {
                        // If there is no answer, the last one is still good.
                        if let Some(Ok(Some(stops))) =
                            tracer.as_ref().map(|t| t.meter(job.camera.eye))
                        {
                            eyes.look(stops);
                        }
                        options.exposure += eyes.stops(options.roof);
                    }
                    let picture = renderer
                        .render(&scene, &job.camera, &options)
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

/// Whether projects have the same scene, which keeps its light. They may differ
/// in how pictures of it are developed, see [`Options::developed`].
fn same_light(a: &Arc<Project>, b: &Arc<Project>) -> bool {
    if Arc::ptr_eq(a, b) {
        return true;
    }
    let plain = |l: &Lighting| Lighting {
        exposure: 0.0,
        contrast: 0.0,
        highlights: 0.0,
        warmth: 0.0,
        saturation: 1.0,
        ..*l
    };
    // Most changes are not to the light, and cost no copy.
    a.lighting != b.lighting
        && plain(&a.lighting) == plain(&b.lighting)
        && Project { lighting: b.lighting, ..Project::clone(a) } == **b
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
    /// When the view was last changed.
    since: Instant,
    /// Light paths per pixel in the last picture that was sent.
    shown: u32,
    fade: Option<Fade>,
}

/// On the way from the quick picture to the one with exact light.
struct Fade {
    from: Frame,
    /// In the size of `from`.
    to: Frame,
    /// The same as it came.
    exact: Frame,
    start: Instant,
}

/// Gets used to brighter or darker light little by little.
struct Eyes {
    /// Photographic stops: now, and where they are going. Nothing if they saw no
    /// light yet.
    now: Option<(f32, f32)>,
    /// When they last moved.
    at: Instant,
}

impl Default for Eyes {
    fn default() -> Self {
        Self { now: None, at: Instant::now() }
    }
}

impl Eyes {
    /// Sees light that needs so many stops.
    fn look(&mut self, stops: f32) {
        if self.settled() {
            self.at = Instant::now();
        }
        // The first light is right from the start.
        let now = self.now.map_or(stops, |(now, _)| now);
        self.now = Some((now, if (now - stops).abs() < SAME { now } else { stops }));
    }

    fn settled(&self) -> bool {
        self.now.is_none_or(|(now, goal)| now == goal)
    }

    /// Goes on for the time that passed, and returns the stops for a picture.
    fn stops(&mut self, roof: bool) -> f32 {
        let Some((now, goal)) = &mut self.now else { return 0.0 };
        if !roof {
            return 0.0; // daylight needs none
        }
        let passed = self.at.elapsed();
        self.at = Instant::now();
        *now = approach(*now, *goal, passed);
        *now
    }
}

fn approach(now: f32, goal: f32, passed: Duration) -> f32 {
    let next = goal + (now - goal) * (-passed.as_secs_f32() / ADAPT.as_secs_f32()).exp();
    if (next - goal).abs() < SAME { goal } else { next }
}

impl Light {
    /// How long to wait for something new before going on.
    fn pause(&self, eyes: &Eyes) -> Duration {
        if self.fade.is_some() || self.adapts(eyes) {
            return FRAME;
        }
        PAUSE.saturating_sub(self.since.elapsed())
    }

    /// Whether the brightness is still changing.
    fn adapts(&self, eyes: &Eyes) -> bool {
        self.options.roof && !eyes.settled()
    }

    /// Works for a moment. Returns a picture if it got clearly better, and what
    /// is left to do.
    fn follow(
        mut self,
        tracer: &mut Tracer,
        renderer: &mut Renderer,
        eyes: &mut Eyes,
    ) -> anyhow::Result<(Option<Frame>, Option<Self>)> {
        if let Some(fade) = self.fade.take() {
            let part = fade.start.elapsed().as_secs_f32() / FADE.as_secs_f32();
            if part >= 1.0 {
                return Ok((Some(fade.exact), Some(self)));
            }
            let frame = fade.from.mixed(&fade.to, part);
            self.fade = Some(fade);
            return Ok((Some(frame), Some(self)));
        }
        let (scene, o) = (&self.scene, &self.options);
        let brighter = |stops: f32| Options { exposure: o.exposure + stops, ..o.clone() };
        if self.adapts(eyes) {
            let o = brighter(eyes.stops(o.roof));
            return Ok((Some(renderer.render(scene, &self.camera, &o)?), Some(self)));
        }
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
            if let Some(stops) = tracer.meter(self.camera.eye)? {
                eyes.look(stops);
            }
            let frame = renderer.render(scene, &self.camera, &brighter(eyes.stops(o.roof)))?;
            return Ok((Some(frame), Some(self)));
        }
        // Only here: light on the surfaces does not depend on the size of the view.
        let part = |pixels: u32| (pixels * self.resolution.clamp(10, 100) / 100).max(1);
        let quick = brighter(eyes.stops(o.roof));
        let small = Options { width: part(o.width), height: part(o.height), ..quick.clone() };
        let samples = tracer.refine(scene, &self.camera, &small, ENOUGH, TURN)?;
        // The first few are noisier than what is there already.
        if samples < (self.shown + self.shown / 2).clamp(16, ENOUGH) {
            return Ok((None, Some(self)));
        }
        let exact = tracer.picture()?;
        if self.shown == 0 {
            let from = renderer.render(scene, &self.camera, &quick)?;
            let to = exact.scaled(from.width, from.height);
            self.fade = Some(Fade { from, to, exact, start: Instant::now() });
            self.shown = samples;
            return Ok((None, Some(self)));
        }
        self.shown = samples;
        Ok((Some(exact), (samples < ENOUGH).then_some(self)))
    }
}

fn preview(p: &Preview, renderer: &mut Renderer, library: &mut Library) -> Option<Frame> {
    let fetch = |name: &str| {
        let own = Store::open(&p.file).and_then(|s| s.asset(name));
        own.or_else(|_| p.shelf.asset(name)).ok()
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_to_the_light_need_new_light() {
        let old = Arc::new(Project::new("Test"));
        let with = |change: &dyn Fn(&mut Project)| {
            let mut new = Project::clone(&old);
            change(&mut new);
            same_light(&old, &Arc::new(new))
        };
        assert!(with(&|p| p.lighting.contrast = 0.7));
        assert!(!with(&|p| p.lighting.sunlight = 0.1));
        assert!(!with(&|p| {
            p.lighting.contrast = 0.7;
            p.sun.altitude = 3.0;
        }));
    }

    #[test]
    fn eyes_get_used_to_the_light_in_about_half_a_second() {
        // The same after one long wait as after many short ones.
        let long = approach(0.0, 2.0, Duration::from_millis(100));
        let short = (0..10).fold(0.0, |now, _| approach(now, 2.0, Duration::from_millis(10)));
        assert!((long - short).abs() < 1e-4 && long > 0.5 && long < 1.5);
        assert!(approach(0.0, 2.0, Duration::from_millis(500)) > 1.8);
        assert_eq!(approach(0.0, 2.0, Duration::from_secs(2)), 2.0);
    }

    #[test]
    fn the_first_light_is_right_at_once() {
        let mut eyes = Eyes::default();
        assert_eq!(eyes.stops(true), 0.0);
        eyes.look(3.0);
        assert!(eyes.settled());
        assert_eq!(eyes.stops(true), 3.0);
        eyes.look(1.0);
        assert!(!eyes.settled());
        assert!(eyes.stops(true) > 2.9, "no jump, however long nothing happened");
        assert_eq!(eyes.stops(false), 0.0);
    }

    /// Only ends tests that hang. Without a graphics card, as in CI, the processor
    /// follows the light, which takes minutes.
    const PATIENCE: Duration = Duration::from_secs(15 * 60);

    /// Pictures that arrive until one has exact light, which is `width` wide, and
    /// nothing new came for a moment. With the time of each.
    fn watch(
        pictures: &async_channel::Receiver<Result<Picture, String>>,
        width: u32,
    ) -> Vec<(Duration, Frame)> {
        let start = Instant::now();
        let mut last = start;
        let mut all: Vec<(Duration, Frame)> = Vec::new();
        while all.last().is_none_or(|(_, f)| f.width != width)
            || last.elapsed() < Duration::from_millis(500)
        {
            assert!(start.elapsed() < PATIENCE, "no exact light");
            match pictures.try_recv() {
                Ok(Ok(Picture::View { frame, .. })) => {
                    last = Instant::now();
                    all.push((start.elapsed(), frame));
                }
                Ok(Err(e)) => panic!("{e}"),
                _ => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        all
    }

    /// Average difference between pictures, of 255.
    fn change(a: &Frame, b: &Frame) -> f32 {
        let sum: u64 = a.bgra.iter().zip(&b.bgra).map(|(a, b)| a.abs_diff(*b) as u64).sum();
        sum as f32 / a.bgra.len() as f32
    }

    #[test]
    fn light_changes_gradually_after_moving() {
        let mut project = Project::new("Test");
        let commands = include_str!("../../../examples/apartment.json");
        project
            .apply(&serde_json::from_str::<Vec<roomio_core::Command>>(commands).unwrap())
            .unwrap();
        let floor = project.floors[0].id;
        let job = |eye: [f32; 3], toward: [f32; 3]| Job {
            project: Arc::new(project.clone()),
            file: PathBuf::new(),
            floor,
            camera: Camera::new(eye.into(), toward.into(), 1.0),
            options: Options {
                width: 240,
                height: 160,
                roof: true,
                sky: true,
                lit: true,
                ..Default::default()
            },
            light_resolution: 50,
        };
        let (engine, pictures) = Engine::start();
        let bathroom = job([5.0, 1.6, 7.5], [6.0, 1.2, 5.0]);
        let living =
            Job { camera: job([5.5, 1.6, 4.0], [1.0, 1.0, 0.5]).camera, ..bathroom.clone() };
        engine.request(bathroom);
        watch(&pictures, 120);
        engine.request(living);
        let frames = watch(&pictures, 120);
        assert!(frames.len() > 20, "{} pictures", frames.len());
        let size = |f: &Frame| (f.width, f.height);
        assert_eq!(size(&frames.last().unwrap().1), (120, 80), "exact light in the end");
        let mut total = 0.0;
        for pair in frames.windows(2).filter(|p| size(&p[0].1) == size(&p[1].1)) {
            let step = change(&pair[0].1, &pair[1].1);
            total += step;
            assert!(step < 4.0, "a jump of {step} after {:?}", pair[1].0);
        }
        assert!(total > 5.0, "the rooms are not equally bright");
    }
}
