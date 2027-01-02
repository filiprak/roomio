mod args;
mod files;
mod picture;
mod text;

use anyhow::{Context, Result, anyhow, bail};
use args::*;
use clap::Parser;
use roomio_core::{Command, Id, OpeningKind, Project, Pt, Report, UnitSystem, pt};
use roomio_store::{Revision, Settings, SettingsFile, Shelf, Store};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

/// What an action has to say, for people and for programs.
struct Output {
    text: String,
    json: Value,
}

fn say(text: impl Into<String>, json: Value) -> Result<Output> {
    Ok(Output { text: text.into(), json })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let as_json = cli.json;
    match run(cli.action) {
        Ok(out) => {
            let text = if as_json { format!("{:#}", out.json) } else { out.text };
            // A closed pipe (`roomio show | head`) is not an error.
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                format!("{}\n", text.trim_end()).as_bytes(),
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            if as_json {
                println!("{:#}", json!({ "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

/// Reads user input in the units of a project.
struct Reader<'a>(&'a Project);

impl Reader<'_> {
    fn length(&self, text: &str) -> Result<f64> {
        Ok(self.0.units.parse_length(text)?)
    }
    fn maybe(&self, text: &Option<String>) -> Result<Option<f64>> {
        text.as_deref().map(|t| self.length(t)).transpose()
    }
    fn lengths<const N: usize>(&self, text: &str, form: &str) -> Result<[f64; N]> {
        let parts = text.split(',').map(|t| self.length(t)).collect::<Result<Vec<_>>>()?;
        parts.try_into().map_err(|_| anyhow!("'{text}' should look like {form}"))
    }
    fn point(&self, text: &str) -> Result<Pt> {
        self.lengths(text, "x,y (use a dot for decimals)").map(Pt::from)
    }
    /// Corners from the top left one, and the width and depth.
    fn rectangle(&self, at: &str, size: &str) -> Result<Vec<Pt>> {
        let o = self.point(at)?;
        let [w, d] = self.lengths(size, "width,depth")?;
        Ok(vec![o, o + pt(w, 0.0), o + pt(w, d), o + pt(0.0, d)])
    }
    fn patch(&self, shape: &PatchShape) -> Result<Option<Vec<Pt>>> {
        match (&shape.at, &shape.size) {
            (Some(at), Some(size)) => self.rectangle(at, size).map(Some),
            _ if shape.points.is_empty() => Ok(None),
            _ => shape.points.iter().map(|p| self.point(p)).collect::<Result<_>>().map(Some),
        }
    }
    fn size(&self, text: &Option<String>) -> Result<Option<[f64; 3]>> {
        text.as_deref().map(|t| self.lengths(t, "width,depth,height")).transpose()
    }
    fn floor(&self, on: &OnFloor) -> Result<Option<Id>> {
        on.floor.as_deref().map(|f| self.floor_named(f)).transpose()
    }
    fn floor_named(&self, text: &str) -> Result<Id> {
        pick("floor", text, self.0.floors.iter().map(|f| (f.id, f.name.as_str())))
    }
    fn room(&self, text: &str) -> Result<Id> {
        let rooms = self.0.floors.iter().flat_map(|f| &f.rooms);
        pick("room", text, rooms.map(|r| (r.id, r.name.as_str())))
    }
}

/// Finds something by id or by name.
fn pick<'a>(what: &str, text: &str, all: impl Iterator<Item = (Id, &'a str)>) -> Result<Id> {
    let all: Vec<_> = all.collect();
    if let Some((id, _)) = all.iter().find(|(id, _)| id.to_string() == text) {
        return Ok(*id);
    }
    let named: Vec<Id> = all
        .iter()
        .filter(|(_, name)| name.to_lowercase() == text.to_lowercase())
        .map(|(id, _)| *id)
        .collect();
    match named[..] {
        [id] => Ok(id),
        [] => {
            let known: Vec<String> = all.iter().map(|(id, n)| format!("{n} ({id})")).collect();
            bail!("there is no {what} '{text}'; known: {}", known.join(", "))
        }
        _ => bail!("several {what}s are called '{text}'; use one of the ids {named:?}"),
    }
}

/// Opens the project, turns arguments into commands and applies them.
fn edit(file: &Path, build: impl FnOnce(&Reader) -> Result<Command>) -> Result<Output> {
    let mut store = Store::open(file)?;
    let command = build(&Reader(store.project()))?;
    apply(&mut store, vec![command])
}

fn apply(store: &mut Store, commands: Vec<Command>) -> Result<Output> {
    let before = store.revision();
    let commands = Shelf::user().supply(store, commands)?;
    let created = store.apply(&commands)?;
    let kinds = store.project().kinds();
    let named: Vec<String> =
        created.iter().filter_map(|id| Some(format!("{} {id}", kinds.get(id)?))).collect();
    let text = match (named.is_empty(), store.revision() == before) {
        (false, _) => format!("Created {}", named.join(", ")),
        (true, false) => "Done".into(),
        (true, true) => "Nothing to change".into(),
    };
    let objects: Vec<Value> =
        created.iter().map(|id| json!({ "id": id, "kind": kinds.get(id) })).collect();
    say(text, json!({ "created": objects, "revision": store.revision() }))
}

fn selection(file: &Path, only_ids: bool) -> Result<Output> {
    let store = Store::open(file)?;
    let selected = store.selection()?;
    let open = selected.is_some();
    let ids = selected.unwrap_or_default();
    let kinds = store.project().kinds();
    let report = Report::of(store.project());
    let text = match (only_ids, open) {
        (true, _) => ids.iter().map(Id::to_string).collect::<Vec<_>>().join(" "),
        (_, false) => "The project is not open in the app".into(),
        _ if ids.is_empty() => "Nothing is selected".into(),
        _ => text::objects(&report, &kinds, &ids),
    };
    let report = serde_json::to_value(&report)?;
    let objects: Vec<Value> = ids
        .iter()
        .filter_map(|id| {
            let mut object = object(&report, *id)?;
            object["kind"] = json!(kinds.get(id));
            Some(object)
        })
        .collect();
    say(text, json!({ "open": open, "selected": objects }))
}

/// What a report says about one object, and the floor it is on.
fn object(report: &Value, id: Id) -> Option<Value> {
    let list = |v: &Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
    report["floors"].as_array()?.iter().find_map(|floor| {
        let rooms = list(floor, "rooms");
        let patches = rooms.iter().flat_map(|r| list(r, "patches"));
        let others = ["walls", "openings", "items"].into_iter().flat_map(|key| list(floor, key));
        let mut found = patches.chain(others).chain(rooms.clone()).find(|o| o["id"] == id)?;
        found["floor"] = floor["id"].clone();
        Some(found)
    })
}

fn run(action: Action) -> Result<Output> {
    match action {
        Action::New { file, name, imperial, height } => {
            let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned());
            let mut project = Project::new(name.or(stem).unwrap_or_else(|| "Home".into()));
            if imperial {
                project.units = UnitSystem::Imperial;
            }
            if let Some(height) = Reader(&project).maybe(&height)? {
                let id = project.floors[0].id;
                project.apply(&[Command::UpdateFloor { id, name: None, height: Some(height) }])?;
            }
            let store = Store::create(&file, project)?;
            say(
                format!("Created {}", file.display()),
                json!({ "file": file, "revision": store.revision() }),
            )
        }
        Action::Show { file } => {
            let store = Store::open(&file)?;
            let report = Report::of(store.project());
            say(text::report(&report), serde_json::to_value(&report)?)
        }
        Action::Selection { file, ids } => selection(&file, ids),
        Action::Apply { file, script } => {
            let mut source = String::new();
            if script == Path::new("-") {
                std::io::stdin().read_to_string(&mut source)?;
            } else {
                source = std::fs::read_to_string(&script)
                    .with_context(|| format!("cannot read {}", script.display()))?;
            }
            let value: Value = serde_json::from_str(&source).context("the script is not JSON")?;
            let list = match value {
                Value::Array(list) => list,
                one => vec![one],
            };
            let commands = list
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    serde_json::from_value(v).with_context(|| format!("command {}", i + 1))
                })
                .collect::<Result<Vec<Command>>>()?;
            apply(&mut Store::open(&file)?, commands)
        }
        Action::Schema => {
            let schema = serde_json::to_value(schemars::schema_for!(Vec<Command>))?;
            say(format!("{schema:#}"), schema)
        }
        Action::Set { file, name, units, facade } => edit(&file, |_| {
            let units = units.map(|u| match u {
                Units::Metric => UnitSystem::Metric,
                Units::Imperial => UnitSystem::Imperial,
            });
            Ok(Command::SetProject { name, units, facade })
        }),
        Action::Floor(FloorAction::Add { file, name, height }) => {
            edit(&file, |r| Ok(Command::AddFloor { name, height: r.maybe(&height)? }))
        }
        Action::Floor(FloorAction::Set { file, floor, name, height }) => edit(&file, |r| {
            Ok(Command::UpdateFloor { id: r.floor_named(&floor)?, name, height: r.maybe(&height)? })
        }),
        Action::Room(action) => room(action),
        Action::Wall(action) => wall(action),
        Action::Door(args) => opening(args, OpeningKind::Door),
        Action::Window(args) => opening(args, OpeningKind::Window),
        Action::Opening(args) => opening(args, OpeningKind::Opening),
        Action::SetOpening {
            file,
            id,
            wall,
            size,
            flip_hinge,
            flip_side,
            closed,
            frame,
            leaf,
            strip,
        } => edit(&file, |r| {
            Ok(Command::UpdateOpening {
                id,
                wall,
                offset: r.maybe(&size.offset)?,
                width: r.maybe(&size.width)?,
                height: r.maybe(&size.height)?,
                sill: r.maybe(&size.sill)?,
                flip_hinge,
                flip_side,
                closed,
                frame,
                leaf,
                strip,
            })
        }),
        Action::Item(ItemAction::Add { file, model, at, look, floor }) => edit(&file, |r| {
            Ok(Command::AddItem {
                floor: r.floor(&floor)?,
                model,
                at: r.point(&at)?,
                rotation: look.rotate.unwrap_or(0.0),
                flipped: look.flipped.unwrap_or(false),
                size: r.size(&look.size)?,
                elevation: r.maybe(&look.elevation)?.unwrap_or(0.0),
                name: look.name,
                material: look.material.filter(|m| !m.is_empty()),
                light: look.light,
            })
        }),
        Action::Item(ItemAction::Set { file, id, at, look }) => edit(&file, |r| {
            Ok(Command::UpdateItem {
                id,
                at: at.map(|p| r.point(&p)).transpose()?,
                rotation: look.rotate,
                flipped: look.flipped,
                size: r.size(&look.size)?,
                elevation: r.maybe(&look.elevation)?,
                name: look.name,
                material: look.material,
                light: look.light,
            })
        }),
        Action::Rm { file, ids } => edit(&file, |_| Ok(Command::Remove { ids })),
        Action::Model(action) => files::model(action),
        Action::Library(action) => files::library(action),
        Action::PlanImage(action) => files::plan_image(action),
        Action::Material(MaterialAction::List { file }) => {
            let store = Store::open(&file)?;
            let materials: Vec<_> = store.project().all_materials().collect();
            say(text::materials(&materials), serde_json::to_value(&materials)?)
        }
        Action::Material(add @ MaterialAction::Add { .. }) => files::add_material(add),
        Action::Material(MaterialAction::Rm { file, key }) => {
            edit(&file, |_| Ok(Command::RemoveMaterial { key }))
        }
        Action::Sun { file, azimuth, altitude, time } => {
            let time = time.map(|t| match t {
                args::Time::Day => roomio_core::Time::Day,
                args::Time::Evening => roomio_core::Time::Evening,
                args::Time::Night => roomio_core::Time::Night,
            });
            let altitude = altitude.or(time.map(|t| t.altitude()));
            edit(&file, |_| Ok(Command::SetSun { azimuth, altitude }))
        }
        Action::Lighting {
            file,
            look,
            lamps,
            lamplight,
            sunlight,
            skylight,
            view,
            exposure,
            contrast,
            highlights,
            warmth,
            saturation,
        } => {
            let part = |percent: Option<f64>| percent.map(|p| p / 100.0);
            let command = Command::SetLighting {
                look: look.map(|l| match l {
                    args::Look::Natural => roomio_core::Look::Natural,
                    args::Look::Studio => roomio_core::Look::Studio,
                }),
                lamps: lamps.map(|l| match l {
                    args::Lamps::Auto => roomio_core::Lamps::Auto,
                    args::Lamps::On => roomio_core::Lamps::On,
                    args::Lamps::Off => roomio_core::Lamps::Off,
                }),
                lamplight: part(lamplight),
                sunlight: part(sunlight),
                skylight: part(skylight),
                view: part(view),
                exposure,
                contrast: part(contrast),
                highlights: part(highlights),
                warmth: part(warmth),
                saturation: part(saturation),
            };
            let nothing: Command = serde_json::from_value(json!({"op": "set_lighting"}))?;
            if command != nothing {
                return edit(&file, |_| Ok(command));
            }
            let store = Store::open(&file)?;
            let lighting = &store.project().lighting;
            say(text::lighting(lighting), serde_json::to_value(lighting)?)
        }
        Action::Surroundings { file, surroundings } => {
            use roomio_core::Surroundings;
            let surroundings = match surroundings {
                args::Surroundings::Open => Surroundings::Open,
                args::Surroundings::Garden => Surroundings::Garden,
                args::Surroundings::City => Surroundings::City,
                args::Surroundings::Sea => Surroundings::Sea,
                args::Surroundings::Hills => Surroundings::Hills,
            };
            edit(&file, |_| Ok(Command::SetSurroundings { surroundings }))
        }
        Action::Render { .. } => picture::render(action),
        Action::Undo { file, steps } => step(&file, steps, "Undone", Store::undo),
        Action::Redo { file, steps } => step(&file, steps, "Redone", Store::redo),
        Action::Settings {
            theme,
            grid,
            outlines,
            realistic,
            light_resolution,
            eye_height,
            fov,
        } => settings(theme, grid, outlines, realistic, light_resolution, eye_height, fov),
        Action::Version(action) => version(action),
    }
}

fn settings(
    theme: Option<Theme>,
    grid: Option<bool>,
    outlines: Option<bool>,
    realistic: Option<bool>,
    light_resolution: Option<u32>,
    eye_height: Option<String>,
    fov: Option<u32>,
) -> Result<Output> {
    // Settings belong to no project, so there are no units to go by.
    let eye_height = eye_height.map(|h| UnitSystem::Metric.parse_length(&h)).transpose()?;
    if eye_height.is_some_and(|h| !Settings::EYE_HEIGHTS.contains(&h)) {
        bail!("the eye height has to be between 10 cm and 3 m");
    }
    let file = SettingsFile::user();
    let switches = [grid, outlines, realistic];
    let numbers = [light_resolution, fov];
    let untouched = theme.is_none() && eye_height.is_none() && numbers.iter().all(Option::is_none);
    let settings = if untouched && switches.iter().all(Option::is_none) {
        file.load()?
    } else {
        file.update(|s| {
            if let Some(theme) = theme {
                s.theme = match theme {
                    Theme::Light => roomio_store::Theme::Light,
                    Theme::Dark => roomio_store::Theme::Dark,
                };
            }
            s.grid = grid.unwrap_or(s.grid);
            s.outlines = outlines.unwrap_or(s.outlines);
            s.realistic = realistic.unwrap_or(s.realistic);
            s.light_resolution = light_resolution.unwrap_or(s.light_resolution);
            s.eye_height = eye_height.unwrap_or(s.eye_height);
            s.fov = fov.unwrap_or(s.fov);
        })?
    };
    say(text::settings(&settings), serde_json::to_value(&settings)?)
}

fn room(action: RoomAction) -> Result<Output> {
    match action {
        RoomAction::Add { file, at, size, points, centerline, name, thickness, floor } => {
            edit(&file, |r| {
                let points = match size {
                    Some(size) => r.rectangle(&at, &size)?,
                    None => points.iter().map(|p| r.point(p)).collect::<Result<_>>()?,
                };
                Ok(Command::AddRoom {
                    floor: r.floor(&floor)?,
                    points,
                    inside: !centerline,
                    name,
                    thickness: r.maybe(&thickness)?,
                })
            })
        }
        RoomAction::Set { file, room, name, floor, walls, ceiling } => edit(&file, |r| {
            Ok(Command::UpdateRoom {
                id: r.room(&room)?,
                name,
                floor_material: floor,
                wall_material: walls,
                ceiling_material: ceiling,
            })
        }),
        RoomAction::Patch { file, room, material, shape } => edit(&file, |r| {
            let Some(outline) = r.patch(&shape)? else {
                bail!("give the shape of the patch with --at and --size, or with --points");
            };
            Ok(Command::AddPatch { room: r.room(&room)?, outline, material })
        }),
        RoomAction::SetPatch { file, id, material, shape } => {
            edit(&file, |r| Ok(Command::UpdatePatch { id, outline: r.patch(&shape)?, material }))
        }
        RoomAction::Resize { file, room, width, depth } => edit(&file, |r| {
            Ok(Command::ResizeRoom {
                id: r.room(&room)?,
                width: r.maybe(&width)?,
                depth: r.maybe(&depth)?,
            })
        }),
        RoomAction::Move { file, room, by } => {
            edit(&file, |r| Ok(Command::MoveRoom { id: r.room(&room)?, by: r.point(&by)? }))
        }
    }
}

fn wall(action: WallAction) -> Result<Output> {
    match action {
        WallAction::Add { file, from, to, thickness, height, floor } => edit(&file, |r| {
            Ok(Command::AddWall {
                floor: r.floor(&floor)?,
                a: r.point(&from)?,
                b: r.point(&to)?,
                thickness: r.maybe(&thickness)?,
                height: r.maybe(&height)?,
            })
        }),
        WallAction::Set { file, id, thickness, height, length } => edit(&file, |r| {
            Ok(Command::UpdateWall {
                id,
                thickness: r.maybe(&thickness)?,
                height: r.maybe(&height)?,
                length: r.maybe(&length)?,
            })
        }),
        WallAction::Move { file, id, by } => {
            edit(&file, |r| Ok(Command::MoveWall { id, by: r.point(&by)? }))
        }
        WallAction::Corner { file, from, to, floor } => edit(&file, |r| {
            Ok(Command::MoveCorner {
                floor: r.floor(&floor)?,
                from: r.point(&from)?,
                to: r.point(&to)?,
            })
        }),
        WallAction::Split { file, id, at } => {
            edit(&file, |r| Ok(Command::SplitWall { id, at: r.point(&at)? }))
        }
    }
}

fn opening(args: OpeningArgs, kind: OpeningKind) -> Result<Output> {
    edit(&args.file, |r| {
        Ok(Command::AddOpening {
            wall: args.wall,
            kind,
            offset: r.maybe(&args.size.offset)?,
            width: r.maybe(&args.size.width)?,
            height: r.maybe(&args.size.height)?,
            sill: r.maybe(&args.size.sill)?,
        })
    })
}

fn step(
    file: &Path,
    steps: usize,
    done: &str,
    f: impl Fn(&mut Store) -> roomio_store::Result<Option<String>>,
) -> Result<Output> {
    let mut store = Store::open(file)?;
    let mut labels = Vec::new();
    for _ in 0..steps {
        match f(&mut store)? {
            Some(label) => labels.push(label),
            None => break,
        }
    }
    let text = match labels.is_empty() {
        true => "Nothing left to do".into(),
        false => format!("{done}: {}", labels.join(", ")),
    };
    say(text, json!({ "steps": labels, "revision": store.revision() }))
}

fn version(action: VersionAction) -> Result<Output> {
    match action {
        VersionAction::Save { file, name } => {
            let revision = Store::open(&file)?.save_version(&name)?;
            say(format!("Saved version {revision}: {name}"), json!({ "revision": revision }))
        }
        VersionAction::List { file, all, limit } => {
            let entries = Store::open(&file)?.history(!all, limit)?;
            let list: Vec<Value> = entries
                .iter()
                .map(|e| {
                    json!({
                        "revision": e.id, "name": e.name, "label": e.label,
                        "time": e.time, "current": e.is_current,
                    })
                })
                .collect();
            say(text::history(&entries), list.into())
        }
        VersionAction::Restore { file, version } => {
            let mut store = Store::open(&file)?;
            let revision: Revision = match version.parse() {
                Ok(n) => n,
                Err(_) => {
                    store
                        .history(true, usize::MAX >> 1)?
                        .into_iter()
                        .find(|e| e.name.as_deref() == Some(&*version))
                        .with_context(|| format!("there is no version called '{version}'"))?
                        .id
                }
            };
            store.restore(revision)?;
            say(format!("Restored version {version}"), json!({ "revision": store.revision() }))
        }
    }
}
