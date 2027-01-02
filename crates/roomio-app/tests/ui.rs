//! Uses the real window with mouse and keyboard, offscreen. Set ROOMIO_SHOTS
//! to a directory to keep screenshots.
use gpui::{
    KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollDelta, ScrollEvent, point, px, size,
};
use image::RgbaImage;
use roomio_app::workspace;
use roomio_core::{
    Command, Item, Lamps, Lighting, Look, Project, Surroundings, Time, UnitSystem, pt,
};
use roomio_io::{Up, import};
use roomio_store::{Settings, SettingsFile, Shelf, Store, Theme};
use roomio_ui::testing::Offscreen;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::Duration;

/// Where "Set scale" is when nothing is selected.
const SCALE_BUTTON: (f32, f32) = (1050.0, 418.0);

/// Left of the cameras in the 3D view.
const OUTLINES_BUTTON: (f32, f32) = (850.0, 72.0);

/// In the panel on the right.
const GARDEN_BUTTON: (f32, f32) = (1095.0, 567.0);
const NIGHT_BUTTON: (f32, f32) = (1225.0, 710.0);

/// In the same panel, after scrolling.
const STUDIO_BUTTON: (f32, f32) = (1204.0, 415.0);
const LAMPS_OFF_BUTTON: (f32, f32) = (1225.0, 529.0);

/// The lamp in the living room, and where to switch it off.
const LAMP: (f32, f32) = (106.0, 368.0);
const SWITCH_BUTTON: (f32, f32) = (1060.0, 746.0);
/// Above the table in the kitchen.
const PENDANT: (f32, f32) = (421.0, 306.0);
const FURNITURE_TOOL: (f32, f32) = (22.0, 350.0);
const FIRST_MODEL: (f32, f32) = (150.0, 200.0);
const DOOR_LEAF: (f32, f32) = (1034.0, 454.0);
const LAMP_MODEL: (f32, f32) = (150.0, 600.0);

/// The door in the top wall, and where to close it.
const TOP_DOOR: (f32, f32) = (286.0, 237.0);
const SWING_BUTTON: (f32, f32) = (1060.0, 317.0);

/// In the settings dialog.
const DARK_BUTTON: (f32, f32) = (760.0, 178.0);
/// There while realistic light is on.
const QUARTER_BUTTON: (f32, f32) = (590.0, 312.0);
const HEIGHT_FIELD: (f32, f32) = (680.0, 302.0);
/// The knob at 60 degrees, and where it is for 80.
const FOV_KNOB: (f32, f32) = (654.0, 363.5);
const FOV_WIDE: (f32, f32) = (732.5, 363.5);
const IMPERIAL_BUTTON: (f32, f32) = (760.0, 474.0);

struct App {
    off: Offscreen,
    file: PathBuf,
    _dir: tempfile::TempDir,
    /// One window at a time: opening a graphics device crashes while another
    /// thread uses Vulkan (see `Engine::start`). Comes last, to be let go after
    /// the window.
    _turn: MutexGuard<'static, ()>,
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
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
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
        let settings = SettingsFile::at(dir.path().join("settings.json"));
        let mut app = Self { off: Self::window(store, settings), file, _dir: dir, _turn: turn };
        app.off.screenshot().unwrap();
        app
    }
    fn window(store: Store, settings: SettingsFile) -> Offscreen {
        let shelf = Shelf::at(settings.path().with_file_name("models"));
        Offscreen::open(size(px(1280.0), px(800.0)), |w, cx| {
            workspace::open(store, settings, shelf, w, cx)
        })
        .unwrap()
    }
    fn settings(&self) -> SettingsFile {
        SettingsFile::at(self.file.with_file_name("settings.json"))
    }
    /// Closes the app and starts it again.
    fn restart(self) -> Self {
        let settings = self.settings();
        let Self { off, file, _dir, _turn } = self;
        drop(off);
        let mut off = Self::window(Store::open(&file).unwrap(), settings);
        off.screenshot().unwrap();
        Self { off, file, _dir, _turn }
    }
    fn saved(&self) -> Project {
        Store::open(&self.file).unwrap().project().clone()
    }
    fn press(&mut self, p: Point<Pixels>) {
        self.press_with(p, Modifiers::default());
    }
    fn press_with(&mut self, p: Point<Pixels>, modifiers: Modifiers) {
        let button = MouseButton::Left;
        self.off.input(MouseMoveEvent { position: p, ..Default::default() }).unwrap();
        self.off
            .input(MouseDownEvent {
                button,
                position: p,
                modifiers,
                click_count: 1,
                ..Default::default()
            })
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
    fn scroll(&mut self, x: f32, y: f32, by: f32) {
        let delta = ScrollDelta::Pixels(point(px(0.0), px(by)));
        self.off.input(ScrollEvent { position: at(x, y), delta, ..Default::default() }).unwrap();
        self.off.screenshot().unwrap();
    }
    fn control_click(&mut self, x: f32, y: f32) {
        let (button, position) = (MouseButton::Left, at(x, y));
        let modifiers = Modifiers { control: true, ..Default::default() };
        let click_count = 1;
        self.off
            .input(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                ..Default::default()
            })
            .unwrap();
        self.off.input(MouseUpEvent { button, position, modifiers, click_count }).unwrap();
    }
    fn drag(&mut self, a: (f32, f32), b: (f32, f32)) {
        self.drag_with(Modifiers::default(), a, b);
    }
    fn shift_drag(&mut self, a: (f32, f32), b: (f32, f32)) {
        self.drag_with(Modifiers { shift: true, ..Default::default() }, a, b);
    }
    fn drag_with(&mut self, modifiers: Modifiers, a: (f32, f32), b: (f32, f32)) {
        self.press_with(at(a.0, a.1), modifiers);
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
        self.off.key(keystroke).unwrap();
    }
    fn keys(&mut self, keys: &str) {
        keys.chars().for_each(|c| self.key(&c.to_string(), Modifiers::default()));
    }
    /// Holds a key for a quarter of a second.
    fn hold(&mut self, key: &str) {
        self.keys(key);
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(50));
            let position = at(500.0, 500.0);
            self.off.input(MouseMoveEvent { position, ..Default::default() }).unwrap();
        }
        let keystroke = Keystroke { key: key.into(), ..Default::default() };
        self.off.input(KeyUpEvent { keystroke }).unwrap();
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

    // The keys for walking do nothing else.
    for key in ["w", "a", "s", "d", "q", "e"] {
        app.keys(key);
        // This looks around, there and back.
        app.drag((250.0, 200.0), (350.0, 250.0));
        app.drag((350.0, 250.0), (250.0, 200.0));
    }
    assert_eq!(app.saved(), p);
    assert!(!app.settings().load().unwrap().outlines);
    app.keys("h");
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
    app.keys("m");
    assert!(app.saved().floors[0].items[0].flipped);
    app.key("z", Modifiers { control: true, ..Default::default() });
    assert!(!app.saved().floors[0].items[0].flipped);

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

    // Straight from above, the sofa is easy to find.
    app.drag((500.0, 200.0), (500.0, 600.0));
    app.settle();
    app.shot("above");
    let sofa = |app: &App| app.saved().floors[0].items[0].at;
    let start = sofa(&app);
    app.click(397.0, 330.0);
    app.settle();
    app.shot("selected");
    assert_eq!(sofa(&app), start, "a click only selects");
    let shift = Modifiers { shift: true, ..Default::default() };
    app.key("left", shift);
    app.keys("t");
    app.shift_drag((397.0, 330.0), (480.0, 250.0));
    app.drag((480.0, 250.0), (397.0, 330.0));
    assert_eq!(sofa(&app), start, "nothing moves in 3D");

    let segments = at(960.0, 70.0);
    app.click(segments.x.into(), segments.y.into());
    let before = app.settle();
    app.shot("walk");
    app.hold("w");
    let walked = app.settle();
    assert!(walked != before, "W walks forward");
    app.shot("walked");
    app.hold("e");
    let higher = app.settle();
    assert!(higher != walked, "E goes up");
    assert!(!app.settings().load().unwrap().outlines, "and does nothing else");
    app.shot("higher");
    app.hold("q");
    assert!(app.settle() != higher, "Q goes down");

    let before = app.settle();
    app.settings().update(|s| s.eye_height = 600.0).unwrap();
    app.off.cx.advance_clock(Duration::from_secs(1));
    assert!(app.settle() != before, "a new height in the settings counts at once");
    app.shot("low");

    let before = app.settle();
    app.settings().update(|s| s.fov = 90).unwrap();
    app.off.cx.advance_clock(Duration::from_secs(1));
    assert!(app.settle() != before, "so does a new field of view");
    app.shot("wide");
}

#[test]
fn time_and_surroundings_can_be_chosen() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.shot("panel");
    app.click(GARDEN_BUTTON.0, GARDEN_BUTTON.1);
    assert_eq!(app.saved().surroundings, Surroundings::Garden);
    app.click(NIGHT_BUTTON.0, NIGHT_BUTTON.1);
    assert_eq!(app.saved().sun.time(), Time::Night);
    app.keys("3");
    app.settle();
    app.click(960.0, 70.0);
    app.settle();
    app.shot("night");
}

#[test]
fn lighting_can_be_chosen() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.scroll(1150.0, 600.0, -520.0);
    app.shot("lighting");
    app.click(STUDIO_BUTTON.0, STUDIO_BUTTON.1);
    assert_eq!(app.saved().lighting.look(), Some(Look::Studio));
    app.click(LAMPS_OFF_BUTTON.0, LAMPS_OFF_BUTTON.1);
    assert_eq!(app.saved().lighting, Lighting { lamps: Lamps::Off, ..Look::Studio.lighting() });
    app.shot("own");
}

#[test]
fn models_added_while_it_runs_can_be_placed() {
    let mut app = App::start(
        r#"[{"op": "add_room", "points": [[0, 0], [5000, 0], [5000, 4000], [0, 4000]]}]"#,
    );
    app.click(FURNITURE_TOOL.0, FURNITURE_TOOL.1);
    app.shot("before");
    // As the CLI does it, in another process.
    let shelf = Shelf::at(app.file.with_file_name("models"));
    let assets = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../roomio-io/assets"));
    let mut found =
        import::model(&shelf.project(), &assets.join("table.glb"), Up::Y, None).unwrap();
    found.entry.name = "My desk".into();
    let desk = shelf.add(found.entry, &found.data, found.extension).unwrap();
    app.settle();
    app.off.cx.advance_clock(Duration::from_millis(500));
    app.settle();
    app.shot("shelf");
    app.click(FIRST_MODEL.0, FIRST_MODEL.1);
    assert!(app.saved().models.is_empty(), "nothing is placed yet");
    app.click(600.0, 400.0);
    app.shot("from-shelf");
    let project = app.saved();
    assert_eq!(project.models.len(), 1);
    assert_eq!(project.models[0], desk);
    assert_eq!(project.floors[0].items[0].model, desk.key);
    assert!(Store::open(&app.file).unwrap().asset(&desk.asset).is_ok());
    app.key("z", Modifiers { control: true, ..Default::default() });
    assert!(app.saved().models.is_empty() && app.saved().floors[0].items.is_empty());
}

#[test]
fn lamps_can_be_placed_moved_and_switched() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    let lamps = |app: &App| -> Vec<Item> {
        let items = app.saved().floors[0].items.clone();
        items.into_iter().filter(|i| i.model == "floor-lamp").collect()
    };
    let before = lamps(&app);
    app.click(LAMP.0, LAMP.1);
    app.shot("lamp");
    app.click(SWITCH_BUTTON.0, SWITCH_BUTTON.1);
    assert_eq!(lamps(&app)[0].light, Some(0.0));
    let shift = Modifiers { shift: true, ..Default::default() };
    app.key("right", Modifiers::default());
    assert_eq!(lamps(&app)[0].at, before[0].at, "arrow keys need Shift");
    app.key("right", shift);
    app.key("left", shift);
    app.shift_drag(LAMP, (LAMP.0 + 60.0, LAMP.1));
    assert!(lamps(&app)[0].at.x > before[0].at.x + 1000.0);
    app.click(FURNITURE_TOOL.0, FURNITURE_TOOL.1);
    app.shot("library");
    app.click(LAMP_MODEL.0, LAMP_MODEL.1);
    app.click(600.0, 480.0);
    assert_eq!(lamps(&app).len(), before.len() + 1);
    // The pendant hangs above the table, so it is what one gets there.
    app.key("escape", Modifiers::default());
    app.click(PENDANT.0, PENDANT.1);
    app.shot("pendant");
    let wheel = gpui::ScrollEvent {
        position: at(LAMP_MODEL.0, LAMP_MODEL.1),
        delta: gpui::ScrollDelta::Pixels(at(0.0, -900.0)),
        ..Default::default()
    };
    app.off.input(wheel).unwrap();
    app.settle();
    app.shot("lamps");
    app.shift_drag(PENDANT, (PENDANT.0, PENDANT.1 + 40.0));
    let items = app.saved().floors[0].items.clone();
    let find = |model: &str| items.iter().find(|i| i.model == model).unwrap().at;
    assert!(find("pendant-lamp").y > 2000.0, "{}", find("pendant-lamp").y);
    assert_eq!(find("table").y, 1700.0);
}

#[test]
fn doors_close_and_open() {
    // A wide door in every wall, so that there is one wherever one looks.
    let mut app = App::start(
        r#"[{"op": "add_room", "points": [[0, 0], [4000, 0], [4000, 4000], [0, 4000]]},
            {"op": "add_opening", "wall": 2, "kind": "door", "width": 3000},
            {"op": "add_opening", "wall": 3, "kind": "door", "width": 3000},
            {"op": "add_opening", "wall": 4, "kind": "door", "width": 3000},
            {"op": "add_opening", "wall": 5, "kind": "door", "width": 3000}]"#,
    );
    let closed = |app: &App| app.saved().floors[0].openings.iter().filter(|o| o.closed).count();
    let doors: Vec<_> = app.saved().floors[0].openings.iter().map(|o| o.id).collect();
    assert_eq!(closed(&app), 0);
    app.shot("doors");
    app.click(TOP_DOOR.0, TOP_DOOR.1);
    app.shot("door");
    app.click(SWING_BUTTON.0, SWING_BUTTON.1);
    app.shot("door-closed");
    assert_eq!(closed(&app), 1);
    app.click(SWING_BUTTON.0, SWING_BUTTON.1);
    assert_eq!(closed(&app), 0);

    let close = |id: &u32| format!(r#"{{"op": "update_opening", "id": {id}, "closed": true}}"#);
    let all: Vec<_> = doors.iter().map(close).collect();
    let all: Vec<Command> = serde_json::from_str(&format!("[{}]", all.join(","))).unwrap();
    Store::open(&app.file).unwrap().apply(&all).unwrap();
    app.off.cx.advance_clock(Duration::from_secs(1));
    app.keys("3");
    app.settle();
    app.click(960.0, 70.0);
    let before = app.settle();
    app.shot("walk-closed");
    app.click(350.0, 420.0);
    assert!(app.settle() != before, "the door swings open");
    app.shot("walk-open");
    assert_eq!(closed(&app), 3, "a click while walking opens the door");
}

#[test]
fn light_gets_realistic_while_nothing_moves() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.keys("3");
    let plain = app.settle();
    app.keys("l");
    assert!(app.settings().load().unwrap().realistic);
    // `settle` could take the pause before the light starts for the end.
    let wait = |app: &mut App, done: &dyn Fn(&RgbaImage) -> bool| {
        (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            done(&app.off.screenshot().unwrap())
        })
    };
    // Away from the button, which changes at once.
    let middle = |i: &RgbaImage| {
        let (w, h) = i.dimensions();
        image::imageops::crop_imm(i, w / 4, h / 4, w / 2, h / 2).to_image()
    };
    let before = middle(&plain);
    assert!(wait(&mut app, &|i| middle(i) != before), "light is followed");
    app.shot("realistic");
    app.keys("l");
    assert!(wait(&mut app, &|i| middle(i) == before), "and can be switched off at any time");
}

#[test]
fn realistic_light_can_have_a_lower_resolution() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.keys("3");
    app.settle();
    app.keys("l");
    app.key(",", Modifiers { control: true, ..Default::default() });
    app.settle();
    app.shot("settings-resolution");
    app.click(QUARTER_BUTTON.0, QUARTER_BUTTON.1);
    assert_eq!(app.settings().load().unwrap().light_resolution, 25);
    app.settle();
    app.shot("settings-quarter");
    app.key("escape", Modifiers::default());

    // Neighbouring pixels differ less in a picture that was made larger.
    let detail = |app: &mut App| {
        let image = app.off.screenshot().unwrap();
        let (w, h) = image.dimensions();
        let (xs, ys) = (w / 4..w * 3 / 4, h / 4..h * 3 / 4);
        let step = |x, y| {
            let [a, b] = [x, x + 1].map(|x| image.get_pixel(x, y).0[1]);
            a.abs_diff(b) as u64
        };
        ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| step(x, y)).sum::<u64>()
    };
    let wait = |app: &mut App, done: &dyn Fn(u64) -> bool| {
        (0..400).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            done(detail(app))
        })
    };
    app.keys("l");
    app.settle();
    let sharp = detail(&mut app);
    app.keys("l");
    assert!(wait(&mut app, &|d| d < sharp * 3 / 4), "the still view is coarser");
    app.shot("quarter");
}

#[test]
fn outlines_can_be_switched_on_and_stay_on() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.keys("3");
    // Counts dark pixels where the model is, away from panels and buttons.
    let dark = |app: &mut App| {
        let image = app.settle();
        let (w, h) = image.dimensions();
        let middle = image
            .enumerate_pixels()
            .filter(|(x, y, _)| (w / 5..w * 7 / 10).contains(x) && (h / 5..h * 4 / 5).contains(y));
        middle.filter(|(.., p)| p.0[..3].iter().all(|v| *v < 60)).count()
    };
    let plain = dark(&mut app);
    app.keys("u");
    let lined = dark(&mut app);
    app.shot("outlines");
    assert!(lined > plain + 2000, "{plain} dark pixels became {lined}");
    assert!(app.settings().load().unwrap().outlines);

    let mut app = app.restart();
    app.keys("3");
    assert!(dark(&mut app) > plain + 2000, "still there after a restart");
    app.click(OUTLINES_BUTTON.0, OUTLINES_BUTTON.1);
    assert!(!app.settings().load().unwrap().outlines, "the button switches them off");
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

#[test]
fn settings_survive_a_restart() {
    let mut app = App::start("[]");
    let paper = |app: &mut App| app.off.screenshot().unwrap().get_pixel(200, 1400).0[0];
    assert!(paper(&mut app) > 200, "light at first");

    app.key(",", Modifiers { control: true, ..Default::default() });
    app.settle();
    app.shot("settings-light");
    app.click(DARK_BUTTON.0, DARK_BUTTON.1);
    app.settle();
    app.shot("settings-dark");
    assert_eq!(app.settings().load().unwrap().theme, Theme::Dark);
    app.click(HEIGHT_FIELD.0, HEIGHT_FIELD.1);
    app.key("a", Modifiers { control: true, ..Default::default() });
    app.keys("9m");
    app.key("enter", Modifiers::default());
    assert_eq!(app.settings().load().unwrap().eye_height, 1600.0, "9 m is refused");
    app.click(HEIGHT_FIELD.0, HEIGHT_FIELD.1);
    app.key("a", Modifiers { control: true, ..Default::default() });
    app.keys("120");
    app.key("enter", Modifiers::default());
    app.settle();
    app.shot("settings-height");
    assert_eq!(app.settings().load().unwrap().eye_height, 1200.0);
    app.drag(FOV_KNOB, FOV_WIDE);
    app.settle();
    app.shot("settings-fov");
    assert_eq!(app.settings().load().unwrap().fov, 80);
    app.click(IMPERIAL_BUTTON.0, IMPERIAL_BUTTON.1);
    assert_eq!(app.saved().units, UnitSystem::Imperial);
    app.key("escape", Modifiers::default());
    app.settle();

    // The keyboard is back with the plan.
    app.keys("g");
    let saved = Settings {
        theme: Theme::Dark,
        grid: false,
        eye_height: 1200.0,
        fov: 80,
        ..Default::default()
    };
    assert_eq!(app.settings().load().unwrap(), saved);

    let mut app = app.restart();
    app.settle();
    app.shot("restarted");
    assert!(paper(&mut app) < 80, "still dark");
    assert_eq!(app.settings().load().unwrap(), saved);

    // A change from outside, as by `roomio settings`, shows up by itself.
    app.settings().update(|s| s.theme = Theme::Light).unwrap();
    app.off.cx.advance_clock(Duration::from_secs(1));
    assert!(paper(&mut app) > 200, "light again");
}

#[test]
fn shows_a_hand_over_what_can_be_clicked() {
    let mut app = App::start("[]");
    let cursor = |app: &mut App, x: f32, y: f32| {
        app.off.input(MouseMoveEvent { position: at(x, y), ..Default::default() }).unwrap();
        app.off.cursor().unwrap()
    };
    assert_eq!(cursor(&mut app, 300.0, 200.0), "Arrow", "the plan");
    assert_eq!(cursor(&mut app, 88.0, 24.0), "PointingHand", "a button");

    app.click(88.0, 24.0);
    app.settle();
    app.shot("menu");
    assert_eq!(cursor(&mut app, 88.0, 70.0), "PointingHand", "a menu row");
    assert_eq!(cursor(&mut app, 178.0, 70.0), "PointingHand", "the end of a menu row");
    app.key("escape", Modifiers::default());

    app.click(178.0, 24.0);
    app.settle();
    app.shot("floors");
    assert_eq!(cursor(&mut app, 164.0, 70.0), "PointingHand", "the check mark of a row");
    app.key("escape", Modifiers::default());

    app.key(",", Modifiers { control: true, ..Default::default() });
    app.settle();
    // All of the switch's row reacts to clicks.
    assert_eq!(cursor(&mut app, 800.0, 212.0), "PointingHand", "a switch");
    app.click(800.0, 212.0);
    assert!(!app.settings().load().unwrap().grid);
}

#[test]
fn part_of_a_floor_gets_another_surface() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.key("p", Modifiers::default());
    app.click(420.0, 300.0);
    app.click(560.0, 380.0);
    let saved = app.saved();
    let patches: Vec<_> = saved.floors[0].rooms.iter().flat_map(|r| &r.patches).collect();
    assert_eq!(patches.len(), 1);
    app.settle();
    app.shot("patch");
}

#[test]
fn doors_get_other_materials() {
    let mut app = App::start(include_str!("../../../examples/apartment.json"));
    app.click(227.0, 426.0);
    app.shot("door-panel");
    // Pointing at the first swatch of the leaf shows it up close.
    let before = app.settle();
    let over = MouseMoveEvent { position: at(DOOR_LEAF.0, DOOR_LEAF.1), ..Default::default() };
    app.off.input(over).unwrap();
    app.off.cx.advance_clock(Duration::from_secs(1));
    let after = app.settle();
    app.shot("close-up");
    let changed = before.pixels().zip(after.pixels()).filter(|(a, b)| a != b).count();
    assert!(changed > 240 * 240, "{changed}");
    app.click(DOOR_LEAF.0, DOOR_LEAF.1);
    let made = app.saved().floors[0].openings.iter().filter_map(|o| o.leaf.clone()).next();
    app.shot("door-oak");
    assert_eq!(made.as_deref(), Some("oak"));
}

#[test]
fn control_click_selects_several() {
    let mut app = App::start(
        r#"[{"op": "add_item", "model": "sofa", "at": [0, 0]},
            {"op": "add_item", "model": "table", "at": [4000, 0]}]"#,
    );
    let ids: Vec<_> = app.saved().floors[0].items.iter().map(|i| i.id).collect();
    let selected = |app: &App| Store::open(&app.file).unwrap().selection().unwrap().unwrap();
    // Looks for a place where a click hits something, in the plan or in 3D.
    let find = |app: &mut App, xs: std::ops::Range<usize>, y: f32, id| {
        let found = xs.step_by(25).find(|x| {
            app.click(*x as f32, y);
            selected(app) == [id]
        });
        found.expect("it is somewhere") as f32
    };
    app.keys("1");
    app.settle();
    let sofa = find(&mut app, 60..1000, 420.0, ids[0]);
    let table = find(&mut app, 60..1000, 420.0, ids[1]);
    app.click(sofa, 420.0);
    app.control_click(table, 420.0);
    assert_eq!(selected(&app), ids);
    app.shot("group");
    app.control_click(sofa, 420.0);
    assert_eq!(selected(&app), [ids[1]]);

    app.keys("3");
    app.settle();
    let y = (300..600).step_by(25).map(|y| y as f32).find(|y| {
        (100..1000).step_by(50).any(|x| {
            app.click(x as f32, *y);
            selected(&app) == [ids[0]]
        })
    });
    let y = y.expect("the sofa is in view");
    let sofa = find(&mut app, 60..1000, y, ids[0]);
    app.key("escape", Modifiers::default());
    app.control_click(sofa, y);
    assert_eq!(selected(&app), [ids[0]]);
    app.control_click(sofa, y);
    assert!(selected(&app).is_empty());
    app.key("escape", Modifiers::default());
}
