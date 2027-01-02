//! The person's own furniture: models that are neither part of the program nor
//! of one project. Each is a file with its geometry and a small JSON file
//! describing it. The app and the CLI read the folder while they run, so what
//! is added to it can be used at once. Placing a model copies it into the
//! project, which therefore never needs the folder.

use crate::{Error, Result, Store, asset_name};
use roomio_core::{Command, Model, Project};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Where the person's own models are kept.
#[derive(Debug, Clone)]
pub struct Shelf(PathBuf);

impl Shelf {
    /// The models of the current user.
    pub fn user() -> Self {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".local/share"));
        Self(base.join("roomio/models"))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Changes whenever models come or go; `None` while there is no folder.
    pub fn changed(&self) -> Option<SystemTime> {
        self.0.metadata().and_then(|m| m.modified()).ok()
    }

    /// All models by name. Files that cannot be read are left out, so that one
    /// damaged file does not hide the rest.
    pub fn models(&self) -> Vec<Model> {
        let Ok(files) = std::fs::read_dir(&self.0) else { return Vec::new() };
        let mut models: Vec<Model> = files
            .filter_map(|f| f.ok().map(|f| f.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter_map(|p| {
                let model: Model = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
                let named = p.file_stem().is_some_and(|s| s == model.key.as_str());
                (named && self.file(&model.asset)?.is_file()).then_some(model)
            })
            .collect();
        models.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
        models
    }

    /// A project that has these models and nothing else. It knows which keys
    /// are taken and what makes a valid model.
    pub fn project(&self) -> Project {
        let mut project = Project::new("Library");
        project.models = self.models();
        project
    }

    /// Adds a model. Its asset name is filled in.
    pub fn add(&self, mut model: Model, data: &[u8], extension: &str) -> Result<Model> {
        model.asset = asset_name(data, extension);
        self.project().apply(&[Command::AddModel { model: model.clone() }])?;
        // The description comes last: only then others see the model.
        let json = serde_json::to_vec_pretty(&model).map_err(|e| Error::Damaged(e.to_string()))?;
        std::fs::create_dir_all(&self.0).map_err(|e| self.error(e))?;
        self.write(&model.asset, data)?;
        self.write(&format!("{}.json", model.key), &json)?;
        Ok(model)
    }

    /// Takes a model off the shelf. Projects that use it keep their copy.
    pub fn remove(&self, key: &str) -> Result<()> {
        let mut models = self.models();
        let Some(i) = models.iter().position(|m| m.key == key) else {
            return Err(Error::NoModel(key.into()));
        };
        let gone = models.remove(i);
        let delete = |name: &str| std::fs::remove_file(self.0.join(name));
        delete(&format!("{key}.json")).map_err(|e| self.error(e))?;
        if models.iter().all(|m| m.asset != gone.asset) {
            match delete(&gone.asset) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(self.error(e)),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn asset(&self, name: &str) -> Result<Vec<u8>> {
        let file = self.file(name).ok_or_else(|| Error::NoAsset(name.into()))?;
        std::fs::read(file).map_err(|e| match e.kind() {
            ErrorKind::NotFound => Error::NoAsset(name.into()),
            _ => self.error(e),
        })
    }

    /// Puts the geometry of a model into a project. Returns the model to add to
    /// the project, or the one that is there already if it has the same geometry.
    pub fn take(&self, model: &Model, store: &mut Store) -> Result<Model> {
        if let Some(own) = store.project().models.iter().find(|m| m.asset == model.asset) {
            return Ok(own.clone());
        }
        let mut model = model.clone();
        let extension = model.asset.rsplit_once('.').map_or("glb", |(_, e)| e);
        model.asset = store.add_asset(&self.asset(&model.asset)?, extension)?;
        if store.project().model(&model.key).is_some() {
            let free = |key: &String| store.project().model(key).is_none();
            let mut keys = (2..).map(|i| format!("{}-{i}", model.key));
            model.key = keys.find(free).expect("numbers do not run out");
        }
        Ok(model)
    }

    /// Completes commands that place models which only the shelf has: these are
    /// added to the project first.
    pub fn supply(&self, store: &mut Store, commands: Vec<Command>) -> Result<Vec<Command>> {
        let mut known = HashSet::new();
        let mut all = Vec::with_capacity(commands.len());
        for command in commands {
            match &command {
                Command::AddModel { model } => drop(known.insert(model.key.clone())),
                Command::AddItem { model: key, .. }
                    if store.project().model(key).is_none() && !known.contains(key) =>
                {
                    if let Some(found) = self.models().into_iter().find(|m| m.key == *key) {
                        let asset = store.add_asset(&self.asset(&found.asset)?, "glb")?;
                        known.insert(key.clone());
                        all.push(Command::AddModel { model: Model { asset, ..found } });
                    }
                }
                _ => {}
            }
            all.push(command);
        }
        Ok(all)
    }

    /// Where an asset is. Names come from files, so they must not lead elsewhere.
    fn file(&self, asset: &str) -> Option<PathBuf> {
        let plain = Path::new(asset).file_name().is_some_and(|n| n == asset);
        plain.then(|| self.0.join(asset))
    }

    /// Renaming means that nobody ever reads half a file.
    fn write(&self, name: &str, data: &[u8]) -> Result<()> {
        let new = self.0.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&new, data)
            .and_then(|()| std::fs::rename(&new, self.0.join(name)))
            .map_err(|e| self.error(e))
    }

    fn error(&self, e: std::io::Error) -> Error {
        Error::Shelf(self.0.clone(), e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chair(key: &str) -> Model {
        Model {
            key: key.into(),
            name: "Chair".into(),
            category: "Seating".into(),
            size: [500.0, 500.0, 900.0],
            asset: String::new(),
            light: None,
            hangs: false,
        }
    }

    fn place(key: &str) -> Command {
        serde_json::from_str(&format!(r#"{{"op":"add_item","model":"{key}","at":[0,0]}}"#)).unwrap()
    }

    #[test]
    fn models_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = Shelf::at(dir.path().join("new/models"));
        assert!(shelf.models().is_empty() && shelf.changed().is_none());
        let model = shelf.add(chair("chair"), b"chair", "glb").unwrap();
        assert!(shelf.changed().is_some());
        assert_eq!(shelf.models().first(), Some(&model));
        assert_eq!(shelf.asset(&model.asset).unwrap(), b"chair");
        assert!(shelf.add(chair("chair"), b"other", "glb").is_err(), "the key is taken");
        assert!(shelf.add(chair("sofa"), b"other", "glb").is_err(), "a built-in one has it");
        assert!(shelf.add(chair("../x"), b"other", "glb").is_err());
        assert!(shelf.asset("../models").is_err());

        // Two models share a file until the last one goes.
        shelf.add(chair("chair-b"), b"chair", "glb").unwrap();
        std::fs::write(shelf.path().join("bad.json"), "{").unwrap();
        shelf.remove("chair").unwrap();
        assert_eq!(shelf.models().len(), 1);
        shelf.asset(&model.asset).unwrap();
        shelf.remove("chair-b").unwrap();
        assert!(shelf.asset(&model.asset).is_err());
        assert!(matches!(shelf.remove("chair-b"), Err(Error::NoModel(_))));
    }

    #[test]
    fn projects_get_their_own_copy() {
        let dir = tempfile::tempdir().unwrap();
        let shelf = Shelf::at(dir.path().join("models"));
        let model = shelf.add(chair("chair"), b"chair", "glb").unwrap();
        let mut store = Store::create(dir.path().join("a.roomio"), Project::new("A")).unwrap();

        let commands = shelf.supply(&mut store, vec![place("chair"), place("chair")]).unwrap();
        assert_eq!(commands.len(), 3, "the model is added once");
        store.apply(&commands).unwrap();
        assert_eq!(shelf.supply(&mut store, vec![place("chair")]).unwrap().len(), 1);
        assert_eq!(shelf.take(&model, &mut store).unwrap(), model, "it is there already");
        shelf.remove("chair").unwrap();
        assert_eq!(store.asset(&model.asset).unwrap(), b"chair");

        // Another model of the same name does not get mixed up with it.
        let other = shelf.add(chair("chair"), b"other", "glb").unwrap();
        assert_eq!(shelf.take(&other, &mut store).unwrap().key, "chair-2");
        store.undo().unwrap();
        assert!(store.project().models.is_empty(), "undone together with the item");
    }
}
