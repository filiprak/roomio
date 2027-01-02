//! Runs the real binary the way a person or an agent would.
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Home {
    _dir: tempfile::TempDir,
    file: PathBuf,
}

fn raw(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_roomio"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

impl Home {
    fn new(extra: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("home.roomio");
        let home = Self { _dir: dir, file };
        home.ok(&[&["new", "@"], extra].concat());
        home
    }
    /// `@` stands for the project file.
    fn call(&self, args: &[&str], stdin: &str) -> (bool, Value) {
        let file = self.file.to_str().unwrap();
        let mut full = vec!["--json"];
        full.extend(args.iter().map(|a| if *a == "@" { file } else { a }));
        let out = raw(&full, stdin);
        let text = String::from_utf8(out.stdout).unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        let value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{full:?}: {text}{err}"));
        (out.status.success(), value)
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (ok, v) = self.call(args, "");
        assert!(ok, "{args:?}: {v}");
        v
    }
    fn fails(&self, args: &[&str]) -> String {
        let (ok, v) = self.call(args, "");
        assert!(!ok, "{args:?} should fail: {v}");
        v["error"].as_str().unwrap().into()
    }
    fn floor(&self) -> Value {
        self.ok(&["show", "@"])["floors"][0].clone()
    }
}

#[test]
fn builds_and_furnishes_an_apartment() {
    let h = Home::new(&["--name", "Flat", "--height", "2.7m"]);
    h.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Living"]);
    h.ok(&["room", "add", "@", "--at", "4.12m,0", "--size", "300,300", "--name", "Kitchen"]);
    let f = h.floor();
    assert_eq!(f["height"], 2700.0);
    assert_eq!(f["walls"].as_array().unwrap().len(), 7);
    assert_eq!(f["area_m2"], 21.0);
    let walls = f["rooms"][0]["walls"].as_array().unwrap();
    let right = walls.iter().find(|w| w["side"] == "right").unwrap()["id"].to_string();
    let top = walls.iter().find(|w| w["side"] == "top").unwrap()["id"].to_string();
    let door = h.ok(&["door", "@", "--wall", &right])["created"][0]["id"].to_string();
    h.ok(&["set-opening", "@", &door, "--closed", "true"]);
    assert_eq!(h.floor()["openings"][0]["closed"], true);
    h.ok(&["set-opening", "@", &door, "--closed", "false"]);
    assert_eq!(h.floor()["openings"][0]["closed"], false);
    h.ok(&["set-opening", "@", &door, "--leaf", "oak", "--strip", "black-metal"]);
    h.ok(&["set-opening", "@", &door, "--frame", "steel", "--strip", ""]);
    let made = h.floor()["openings"][0].clone();
    assert_eq!((&made["leaf"], &made["frame"]), (&"oak".into(), &"steel".into()));
    assert!(made["strip"].is_null());
    h.ok(&["window", "@", "--wall", &top, "--width", "1.5m"]);
    let item = h.ok(&["item", "add", "@", "sofa", "--at", "2m,1m", "--rotate", "-90"]);
    assert_eq!(item["created"][0]["kind"], "item");
    let id = item["created"][0]["id"].to_string();
    h.ok(&["item", "set", "@", &id, "--flipped", "true"]);
    assert_eq!(h.floor()["items"][0]["flipped"], true);
    h.ok(&["item", "set", "@", &id, "--flipped", "false"]);
    assert!(h.floor()["items"][0]["flipped"].is_null());
    h.ok(&["room", "set", "@", "living", "--floor", "tile", "--walls", "paint-sage"]);
    h.ok(&["room", "resize", "@", "Living", "--width", "5m"]);
    let f = h.floor();
    assert_eq!(f["rooms"][0]["size"][0], 5000.0);
    assert_eq!(f["rooms"][0]["floor_material"], "tile");
    let shape = ["--at", "0,0", "--size", "2m,1m"];
    let patch =
        h.ok(&[&["room", "patch", "@", "living", "--material", "oak"], &shape[..]].concat());
    assert_eq!(patch["created"][0]["kind"], "floor patch");
    let id = patch["created"][0]["id"].to_string();
    let corners = ["0,0", "1m,0", "1m,1m", "0,1m"];
    h.ok(&[&["room", "set-patch", "@", &id, "--points"], &corners[..]].concat());
    let patches = || h.floor()["rooms"][0]["patches"].clone();
    assert_eq!((&patches()[0]["area_m2"], &patches()[0]["material"]), (&1.0.into(), &"oak".into()));
    h.ok(&["rm", "@", &id]);
    assert_eq!(patches().as_array().unwrap().len(), 0);
    assert_eq!(f["openings"].as_array().unwrap().len(), 2);
    assert_eq!(f["items"][0]["rotation"], 270.0);
    assert_eq!(f["items"][0]["room"], f["rooms"][0]["id"]);
}

#[test]
fn undo_redo_and_versions() {
    let h = Home::new(&[]);
    h.ok(&["room", "add", "@", "--size", "4m,3m"]);
    h.ok(&["version", "save", "@", "Box"]);
    h.ok(&["room", "add", "@", "--at", "10m,0", "--size", "4m,3m"]);
    let rooms = || h.floor()["rooms"].as_array().unwrap().len();
    assert_eq!(h.ok(&["undo", "@", "--steps", "9"])["steps"].as_array().unwrap().len(), 2);
    assert_eq!(rooms(), 0);
    h.ok(&["redo", "@", "--steps", "2"]);
    assert_eq!(rooms(), 2);
    h.ok(&["version", "restore", "@", "Box"]);
    assert_eq!(rooms(), 1);
    assert_eq!(h.ok(&["version", "list", "@"]).as_array().unwrap().len(), 1);
    assert!(h.ok(&["version", "list", "@", "--all"]).as_array().unwrap().len() > 3);
}

#[test]
fn batches_run_from_stdin_as_one_step() {
    let h = Home::new(&[]);
    let script = r#"[
        {"op": "add_room", "points": [[0,0],[4000,0],[4000,3000],[0,3000]], "name": "Hall"},
        {"op": "add_item", "model": "table", "at": [2000, 1500]}
    ]"#;
    let (ok, v) = h.call(&["apply", "@"], script);
    assert!(ok, "{v}");
    assert_eq!(v["created"][0]["kind"], "room");
    h.ok(&["undo", "@"]);
    assert_eq!(h.floor()["walls"].as_array().unwrap().len(), 0);
    let (ok, v) = h.call(&["apply", "@"], r#"[{"op": "add_sofa"}]"#);
    assert!(!ok && v["error"].as_str().unwrap().contains("command 1"), "{v}");
}

#[test]
fn errors_say_what_is_wrong() {
    let h = Home::new(&[]);
    h.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Hall"]);
    assert!(h.fails(&["item", "add", "@", "throne", "--at", "0,0"]).contains("throne"));
    assert!(h.fails(&["room", "set", "@", "Attic", "--name", "x"]).contains("Hall ("));
    assert!(h.fails(&["wall", "add", "@", "--from", "1", "--to", "2,3"]).contains("x,y"));
    assert!(h.fails(&["rm", "@", "4711"]).contains("4711"));
    assert!(h.fails(&["new", "@"]).contains("already exists"));
}

#[test]
fn imperial_projects_read_and_show_feet() {
    let h = Home::new(&["--imperial"]);
    h.ok(&["room", "add", "@", "--size", "12'6\",10ft"]);
    assert_eq!(h.floor()["rooms"][0]["size"][0], 3810.0);
    let out = raw(&["show", h.file.to_str().unwrap()], "");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("125 ft² (12' 6\" × 10' 0\")"), "{text}");
}

#[test]
fn schema_lists_every_command() {
    let out = raw(&["schema"], "");
    let text = String::from_utf8(out.stdout).unwrap();
    for op in ["add_wall", "add_room", "update_item", "set_underlay", "remove"] {
        assert!(text.contains(op), "{op}");
    }
}

#[test]
fn imports_models_textures_and_plans() {
    let home = Home::new(&[]);
    let assets = concat!(env!("CARGO_MANIFEST_DIR"), "/../roomio-io/assets");
    let (sofa, oak) = (format!("{assets}/sofa.glb"), format!("{assets}/oak.png"));

    let v = home.ok(&["model", "add", "@", &sofa, "--name", "My sofa"]);
    assert_eq!(v["model"]["key"], "sofa-2", "the name of the built-in one is taken");
    assert_eq!(v["model"]["size"], serde_json::json!([2100.0, 900.0, 800.0]));
    home.ok(&["item", "add", "@", "sofa-2", "--at", "1m,1m"]);
    assert!(home.fails(&["model", "rm", "@", "sofa-2"]).contains("still placed"));

    home.ok(&["material", "add", "@", "parquet", "--texture", &oak, "--tile", "1.2m"]);
    let list = home.ok(&["material", "list", "@"]);
    let parquet = list.as_array().unwrap().iter().find(|m| m["key"] == "parquet").unwrap();
    assert_eq!(parquet["tile"], 1200.0);
    assert!(parquet["texture"].is_string());

    // 512 of 1024 pixels are 4 m, so the image is 8 m wide.
    home.ok(&["plan-image", "set", "@", &oak]);
    let scale = ["--from", "256,0", "--to", "768,0", "--length", "4m", "--pixels"];
    home.ok(&[&["plan-image", "scale", "@"], &scale[..]].concat());
    home.ok(&["plan-image", "rm", "@"]);
    assert!(home.fails(&[&["plan-image", "scale", "@"], &scale[..]].concat()).contains("image"));
}

#[test]
fn renders_a_picture() {
    let home = Home::new(&[]);
    let out = home.file.with_extension("png");
    let out = out.to_str().unwrap();
    assert!(home.fails(&["render", "@", out]).contains("nothing to show"));
    home.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Den"]);
    for view in [&["--room", "den"][..], &["--down", "90"]] {
        home.ok(&[&["render", "@", out, "--size", "320x200"], view].concat());
        let image = image::open(out).unwrap().into_rgb8();
        assert_eq!(image.dimensions(), (320, 200));
        let first = image.get_pixel(0, 0);
        assert!(image.pixels().any(|p| p != first), "the picture is not empty");

        home.ok(&[&["render", "@", out, "--size", "320x200", "--outlines"], view].concat());
        let lined = image::open(out).unwrap().into_rgb8();
        let darker =
            image.pixels().zip(lined.pixels()).filter(|(a, b)| a.0[1].saturating_sub(b.0[1]) > 40);
        assert!(darker.count() > 100, "there are lines along the edges");

        let realistic = ["render", "@", out, "--size", "320x200", "--realistic", "--samples", "4"];
        home.ok(&[&realistic[..], view].concat());
        let traced = image::open(out).unwrap().into_rgb8();
        assert_eq!(traced.dimensions(), (320, 200));
        assert!(traced != image, "light is followed");

        home.ok(&[&realistic[..], &["--baked"], view].concat());
        let baked = image::open(out).unwrap().into_rgb8();
        assert!(baked != image && baked != traced, "light is kept on the surfaces");
    }
}

#[test]
fn changes_time_and_surroundings() {
    let home = Home::new(&[]);
    home.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Den"]);
    let out = home.file.with_extension("png");
    let look = || {
        let view = ["render", "@", out.to_str().unwrap(), "--size", "160x100", "--eye"];
        home.ok(&[&view[..], &["-4m,1m", "--toward", "-9m,1m"]].concat());
        image::open(&out).unwrap().into_rgb8()
    };
    let brightness = |i: &image::RgbImage| i.pixels().map(|p| p.0[1] as u32).sum::<u32>();
    let open = look();
    home.ok(&["surroundings", "@", "garden"]);
    let garden = look();
    assert!(garden != open, "there are trees");
    home.ok(&["sun", "@", "--time", "night"]);
    assert!(brightness(&look()) * 3 < brightness(&garden) * 2, "it is dark outside");
    home.ok(&["undo", "@", "--steps", "2"]);
    assert_eq!(look(), open);
}

#[test]
fn lamps_light_rooms_at_night() {
    let home = Home::new(&[]);
    home.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Den"]);
    home.ok(&["sun", "@", "--time", "night"]);
    let lamp = home.ok(&["item", "add", "@", "floor-lamp", "--at", "1m,1m"]);
    let id = lamp["created"][0]["id"].to_string();
    let out = home.file.with_extension("png");
    let brightness = || {
        let view = ["render", "@", out.to_str().unwrap(), "--size", "160x100", "--room", "den"];
        home.ok(&view);
        let image = image::open(&out).unwrap().into_rgb8();
        image.pixels().map(|p| p.0[1] as u32).sum::<u32>()
    };
    let on = brightness();
    home.ok(&["item", "set", "@", &id, "--light", "0"]);
    assert!(on > brightness() * 11 / 10);
    assert!(home.fails(&["item", "set", "@", &id, "--light", "1e9"]).contains("light"));
}

#[test]
fn lighting_changes_light_and_pictures() {
    let home = Home::new(&[]);
    home.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Den"]);
    home.ok(&["item", "add", "@", "floor-lamp", "--at", "1m,1m"]);
    let out = home.file.with_extension("png");
    let look = || {
        let view = ["render", "@", out.to_str().unwrap(), "--size", "160x100", "--room", "den"];
        home.ok(&view);
        image::open(&out).unwrap().into_rgb8()
    };
    let sum = |i: &image::RgbImage, c: usize| i.pixels().map(|p| p.0[c] as u64).sum::<u64>();
    let natural = look();
    home.ok(&["lighting", "@", "--lamps", "on"]);
    assert!(sum(&look(), 1) > sum(&natural, 1), "lamps are on by day");
    home.ok(&["lighting", "@", "--look", "natural", "--exposure", "-1"]);
    assert!(sum(&look(), 1) < sum(&natural, 1));
    home.ok(&["lighting", "@", "--look", "natural", "--saturation", "0"]);
    assert!(look().pixels().all(|p| p.0.iter().all(|c| c.abs_diff(p.0[0]) < 2)), "no colours");
    home.ok(&["lighting", "@", "--look", "natural", "--warmth", "50"]);
    let warm = look();
    assert!(sum(&warm, 0) * sum(&natural, 2) > sum(&natural, 0) * sum(&warm, 2));
    home.ok(&["lighting", "@", "--look", "natural"]);
    assert_eq!(look(), natural);
    home.ok(&["lighting", "@", "--look", "studio"]);
    assert_eq!(home.ok(&["lighting", "@"])["lamps"], "on");
    assert!(home.fails(&["lighting", "@", "--contrast", "300"]).contains("contrast"));
}

#[test]
fn looks_at_a_room_from_any_height() {
    let home = Home::new(&[]);
    home.ok(&["room", "add", "@", "--size", "4m,3m", "--name", "Den"]);
    let out = home.file.with_extension("png");
    let picture = |height: &[&str]| {
        let view = ["render", "@", out.to_str().unwrap(), "--size", "160x100", "--room", "den"];
        home.ok(&[&view[..], height].concat());
        image::open(&out).unwrap().into_rgb8()
    };
    let usual = picture(&[]);
    assert!(usual == picture(&["--eye-height", "160cm"]));
    assert!(usual != picture(&["--eye-height", "60cm"]));
    assert!(usual == picture(&["--fov", "60"]));
    assert!(usual != picture(&["--fov", "90"]));
}

#[test]
fn remembers_settings() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_roomio"))
            .env("XDG_CONFIG_HOME", dir.path())
            .args(["--json", "settings"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let fresh = serde_json::json!(
        { "theme": "light", "grid": true, "outlines": false, "realistic": false,
          "light_resolution": 100, "eye_height": 1600.0, "fov": 60 });
    assert_eq!(run(&[]), fresh);
    run(&["--theme", "dark"]);
    run(&["--grid", "false"]);
    run(&["--outlines", "true"]);
    run(&["--realistic", "true"]);
    run(&["--light-resolution", "50"]);
    run(&["--eye-height", "1.2m"]);
    run(&["--fov", "75"]);
    let changed = serde_json::json!(
        { "theme": "dark", "grid": false, "outlines": true, "realistic": true,
          "light_resolution": 50, "eye_height": 1200.0, "fov": 75 });
    assert_eq!(run(&[]), changed);
    let high = Command::new(env!("CARGO_BIN_EXE_roomio"))
        .env("XDG_CONFIG_HOME", dir.path())
        .args(["settings", "--eye-height", "9m"])
        .output()
        .unwrap();
    assert!(!high.status.success());
    assert_eq!(run(&[]), changed);
}

#[test]
fn keeps_models_for_every_project() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("home.roomio");
    let file = file.to_str().unwrap();
    let run = |args: &[&str]| -> (bool, Value) {
        let out = Command::new(env!("CARGO_BIN_EXE_roomio"))
            .env("XDG_DATA_HOME", dir.path())
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        (out.status.success(), serde_json::from_slice(&out.stdout).unwrap())
    };
    let ok = |args: &[&str]| {
        let (ok, v) = run(args);
        assert!(ok, "{args:?}: {v}");
        v
    };
    let table = concat!(env!("CARGO_MANIFEST_DIR"), "/../roomio-io/assets/table.glb");
    ok(&["new", file]);
    assert_eq!(ok(&["library", "list"]), serde_json::json!([]));
    ok(&["library", "add", table, "--key", "desk", "--name", "My desk"]);
    assert!(!run(&["library", "add", table, "--key", "desk"]).0, "the key is taken");
    assert_eq!(ok(&["library", "list"])[0]["name"], "My desk");
    let all = ok(&["model", "list", file]);
    assert!(all.as_array().unwrap().iter().any(|m| m["key"] == "desk"));

    ok(&["item", "add", file, "desk", "--at", "1m,1m"]);
    ok(&["library", "rm", "desk"]);
    assert!(!run(&["library", "rm", "desk"]).0);
    ok(&["item", "add", file, "desk", "--at", "3m,1m"]);
    let items = ok(&["show", file])["floors"][0]["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 2, "the project has its own copy");
}

#[test]
fn shows_what_is_selected_in_the_app() {
    let home = Home::new(&[]);
    assert_eq!(home.ok(&["selection", "@"])["open"], false);
    home.ok(&["item", "add", "@", "sofa", "--at", "1m,1m"]);
    home.ok(&["item", "add", "@", "table", "--at", "4m,1m"]);
    let mut app = roomio_store::Store::open(&home.file).unwrap();
    let ids: Vec<_> = app.project().floors[0].items.iter().map(|i| i.id).rev().collect();
    app.publish_selection(&ids).unwrap();
    let v = home.ok(&["selection", "@"]);
    assert_eq!(v["open"], true);
    assert_eq!(v["selected"][0]["model"], "table");
    assert_eq!(
        (&v["selected"][1]["kind"], &v["selected"][1]["id"]),
        (&"item".into(), &ids[1].into())
    );
    let file = home.file.to_str().unwrap();
    let text = |args: &[&str]| String::from_utf8(raw(args, "").stdout).unwrap();
    assert_eq!(text(&["selection", file, "--ids"]).trim(), format!("{} {}", ids[0], ids[1]));
    assert!(text(&["selection", file]).starts_with(&format!("item {}: Dining table", ids[0])));
    home.ok(&["rm", "@", &ids[0].to_string()]);
    assert_eq!(home.ok(&["selection", "@"])["selected"].as_array().unwrap().len(), 1);
}
