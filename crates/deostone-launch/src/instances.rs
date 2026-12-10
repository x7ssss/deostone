use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};
use crate::launcher::LaunchProfileKind;
use crate::mods::{
    deostone_client_flavor_for, remove_managed_deostone_client_mod,
    supports_bundled_deostone_client,
};

pub const DEFAULT_INSTANCE_ID: &str = "1.8.9-pvp";
const INSTANCE_META_FILE: &str = "instance.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModLoader {
    #[default]
    #[serde(alias = "ornithe")]
    Ornithe,
    #[serde(alias = "fabric")]
    Fabric,
    #[serde(alias = "quilt")]
    Quilt,
    #[serde(alias = "neoforge", alias = "neo-forge")]
    NeoForge,
    #[serde(alias = "forge")]
    Forge,
    #[serde(alias = "vanilla")]
    Vanilla,
}

impl ModLoader {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ornithe => "Ornithe",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::NeoForge => "NeoForge",
            Self::Forge => "Forge",
            Self::Vanilla => "Vanilla",
        }
    }

    pub fn modrinth_loader(self) -> Option<&'static str> {
        match self {
            Self::Ornithe => Some("ornithe"),
            Self::Fabric => Some("fabric"),
            Self::Quilt => Some("quilt"),
            Self::NeoForge => Some("neoforge"),
            Self::Forge => Some("forge"),
            Self::Vanilla => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GraphicsApiOverride {
    #[default]
    #[serde(alias = "auto")]
    Auto,
    #[serde(alias = "vulkan")]
    Vulkan,
    #[serde(alias = "opengl")]
    OpenGL,
}

impl GraphicsApiOverride {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Vulkan => "Vulkan",
            Self::OpenGL => "OpenGL",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vulkan" => Self::Vulkan,
            "opengl" => Self::OpenGL,
            _ => Self::Auto,
        }
    }

    /// Maps Deostone's per-instance Graphics API override to Minecraft `>=26.2`'s
    /// `options.txt` `graphicsApiPreference` value.
    pub fn to_options_preference(self) -> &'static str {
        match self {
            Self::Auto => "default",
            Self::Vulkan => "prefer_vulkan",
            Self::OpenGL => "prefer_opengl",
        }
    }

    /// Parses Minecraft `>=26.2`'s `options.txt` `graphicsApiPreference` value back into
    /// Deostone's [`GraphicsApiOverride`].
    pub fn from_options_preference(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" | "auto" => Some(Self::Auto),
            "prefer_vulkan" | "vulkan" => Some(Self::Vulkan),
            "prefer_opengl" | "opengl" => Some(Self::OpenGL),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UpdateChannel {
    #[default]
    #[serde(alias = "release")]
    Release,
    #[serde(alias = "beta")]
    Beta,
    #[serde(alias = "alpha")]
    Alpha,
}

impl UpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Beta => "Beta",
            Self::Alpha => "Alpha",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Release => Self::Beta,
            Self::Beta => Self::Alpha,
            Self::Alpha => Self::Release,
        }
    }

    pub fn allows_version_type(self, version_type: &str) -> bool {
        match self {
            Self::Release => version_type.eq_ignore_ascii_case("release"),
            Self::Beta => {
                version_type.eq_ignore_ascii_case("release")
                    || version_type.eq_ignore_ascii_case("beta")
            }
            Self::Alpha => true,
        }
    }
}

fn default_true_instance() -> bool {
    true
}

pub const DEFAULT_MAX_BACKUPS_PER_WORLD: usize = 5;
pub const DEFAULT_MAX_BACKUP_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB

fn default_max_backups_per_world() -> usize {
    DEFAULT_MAX_BACKUPS_PER_WORLD
}

fn default_max_backup_bytes() -> u64 {
    DEFAULT_MAX_BACKUP_BYTES
}

#[derive(Deserialize)]
struct InstanceMetadataSerde {
    id: String,
    name: String,
    mc_version: String,
    loader: ModLoader,
    #[serde(default)]
    loader_version: Option<String>,
    profile_preset: LaunchProfileKind,
    #[serde(default)]
    force_opengl: bool,
    #[serde(default)]
    graphics_api_override: GraphicsApiOverride,
    #[serde(default)]
    quick_play_server: Option<String>,
    #[serde(default)]
    playtime_secs: u64,
    #[serde(default)]
    locked_mods: Vec<String>,
    #[serde(default)]
    update_channel: UpdateChannel,
    #[serde(default)]
    bundle_deostone_client: Option<bool>,
    #[serde(default = "default_true_instance")]
    compact_object_headers: bool,
    #[serde(default)]
    force_x11: bool,
    #[serde(default)]
    hardware_tuned: bool,
    #[serde(default)]
    sync_opt_out: bool,
    #[serde(default = "default_true_instance")]
    use_shared_pools: bool,
    #[serde(default)]
    heap_override_mb: Option<u32>,
    #[serde(default)]
    auto_backup_worlds: bool,
    #[serde(default = "default_max_backups_per_world")]
    max_backups_per_world: usize,
    #[serde(default = "default_max_backup_bytes")]
    max_backup_bytes: u64,
    #[serde(default)]
    skin_id: Option<String>,
    #[serde(default)]
    cape_id: Option<String>,
    #[serde(default)]
    remote_pack_url: Option<String>,
    #[serde(default)]
    last_synced_pack_version: Option<String>,
    created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "InstanceMetadataSerde")]
pub struct InstanceMetadata {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub loader: ModLoader,
    #[serde(default)]
    pub loader_version: Option<String>,
    pub profile_preset: LaunchProfileKind,
    #[serde(default)]
    pub force_opengl: bool,
    #[serde(default)]
    pub graphics_api_override: GraphicsApiOverride,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_play_server: Option<String>,
    #[serde(default)]
    pub playtime_secs: u64,
    #[serde(default)]
    pub locked_mods: Vec<String>,
    #[serde(default)]
    pub update_channel: UpdateChannel,
    pub bundle_deostone_client: bool,
    #[serde(default = "default_true_instance")]
    pub compact_object_headers: bool,
    #[serde(default)]
    pub force_x11: bool,
    #[serde(default)]
    pub hardware_tuned: bool,
    #[serde(default)]
    pub sync_opt_out: bool,
    #[serde(default = "default_true_instance")]
    pub use_shared_pools: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heap_override_mb: Option<u32>,
    #[serde(default)]
    pub auto_backup_worlds: bool,
    #[serde(default = "default_max_backups_per_world")]
    pub max_backups_per_world: usize,
    #[serde(default = "default_max_backup_bytes")]
    pub max_backup_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cape_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_pack_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_pack_version: Option<String>,
    pub created_at: String,
}

impl From<InstanceMetadataSerde> for InstanceMetadata {
    fn from(raw: InstanceMetadataSerde) -> Self {
        let supported = supports_bundled_deostone_client(&raw.mc_version, raw.loader);
        let bundle_deostone_client = match raw.bundle_deostone_client {
            Some(val) => val && supported,
            None => supported,
        };
        Self {
            id: raw.id,
            name: raw.name,
            mc_version: raw.mc_version,
            loader: raw.loader,
            loader_version: raw.loader_version,
            profile_preset: raw.profile_preset,
            force_opengl: raw.force_opengl,
            graphics_api_override: raw.graphics_api_override,
            quick_play_server: raw.quick_play_server,
            playtime_secs: raw.playtime_secs,
            locked_mods: raw.locked_mods,
            update_channel: raw.update_channel,
            bundle_deostone_client,
            compact_object_headers: raw.compact_object_headers,
            force_x11: raw.force_x11,
            hardware_tuned: raw.hardware_tuned,
            sync_opt_out: raw.sync_opt_out,
            use_shared_pools: raw.use_shared_pools,
            heap_override_mb: raw.heap_override_mb,
            auto_backup_worlds: raw.auto_backup_worlds,
            max_backups_per_world: raw.max_backups_per_world,
            max_backup_bytes: raw.max_backup_bytes,
            skin_id: raw.skin_id.filter(|s| !s.trim().is_empty()),
            cape_id: raw.cape_id.filter(|s| !s.trim().is_empty()),
            remote_pack_url: raw.remote_pack_url.and_then(|s| {
                let t = s.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            }),
            last_synced_pack_version: raw.last_synced_pack_version.and_then(|s| {
                let t = s.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            }),
            created_at: raw.created_at,
        }
    }
}

impl InstanceMetadata {
    pub fn instance_dir(&self, layout: &DataLayout) -> PathBuf {
        layout.instance_dir(&self.id)
    }

    pub fn mods_dir(&self, layout: &DataLayout) -> PathBuf {
        self.instance_dir(layout).join("mods")
    }
}

pub fn instance_meta_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(INSTANCE_META_FILE)
}

/// Recommends `Ornithe` for `1.8.9`, `Vanilla` for other legacy `< 1.14` versions
/// (e.g. `1.12.2`, `1.7.10`), and `Fabric` for modern versions (`>= 1.14` / `26.x`).
pub fn recommended_loader_for_version(mc_version: &str) -> ModLoader {
    let trimmed = mc_version.trim();
    if trimmed == "1.8.9" {
        ModLoader::Ornithe
    } else if is_legacy_pre_1_14_mc_version(trimmed) {
        ModLoader::Vanilla
    } else {
        ModLoader::Fabric
    }
}

/// Returns true for legacy Minecraft versions `< 1.14` (`1.0` through `1.13.x`).
pub fn is_legacy_pre_1_14_mc_version(mc_version: &str) -> bool {
    let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let Some(minor) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    major == 1 && minor <= 13
}

/// Returns true for legacy Minecraft versions `<= 1.12.2` (1.0 through 1.12.x).
pub fn is_legacy_optifine_mc_version(mc_version: &str) -> bool {
    let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let Some(minor) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    major == 1 && minor <= 12
}

/// Returns true when the clean "Add Local OptiFine JAR" slot should be exposed
/// (`<= 1.12.2` and `Forge` or `Vanilla`).
pub fn is_legacy_optifine_eligible(mc_version: &str, loader: ModLoader) -> bool {
    is_legacy_optifine_mc_version(mc_version)
        && matches!(loader, ModLoader::Forge | ModLoader::Vanilla)
}

/// Returns the supported loaders for a Minecraft version era in the `+ New` Instance Creator modal.
pub fn available_loaders_for_version(mc_version: &str) -> Vec<ModLoader> {
    let trimmed = mc_version.trim();
    if trimmed == "1.8.9" {
        return vec![ModLoader::Ornithe, ModLoader::Forge, ModLoader::Vanilla];
    }

    let core = trimmed.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<u32> = core
        .split('.')
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();

    if let Some(&major) = parts.first() {
        if major >= 26 {
            return vec![
                ModLoader::Fabric,
                ModLoader::NeoForge,
                ModLoader::Quilt,
                ModLoader::Vanilla,
            ];
        }
        if major == 1 {
            let minor = parts.get(1).copied().unwrap_or(0);
            let patch = parts.get(2).copied().unwrap_or(0);
            if minor <= 13 {
                return vec![ModLoader::Forge, ModLoader::Vanilla];
            }
            if minor <= 19 || (minor == 20 && patch <= 1) {
                return vec![
                    ModLoader::Fabric,
                    ModLoader::Quilt,
                    ModLoader::Forge,
                    ModLoader::Vanilla,
                ];
            }
            if minor == 20 {
                return vec![
                    ModLoader::Fabric,
                    ModLoader::NeoForge,
                    ModLoader::Quilt,
                    ModLoader::Forge,
                    ModLoader::Vanilla,
                ];
            }
            return vec![
                ModLoader::Fabric,
                ModLoader::NeoForge,
                ModLoader::Quilt,
                ModLoader::Vanilla,
            ];
        }
    }

    vec![
        ModLoader::Fabric,
        ModLoader::NeoForge,
        ModLoader::Quilt,
        ModLoader::Vanilla,
    ]
}

/// Copies a user-selected local `OptiFine_*.jar` into `<instance_dir>/mods/`.
pub fn install_local_optifine_jar(instance_dir: &Path, source_jar: &Path) -> Result<PathBuf> {
    if !source_jar.is_file() {
        return Err(LaunchError::Other(format!(
            "OptiFine JAR not found: {}",
            source_jar.display()
        )));
    }
    let file_name = source_jar
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| LaunchError::Other("Invalid OptiFine JAR filename".to_string()))?;
    if !file_name.to_ascii_lowercase().ends_with(".jar") {
        return Err(LaunchError::Other(
            "Selected OptiFine file must be a .jar archive".to_string(),
        ));
    }

    let mods_dir = instance_dir.join("mods");
    fs::create_dir_all(&mods_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", mods_dir.display()), e)
    })?;
    let dest = mods_dir.join(file_name);
    fs::copy(source_jar, &dest).map_err(|e| {
        LaunchError::io(
            format!("failed copying {} -> {}", source_jar.display(), dest.display()),
            e,
        )
    })?;
    Ok(dest)
}

/// Finds an active `OptiFine*.jar` inside `<instance_dir>/mods/`, if present.
pub fn find_optifine_mod_jar(instance_dir: &Path) -> Option<PathBuf> {
    let mods_dir = instance_dir.join("mods");
    let entries = fs::read_dir(&mods_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("optifine") && lower.ends_with(".jar") {
            return Some(path);
        }
    }
    None
}

/// Auto-migrates `<data_dir>/instances/1.8.9` (if present without `instance.json`) into the
/// default `"1.8.9-pvp"` instance, ensures at least the default `"1.8.9-pvp"` instance exists,
/// and returns all registered instances sorted cleanly.
pub fn list_instances(layout: &DataLayout) -> Result<Vec<InstanceMetadata>> {
    ensure_default_and_migrate(layout)?;

    let instances_root = layout.instances_dir();
    let entries = fs::read_dir(&instances_root).map_err(|e| {
        LaunchError::io(
            format!("failed to read instances directory {}", instances_root.display()),
            e,
        )
    })?;

    let mut list = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let meta_file = instance_meta_path(&dir);
        if !meta_file.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&meta_file) else {
            continue;
        };
        if let Ok(meta) = serde_json::from_slice::<InstanceMetadata>(&bytes) {
            list.push(meta);
        }
    }

    list.sort_by(|a, b| {
        let a_default = a.id == DEFAULT_INSTANCE_ID;
        let b_default = b.id == DEFAULT_INSTANCE_ID;
        b_default
            .cmp(&a_default)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    Ok(list)
}

pub fn ensure_default_and_migrate(layout: &DataLayout) -> Result<()> {
    let instances_root = layout.instances_dir();
    fs::create_dir_all(&instances_root).map_err(|e| {
        LaunchError::io(
            format!("failed to create instances directory {}", instances_root.display()),
            e,
        )
    })?;

    let legacy_dir = layout.instance_dir("1.8.9");
    let default_dir = layout.instance_dir(DEFAULT_INSTANCE_ID);
    let default_meta = instance_meta_path(&default_dir);

    // Auto-migrate legacy `instances/1.8.9` if it exists without `instance.json`.
    if legacy_dir.is_dir() && !instance_meta_path(&legacy_dir).exists() && !default_dir.exists() {
        fs::rename(&legacy_dir, &default_dir).map_err(|e| {
            LaunchError::io(
                format!(
                    "failed to migrate {} -> {}",
                    legacy_dir.display(),
                    default_dir.display()
                ),
                e,
            )
        })?;
        let meta = InstanceMetadata {
            id: DEFAULT_INSTANCE_ID.to_string(),
            name: "1.8.9 PvP".to_string(),
            mc_version: "1.8.9".to_string(),
            loader: ModLoader::Ornithe,
            loader_version: None,
            profile_preset: LaunchProfileKind::Performance,
            force_opengl: false,
            graphics_api_override: GraphicsApiOverride::Auto,
            quick_play_server: None,
            playtime_secs: 0,
            locked_mods: Vec::new(),
            update_channel: UpdateChannel::Release,
            bundle_deostone_client: supports_bundled_deostone_client("1.8.9", ModLoader::Ornithe),
            compact_object_headers: true,
            force_x11: false,
            hardware_tuned: false,
            sync_opt_out: false,
            use_shared_pools: true,
            heap_override_mb: None,
            auto_backup_worlds: false,
            max_backups_per_world: DEFAULT_MAX_BACKUPS_PER_WORLD,
            max_backup_bytes: DEFAULT_MAX_BACKUP_BYTES,
            skin_id: None,
            cape_id: None,
            remote_pack_url: None,
            last_synced_pack_version: None,
            created_at: current_utc_iso8601(),
        };
        save_instance_metadata(&default_dir, &meta)?;
        return Ok(());
    }

    // Ensure at least one instance exists on first launch.
    let has_any_instance = fs::read_dir(&instances_root)
        .ok()
        .is_some_and(|entries| {
            entries.flatten().any(|e| {
                let p = e.path();
                p.is_dir() && instance_meta_path(&p).is_file()
            })
        });

    if !has_any_instance && !default_meta.exists() {
        fs::create_dir_all(&default_dir).map_err(|e| {
            LaunchError::io(
                format!("failed to create default instance {}", default_dir.display()),
                e,
            )
        })?;
        let meta = InstanceMetadata {
            id: DEFAULT_INSTANCE_ID.to_string(),
            name: "1.8.9 PvP".to_string(),
            mc_version: "1.8.9".to_string(),
            loader: ModLoader::Ornithe,
            loader_version: None,
            profile_preset: LaunchProfileKind::Performance,
            force_opengl: false,
            graphics_api_override: GraphicsApiOverride::Auto,
            quick_play_server: None,
            playtime_secs: 0,
            locked_mods: Vec::new(),
            update_channel: UpdateChannel::Release,
            bundle_deostone_client: supports_bundled_deostone_client("1.8.9", ModLoader::Ornithe),
            compact_object_headers: true,
            force_x11: false,
            hardware_tuned: false,
            sync_opt_out: false,
            use_shared_pools: true,
            heap_override_mb: None,
            auto_backup_worlds: false,
            max_backups_per_world: DEFAULT_MAX_BACKUPS_PER_WORLD,
            max_backup_bytes: DEFAULT_MAX_BACKUP_BYTES,
            skin_id: None,
            cape_id: None,
            remote_pack_url: None,
            last_synced_pack_version: None,
            created_at: current_utc_iso8601(),
        };
        save_instance_metadata(&default_dir, &meta)?;
    }

    Ok(())
}

pub fn load_instance(layout: &DataLayout, id: &str) -> Result<InstanceMetadata> {
    let dir = layout.instance_dir(id);
    let path = instance_meta_path(&dir);
    let bytes = fs::read(&path)
        .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed to parse {}", path.display()), e))
}

pub fn create_instance(
    layout: &DataLayout,
    name: &str,
    mc_version: &str,
    loader: ModLoader,
    profile_preset: LaunchProfileKind,
) -> Result<InstanceMetadata> {
    create_instance_with_loader_version(layout, name, mc_version, loader, None, profile_preset)
}

pub fn create_instance_with_loader_version(
    layout: &DataLayout,
    name: &str,
    mc_version: &str,
    loader: ModLoader,
    loader_version: Option<String>,
    profile_preset: LaunchProfileKind,
) -> Result<InstanceMetadata> {
    let trimmed_name = name.trim();
    let trimmed_ver = mc_version.trim();
    if trimmed_name.is_empty() {
        return Err(LaunchError::Other("instance name cannot be empty".to_string()));
    }
    if trimmed_ver.is_empty() {
        return Err(LaunchError::Other("Minecraft version cannot be empty".to_string()));
    }

    ensure_default_and_migrate(layout)?;

    let base_id = sanitize_instance_id(trimmed_name);
    let mut id = base_id.clone();
    let mut suffix = 2u32;
    while layout.instance_dir(&id).exists() {
        id = format!("{base_id}-{suffix}");
        suffix += 1;
    }

    let instance_dir = layout.instance_dir(&id);
    fs::create_dir_all(instance_dir.join("mods")).map_err(|e| {
        LaunchError::io(format!("failed to create {}", instance_dir.display()), e)
    })?;

    // Seed baseline configs/files from `<data_dir>/instance-template/` before metadata & Settings Sync.
    let _ = seed_instance_from_template(layout, &instance_dir)?;

    let meta = InstanceMetadata {
        id,
        name: trimmed_name.to_string(),
        mc_version: trimmed_ver.to_string(),
        loader,
        loader_version,
        profile_preset,
        force_opengl: false,
        graphics_api_override: GraphicsApiOverride::Auto,
        quick_play_server: None,
        playtime_secs: 0,
        locked_mods: Vec::new(),
        update_channel: UpdateChannel::Release,
        bundle_deostone_client: supports_bundled_deostone_client(trimmed_ver, loader),
        compact_object_headers: true,
        force_x11: false,
        hardware_tuned: false,
        sync_opt_out: false,
        use_shared_pools: true,
        heap_override_mb: None,
        auto_backup_worlds: false,
        max_backups_per_world: DEFAULT_MAX_BACKUPS_PER_WORLD,
        max_backup_bytes: DEFAULT_MAX_BACKUP_BYTES,
        skin_id: None,
        cape_id: None,
        remote_pack_url: None,
        last_synced_pack_version: None,
        created_at: current_utc_iso8601(),
    };
    save_instance_metadata(&instance_dir, &meta)?;
    Ok(meta)
}

/// Recursively copies baseline configs and files from `<data_dir>/instance-template/`
/// into `instance_dir` when a new instance is created (before Settings Sync runs).
/// Never copies `instance.json` or follows symlinks. Returns the number of files copied.
pub fn seed_instance_from_template(layout: &DataLayout, instance_dir: &Path) -> Result<usize> {
    let template_dir = layout.instance_template_dir();
    if !template_dir.is_dir() {
        return Ok(0);
    }
    copy_template_dir_recursive(&template_dir, instance_dir, true)
}

fn copy_template_dir_recursive(src_dir: &Path, dst_dir: &Path, is_root: bool) -> Result<usize> {
    let mut copied = 0usize;
    let entries = fs::read_dir(src_dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", src_dir.display()), e))?;
    for entry in entries.flatten() {
        let src_path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&src_path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = src_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_root && name.eq_ignore_ascii_case(INSTANCE_META_FILE) {
            continue;
        }
        let dst_path = dst_dir.join(name);
        if meta.is_dir() {
            fs::create_dir_all(&dst_path).map_err(|e| {
                LaunchError::io(format!("failed to create {}", dst_path.display()), e)
            })?;
            copied += copy_template_dir_recursive(&src_path, &dst_path, false)?;
        } else if meta.is_file() {
            if let Some(parent) = dst_path.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    LaunchError::io(format!("failed to create {}", parent.display()), e)
                })?;
            }
            fs::copy(&src_path, &dst_path).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to copy template file {} -> {}",
                        src_path.display(),
                        dst_path.display()
                    ),
                    e,
                )
            })?;
            copied += 1;
        }
    }
    Ok(copied)
}

pub fn save_instance_metadata(instance_dir: &Path, meta: &InstanceMetadata) -> Result<()> {
    fs::create_dir_all(instance_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", instance_dir.display()), e)
    })?;
    let path = instance_meta_path(instance_dir);
    let tmp = instance_dir.join("instance.json.part");
    let bytes = serde_json::to_vec_pretty(meta)
        .map_err(|e| LaunchError::json("failed to serialize instance.json", e))?;
    fs::write(&tmp, bytes)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to finalize {}", path.display()), e))?;
    Ok(())
}

pub(crate) fn allocate_unique_instance_id(layout: &DataLayout, name: &str) -> String {
    let base_id = sanitize_instance_id(name);
    let mut id = base_id.clone();
    let mut suffix = 2u32;
    while layout.instance_dir(&id).exists() {
        id = format!("{base_id}-{suffix}");
        suffix += 1;
    }
    id
}

pub(crate) fn copy_dir_recursive(src: &Path, dst: &Path, prefer_hardlink: bool) -> Result<()> {
    fs::create_dir_all(dst).map_err(|e| {
        LaunchError::io(format!("failed to create directory {}", dst.display()), e)
    })?;
    let entries = fs::read_dir(src)
        .map_err(|e| LaunchError::io(format!("failed to read directory {}", src.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            LaunchError::io(format!("failed reading entry in {}", src.display()), e)
        })?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target, prefer_hardlink)?;
        } else if path.is_file() {
            if prefer_hardlink && fs::hard_link(&path, &target).is_ok() {
                continue;
            }
            fs::copy(&path, &target).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", path.display(), target.display()),
                    e,
                )
            })?;
        }
    }
    Ok(())
}

/// Clones an existing instance into a new managed instance directory, copying `instance.json`,
/// `options.txt` (and `optionsof.txt` if present), `config/`, and hardlinking/copying `mods/`
/// while skipping `logs/`, `saves/`, `crash-reports/`, and `natives/`.
pub fn clone_instance(
    layout: &DataLayout,
    source_id: &str,
    new_name: &str,
) -> Result<InstanceMetadata> {
    let trimmed_name = new_name.trim();
    if trimmed_name.is_empty() {
        return Err(LaunchError::Other("cloned instance name cannot be empty".to_string()));
    }

    let source = load_instance(layout, source_id)?;
    let source_dir = source.instance_dir(layout);
    let new_id = allocate_unique_instance_id(layout, trimmed_name);
    let dest_dir = layout.instance_dir(&new_id);

    fs::create_dir_all(dest_dir.join("mods")).map_err(|e| {
        LaunchError::io(format!("failed to create {}", dest_dir.display()), e)
    })?;

    for opt_file in ["options.txt", "optionsof.txt"] {
        let src_opt = source_dir.join(opt_file);
        if src_opt.is_file() {
            let dst_opt = dest_dir.join(opt_file);
            fs::copy(&src_opt, &dst_opt).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", src_opt.display(), dst_opt.display()),
                    e,
                )
            })?;
        }
    }

    let src_config = source_dir.join("config");
    if src_config.is_dir() {
        copy_dir_recursive(&src_config, &dest_dir.join("config"), false)?;
    }

    let src_mods = source_dir.join("mods");
    if src_mods.is_dir() {
        copy_dir_recursive(&src_mods, &dest_dir.join("mods"), true)?;
    }

    let cloned = InstanceMetadata {
        id: new_id,
        name: trimmed_name.to_string(),
        mc_version: source.mc_version,
        loader: source.loader,
        loader_version: source.loader_version,
        profile_preset: source.profile_preset,
        force_opengl: source.force_opengl,
        graphics_api_override: source.graphics_api_override,
        quick_play_server: source.quick_play_server,
        playtime_secs: 0,
        locked_mods: source.locked_mods,
        update_channel: source.update_channel,
        bundle_deostone_client: source.bundle_deostone_client,
        compact_object_headers: source.compact_object_headers,
        force_x11: source.force_x11,
        hardware_tuned: false,
        sync_opt_out: false,
        use_shared_pools: source.use_shared_pools,
        heap_override_mb: source.heap_override_mb,
        auto_backup_worlds: source.auto_backup_worlds,
        max_backups_per_world: source.max_backups_per_world,
        max_backup_bytes: source.max_backup_bytes,
        skin_id: source.skin_id,
        cape_id: source.cape_id,
        remote_pack_url: source.remote_pack_url,
        last_synced_pack_version: source.last_synced_pack_version,
        created_at: current_utc_iso8601(),
    };
    save_instance_metadata(&dest_dir, &cloned)?;
    Ok(cloned)
}

/// Deletes `<data_dir>/instances/<id>/` cleanly and returns a fallback active instance.
pub fn delete_instance(layout: &DataLayout, id: &str) -> Result<InstanceMetadata> {
    let dir = layout.instance_dir(id);
    if !dir.exists() {
        return Err(LaunchError::Other(format!("instance '{id}' does not exist")));
    }

    crate::pools::safe_remove_instance_dir(&dir)?;

    let remaining = list_instances(layout)?;
    let fallback = remaining
        .into_iter()
        .next()
        .ok_or_else(|| LaunchError::Other("no fallback instance available".to_string()))?;

    let mut cfg = crate::config::load_config(layout);
    if cfg.selected_instance_id.as_deref() == Some(id) {
        cfg.selected_instance_id = Some(fallback.id.clone());
        let _ = crate::config::save_config(layout, &cfg);
    }

    Ok(fallback)
}

/// Formats total playtime seconds cleanly (e.g. `12h 40m`, `45m`, or `0m`).
pub fn format_playtime(total_secs: u64) -> String {
    let total_mins = total_secs / 60;
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else if total_secs > 0 && total_mins == 0 {
        "< 1m".to_string()
    } else {
        format!("{mins}m")
    }
}

/// Increments `playtime_secs` in `<instance_dir>/instance.json` by `elapsed_secs`.
pub fn add_instance_playtime(instance_dir: &Path, elapsed_secs: u64) -> Result<u64> {
    if elapsed_secs == 0 {
        return Ok(0);
    }
    let meta_path = instance_meta_path(instance_dir);
    if !meta_path.is_file() {
        return Ok(0);
    }
    let bytes = fs::read(&meta_path).map_err(|e| {
        LaunchError::io(format!("failed to read {}", meta_path.display()), e)
    })?;
    let mut meta: InstanceMetadata = serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed to parse {}", meta_path.display()), e))?;
    meta.playtime_secs = meta.playtime_secs.saturating_add(elapsed_secs);
    save_instance_metadata(instance_dir, &meta)?;
    Ok(meta.playtime_secs)
}

/// Calculates and deletes cached server resource-pack files inside `<instance>/downloads/`
/// and `<instance>/server-resource-packs/`, returning freed megabytes (MiB).
pub fn clear_server_resource_pack_cache(instance_id: &str) -> Result<f64> {
    let layout = DataLayout::resolve(None)?;
    let instance_dir = layout.instance_dir(instance_id);
    clear_server_resource_pack_cache_in_dir(&instance_dir)
}

/// Calculates and deletes cached server resource-pack files inside `instance_dir/downloads/`
/// and `instance_dir/server-resource-packs/`, returning freed megabytes (MiB).
pub fn clear_server_resource_pack_cache_in_dir(instance_dir: &Path) -> Result<f64> {
    let mut freed_bytes: u64 = 0;
    for sub in ["downloads", "server-resource-packs"] {
        let dir = instance_dir.join(sub);
        if dir.is_dir() {
            freed_bytes = freed_bytes.saturating_add(clear_dir_contents_counting(&dir)?);
        }
    }
    Ok(freed_bytes as f64 / (1024.0 * 1024.0))
}

fn clear_dir_contents_counting(dir: &Path) -> Result<u64> {
    let mut bytes: u64 = 0;
    let entries = fs::read_dir(dir).map_err(|e| {
        LaunchError::io(format!("failed to read {}", dir.display()), e)
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            bytes = bytes.saturating_add(clear_dir_contents_counting(&path)?);
            let _ = fs::remove_dir(&path);
        } else if path.is_file() {
            if let Ok(meta) = fs::metadata(&path) {
                bytes = bytes.saturating_add(meta.len());
            }
            fs::remove_file(&path).map_err(|e| {
                LaunchError::io(format!("failed to remove {}", path.display()), e)
            })?;
        }
    }
    Ok(bytes)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MinecraftImportSummary {
    pub worlds_imported: usize,
    pub servers_imported: bool,
    pub resource_packs_imported: usize,
    pub shader_packs_imported: usize,
}

impl MinecraftImportSummary {
    pub fn format_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.worlds_imported > 0 {
            let suffix = if self.worlds_imported == 1 { "" } else { "s" };
            parts.push(format!("{} world{suffix}", self.worlds_imported));
        }
        if self.servers_imported {
            parts.push("servers.dat".to_string());
        }
        let total_packs = self.resource_packs_imported + self.shader_packs_imported;
        if total_packs > 0 {
            let suffix = if total_packs == 1 { "" } else { "s" };
            parts.push(format!("{total_packs} pack{suffix}"));
        }
        if parts.is_empty() {
            "Nothing new to import (already present or empty).".to_string()
        } else {
            format!("Imported {}", parts.join(", "))
        }
    }
}

/// Detects the OS default `.minecraft` directory.
pub fn default_minecraft_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join(".minecraft"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|p| PathBuf::from(p).join("Library/Application Support/minecraft"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".minecraft"))
    }
}

fn copy_dir_no_overwrite(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).map_err(|e| {
        LaunchError::io(format!("failed to create directory {}", dst.display()), e)
    })?;
    let entries = fs::read_dir(src).map_err(|e| {
        LaunchError::io(format!("failed to read directory {}", src.display()), e)
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            LaunchError::io(format!("failed reading entry in {}", src.display()), e)
        })?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_no_overwrite(&path, &target)?;
        } else if path.is_file() && !target.exists() {
            fs::copy(&path, &target).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", path.display(), target.display()),
                    e,
                )
            })?;
        }
    }
    Ok(())
}

fn copy_pack_folder_no_overwrite(src_dir: &Path, dst_dir: &Path) -> Result<usize> {
    if !src_dir.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(dst_dir).map_err(|e| {
        LaunchError::io(format!("failed to create directory {}", dst_dir.display()), e)
    })?;
    let mut count = 0usize;
    let entries = fs::read_dir(src_dir).map_err(|e| {
        LaunchError::io(format!("failed to read directory {}", src_dir.display()), e)
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            LaunchError::io(format!("failed reading entry in {}", src_dir.display()), e)
        })?;
        let path = entry.path();
        let target = dst_dir.join(entry.file_name());
        if target.exists() {
            continue;
        }
        if path.is_dir() {
            copy_dir_no_overwrite(&path, &target)?;
            count += 1;
        } else if path.is_file() {
            fs::copy(&path, &target).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", path.display(), target.display()),
                    e,
                )
            })?;
            count += 1;
        }
    }
    Ok(count)
}

/// Imports saves, `servers.dat`, resource packs, and shader packs from a `.minecraft` directory
/// into an instance without overwriting existing files and never copying `mods/`.
pub fn import_from_minecraft_dir(
    layout: &DataLayout,
    instance_id: &str,
    source_mc_dir: &Path,
    include_saves: bool,
    include_servers: bool,
    include_packs: bool,
) -> Result<MinecraftImportSummary> {
    if !source_mc_dir.is_dir() {
        return Err(LaunchError::Other(format!(
            "Default .minecraft folder not found at {}",
            source_mc_dir.display()
        )));
    }
    let inst = load_instance(layout, instance_id)?;
    let dest_dir = inst.instance_dir(layout);
    let mut summary = MinecraftImportSummary::default();

    if include_saves {
        let src_saves = source_mc_dir.join("saves");
        if src_saves.is_dir() {
            let dst_saves = dest_dir.join("saves");
            fs::create_dir_all(&dst_saves).map_err(|e| {
                LaunchError::io(format!("failed to create {}", dst_saves.display()), e)
            })?;
            let entries = fs::read_dir(&src_saves).map_err(|e| {
                LaunchError::io(format!("failed to read {}", src_saves.display()), e)
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| {
                    LaunchError::io(format!("failed reading entry in {}", src_saves.display()), e)
                })?;
                let src_world = entry.path();
                if !src_world.is_dir() {
                    continue;
                }
                let dst_world = dst_saves.join(entry.file_name());
                if !dst_world.exists() {
                    copy_dir_no_overwrite(&src_world, &dst_world)?;
                    summary.worlds_imported += 1;
                }
            }
        }
    }

    if include_servers {
        let src_servers = source_mc_dir.join("servers.dat");
        let dst_servers = dest_dir.join("servers.dat");
        if src_servers.is_file() && !dst_servers.exists() {
            fs::copy(&src_servers, &dst_servers).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to copy {} -> {}",
                        src_servers.display(),
                        dst_servers.display()
                    ),
                    e,
                )
            })?;
            summary.servers_imported = true;
        }
    }

    if include_packs {
        summary.resource_packs_imported = copy_pack_folder_no_overwrite(
            &source_mc_dir.join("resourcepacks"),
            &dest_dir.join("resourcepacks"),
        )?;
        summary.shader_packs_imported = copy_pack_folder_no_overwrite(
            &source_mc_dir.join("shaderpacks"),
            &dest_dir.join("shaderpacks"),
        )?;
    }

    Ok(summary)
}

/// Detects the OS default `.minecraft` folder and imports selected content into `instance_id`
/// without overwriting existing files or copying `mods/`.
pub fn import_from_default_minecraft(
    layout: &DataLayout,
    instance_id: &str,
    include_saves: bool,
    include_servers: bool,
    include_packs: bool,
) -> Result<MinecraftImportSummary> {
    let source = default_minecraft_dir().ok_or_else(|| {
        LaunchError::Other("Could not determine default .minecraft directory.".to_string())
    })?;
    import_from_minecraft_dir(
        layout,
        instance_id,
        &source,
        include_saves,
        include_servers,
        include_packs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::LaunchProfileKind;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("deostone_{name}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn import_from_minecraft_dir_skips_mods_and_existing_files() {
        let root = temp_dir("mc_import");
        let layout = DataLayout::resolve(Some(root.join("data"))).unwrap();
        let inst = create_instance(
            &layout,
            "Test Inst",
            "1.8.9",
            ModLoader::Ornithe,
            LaunchProfileKind::Performance,
        )
        .unwrap();
        let inst_dir = inst.instance_dir(&layout);
        fs::write(inst_dir.join("servers.dat"), b"existing-servers").unwrap();

        let src_mc = root.join("dot_minecraft");
        fs::create_dir_all(src_mc.join("saves/WorldA")).unwrap();
        fs::write(src_mc.join("saves/WorldA/level.dat"), b"world-a").unwrap();
        fs::create_dir_all(src_mc.join("saves/WorldB")).unwrap();
        fs::write(src_mc.join("saves/WorldB/level.dat"), b"world-b").unwrap();
        fs::write(src_mc.join("servers.dat"), b"source-servers").unwrap();
        fs::create_dir_all(src_mc.join("resourcepacks")).unwrap();
        fs::write(src_mc.join("resourcepacks/pack1.zip"), b"zip1").unwrap();
        fs::create_dir_all(src_mc.join("shaderpacks")).unwrap();
        fs::write(src_mc.join("shaderpacks/shader1.zip"), b"shader1").unwrap();
        fs::create_dir_all(src_mc.join("mods")).unwrap();
        fs::write(src_mc.join("mods/bad_mod.jar"), b"jar").unwrap();

        let summary = import_from_minecraft_dir(&layout, &inst.id, &src_mc, true, true, true).unwrap();
        assert_eq!(summary.worlds_imported, 2);
        assert!(!summary.servers_imported);
        assert_eq!(summary.resource_packs_imported, 1);
        assert_eq!(summary.shader_packs_imported, 1);
        assert_eq!(summary.format_summary(), "Imported 2 worlds, 2 packs");

        assert_eq!(fs::read(inst_dir.join("servers.dat")).unwrap(), b"existing-servers");
        assert!(inst_dir.join("saves/WorldA/level.dat").is_file());
        assert!(inst_dir.join("resourcepacks/pack1.zip").is_file());
        assert!(inst_dir.join("shaderpacks/shader1.zip").is_file());
        assert!(!inst_dir.join("mods/bad_mod.jar").exists());

        let _ = fs::remove_dir_all(&root);
    }
}

pub fn sanitize_instance_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '.' || lower == '_' {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') || out.ends_with('.') {
        out.pop();
    }
    if out.is_empty() {
        "instance".to_string()
    } else {
        out
    }
}

pub fn normalize_mod_lock_key(mod_filename: &str) -> String {
    let trimmed = mod_filename.trim();
    if trimmed.len() > 9 && trimmed[trimmed.len() - 9..].eq_ignore_ascii_case(".disabled") {
        trimmed[..trimmed.len() - 9].to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn is_mod_locked(locked_mods: &[String], mod_filename: &str) -> bool {
    let target = normalize_mod_lock_key(mod_filename);
    if target.is_empty() {
        return false;
    }
    locked_mods
        .iter()
        .any(|entry| normalize_mod_lock_key(entry).eq_ignore_ascii_case(&target))
}

pub fn set_instance_update_channel_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    channel: UpdateChannel,
) -> Result<UpdateChannel> {
    let mut meta = load_instance(layout, instance_id)?;
    meta.update_channel = channel;
    save_instance_metadata(&layout.instance_dir(instance_id), &meta)?;
    Ok(channel)
}

pub fn set_instance_update_channel(
    instance_id: &str,
    channel: UpdateChannel,
) -> Result<UpdateChannel> {
    let layout = DataLayout::resolve(None)?;
    set_instance_update_channel_in_layout(&layout, instance_id, channel)
}

/// Persists `bundle_deostone_client` for `instance_id` inside `layout`.
/// When toggled OFF, immediately removes any managed `deostone-client*.jar` from
/// `<instance>/mods/` and cleans its `.deostone-mod-manifest.json` entry.
pub fn set_instance_bundle_deostone_client_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    enabled: bool,
) -> Result<bool> {
    let mut meta = load_instance(layout, instance_id)?;
    let flavor = deostone_client_flavor_for(&meta.mc_version, meta.loader);
    let effective = enabled && flavor.is_some();
    meta.bundle_deostone_client = effective;
    let instance_dir = layout.instance_dir(instance_id);
    save_instance_metadata(&instance_dir, &meta)?;
    if !effective {
        if let Some(flavor) = flavor {
            let _ = remove_managed_deostone_client_mod(&instance_dir, flavor)?;
        }
    }
    Ok(effective)
}

/// Persists `bundle_deostone_client` for `instance_id` in the default data layout.
pub fn set_instance_bundle_deostone_client(instance_id: &str, enabled: bool) -> Result<bool> {
    let layout = DataLayout::resolve(None)?;
    set_instance_bundle_deostone_client_in_layout(&layout, instance_id, enabled)
}

/// Persists `remote_pack_url` (and clears `last_synced_pack_version` when the URL changes or is cleared)
/// for `instance_id` inside `layout`.
pub fn set_instance_remote_pack_url_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    remote_pack_url: Option<String>,
) -> Result<InstanceMetadata> {
    let mut meta = load_instance(layout, instance_id)?;
    let normalized = remote_pack_url.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });
    if meta.remote_pack_url != normalized {
        meta.last_synced_pack_version = None;
    }
    meta.remote_pack_url = normalized;
    save_instance_metadata(&layout.instance_dir(instance_id), &meta)?;
    Ok(meta)
}

/// Persists `remote_pack_url` for `instance_id` in the default data layout.
pub fn set_instance_remote_pack_url(
    instance_id: &str,
    remote_pack_url: Option<String>,
) -> Result<InstanceMetadata> {
    let layout = DataLayout::resolve(None)?;
    set_instance_remote_pack_url_in_layout(&layout, instance_id, remote_pack_url)
}

/// Known client-only mod prefixes/slugs excluded when exporting a local server.
pub const CLIENT_ONLY_SERVER_EXPORT_MODS: &[&str] = &[
    "sodium",
    "sodium-extra",
    "reeses-sodium-options",
    "iris",
    "immediatelyfast",
    "entityculling",
    "moreculling",
    "modmenu",
    "deostone-client",
    "deostone-client-modern",
    "argentum",
    "legacy-lwjgl3",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerExportSummary {
    pub copied_mods: usize,
    pub skipped_client_mods: Vec<String>,
}

/// Returns `true` if `filename` matches a known client-only mod that must be excluded from server exports.
pub fn is_client_only_mod_filename(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".jar.disabled")
        .or_else(|| lower.strip_suffix(".jar"))
        .unwrap_or(&lower);
    CLIENT_ONLY_SERVER_EXPORT_MODS.iter().any(|&slug| {
        stem == slug
            || stem.starts_with(&format!("{slug}-"))
            || stem.starts_with(&format!("{slug}_"))
            || (slug == "legacy-lwjgl3" && stem.contains("legacy-lwjgl3"))
    })
}

fn resolve_server_java_bin(layout: &DataLayout, meta: &InstanceMetadata) -> PathBuf {
    let major = crate::runtime::select_required_java_major(None, &meta.mc_version, meta.loader);
    let runtime_dir = layout.runtimes_dir().join(format!("temurin-{major}"));
    if let Some(bin) = crate::runtime::find_runtime_java_bin(&runtime_dir) {
        // On Windows, prefer console `java.exe` over `javaw.exe` for server stdout.
        if cfg!(windows)
            && bin
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("javaw.exe"))
        {
            let console_bin = bin.with_file_name("java.exe");
            if console_bin.is_file() {
                return console_bin;
            }
        }
        return bin;
    }
    PathBuf::from("java")
}

/// Exports a clean client-safe local server folder from `instance_id` into `output_dir`.
///
/// Copies `config/` and `mods/` (excluding known client-only mods and disabled `.jar.disabled` files),
/// and generates ready-to-run `start.bat` and `start.sh` scripts pointing to Deostone's provisioned
/// Temurin Java binary.
pub fn export_local_server(instance_id: &str, output_dir: &Path) -> Result<ServerExportSummary> {
    let layout = DataLayout::resolve(None)?;
    let meta = load_instance(&layout, instance_id)?;
    let instance_dir = meta.instance_dir(&layout);
    let java_bin = resolve_server_java_bin(&layout, &meta);
    export_local_server_in_dir(&instance_dir, &java_bin, output_dir)
}

/// Inner helper for `export_local_server` operating on an explicit `instance_dir` and `java_bin`.
pub fn export_local_server_in_dir(
    instance_dir: &Path,
    java_bin: &Path,
    output_dir: &Path,
) -> Result<ServerExportSummary> {
    if !instance_dir.is_dir() {
        return Err(LaunchError::Other(format!(
            "instance directory not found: {}",
            instance_dir.display()
        )));
    }
    fs::create_dir_all(output_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create server output dir {}", output_dir.display()),
            e,
        )
    })?;

    let src_config = instance_dir.join("config");
    if src_config.is_dir() {
        copy_dir_recursive(&src_config, &output_dir.join("config"), false)?;
    }

    let dst_mods = output_dir.join("mods");
    fs::create_dir_all(&dst_mods).map_err(|e| {
        LaunchError::io(
            format!("failed to create server mods dir {}", dst_mods.display()),
            e,
        )
    })?;

    let mut summary = ServerExportSummary::default();
    let src_mods = instance_dir.join("mods");
    if src_mods.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(&src_mods)
            .map_err(|e| LaunchError::io(format!("failed to read {}", src_mods.display()), e))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            if !fname.to_ascii_lowercase().ends_with(".jar") {
                continue;
            }
            if is_client_only_mod_filename(&fname) {
                summary.skipped_client_mods.push(fname);
                continue;
            }
            let dest = dst_mods.join(&fname);
            fs::copy(&path, &dest).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to copy server mod {} to {}",
                        path.display(),
                        dest.display()
                    ),
                    e,
                )
            })?;
            summary.copied_mods += 1;
        }
    }

    let java_str = java_bin.display().to_string();
    let start_bat = format!(
        "@echo off\r\n\"{java_str}\" -Xms2G -Xmx4G -XX:+UseG1GC -jar server.jar nogui\r\npause\r\n"
    );
    fs::write(output_dir.join("start.bat"), start_bat).map_err(|e| {
        LaunchError::io(
            format!("failed to write {}", output_dir.join("start.bat").display()),
            e,
        )
    })?;

    let start_sh_path = output_dir.join("start.sh");
    let start_sh = format!(
        "#!/usr/bin/env sh\n\"{java_str}\" -Xms2G -Xmx4G -XX:+UseG1GC -jar server.jar nogui\n"
    );
    fs::write(&start_sh_path, start_sh).map_err(|e| {
        LaunchError::io(format!("failed to write {}", start_sh_path.display()), e)
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(&start_sh_path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&start_sh_path, perms);
        }
    }

    Ok(summary)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmpServerExportSummary {
    pub exported_mods: Vec<String>,
    pub stripped_client_mods: Vec<String>,
    pub unknown_mods: Vec<String>,
    pub config_copied: bool,
    pub java_major: u32,
    pub uses_gen_zgc: bool,
    pub mc_version: String,
}

fn build_smp_server_jvm_args(mc_version: &str, java_major: u32) -> (String, bool) {
    let is_26_plus = deostone_probe::parse_mc_26_minor(mc_version).is_some();
    if is_26_plus && java_major >= 25 {
        // JDK 25 ZGC is generational by default (never pass -XX:+ZGenerational on JDK >= 23).
        (
            "-Xms4G -Xmx4G -XX:+UseZGC -XX:-ZUncommit -XX:+UseCompactObjectHeaders -XX:+DisableExplicitGC"
                .to_string(),
            true,
        )
    } else if java_major >= 21 {
        (
            "-Xms2G -Xmx4G -XX:+UseG1GC -XX:+UnlockExperimentalVMOptions -XX:G1NewSizePercent=30 -XX:G1MaxNewSizePercent=40 -XX:G1HeapRegionSize=8M -XX:MaxGCPauseMillis=50 -XX:+DisableExplicitGC"
                .to_string(),
            false,
        )
    } else {
        (
            "-Xms2G -Xmx4G -XX:+UseG1GC -XX:+DisableExplicitGC".to_string(),
            false,
        )
    }
}

/// Exports a ready-to-run SMP server directory from an instance folder (`instance_dir`) into `output_dir`.
///
/// - Classifies every enabled `.jar` in `<instance_dir>/mods/` using `fabric.mod.json` `environment`,
///   cached Modrinth `client_side`/`server_side` metadata, Deostone managed client detection, and
///   known client-only filename fallback for unclassified non-Fabric JARs.
/// - Copies only `Both`, `ServerOnly`, and `Unknown` mods (recording `Unknown` mods in the summary
///   and `README-SERVER.txt` warning list), stripping all `ClientOnly` mods.
/// - Copies `<instance_dir>/config/` into `<output_dir>/config/`.
/// - Generates tuned `start.bat`, `start.sh` (`chmod +x` on Unix), and `README-SERVER.txt`.
pub fn export_smp_server(instance_dir: &Path, output_dir: &Path) -> Result<SmpServerExportSummary> {
    if !instance_dir.is_dir() {
        return Err(LaunchError::Other(format!(
            "instance directory not found: {}",
            instance_dir.display()
        )));
    }
    fs::create_dir_all(output_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create server output dir {}", output_dir.display()),
            e,
        )
    })?;

    let raw_meta_bytes = fs::read(instance_dir.join("instance.json")).ok();
    let meta_opt: Option<InstanceMetadata> = raw_meta_bytes
        .as_deref()
        .and_then(|bytes| serde_json::from_slice(bytes).ok());
    let meta_json_opt: Option<serde_json::Value> = raw_meta_bytes
        .as_deref()
        .and_then(|bytes| serde_json::from_slice(bytes).ok());

    let mc_version = meta_opt
        .as_ref()
        .map(|m| m.mc_version.clone())
        .or_else(|| {
            meta_json_opt
                .as_ref()
                .and_then(|v| v.get("mc_version"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "1.21.11".to_string());
    let loader = meta_opt
        .as_ref()
        .map(|m| m.loader)
        .or_else(|| {
            meta_json_opt
                .as_ref()
                .and_then(|v| v.get("loader"))
                .and_then(|v| serde_json::from_value::<ModLoader>(v.clone()).ok())
        })
        .unwrap_or(ModLoader::Fabric);
    let java_major = crate::runtime::select_required_java_major(None, &mc_version, loader);

    let java_bin = if let (Ok(layout), Some(meta)) = (DataLayout::resolve(None), &meta_opt) {
        resolve_server_java_bin(&layout, meta)
    } else {
        PathBuf::from("java")
    };

    let mut summary = SmpServerExportSummary {
        java_major,
        mc_version: mc_version.clone(),
        ..Default::default()
    };

    let src_config = instance_dir.join("config");
    if src_config.is_dir() {
        copy_dir_recursive(&src_config, &output_dir.join("config"), false)?;
        summary.config_copied = true;
    }

    let dst_mods = output_dir.join("mods");
    fs::create_dir_all(&dst_mods).map_err(|e| {
        LaunchError::io(
            format!("failed to create server mods dir {}", dst_mods.display()),
            e,
        )
    })?;

    let src_mods = instance_dir.join("mods");
    if src_mods.is_dir() {
        let mod_manifest = crate::mod_manager::load_mod_manifest(&src_mods);
        let mut entries: Vec<_> = fs::read_dir(&src_mods)
            .map_err(|e| LaunchError::io(format!("failed to read {}", src_mods.display()), e))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            if !fname.to_ascii_lowercase().ends_with(".jar") {
                continue;
            }

            let manifest_key = crate::mod_manager::mod_manifest_key(&fname);
            let manifest_entry = mod_manifest.entries.get(&manifest_key);
            let mut side =
                crate::mod_manager::classify_mod_jar_side(&path, &fname, manifest_entry);
            if side == crate::mod_manager::ModSide::Unknown && is_client_only_mod_filename(&fname) {
                side = crate::mod_manager::ModSide::ClientOnly;
            }

            match side {
                crate::mod_manager::ModSide::ClientOnly => {
                    summary.stripped_client_mods.push(fname);
                }
                crate::mod_manager::ModSide::Both | crate::mod_manager::ModSide::ServerOnly => {
                    let dest = dst_mods.join(&fname);
                    fs::copy(&path, &dest).map_err(|e| {
                        LaunchError::io(
                            format!(
                                "failed to copy server mod {} to {}",
                                path.display(),
                                dest.display()
                            ),
                            e,
                        )
                    })?;
                    summary.exported_mods.push(fname);
                }
                crate::mod_manager::ModSide::Unknown => {
                    let dest = dst_mods.join(&fname);
                    fs::copy(&path, &dest).map_err(|e| {
                        LaunchError::io(
                            format!(
                                "failed to copy unknown-side mod {} to {}",
                                path.display(),
                                dest.display()
                            ),
                            e,
                        )
                    })?;
                    summary.exported_mods.push(fname.clone());
                    summary.unknown_mods.push(fname);
                }
            }
        }
    }

    let (jvm_args, uses_gen_zgc) = build_smp_server_jvm_args(&mc_version, java_major);
    summary.uses_gen_zgc = uses_gen_zgc;

    let java_str = java_bin.display().to_string();
    let start_bat = format!(
        "@echo off\r\nREM Deostone SMP Server ({mc_version}, Java {java_major})\r\n\"{java_str}\" {jvm_args} -jar server.jar nogui\r\npause\r\n"
    );
    fs::write(output_dir.join("start.bat"), start_bat).map_err(|e| {
        LaunchError::io(
            format!("failed to write {}", output_dir.join("start.bat").display()),
            e,
        )
    })?;

    let start_sh_path = output_dir.join("start.sh");
    let start_sh = format!(
        "#!/usr/bin/env sh\n# Deostone SMP Server ({mc_version}, Java {java_major})\n\"{java_str}\" {jvm_args} -jar server.jar nogui\n"
    );
    fs::write(&start_sh_path, start_sh).map_err(|e| {
        LaunchError::io(format!("failed to write {}", start_sh_path.display()), e)
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(&start_sh_path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&start_sh_path, perms);
        }
    }

    let gc_label = if uses_gen_zgc {
        "Generational ZGC + Compact Object Headers"
    } else {
        "G1GC"
    };
    let mut readme = String::new();
    readme.push_str("Deostone SMP Server Export\n");
    readme.push_str("==========================\n\n");
    readme.push_str(&format!("Minecraft Version: {mc_version}\n"));
    readme.push_str(&format!("Loader: {}\n", loader.as_str()));
    readme.push_str(&format!("Target Java Runtime: Java {java_major} ({gc_label})\n"));
    readme.push_str(&format!("Exported Server Mods: {}\n", summary.exported_mods.len()));
    readme.push_str(&format!(
        "Stripped Client-Only Mods: {}\n",
        summary.stripped_client_mods.len()
    ));
    readme.push_str(&format!(
        "Unknown-Side Mods Included (review below): {}\n\n",
        summary.unknown_mods.len()
    ));
    readme.push_str("Quick Start:\n");
    readme.push_str("1. Download your loader server JAR (Fabric/Ornithe/NeoForge/Forge) and name it `server.jar` in this folder.\n");
    readme.push_str("2. Run `start.bat` (Windows) or `./start.sh` (Linux/macOS).\n");
    readme.push_str("3. Accept the Minecraft EULA in `eula.txt` (`eula=true`) and start the server again.\n\n");

    readme.push_str("Stripped Client-Only Mods:\n");
    if summary.stripped_client_mods.is_empty() {
        readme.push_str("  (none)\n");
    } else {
        for m in &summary.stripped_client_mods {
            readme.push_str(&format!("  - {m}\n"));
        }
    }

    readme.push_str("\nUnknown-Side Mods (double-check if server fails to boot with client-class errors):\n");
    if summary.unknown_mods.is_empty() {
        readme.push_str("  (none)\n");
    } else {
        for m in &summary.unknown_mods {
            readme.push_str(&format!("  - {m}\n"));
        }
    }

    let readme_path = output_dir.join("README-SERVER.txt");
    fs::write(&readme_path, readme)
        .map_err(|e| LaunchError::io(format!("failed to write {}", readme_path.display()), e))?;

    Ok(summary)
}

/// Convenience wrapper for [`export_smp_server`] resolving `instance_id` via the default `DataLayout`.
pub fn export_smp_server_for_instance(
    instance_id: &str,
    output_dir: &Path,
) -> Result<SmpServerExportSummary> {
    let layout = DataLayout::resolve(None)?;
    let meta = load_instance(&layout, instance_id)?;
    let instance_dir = meta.instance_dir(&layout);
    export_smp_server(&instance_dir, output_dir)
}

pub(crate) fn current_utc_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil_from_days (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}
