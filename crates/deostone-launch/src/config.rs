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

/// Supported UI scale presets for the Slint launcher interface.
pub const UI_SCALE_PRESETS: [f32; 4] = [1.0, 1.15, 1.25, 1.40];

/// Default UI scale multiplier (`115%`).
pub const DEFAULT_UI_SCALE: f32 = 1.15;

fn default_ui_scale() -> f32 {
    DEFAULT_UI_SCALE
}

/// Clamps a UI scale multiplier to a safe readable range, falling back to [`DEFAULT_UI_SCALE`]
/// for non-finite values.
pub fn normalize_ui_scale(scale: f32) -> f32 {
    if !scale.is_finite() {
        return DEFAULT_UI_SCALE;
    }
    scale.clamp(0.85, 1.60)
}

/// Cross-instance settings sync category preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSyncConfig {
    #[serde(default = "default_true")]
    pub sync_controls: bool,
    #[serde(default = "default_true")]
    pub sync_video: bool,
    #[serde(default = "default_true")]
    pub sync_audio: bool,
    #[serde(default = "default_true")]
    pub sync_accessibility: bool,
    /// Opt-in multiplayer `servers.dat` sync (disabled by default until user enables or seeds).
    #[serde(default)]
    pub sync_servers: bool,
}

impl Default for SettingsSyncConfig {
    fn default() -> Self {
        Self {
            sync_controls: true,
            sync_video: true,
            sync_audio: true,
            sync_accessibility: true,
            sync_servers: false,
        }
    }
}

impl SettingsSyncConfig {
    /// Returns true if any `options.txt` sync category is enabled.
    pub fn any_options_enabled(&self) -> bool {
        self.sync_controls || self.sync_video || self.sync_audio || self.sync_accessibility
    }
}

/// Global shared asset pool preferences (all opt-in, default OFF).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedPoolsConfig {
    #[serde(default)]
    pub share_resource_packs: bool,
    #[serde(default)]
    pub share_shader_packs: bool,
    #[serde(default)]
    pub share_screenshots: bool,
}

impl SharedPoolsConfig {
    /// Returns true if at least one shared pool is enabled globally.
    pub fn any_enabled(&self) -> bool {
        self.share_resource_packs || self.share_shader_packs || self.share_screenshots
    }

    /// Returns the effective pool settings for an instance, respecting its opt-out flag.
    pub fn effective_for_instance(&self, use_shared_pools: bool) -> Self {
        if use_shared_pools {
            *self
        } else {
            Self::default()
        }
    }
}

/// Persisted launcher preferences stored at `<data_dir>/config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default = "default_true")]
    pub enable_vram_guard: bool,
    #[serde(default = "default_true")]
    pub enable_gamemode: bool,
    #[serde(default)]
    pub enable_mangohud: bool,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    #[serde(default)]
    pub settings_sync: SettingsSyncConfig,
    #[serde(default)]
    pub shared_pools: SharedPoolsConfig,
    #[serde(default)]
    pub selected_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msa_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_api_key: Option<String>,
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
            enable_vram_guard: true,
            enable_gamemode: true,
            enable_mangohud: false,
            ui_scale: DEFAULT_UI_SCALE,
            settings_sync: SettingsSyncConfig::default(),
            shared_pools: SharedPoolsConfig::default(),
            selected_instance_id: None,
            msa_client_id: None,
            update_repo: None,
            curseforge_api_key: None,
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
