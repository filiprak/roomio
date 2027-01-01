//! Uses the real window with mouse and keyboard, offscreen. Set ROOMIO_SHOTS
//! to a directory to keep screenshots.
use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, point, px, size,
};
use image::RgbaImage;
use roomio_app::workspace;
use roomio_core::{Command, Project, pt};
use roomio_io::{Up, import};
use roomio_store::Store;
use roomio_ui::testing::Offscreen;
use std::path::PathBuf;
use std::sync::Once;
use std::time::Duration;

/// Where "Set scale" is when nothing is selected.
const SCALE_BUTTON: (f32, f32) = (1050.0, 394.0);

struct App {
    off: Offscreen,
    file: PathBuf,
    _dir: tempfile::TempDir,
}

/// The plan starts right of the 44 px toolbar and below the 44 px title bar.
fn at(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

impl App {
    fn start(commands: &str) -> Self {
        Self::prepared(commands, |_| {})
    }
    fn prepared(commands: &str, prepare: impl FnOnce(&mut Store)) -> Self {
        static ENV: Once = Once::new();
        // SAFETY: every test waits here before it does anything that reads the
        // environment.
        ENV.call_once(|| unsafe { std::env::set_var("ROOMIO_NO_RECENT", "1") });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("home.roomio");
        let mut store = Store::create(&file, Project::new("Test home")).unwrap();
        let commands: Vec<Command> = serde_json::from_str(commands).unwrap();
        if !commands.is_empty() {
            store.apply(&commands).unwrap();
        }
        prepare(&mut store);
        let off =
            Offscreen::open(size(px(1280.0), px(800.0)), |w, cx| workspace::open(store, w, cx))
                .unwrap();
        let mut app = Self { off, file, _dir: dir };
        app.off.screenshot().unwrap();
        app
    }
    fn saved(&self) -> Project {
        Store::open(&self.file).unwrap().project().clone()
    }
    fn press(&mut self, p: Point<Pixels>) {
        let button = MouseButton::Left;
        self.off.input(MouseMoveEvent { position: p, ..Default::default() }).unwrap();
        self.off
            .input(MouseDownEvent { button, position: p, click_count: 1, ..Default::default() })
            .unwrap();
    }
    fn release(&mut self, p: Point<Pixels>) {
        let button = MouseButton::Left;
        self.off
            .input(MouseUpEvent { button, position: p, click_count: 1, ..Default::default() })
            .unwrap();
    }
    fn click(&mut self, x: f32, y: f32) {
        self.press(at(x, y));
        self.release(at(x, y));
    }
    fn drag(&mut self, a: (f32, f32), b: (f32, f32)) {
        self.press(at(a.0, a.1));
        for i in 1..=4 {
            let t = i as f32 / 4.0;
            let position = at(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let pressed_button = Some(MouseButton::Left);
            self.off
                .input(MouseMoveEvent { position, pressed_button, ..Default::default() })
                .unwrap();
        }
        self.release(at(b.0, b.1));
    }
    fn key(&mut self, key: &str, modifiers: Modifiers) {
        let key_char = (key.len() == 1 && !modifiers.control).then(|| key.to_string());
        let keystroke = Keystroke { modifiers, key: key.into(), key_char };
        self.off
            .input(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
            .unwrap();
    }
    fn keys(&mut self, keys: &str) {
        keys.chars().for_each(|c| self.key(&c.to_string(), Modifiers::default()));
    }
    /// Waits until the 3D thread has nothing new to show.
    fn settle(&mut self) -> RgbaImage {
        let mut last = self.off.screenshot().unwrap();
        let mut same = 0;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(40));
            let next = self.off.screenshot().unwrap();
            same = if next == last { same + 1 } else { 0 };
            last = next;
            if same == 8 {
                break;
            }
        }
        last
    }
    fn shot(&mut self, name: &str) {
        let image = self.off.screenshot().unwrap();
        if let Some(dir) = std::env::var_os("ROOMIO_SHOTS") {
            image.save(PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
        }
    }
}

#[test]
fn draws_an_apartment() {
    let mut app = App::start("[]");
    app.keys("1");
    app.shot("empty");

    app.keys("r");
    app.drag((200.0, 150.0), (600.0, 450.0));
    let p = app.saved();
    assert_eq!(p.floors[0].rooms.len(), 1, "a room was drawn and saved");

    // A second room of an exact size, next to the first.
    app.keys("r");
    app.click(600.0, 150.0);
    app.off.input(MouseMoveEvent { position: at(800.0, 300.0), ..Default::default() }).unwrap();
    app.keys("250x300");
    app.shot("typing");
    app.key("enter", Modifiers::default());
    let p = app.saved();
    assert_eq!(p.floors[0].rooms.len(), 2);

    app.keys("d");
    app.click(600.0, 250.0);
    app.keys("n");
    app.click(400.0, 150.0);
    let kinds: Vec<_> = app.saved().floors[0].openings.iter().map(|o| o.kind).collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    app.shot("opening");

    // Furniture from the library.
    app.keys("vf");
    app.shot("library");
    app.key("escape", Modifiers::default());
    app.click(140.0, 160.0);
    app.click(400.0, 420.0);
    assert_eq!(app.saved().floors[0].items.len(), 1);
    app.shot("item");

    let count = app.saved().floors[0].items.len();
    app.key("z", Modifiers { control: true, ..Default::default() });
    assert_eq!(app.saved().floors[0].items.len(), count - 1);
    app.click(520.0, 300.0);
    app.shot("room");
}

#[test]
fn works_in_3d() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    // The engine starts with the first picture; give a slow machine time.
    for _ in 0..50 {
        let image = app.settle();
        let colors: std::collections::HashSet<_> = image
            .enumerate_pixels()
            .filter(|(x, ..)| (560..980).contains(x))
            .map(|p| p.2)
            .collect();
        if colors.len() > 500 {
            break;
        }
    }
    app.shot("both");

    app.keys("3");
    let before = app.settle();
    app.shot("model");
    app.drag((500.0, 400.0), (700.0, 420.0));
    assert!(app.settle() != before, "dragging turns the model");
    app.keys("0");

    // Straight from above, the sofa is easy to find and drag.
    app.drag((500.0, 200.0), (500.0, 600.0));
    app.settle();
    app.shot("above");
    let sofa = |app: &App| app.saved().floors[0].items[0].at;
    let start = sofa(&app);
    app.click(397.0, 330.0);
    app.settle();
    app.shot("selected");
    assert_eq!(sofa(&app), start, "a click only selects");
    app.drag((397.0, 330.0), (480.0, 250.0));
    assert!(sofa(&app).dist(start) > 500.0, "a selected sofa can be dragged in 3D");
    app.settle();
    app.shot("moved");

    let segments = at(960.0, 70.0);
    app.click(segments.x.into(), segments.y.into());
    let before = app.settle();
    app.shot("walk");
    app.keys("w");
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(50));
        app.off.input(MouseMoveEvent { position: at(500.0, 500.0), ..Default::default() }).unwrap();
    }
    let keystroke = Keystroke { key: "w".into(), ..Default::default() };
    app.off.input(KeyUpEvent { keystroke }).unwrap();
    assert!(app.settle() != before, "W walks forward");
    app.shot("walked");
}

#[test]
fn shows_imports_and_scales_a_plan_image() {
    let assets = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../roomio-io/assets"));
    let mut app = App::prepared("[]", |store| {
        let project = store.project().clone();
        let found = import::model(&project, &assets.join("table.glb"), Up::Y, None).unwrap();
        let mut model = found.entry;
        model.asset = store.add_asset(&found.data, found.extension).unwrap();
        let found = import::texture(&project, &assets.join("tile.png"), 1200.0).unwrap();
        let mut material = found.entry;
        material.texture = Some(store.add_asset(&found.data, found.extension).unwrap());
        // 1024 pixels shown as 10 m.
        let found = import::underlay(&assets.join("oak.png"), pt(0.0, 0.0), 10_000.0).unwrap();
        let mut underlay = found.entry;
        underlay.asset = store.add_asset(&found.data, found.extension).unwrap();
        store
            .apply(&[
                Command::AddModel { model },
                Command::SetMaterial { material },
                Command::SetUnderlay { floor: None, underlay: Some(underlay) },
            ])
            .unwrap();
    });
    app.keys("1f");
    app.settle();
    app.shot("imports");

    let before = app.saved().floors[0].underlay.clone().unwrap();
    app.click(SCALE_BUTTON.0, SCALE_BUTTON.1);
    app.click(450.0, 300.0);
    app.click(650.0, 300.0);
    app.keys("4m");
    app.shot("scaling");
    app.key("enter", Modifiers::default());
    let after = app.saved().floors[0].underlay.clone().unwrap();
    assert!(after.mm_per_px != before.mm_per_px, "the image was scaled");
    app.settle();
    app.shot("scaled");
}
