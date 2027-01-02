//! The `.roomio` project file.
//!
//! It is a SQLite database holding every state the project went through, plus
//! imported assets. Each edit is saved as it happens, so there is no "save" and
//! nothing to lose. States form a tree: undo steps to the parent, a new edit
//! after an undo starts a branch, and nothing is ever overwritten.
//!
//! Several processes may use one file at the same time. Every edit runs in a
//! transaction on top of the newest state, whoever wrote it.

mod settings;
mod shelf;

pub use settings::{Settings, SettingsError, SettingsFile, Theme};
pub use shelf::Shelf;

use roomio_core::{Command, CommandError, Id, Project};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// "Room" in ASCII, so that tools can recognise the file.
const APPLICATION_ID: i32 = 0x526f_6f6d;
const FORMAT: i32 = 1;
/// Unnamed states kept for undo and history.
const KEEP: i64 = 2000;

pub type Revision = i64;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Command(#[from] CommandError),
    #[error("{0} does not exist")]
    Missing(PathBuf),
    #[error("{0} already exists")]
    Exists(PathBuf),
    #[error("{0} is not a Roomio project")]
    NotAProject(PathBuf),
    #[error("{0} was made by a newer version of Roomio")]
    TooNew(PathBuf),
    #[error("there is no version {0}")]
    NoRevision(Revision),
    #[error("there is no asset '{0}' in this project")]
    NoAsset(String),
    #[error("there is no model '{0}' in the library")]
    NoModel(String),
    #[error("the library in {0} could not be used: {1}")]
    Shelf(PathBuf, std::io::Error),
    #[error("a version needs a name")]
    EmptyName,
    #[error("the project file could not be used: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("the project file is damaged: {0}")]
    Damaged(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What is selected in the app that has a project open. It is not part of the
/// project: it has no history and means nothing once the app is closed.
const SELECTION: &str = "CREATE TABLE IF NOT EXISTS selection (
    pid     INTEGER NOT NULL,
    started TEXT NOT NULL,     -- tells processes apart that had the same pid
    ids     TEXT NOT NULL      -- JSON
)";

/// When a process started, or nothing if there is none.
fn started(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name before the last bracket may contain anything.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19).map(Into::into)
}

/// One entry of the history.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: Revision,
    /// Seconds since 1970.
    pub time: i64,
    /// What was done, e.g. "Add door".
    pub label: String,
    /// Set when the user marked this state as a version.
    pub name: Option<String>,
    pub is_current: bool,
}

pub struct Store {
    db: Connection,
    path: PathBuf,
    head: Revision,
    project: Project,
}

impl Store {
    /// Starts a new project file. Refuses to touch an existing file.
    pub fn create(path: impl AsRef<Path>, project: Project) -> Result<Self> {
        let path = path.as_ref();
        if path.exists() {
            return Err(Error::Exists(path.into()));
        }
        let mut db = Self::connect(path)?;
        let tx = db.transaction()?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", FORMAT)?;
        tx.execute_batch(
            "CREATE TABLE revisions (
                 id     INTEGER PRIMARY KEY AUTOINCREMENT,
                 parent INTEGER,
                 redo   INTEGER,           -- the child that redo leads to
                 time   INTEGER NOT NULL,
                 label  TEXT NOT NULL,
                 name   TEXT,
                 data   BLOB NOT NULL      -- zstd compressed JSON
             );
             CREATE TABLE head (revision INTEGER NOT NULL);
             CREATE TABLE assets (name TEXT PRIMARY KEY, data BLOB NOT NULL) WITHOUT ROWID;
             INSERT INTO head VALUES (0);",
        )?;
        let head = insert(&tx, None, "New project", &project)?;
        tx.commit()?;
        Ok(Self { db, path: path.into(), head, project })
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(Error::Missing(path.into()));
        }
        let db = Self::connect(path)?;
        let pragma = |name| db.pragma_query_value(None, name, |r| r.get::<_, i32>(0));
        match pragma("application_id") {
            Ok(APPLICATION_ID) => {}
            Ok(_) => return Err(Error::NotAProject(path.into())),
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) => {
                return Err(Error::NotAProject(path.into()));
            }
            Err(e) => return Err(e.into()),
        }
        if pragma("user_version")? > FORMAT {
            return Err(Error::TooNew(path.into()));
        }
        let head = head(&db)?;
        let project = load(&db, head)?;
        Ok(Self { db, path: path.into(), head, project })
    }

    fn connect(path: &Path) -> Result<Connection> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The state as of the last call on this store.
    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn revision(&self) -> Revision {
        self.head
    }

    /// Picks up edits made by other processes. Returns whether there were any.
    pub fn refresh(&mut self) -> Result<bool> {
        let newest = head(&self.db)?;
        if newest == self.head {
            return Ok(false);
        }
        self.project = load(&self.db, newest)?;
        self.head = newest;
        Ok(true)
    }

    /// Applies commands as one undo step and saves. Returns created ids.
    pub fn apply(&mut self, commands: &[Command]) -> Result<Vec<Id>> {
        let label = match commands {
            [] => return Ok(Vec::new()),
            [one] => one.describe(),
            [first, rest @ ..] if rest.iter().all(|c| c.describe() == first.describe()) => {
                first.describe()
            }
            [first, ..] => format!("{} and more", first.describe()),
        };
        self.edit(&label, |project| Ok(project.apply(commands)?))
    }

    fn edit<T>(&mut self, label: &str, f: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let newest = head(&tx)?;
        let mut project =
            if newest == self.head { self.project.clone() } else { load(&tx, newest)? };
        let before = project.clone();
        let out = f(&mut project)?;
        let mut id = newest;
        if project != before {
            id = insert(&tx, Some(newest), label, &project)?;
            tx.execute("UPDATE revisions SET redo = ?1 WHERE id = ?2", params![id, newest])?;
            tx.execute("DELETE FROM revisions WHERE id <= ?1 AND name IS NULL", [id - KEEP])?;
        }
        tx.commit()?;
        (self.head, self.project) = (id, project);
        Ok(out)
    }

    /// Steps back. Returns what was undone, or `None` at the beginning.
    pub fn undo(&mut self) -> Result<Option<String>> {
        self.step("SELECT p.id, r.label FROM revisions r JOIN revisions p ON p.id = r.parent WHERE r.id = ?1", |tx, from, to| {
            tx.execute("UPDATE revisions SET redo = ?1 WHERE id = ?2", params![from, to])?;
            Ok(())
        })
    }

    /// Steps forward again. Returns what was redone.
    pub fn redo(&mut self) -> Result<Option<String>> {
        self.step(
            "SELECT n.id, n.label FROM revisions r JOIN revisions n ON n.id = r.redo WHERE r.id = ?1",
            |_, _, _| Ok(()),
        )
    }

    fn step(
        &mut self,
        query: &str,
        also: impl FnOnce(&Transaction, Revision, Revision) -> Result<()>,
    ) -> Result<Option<String>> {
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let from = head(&tx)?;
        let target: Option<(Revision, String)> =
            tx.query_row(query, [from], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((to, label)) = target else {
            drop(tx);
            self.refresh()?;
            return Ok(None);
        };
        also(&tx, from, to)?;
        tx.execute("UPDATE head SET revision = ?1", [to])?;
        let project = load(&tx, to)?;
        tx.commit()?;
        (self.head, self.project) = (to, project);
        Ok(Some(label))
    }

    /// Whether undo and redo would do anything.
    pub fn can_step(&self) -> Result<(bool, bool)> {
        Ok(self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM revisions p WHERE p.id = r.parent),
                    EXISTS (SELECT 1 FROM revisions n WHERE n.id = r.redo)
             FROM revisions r WHERE r.id = ?1",
            [self.head],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Marks the current state as a named version, which is kept forever.
    pub fn save_version(&mut self, name: &str) -> Result<Revision> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        self.refresh()?;
        self.db
            .execute("UPDATE revisions SET name = ?1 WHERE id = ?2", params![name, self.head])?;
        Ok(self.head)
    }

    /// Goes back to an earlier state as a new edit, so this can be undone too.
    pub fn restore(&mut self, revision: Revision) -> Result<()> {
        let mut old = load(&self.db, revision)?;
        let name: Option<String> =
            self.db
                .query_row("SELECT name FROM revisions WHERE id = ?1", [revision], |r| r.get(0))?;
        let label = format!("Restore {}", name.unwrap_or_else(|| format!("version {revision}")));
        self.edit(&label, |project| {
            // Ids stay unique across everything that ever was in this file.
            old.next_id = old.next_id.max(project.next_id);
            *project = old;
            Ok(())
        })
    }

    /// The project as it was at some revision, without going back to it.
    pub fn project_at(&self, revision: Revision) -> Result<Project> {
        load(&self.db, revision)
    }

    /// History, newest first. `named` limits it to named versions.
    pub fn history(&self, named: bool, limit: usize) -> Result<Vec<Entry>> {
        let mut query = self.db.prepare(
            "SELECT id, time, label, name FROM revisions
             WHERE name IS NOT NULL OR NOT ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = query.query_map(params![named, limit as i64], |r| {
            let id = r.get(0)?;
            Ok(Entry {
                id,
                time: r.get(1)?,
                label: r.get(2)?,
                name: r.get(3)?,
                is_current: id == self.head,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Tells other processes what is selected in this one.
    pub fn publish_selection(&mut self, ids: &[Id]) -> Result<()> {
        let pid = std::process::id();
        let ids = serde_json::to_string(ids).map_err(|e| Error::Damaged(e.to_string()))?;
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SELECTION)?;
        tx.execute("DELETE FROM selection", [])?;
        let row = params![pid, started(pid).unwrap_or_default(), ids];
        tx.execute("INSERT INTO selection VALUES (?1, ?2, ?3)", row)?;
        Ok(tx.commit()?)
    }

    /// Says that this process no longer shows the project.
    pub fn withdraw_selection(&mut self) -> Result<()> {
        self.db.execute_batch(SELECTION)?;
        self.db.execute("DELETE FROM selection WHERE pid = ?1", [std::process::id()])?;
        Ok(())
    }

    /// What is selected in the app, in the order it was picked, or `None` if
    /// the project is not open there.
    pub fn selection(&self) -> Result<Option<Vec<Id>>> {
        let exists = "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'selection')";
        if !self.db.query_row(exists, [], |r| r.get::<_, bool>(0))? {
            return Ok(None);
        }
        let row: Option<(u32, String, String)> = self
            .db
            .query_row("SELECT pid, started, ids FROM selection", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        // An app that crashed leaves its selection behind.
        let Some((_, _, ids)) = row.filter(|(pid, then, _)| started(*pid).as_ref() == Some(then))
        else {
            return Ok(None);
        };
        let mut ids: Vec<Id> =
            serde_json::from_str(&ids).map_err(|e| Error::Damaged(e.to_string()))?;
        let kinds = self.project.kinds();
        ids.retain(|id| kinds.contains_key(id));
        Ok(Some(ids))
    }

    /// Stores a file inside the project and returns its asset name. The same
    /// content is stored once.
    pub fn add_asset(&mut self, data: &[u8], extension: &str) -> Result<String> {
        let name = asset_name(data, extension);
        self.db.execute("INSERT OR IGNORE INTO assets VALUES (?1, ?2)", params![name, data])?;
        Ok(name)
    }

    pub fn asset(&self, name: &str) -> Result<Vec<u8>> {
        self.db
            .query_row("SELECT data FROM assets WHERE name = ?1", [name], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::NoAsset(name.into()))
    }
}

/// Assets are named after what is in them, so the same file is stored once.
fn asset_name(data: &[u8], extension: &str) -> String {
    let hash = Sha256::digest(data);
    let hex: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("{hex}.{extension}")
}

fn head(db: &Connection) -> Result<Revision> {
    Ok(db.query_row("SELECT revision FROM head", [], |r| r.get(0))?)
}

fn insert(db: &Connection, parent: Option<Revision>, label: &str, p: &Project) -> Result<Revision> {
    let damaged = |e: &dyn std::fmt::Display| Error::Damaged(e.to_string());
    let json = serde_json::to_vec(p).map_err(|e| damaged(&e))?;
    let data = zstd::encode_all(&*json, 3).map_err(|e| damaged(&e))?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    db.execute(
        "INSERT INTO revisions (parent, time, label, data) VALUES (?1, ?2, ?3, ?4)",
        params![parent, time, label, data],
    )?;
    let id = db.last_insert_rowid();
    db.execute("UPDATE head SET revision = ?1", [id])?;
    Ok(id)
}

fn load(db: &Connection, revision: Revision) -> Result<Project> {
    let data: Vec<u8> = db
        .query_row("SELECT data FROM revisions WHERE id = ?1", [revision], |r| r.get(0))
        .optional()?
        .ok_or(Error::NoRevision(revision))?;
    let json = zstd::decode_all(&*data).map_err(|e| Error::Damaged(e.to_string()))?;
    serde_json::from_slice(&json).map_err(|e| Error::Damaged(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomio_core::pt;

    fn wall(y: f64) -> Command {
        Command::AddWall {
            floor: None,
            a: pt(0.0, y),
            b: pt(3000.0, y),
            thickness: None,
            height: None,
        }
    }

    fn walls(s: &Store) -> usize {
        s.project().floors[0].walls.len()
    }

    fn temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home.roomio");
        (dir, path)
    }

    #[test]
    fn edits_undo_and_redo_survive_reopening() {
        let (_dir, path) = temp();
        let mut s = Store::create(&path, Project::new("Home")).unwrap();
        s.apply(&[wall(0.0)]).unwrap();
        s.apply(&[wall(1000.0)]).unwrap();
        drop(s);
        let mut s = Store::open(&path).unwrap();
        assert_eq!(walls(&s), 2);
        assert_eq!(s.undo().unwrap().as_deref(), Some("Draw wall"));
        drop(s);
        let mut s = Store::open(&path).unwrap();
        assert_eq!(walls(&s), 1);
        assert_eq!(s.can_step().unwrap(), (true, true));
        s.redo().unwrap();
        assert_eq!(walls(&s), 2);
        assert_eq!(s.redo().unwrap(), None);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(s.undo().unwrap(), None);
        assert_eq!(walls(&s), 0);
    }

    #[test]
    fn a_new_edit_replaces_redo_but_not_history() {
        let (_dir, path) = temp();
        let mut s = Store::create(&path, Project::new("Home")).unwrap();
        s.apply(&[wall(0.0), wall(1000.0)]).unwrap();
        let abandoned = s.revision();
        s.undo().unwrap();
        s.apply(&[wall(5000.0)]).unwrap();
        assert_eq!(s.redo().unwrap(), None);
        s.restore(abandoned).unwrap();
        assert_eq!(walls(&s), 2);
        s.undo().unwrap();
        assert_eq!(walls(&s), 1);
    }

    #[test]
    fn named_versions_can_be_restored() {
        let (_dir, path) = temp();
        let mut s = Store::create(&path, Project::new("Home")).unwrap();
        s.apply(&[wall(0.0)]).unwrap();
        let v = s.save_version(" First idea ").unwrap();
        s.apply(&[wall(1000.0)]).unwrap();
        let next_id = s.project().next_id;
        let named = s.history(true, 10).unwrap();
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].name.as_deref(), Some("First idea"));
        s.restore(v).unwrap();
        assert_eq!(walls(&s), 1);
        assert_eq!(s.project().next_id, next_id);
        assert_eq!(s.history(false, 1).unwrap()[0].label, "Restore First idea");
        assert!(matches!(s.restore(999), Err(Error::NoRevision(999))));
    }

    #[test]
    fn two_processes_build_on_each_other() {
        let (_dir, path) = temp();
        let mut app = Store::create(&path, Project::new("Home")).unwrap();
        let mut cli = Store::open(&path).unwrap();
        cli.apply(&[wall(0.0)]).unwrap();
        app.apply(&[wall(1000.0)]).unwrap();
        assert_eq!(walls(&app), 2);
        assert!(cli.refresh().unwrap());
        assert!(!cli.refresh().unwrap());
        assert_eq!(walls(&cli), 2);
    }

    #[test]
    fn failed_and_empty_edits_leave_no_trace() {
        let (_dir, path) = temp();
        let mut s = Store::create(&path, Project::new("Home")).unwrap();
        let before = s.revision();
        assert!(s.apply(&[wall(0.0), Command::Remove { ids: vec![99] }]).is_err());
        s.apply(&[Command::SetSun { azimuth: None, altitude: None }]).unwrap();
        assert_eq!(s.revision(), before);
        assert_eq!(Store::open(&path).unwrap().project(), s.project());
    }

    #[test]
    fn the_selection_lasts_as_long_as_the_app() {
        let (_dir, path) = temp();
        let mut app = Store::create(&path, Project::new("Home")).unwrap();
        let other = || Store::open(&path).unwrap().selection().unwrap();
        assert_eq!(other(), None);
        let ids = app.apply(&[wall(0.0), wall(500.0)]).unwrap();
        let before = app.revision();
        let (a, b) = (ids[0], ids[1]);
        app.publish_selection(&[b, a, 999]).unwrap();
        assert_eq!(other(), Some(vec![b, a]), "in order, without what is gone");
        assert_eq!(Store::open(&path).unwrap().revision(), before);
        app.publish_selection(&[]).unwrap();
        assert_eq!(other(), Some(vec![]));
        // As if a process that is gone had written it.
        app.db.execute("UPDATE selection SET started = 'x'", []).unwrap();
        assert_eq!(other(), None);
        app.publish_selection(&[a]).unwrap();
        app.withdraw_selection().unwrap();
        assert_eq!(other(), None);
    }

    #[test]
    fn other_files_are_refused_untouched() {
        let (dir, path) = temp();
        std::fs::write(&path, "just some notes, long enough to have a header").unwrap();
        assert!(matches!(Store::open(&path), Err(Error::NotAProject(_))));
        assert!(matches!(Store::create(&path, Project::new("x")), Err(Error::Exists(_))));
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("just"));
        assert!(matches!(Store::open(dir.path().join("no")), Err(Error::Missing(_))));
    }

    #[test]
    fn assets_are_stored_once() {
        let (_dir, path) = temp();
        let mut s = Store::create(&path, Project::new("Home")).unwrap();
        let a = s.add_asset(b"chair", "glb").unwrap();
        assert_eq!(a, s.add_asset(b"chair", "glb").unwrap());
        assert_eq!(Store::open(&path).unwrap().asset(&a).unwrap(), b"chair");
        assert!(matches!(s.asset("nope"), Err(Error::NoAsset(_))));
    }
}
