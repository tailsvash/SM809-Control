//! The app's own saved copy of every setting it writes, plus named profiles
//! and the background choice. The mouse can't report its full settings, so
//! this copy is how the app knows what is on the mouse.

use crate::proto::{self, Code, Dpi, Lighting};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MouseSetup {
    pub lighting: Lighting,
    pub dpi: Dpi,
    pub buttons: [Code; 18],
}

impl Default for MouseSetup {
    fn default() -> Self {
        Self { lighting: Lighting::default(), dpi: Dpi::default(), buttons: proto::FACTORY_BUTTONS }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub accepted_first_run: bool,
    /// what the app last wrote to the mouse
    pub on_mouse: MouseSetup,
    /// true once the app has written every group at least once
    pub mouse_known: bool,
    pub background: Option<PathBuf>,
    /// 0.0 = picture at full strength, 1.0 = fully darkened
    pub background_dim: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            accepted_first_run: false,
            on_mouse: MouseSetup::default(),
            mouse_known: false,
            background: None,
            background_dim: 0.55,
        }
    }
}

/// Folder name under the OS config directory.
pub const DATA_DIR_NAME: &str = "SM809 Control";

/// %APPDATA%\SM809 Control on Windows, ~/.config/SM809 Control on Linux
/// (or $XDG_CONFIG_HOME/SM809 Control).
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(a) = std::env::var_os("APPDATA") {
            return PathBuf::from(a).join(DATA_DIR_NAME);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(x).join(DATA_DIR_NAME);
        }
        if let Some(h) = std::env::var_os("HOME") {
            return PathBuf::from(h).join(".config").join(DATA_DIR_NAME);
        }
    }
    PathBuf::from(".").join("SM809 Control data")
}

pub fn profiles_dir() -> PathBuf {
    data_dir().join("profiles")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load_settings() -> Settings {
    fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let tmp = settings_path().with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, settings_path()).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub app: String,
    pub version: u32,
    pub name: String,
    pub setup: MouseSetup,
}

pub fn safe_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() { "Profile".into() } else { s.chars().take(60).collect() }
}

pub fn list_profiles() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = fs::read_dir(profiles_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "json").unwrap_or(false) {
                if let Some(stem) = p.file_stem() {
                    v.push(stem.to_string_lossy().to_string());
                }
            }
        }
    }
    v.sort_by_key(|a| a.to_lowercase());
    v
}

pub fn save_profile(name: &str, setup: &MouseSetup) -> Result<PathBuf, String> {
    fs::create_dir_all(profiles_dir()).map_err(|e| e.to_string())?;
    let name = safe_name(name);
    let p = Profile { app: "SM809 Control".into(), version: 1, name: name.clone(), setup: setup.clone() };
    let path = profiles_dir().join(format!("{name}.json"));
    fs::write(&path, serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn load_profile_file(path: &std::path::Path) -> Result<Profile, String> {
    let s = fs::read_to_string(path).map_err(|e| format!("Could not read the file: {e}"))?;
    let p: Profile = serde_json::from_str(&s).map_err(|_| "That file isn't an SM809 Control profile.".to_string())?;
    validate(&p.setup)?;
    Ok(p)
}

pub fn load_profile(name: &str) -> Result<Profile, String> {
    load_profile_file(&profiles_dir().join(format!("{}.json", safe_name(name))))
}

/// Profiles can come from friends, so check them before they ever reach the mouse.
pub fn validate(s: &MouseSetup) -> Result<(), String> {
    if !proto::LIGHT_MODES.iter().any(|(m, _)| *m == s.lighting.mode) {
        return Err("Profile has an unknown lighting mode.".into());
    }
    if s.dpi.stages < 1 || s.dpi.stages > 8 {
        return Err("Profile has a bad number of DPI stages.".into());
    }
    if s.buttons[proto::LEFT_CLICK_BUTTON] != proto::FACTORY_BUTTONS[proto::LEFT_CLICK_BUTTON] {
        return Err("Profile changes left click, which this app never allows.".into());
    }
    for (i, c) in s.buttons.iter().enumerate() {
        if proto::is_rapid_fire(c) && *c != proto::FACTORY_BUTTONS[i] {
            return Err(format!("Profile puts a rapid-fire action on button {}; blocked.", i + 1));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_uses_friendly_name() {
        let p = data_dir();
        assert_eq!(p.file_name().and_then(|n| n.to_str()), Some(DATA_DIR_NAME));
    }
}
