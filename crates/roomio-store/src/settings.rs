//! Preferences of the person, not of a project: one small JSON file shared by
//! the app and the CLI.

use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Drawing and dragging snap to the grid.
    pub grid: bool,
    /// The 3D view has lines along the edges of everything.
    pub outlines: bool,
    /// The 3D view follows the light as it bounces while nothing moves.
    pub realistic: bool,
    /// Percent of the pixels along each side of the 3D view for which that
    /// light is followed. Less is faster and softer.
    pub light_resolution: u32,
    /// How high above the floor one starts to walk in 3D, in millimetres.
    pub eye_height: f64,
    /// Degrees from the top to the bottom of the 3D view while walking.
    pub fov: u32,
}

impl Settings {
    /// Heights that make sense for [`Settings::eye_height`].
    pub const EYE_HEIGHTS: RangeInclusive<f64> = 100.0..=3000.0;
    /// Angles that make sense for [`Settings::fov`]: wider ones bend the room.
    pub const FOVS: RangeInclusive<u32> = 30..=100;
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Light,
            grid: true,
            outlines: false,
            realistic: false,
            light_resolution: 100,
            eye_height: 1600.0,
            fov: 60,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("the settings in {0} could not be used: {1}")]
    File(PathBuf, std::io::Error),
    #[error("the settings in {0} are damaged: {1}")]
    Damaged(PathBuf, serde_json::Error),
}

/// Where settings are kept.
#[derive(Debug, Clone)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    /// The settings of the current user.
    pub fn user() -> Self {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"));
        Self(base.join("roomio/settings.json"))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Reads the settings; defaults if none were ever saved.
    pub fn load(&self) -> Result<Settings, SettingsError> {
        match std::fs::read(&self.0) {
            Ok(data) => {
                serde_json::from_slice(&data).map_err(|e| SettingsError::Damaged(self.0.clone(), e))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(SettingsError::File(self.0.clone(), e)),
        }
    }

    /// Changes the newest saved settings. A damaged file is replaced.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, SettingsError> {
        let mut settings = match self.load() {
            Err(SettingsError::Damaged(..)) => Settings::default(),
            other => other?,
        };
        change(&mut settings);
        self.save(&settings).map_err(|e| SettingsError::File(self.0.clone(), e))?;
        Ok(settings)
    }

    fn save(&self, settings: &Settings) -> std::io::Result<()> {
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Renaming means that nobody ever reads half a file.
        let new = self.0.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&new, serde_json::to_vec_pretty(settings)?)?;
        std::fs::rename(&new, &self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_fill_in_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let file = SettingsFile::at(dir.path().join("new/settings.json"));
        assert_eq!(file.load().unwrap(), Settings::default());
        file.update(|s| s.theme = Theme::Dark).unwrap();
        file.update(|s| s.grid = false).unwrap();
        assert_eq!(
            file.load().unwrap(),
            Settings { theme: Theme::Dark, grid: false, ..Default::default() }
        );

        std::fs::write(file.path(), r#"{"theme":"dark","later":1}"#).unwrap();
        assert_eq!(file.load().unwrap(), Settings { theme: Theme::Dark, ..Default::default() });

        std::fs::write(file.path(), "{").unwrap();
        assert!(matches!(file.load(), Err(SettingsError::Damaged(..))));
        file.update(|_| {}).unwrap();
        assert_eq!(file.load().unwrap(), Settings::default());
    }
}
