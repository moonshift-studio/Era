//! Era's persistent user settings, stored as `settings.json` in the app data
//! directory (the same scheme glassbar uses). The glass material is persisted
//! separately by the liquid-glass broker.

use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    pub font_family: String,
    /// Multiplier on the base subtitle size.
    pub size_scale: f64,
    pub bold: bool,
    pub text_color: String,
    pub background_color: String,
    pub background_opacity: f64,
    pub outline: bool,
    /// Distance in px from the bottom of the window.
    pub bottom_offset: f64,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font_family: "sans".to_string(),
            size_scale: 1.0,
            bold: true,
            text_color: "#ffffff".to_string(),
            background_color: "#000000".to_string(),
            background_opacity: 0.55,
            outline: true,
            bottom_offset: 110.0,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub playback_speed: f32,
    pub volume: f32,
    pub dynamic_fullscreen: bool,
    pub subtitles_enabled: bool,
    pub subtitle_style: SubtitleStyle,
    /// Play the next video in the folder playlist when one ends.
    pub autoplay: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            playback_speed: 1.0,
            volume: 0.8,
            dynamic_fullscreen: false,
            subtitles_enabled: false,
            subtitle_style: SubtitleStyle::default(),
            autoplay: true,
        }
    }
}

pub struct SettingsStore {
    path: Option<PathBuf>,
    value: Mutex<Settings>,
}

impl SettingsStore {
    pub fn load(app: &AppHandle) -> Self {
        let path = app.path().app_data_dir().ok().map(|dir| dir.join("settings.json"));
        let value = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            path,
            value: Mutex::new(value),
        }
    }

    pub fn get(&self) -> Settings {
        self.value.lock().map(|value| value.clone()).unwrap_or_default()
    }

    /// Applies `change`, writes the file, and tells every window.
    pub fn update(&self, app: &AppHandle, change: impl FnOnce(&mut Settings)) -> Settings {
        let snapshot = {
            let Ok(mut value) = self.value.lock() else {
                return Settings::default();
            };
            change(&mut value);
            value.clone()
        };
        self.save(&snapshot);
        let _ = app.emit("settings:changed", &snapshot);
        snapshot
    }

    fn save(&self, settings: &Settings) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(text) = serde_json::to_string_pretty(settings) else {
            return;
        };
        // Write-then-rename so a crash mid-write can't leave a torn file.
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, text).is_ok() {
            let _ = std::fs::rename(&temp, path);
        }
    }
}
