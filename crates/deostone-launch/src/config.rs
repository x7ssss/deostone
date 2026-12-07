use std::fs;
use std::path::PathBuf;

use deostone_probe::GcKind;
use serde::{Deserialize, Serialize};

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};
use crate::launcher::LaunchProfileKind;
use crate::mods::ModSelection;

fn default_true() -> bool {
    true
}

/// Persisted launcher preferences stored at `<data_dir>/config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeostoneConfig {
    pub username: String,
    pub profile: LaunchProfileKind,
    pub gc: GcKind,
    #[serde(default = "default_true")]
    pub enable_sarcio: bool,
    #[serde(default = "default_true")]
    pub enable_dynamic_fps: bool,
    #[serde(default)]
    pub enable_spark: bool,
    #[serde(default = "default_true")]
    pub auto_copy_screenshots: bool,
    #[serde(default = "default_true")]
    pub enable_sandbox: bool,
    #[serde(default)]
    pub selected_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msa_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_repo: Option<String>,
}

impl Default for DeostoneConfig {
    fn default() -> Self {
        Self {
            username: "Player".to_string(),
            profile: LaunchProfileKind::Performance,
            gc: GcKind::G1GC,
            enable_sarcio: true,
            enable_dynamic_fps: true,
            enable_spark: false,
            auto_copy_screenshots: true,
            enable_sandbox: true,
            selected_instance_id: None,
            msa_client_id: None,
            update_repo: None,
        }
    }
}

impl DeostoneConfig {
    /// Returns the optional module selection derived from persisted flags.
    pub fn mod_selection(&self) -> ModSelection {
        ModSelection {
            sarcio: self.enable_sarcio,
            dynamic_fps: self.enable_dynamic_fps,
            spark: self.enable_spark,
        }
    }
}

/// Returns `<data_dir>/config.json`.
pub fn config_path(layout: &DataLayout) -> PathBuf {
    layout.root.join("config.json")
}

/// Loads `<data_dir>/config.json`, falling back to [`DeostoneConfig::default`] if
/// missing or invalid.
pub fn load_config(layout: &DataLayout) -> DeostoneConfig {
    let path = config_path(layout);
    let Ok(bytes) = fs::read(&path) else {
        return DeostoneConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Persists [`DeostoneConfig`] to `<data_dir>/config.json`.
pub fn save_config(layout: &DataLayout, config: &DeostoneConfig) -> Result<()> {
    fs::create_dir_all(&layout.root).map_err(|e| {
        LaunchError::io(
            format!("failed to create config directory {}", layout.root.display()),
            e,
        )
    })?;
    let path = config_path(layout);
    let json = serde_json::to_vec_pretty(config)
        .map_err(|e| LaunchError::json("failed to serialize config.json", e))?;
    let tmp = path.with_extension("json.part");
    fs::write(&tmp, json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to save {}", path.display()), e))?;
    Ok(())
}
