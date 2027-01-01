//! Runs the 3D renderer on its own thread, so the interface never waits for it.

use roomio_core::{Id, Project};
use roomio_io::{Library, Scene};
use roomio_render::{Camera, Frame, Options, Renderer};
use roomio_store::Store;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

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

pub struct Picture {
    pub frame: Frame,
    /// What the picture shows, for finding out what was clicked.
    pub scene: Arc<Scene>,
}

#[derive(Default)]
struct Mailbox {
    job: Option<Job>,
    closed: bool,
}

/// Only the newest job matters: one that was not started yet is replaced.
pub struct Engine {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl Engine {
    /// Starts the thread. Pictures, or the reason there are none, arrive on
    /// the receiver.
    pub fn start() -> (Self, async_channel::Receiver<Result<Picture, String>>) {
        let mailbox = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        // One waiting picture is enough; the engine pauses until it is taken.
        let (send, receive) = async_channel::bounded(1);
        let shared = mailbox.clone();
        std::thread::Builder::new()
            .name("3d".into())
            .spawn(move || {
                let mut renderer = match Renderer::new() {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = send.send_blocking(Err(format!("3D is not available: {e:#}")));
                        return;
                    }
                };
                let mut library = Library::default();
                let mut built: Option<(Arc<Project>, Id, Arc<Scene>)> = None;
                while let Some(job) = next(&shared) {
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
                        .map(|frame| Picture { frame, scene })
                        .map_err(|e| format!("3D stopped working: {e:#}"));
                    if send.send_blocking(picture).is_err() {
                        return;
                    }
                }
            })
            .expect("the system can start a thread");
        (Self { mailbox }, receive)
    }

    pub fn request(&self, job: Job) {
        self.mailbox.0.lock().unwrap().job = Some(job);
        self.mailbox.1.notify_one();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.mailbox.0.lock().unwrap().closed = true;
        self.mailbox.1.notify_one();
    }
}

fn next((mailbox, bell): &(Mutex<Mailbox>, Condvar)) -> Option<Job> {
    let mut m = mailbox.lock().unwrap();
    loop {
        if m.closed {
            return None;
        }
        if let Some(job) = m.job.take() {
            return Some(job);
        }
        m = bell.wait(m).unwrap();
    }
}
