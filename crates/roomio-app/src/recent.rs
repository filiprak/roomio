//! Remembers which project was open last.

use std::path::{Path, PathBuf};

fn data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))?;
    Some(base.join("roomio"))
}

pub fn remember(path: &Path) {
    // Tests and screenshots must not change what the user sees next time.
    if cfg!(test) || std::env::var_os("ROOMIO_NO_RECENT").is_some() {
        return;
    }
    if let (Some(dir), Ok(path)) = (data_dir(), path.canonicalize()) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("recent"), path.to_string_lossy().as_bytes());
    }
}

/// The project to open when none was asked for.
pub fn last() -> PathBuf {
    let Some(dir) = data_dir() else { return "home.roomio".into() };
    let recent = std::fs::read_to_string(dir.join("recent")).map(PathBuf::from);
    match recent {
        Ok(path) if path.is_file() => path,
        _ => {
            let _ = std::fs::create_dir_all(&dir);
            dir.join("My home.roomio")
        }
    }
}

pub fn project_name(path: &Path) -> String {
    path.file_stem().map_or_else(|| "Home".into(), |s| s.to_string_lossy().into_owned())
}
