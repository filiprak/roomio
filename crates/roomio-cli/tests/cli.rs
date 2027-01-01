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
    h.ok(&["door", "@", "--wall", &right]);
    h.ok(&["window", "@", "--wall", &top, "--width", "1.5m"]);
    let item = h.ok(&["item", "add", "@", "sofa", "--at", "2m,1m", "--rotate", "-90"]);
    assert_eq!(item["created"][0]["kind"], "item");
    h.ok(&["room", "set", "@", "living", "--floor", "tile", "--walls", "paint-sage"]);
    h.ok(&["room", "resize", "@", "Living", "--width", "5m"]);
    let f = h.floor();
    assert_eq!(f["rooms"][0]["size"][0], 5000.0);
    assert_eq!(f["rooms"][0]["floor_material"], "tile");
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
