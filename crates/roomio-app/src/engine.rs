//! Runs the 3D renderer on its own thread, so the interface never waits for it.

use roomio_core::{Id, Project};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Frame, Gpu, Options, Orbit, Renderer};
use roomio_store::Store;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

/// Everything that decides what a picture looks like.
#[derive(Clone)]
pub struct Job {
    pub project: Arc<Project>,
    pub file: PathBuf,
    /// Floors above this one are left out.
    pub floor: Id,
    pub camera: Camera,
    pub options: Options,
}

impl PartialEq for Job {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.project, &o.project)
            && (self.floor, self.camera) == (o.floor, o.camera)
            && self.options == o.options
    }
}

/// A small picture of a model or texture for the library.
pub struct Preview {
    pub asset: String,
    pub file: PathBuf,
    /// Linear light.
    pub backdrop: [f32; 3],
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
                let mut renderer = match gpu.and_then(Renderer::on) {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = send.send_blocking(Err(format!("3D is not available: {e:#}")));
                        return;
                    }
                };
                let mut library = Library::default();
                let mut built: Option<(Arc<Project>, Id, Arc<Scene>)> = None;
                while let Some(task) = next(&shared) {
                    let job = match task {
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
}

fn preview(p: &Preview, renderer: &mut Renderer, library: &mut Library) -> Option<Frame> {
    let fetch = |name: &str| Store::open(&p.file).ok()?.asset(name).ok();
    if !p.asset.ends_with(".glb") {
        let small = library.picture(&p.asset, &fetch)?.thumbnail(64);
        let mut bgra = small.rgba;
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        return Some(Frame { width: small.width, height: small.height, bgra });
    }
    let scene = Scene::of_model(&*library.model(&p.asset, &fetch)?);
    let (width, height) = (384, 256);
    let mut orbit = Orbit::around(scene.center(), scene.radius_exact(), 1.5);
    (orbit.yaw, orbit.pitch) = (-0.6, -0.4);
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

fn next((mailbox, bell): &(Mutex<Mailbox>, Condvar)) -> Option<Task> {
    let mut m = mailbox.lock().unwrap();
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
        m = bell.wait(m).unwrap();
    }
}
