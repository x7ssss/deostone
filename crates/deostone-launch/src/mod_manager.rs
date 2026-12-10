use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};

use crate::backups::create_backup;
use crate::downloader::{DataLayout, sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::instances::{
    UpdateChannel, is_mod_locked, load_instance, normalize_mod_lock_key, save_instance_metadata,
};
use deostone_probe::parse_mc_26_minor;
use crate::mods::{
    ModrinthFile, ModrinthVersion, build_modrinth_project_versions_url,
    select_latest_modrinth_version_with_channel, select_primary_modrinth_file, sha256_hex,
    sha512_hex,
};
use crate::options::merge_options_file;

pub const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";
pub const MODRINTH_USER_AGENT: &str = "deostone-launcher/1.0 (https://github.com/deostone)";
pub const MODRINTH_SEARCH_FACETS: &str =
    r#"[["versions:1.8.9"],["categories:ornithe"],["project_type:mod"]]"#;

const MANAGED_MANIFEST_FILE: &str = ".deostone-managed.json";
pub const MOD_MANIFEST_FILE: &str = ".deostone-mod-manifest.json";

/// Ownership classification for an installed mod JAR in `.deostone-mod-manifest.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModOrigin {
    /// Managed by a linked remote SMP pack manifest (`deostone-pack.json`).
    Pack,
    /// Manually added by the user (Modrinth, CurseForge, or Local `.jar`).
    #[default]
    Personal,
    /// Built-in Deostone managed client mod (`deostone-client*.jar`).
    Managed,
}

impl ModOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pack => "pack",
            Self::Personal => "personal",
            Self::Managed => "managed",
        }
    }
}

/// Side/environment classification for an installed mod JAR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSide {
    ClientOnly,
    ServerOnly,
    Both,
    #[default]
    Unknown,
}

impl ModSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClientOnly => "client",
            Self::ServerOnly => "server",
            Self::Both => "both",
            Self::Unknown => "unknown",
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::ClientOnly => "Client",
            Self::ServerOnly => "Server",
            Self::Both => "Both",
            Self::Unknown => "",
        }
    }
}

/// Classifies a mod's `environment` field from a `fabric.mod.json` string.
///
/// - `"client"` -> `ClientOnly`
/// - `"server"` -> `ServerOnly`
/// - `"*"` or omitted/null -> `Both`
pub fn classify_fabric_mod_json_environment(raw: &str) -> Option<ModSide> {
    let val = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let obj = val.as_object()?;
    match obj.get("environment") {
        None | Some(serde_json::Value::Null) => Some(ModSide::Both),
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("client") {
                Some(ModSide::ClientOnly)
            } else if trimmed.eq_ignore_ascii_case("server") {
                Some(ModSide::ServerOnly)
            } else if trimmed == "*" || trimmed.is_empty() || trimmed.eq_ignore_ascii_case("both") {
                Some(ModSide::Both)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Fast local `.jar` inspection of `fabric.mod.json` to determine [`ModSide`].
pub fn classify_mod_jar_fabric_environment(jar_path: &Path) -> Option<ModSide> {
    use std::io::Read;

    let file = fs::File::open(jar_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let fmj = archive.by_name("fabric.mod.json").ok()?;
    let mut raw = String::new();
    fmj.take(512 * 1024).read_to_string(&mut raw).ok()?;
    classify_fabric_mod_json_environment(&raw)
}

/// Classifies a mod's side from cached Modrinth `client_side` / `server_side` metadata.
pub fn classify_modrinth_sides(
    client_side: Option<&str>,
    server_side: Option<&str>,
) -> Option<ModSide> {
    let norm = |opt: Option<&str>| opt.map(|s| s.trim().to_ascii_lowercase());
    let client = norm(client_side);
    let server = norm(server_side);
    let client_supported = matches!(client.as_deref(), Some("required" | "optional"));
    let server_supported = matches!(server.as_deref(), Some("required" | "optional"));
    let client_unsupported = client.as_deref() == Some("unsupported");
    let server_unsupported = server.as_deref() == Some("unsupported");

    if client_supported && server_unsupported {
        Some(ModSide::ClientOnly)
    } else if server_supported && client_unsupported {
        Some(ModSide::ServerOnly)
    } else if client_supported && server_supported {
        Some(ModSide::Both)
    } else {
        None
    }
}

/// Classifies an installed mod JAR as `ClientOnly`, `ServerOnly`, `Both`, or `Unknown`.
///
/// Priority:
/// 1. Built-in Deostone managed client mods (`deostone-client*.jar`) -> `ClientOnly`.
/// 2. Primary source: fast local `.jar` inspection of `fabric.mod.json` `environment`.
/// 3. Secondary fallback: cached Modrinth manifest metadata (`client_side` / `server_side`).
/// 4. Otherwise `Unknown`.
pub fn classify_mod_jar_side(
    jar_path: &Path,
    filename: &str,
    manifest_entry: Option<&ModManifestEntry>,
) -> ModSide {
    if is_managed_deostone_client_filename(filename) {
        return ModSide::ClientOnly;
    }
    if let Some(side) = classify_mod_jar_fabric_environment(jar_path) {
        return side;
    }
    if let Some(entry) = manifest_entry {
        if let Some(side) =
            classify_modrinth_sides(entry.client_side.as_deref(), entry.server_side.as_deref())
        {
            return side;
        }
    }
    ModSide::Unknown
}

/// Returns `true` if `filename` is a bundled Deostone Client JAR (`deostone-client*.jar`).
pub fn is_managed_deostone_client_filename(filename: &str) -> bool {
    let base = strip_disabled_suffix(filename).to_ascii_lowercase();
    base.starts_with("deostone-client-")
        || base.starts_with("deostone-client_")
        || base == "deostone-client.jar"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModManifestEntry {
    pub filename: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub version_id: String,
    pub version_number: String,
    pub version_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha512: Option<String>,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    /// Origin provider: `"modrinth"`, `"curseforge"`, `"pack"`, or `"local"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_mod_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_file_id: Option<u64>,
    /// Ownership tag: `"pack"`, `"personal"`, or `"managed"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<ModOrigin>,
    /// Direct download URL recorded at install time (used when exporting `deostone-pack.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    /// Cached Modrinth `client_side` metadata (`"required"`, `"optional"`, `"unsupported"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_side: Option<String>,
    /// Cached Modrinth `server_side` metadata (`"required"`, `"optional"`, `"unsupported"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_side: Option<String>,
}

impl ModManifestEntry {
    pub fn source_label(&self) -> &str {
        self.source.as_deref().unwrap_or("modrinth")
    }

    pub fn effective_origin(&self) -> ModOrigin {
        if let Some(origin) = self.origin {
            return origin;
        }
        if self.version_id == "bundled-local"
            || self.project_id.eq_ignore_ascii_case("deostone-client")
            || self.project_id.eq_ignore_ascii_case("deostone-client-modern")
            || is_managed_deostone_client_filename(&self.filename)
        {
            return ModOrigin::Managed;
        }
        if self.source.as_deref() == Some("pack") {
            return ModOrigin::Pack;
        }
        ModOrigin::Personal
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModManifest {
    #[serde(default)]
    pub entries: BTreeMap<String, ModManifestEntry>,
}

pub fn mod_manifest_key(filename: &str) -> String {
    strip_disabled_suffix(filename).to_ascii_lowercase()
}

pub fn load_mod_manifest(mods_dir: &Path) -> ModManifest {
    let path = mods_dir.join(MOD_MANIFEST_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return ModManifest::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_mod_manifest(mods_dir: &Path, manifest: &ModManifest) -> Result<()> {
    let path = mods_dir.join(MOD_MANIFEST_FILE);
    let json = serde_json::to_vec_pretty(manifest)
        .map_err(|e| LaunchError::json("failed to serialize mod manifest", e))?;
    fs::write(&path, json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", path.display()), e))?;
    Ok(())
}

/// Sets the ownership [`ModOrigin`] (`Pack` vs `Personal`) for `filename` inside `mods_dir`.
/// Refuses to change ownership of Deostone's built-in `Managed` client mod.
/// If the JAR is not yet in `.deostone-mod-manifest.json`, hashes it on disk and creates an entry.
pub fn set_mod_origin(mods_dir: &Path, filename: &str, origin: ModOrigin) -> Result<ModOrigin> {
    if is_managed_deostone_client_filename(filename) {
        return Ok(ModOrigin::Managed);
    }
    let key = mod_manifest_key(filename);
    let mut manifest = load_mod_manifest(mods_dir);
    if let Some(entry) = manifest.entries.get_mut(&key) {
        if entry.effective_origin() == ModOrigin::Managed {
            return Ok(ModOrigin::Managed);
        }
        entry.origin = Some(origin);
    } else {
        let canonical = strip_disabled_suffix(filename);
        let candidate = mods_dir.join(filename);
        let alt_path = if candidate.is_file() {
            candidate
        } else {
            mods_dir.join(canonical)
        };
        let bytes = fs::read(&alt_path).map_err(|e| {
            LaunchError::io(format!("failed to read mod file {}", alt_path.display()), e)
        })?;
        manifest.entries.insert(
            key,
            ModManifestEntry {
                filename: canonical.to_string(),
                project_id: String::new(),
                slug: None,
                version_id: "local".to_string(),
                version_number: "local".to_string(),
                version_type: "release".to_string(),
                sha512: Some(sha512_hex(&bytes)),
                sha256: sha256_hex(&bytes),
                sha1: Some(sha1_hex(&bytes)),
                source: Some("local".to_string()),
                curseforge_mod_id: None,
                curseforge_file_id: None,
                origin: Some(origin),
                download_url: None,
                client_side: None,
                server_side: None,
            },
        );
    }
    save_mod_manifest(mods_dir, &manifest)?;
    Ok(origin)
}

/// Toggles a non-managed mod's ownership between [`ModOrigin::Pack`] and [`ModOrigin::Personal`].
pub fn toggle_mod_origin(mods_dir: &Path, filename: &str) -> Result<ModOrigin> {
    if is_managed_deostone_client_filename(filename) {
        return Ok(ModOrigin::Managed);
    }
    let key = mod_manifest_key(filename);
    let manifest = load_mod_manifest(mods_dir);
    let current = manifest
        .entries
        .get(&key)
        .map(ModManifestEntry::effective_origin)
        .unwrap_or(ModOrigin::Personal);
    let next = match current {
        ModOrigin::Managed => return Ok(ModOrigin::Managed),
        ModOrigin::Pack => ModOrigin::Personal,
        ModOrigin::Personal => ModOrigin::Pack,
    };
    set_mod_origin(mods_dir, filename, next)
}

/// Checks `dependencies` for any `dependency_type == "incompatible"` project ID that is
/// already installed in `manifest`. Returns `Some((conflicting_project_id, installed_filename))`.
pub fn find_incompatible_installed_mod(
    dependencies: &[ModrinthDependency],
    manifest: &ModManifest,
) -> Option<(String, String)> {
    for dep in dependencies {
        if !dep.dependency_type.eq_ignore_ascii_case("incompatible") {
            continue;
        }
        let Some(ref dep_pid) = dep.project_id else {
            continue;
        };
        if dep_pid.trim().is_empty() {
            continue;
        }
        if let Some(entry) = manifest.entries.values().find(|e| {
            e.project_id.eq_ignore_ascii_case(dep_pid)
                || e.slug
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(dep_pid))
        }) {
            return Some((dep_pid.clone(), entry.filename.clone()));
        }
    }
    None
}

/// Async version of [`find_incompatible_installed_mod`] that also resolves `version_id -> project_id`
/// via Modrinth when an incompatible dependency omits `project_id`.
pub(crate) async fn check_incompatible_dependencies_async(
    client: &Client,
    dependencies: &[ModrinthDependency],
    manifest: &ModManifest,
) -> Result<Option<(String, String)>> {
    if let Some(hit) = find_incompatible_installed_mod(dependencies, manifest) {
        return Ok(Some(hit));
    }
    for dep in dependencies {
        if !dep.dependency_type.eq_ignore_ascii_case("incompatible") {
            continue;
        }
        if dep.project_id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        if let Some(ref vid) = dep.version_id {
            if !vid.trim().is_empty() {
                if let Some(dep_pid) = fetch_version_project_id(client, vid).await.ok().flatten() {
                    if let Some(entry) = manifest.entries.values().find(|e| {
                        e.project_id.eq_ignore_ascii_case(&dep_pid)
                            || e.slug
                                .as_deref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(&dep_pid))
                    }) {
                        return Ok(Some((dep_pid, entry.filename.clone())));
                    }
                }
            }
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentKind {
    Mod,
    ResourcePack,
    ShaderPack,
}

impl ContentKind {
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::ResourcePack => "resourcepacks",
            Self::ShaderPack => "shaderpacks",
        }
    }

    pub fn dir_in_instance(self, instance_dir: &Path) -> PathBuf {
        instance_dir.join(self.folder_name())
    }

    pub fn modrinth_project_type(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::ResourcePack => "resourcepack",
            Self::ShaderPack => "shader",
        }
    }

    pub fn label_plural(self) -> &'static str {
        match self {
            Self::Mod => "mod(s)",
            Self::ResourcePack => "resource pack(s)",
            Self::ShaderPack => "shader pack(s)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMod {
    pub path: PathBuf,
    pub filename: String,
    pub size_bytes: u64,
    pub sha1: String,
    pub enabled: bool,
    pub is_core: bool,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub version_type: Option<String>,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
    pub origin: ModOrigin,
    pub side: ModSide,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ModrinthDependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthDetailedVersion {
    #[serde(flatten)]
    pub base: ModrinthVersion,
    #[serde(default)]
    pub dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Clone)]
pub struct ModUpdateInfo {
    pub installed_sha1: String,
    pub installed_path: PathBuf,
    pub new_version: ModrinthVersion,
    pub new_file: ModrinthFile,
    pub source: String,
    pub curseforge_mod_id: Option<u64>,
    pub curseforge_file: Option<crate::curseforge::CurseForgeFile>,
    pub curseforge_slug: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthSearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthSearchResponse {
    pub hits: Vec<ModrinthSearchHit>,
}

#[derive(Debug, Clone, Default)]
pub struct InstallModOutcome {
    pub installed_files: Vec<String>,
    pub skipped_existing: usize,
    pub resolved_version_type: Option<String>,
    pub resolved_versions: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct ShaderInstallOutcome {
    pub shader_outcome: InstallModOutcome,
    pub iris_auto_installed: Vec<String>,
    pub pinned_opengl_for_26_3: bool,
}

pub(crate) fn build_modrinth_client() -> Result<Client> {
    Client::builder()
        .user_agent(MODRINTH_USER_AGENT)
        .build()
        .map_err(|e| LaunchError::http("failed to build Modrinth HTTP client", e))
}

/// Returns `true` when `filename` belongs to a core/managed performance mod
/// (`deostone-client`, `legacy-lwjgl3`, `osl`, `argentum`, `sarcio`).
pub fn is_core_mod_filename(filename: &str, managed_map: Option<&BTreeMap<String, String>>) -> bool {
    let base_jar = strip_disabled_suffix(filename);
    let lower = base_jar.to_ascii_lowercase();

    if let Some(map) = managed_map {
        for slug in [
            "deostone-client",
            "legacy-lwjgl3",
            "moehreag-legacy-lwjgl3",
            "osl",
            "argentum",
            "sarcio",
        ] {
            if map.get(slug).is_some_and(|recorded| recorded.eq_ignore_ascii_case(base_jar)) {
                return true;
            }
        }
    }

    const CORE_PREFIXES: &[&str] = &[
        "deostone-client",
        "legacy-lwjgl3",
        "moehreag-legacy-lwjgl3",
        "osl",
        "ornithe-standard-libraries",
        "argentum",
        "sarcio",
    ];
    CORE_PREFIXES.iter().any(|prefix| {
        lower.starts_with(&format!("{prefix}-"))
            || lower.starts_with(&format!("{prefix}_"))
            || lower == format!("{prefix}.jar")
    })
}

fn strip_disabled_suffix(filename: &str) -> &str {
    if filename.len() > ".disabled".len()
        && filename[filename.len() - ".disabled".len()..].eq_ignore_ascii_case(".disabled")
    {
        &filename[..filename.len() - ".disabled".len()]
    } else {
        filename
    }
}

fn classify_mod_jar_state(filename: &str) -> Option<bool> {
    classify_content_file_state(filename, ContentKind::Mod)
}

pub(crate) fn classify_content_file_state(filename: &str, kind: ContentKind) -> Option<bool> {
    let lower = filename.to_ascii_lowercase();
    match kind {
        ContentKind::Mod => {
            if lower.ends_with(".jar") {
                Some(true)
            } else if lower.ends_with(".jar.disabled") {
                Some(false)
            } else {
                None
            }
        }
        ContentKind::ResourcePack | ContentKind::ShaderPack => {
            if lower.ends_with(".zip") {
                Some(true)
            } else if lower.ends_with(".zip.disabled") {
                Some(false)
            } else {
                None
            }
        }
    }
}

fn load_managed_manifest(mods_dir: &Path) -> BTreeMap<String, String> {
    let path = mods_dir.join(MANAGED_MANIFEST_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return BTreeMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Scans `<instance>/mods/` for `.jar` (enabled) and `.jar.disabled` (disabled) files,
/// computing each file's SHA-1 hash, size, enabled status, and core/managed mod flag.
pub fn scan_installed_mods(mods_dir: &Path) -> Result<Vec<InstalledMod>> {
    scan_installed_content(mods_dir, ContentKind::Mod)
}

/// Scans an instance content directory (`mods/`, `resourcepacks/`, or `shaderpacks/`)
/// for enabled (`.jar`/`.zip`) and disabled (`.jar.disabled`/`.zip.disabled`) files.
pub fn scan_installed_content(dir: &Path, kind: ContentKind) -> Result<Vec<InstalledMod>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let managed = if kind == ContentKind::Mod {
        load_managed_manifest(dir)
    } else {
        BTreeMap::new()
    };
    let mod_manifest = if kind == ContentKind::Mod {
        load_mod_manifest(dir)
    } else {
        ModManifest::default()
    };
    let entries = fs::read_dir(dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", dir.display()), e))?;

    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let Some(enabled) = classify_content_file_state(&filename, kind) else {
            continue;
        };

        let bytes = fs::read(&path)
            .map_err(|e| LaunchError::io(format!("failed to read file {}", path.display()), e))?;
        let size_bytes = bytes.len() as u64;
        let sha1 = sha1_hex(&bytes);
        let is_core = kind == ContentKind::Mod && is_core_mod_filename(&filename, Some(&managed));
        let manifest_entry = if kind == ContentKind::Mod {
            let key = mod_manifest_key(&filename);
            mod_manifest.entries.get(&key).or_else(|| {
                mod_manifest
                    .entries
                    .values()
                    .find(|e| e.sha1.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&sha1)))
            })
        } else {
            None
        };

        let origin = if kind == ContentKind::Mod {
            if is_managed_deostone_client_filename(&filename) {
                ModOrigin::Managed
            } else if let Some(entry) = manifest_entry {
                entry.effective_origin()
            } else {
                ModOrigin::Personal
            }
        } else {
            ModOrigin::Personal
        };

        let side = if kind == ContentKind::Mod {
            classify_mod_jar_side(&path, &filename, manifest_entry)
        } else {
            ModSide::Unknown
        };

        items.push(InstalledMod {
            path,
            filename,
            size_bytes,
            sha1,
            enabled,
            is_core,
            project_id: manifest_entry.map(|e| e.project_id.clone()),
            version_id: manifest_entry.map(|e| e.version_id.clone()),
            version_number: manifest_entry.map(|e| e.version_number.clone()),
            version_type: manifest_entry.map(|e| e.version_type.clone()),
            sha256: manifest_entry.map(|e| e.sha256.clone()),
            sha512: manifest_entry.and_then(|e| e.sha512.clone()),
            origin,
            side,
        });
    }

    items.sort_by(|a, b| {
        b.is_core
            .cmp(&a.is_core)
            .then_with(|| a.filename.to_ascii_lowercase().cmp(&b.filename.to_ascii_lowercase()))
    });
    Ok(items)
}

/// Toggles a mod between enabled (`.jar`) and disabled (`.jar.disabled`), returning the new path.
pub fn toggle_mod(path: &Path) -> Result<PathBuf> {
    toggle_content_file(path, ContentKind::Mod)
}

/// Toggles a mod (`.jar`), resource pack (`.zip`), or shader pack (`.zip`) between enabled and `.disabled`.
pub fn toggle_content_file(path: &Path, kind: ContentKind) -> Result<PathBuf> {
    if !path.exists() {
        return Err(LaunchError::Other(format!(
            "content file does not exist: {}",
            path.display()
        )));
    }
    let Some(parent) = path.parent() else {
        return Err(LaunchError::Other(format!(
            "content path has no parent directory: {}",
            path.display()
        )));
    };
    let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
        return Err(LaunchError::Other(format!(
            "invalid content filename: {}",
            path.display()
        )));
    };

    let target_name = match classify_content_file_state(filename, kind) {
        Some(true) => format!("{filename}.disabled"),
        Some(false) => strip_disabled_suffix(filename).to_string(),
        None => {
            return Err(LaunchError::Other(format!(
                "unsupported file extension for {:?}: {filename}",
                kind
            )));
        }
    };

    let dest = parent.join(target_name);
    if dest.exists() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(path, &dest).map_err(|e| {
        LaunchError::io(
            format!("failed to rename {} -> {}", path.display(), dest.display()),
            e,
        )
    })?;
    Ok(dest)
}

/// Deletes an installed `.jar` or `.jar.disabled` mod file cleanly from disk.
pub fn delete_mod(path: &Path) -> Result<()> {
    delete_content_file(path, ContentKind::Mod)
}

/// Deletes an installed mod (`.jar`/`.jar.disabled`) or pack (`.zip`/`.zip.disabled`) from disk.
pub fn delete_content_file(path: &Path, kind: ContentKind) -> Result<()> {
    let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
        return Err(LaunchError::Other(format!(
            "invalid content path: {}",
            path.display()
        )));
    };
    if classify_content_file_state(filename, kind).is_none() {
        return Err(LaunchError::Other(format!(
            "refusing to delete unsupported file for {:?}: {}",
            kind,
            path.display()
        )));
    }
    if path.exists() {
        fs::remove_file(path)
            .map_err(|e| LaunchError::io(format!("failed to delete {}", path.display()), e))?;
    }
    if kind == ContentKind::Mod {
        if let Some(parent) = path.parent() {
            let mut manifest = load_mod_manifest(parent);
            let key = mod_manifest_key(filename);
            if manifest.entries.remove(&key).is_some() {
                let _ = save_mod_manifest(parent, &manifest);
            }
        }
    }
    Ok(())
}

/// Builds the Modrinth `facets` JSON string for `(mc_version, loader)`.
pub fn build_modrinth_search_facets(mc_version: &str, loader: &str) -> String {
    build_modrinth_content_search_facets(ContentKind::Mod, mc_version, Some(loader))
}

/// Builds the Modrinth `facets` JSON string for a given [`ContentKind`].
pub fn build_modrinth_content_search_facets(
    kind: ContentKind,
    mc_version: &str,
    loader: Option<&str>,
) -> String {
    let project_type = kind.modrinth_project_type();
    match kind {
        ContentKind::Mod => {
            if let Some(loader_str) = loader.filter(|s| !s.trim().is_empty()) {
                format!(
                    r#"[["versions:{mc_version}"],["categories:{loader_str}"],["project_type:{project_type}"]]"#
                )
            } else {
                format!(r#"[["versions:{mc_version}"],["project_type:{project_type}"]]"#)
            }
        }
        ContentKind::ResourcePack | ContentKind::ShaderPack => {
            format!(r#"[["versions:{mc_version}"],["project_type:{project_type}"]]"#)
        }
    }
}

/// Builds the Modrinth v2 filtered search URL for `(mc_version, loader)`.
pub fn build_modrinth_search_url(
    query: &str,
    mc_version: &str,
    loader: &str,
    limit: usize,
) -> Result<Url> {
    build_modrinth_content_search_url(ContentKind::Mod, query, mc_version, Some(loader), limit)
}

/// Builds the Modrinth v2 filtered search URL for a given [`ContentKind`].
pub fn build_modrinth_content_search_url(
    kind: ContentKind,
    query: &str,
    mc_version: &str,
    loader: Option<&str>,
    limit: usize,
) -> Result<Url> {
    let limit_str = limit.to_string();
    let trimmed = query.trim();
    let index = if trimmed.is_empty() {
        "downloads"
    } else {
        "relevance"
    };
    let facets = build_modrinth_content_search_facets(kind, mc_version, loader);

    Url::parse_with_params(
        &format!("{MODRINTH_API_BASE}/search"),
        &[
            ("query", trimmed),
            ("facets", facets.as_str()),
            ("index", index),
            ("limit", limit_str.as_str()),
        ],
    )
    .map_err(|e| LaunchError::Other(format!("failed to build Modrinth search URL: {e}")))
}

/// Searches Modrinth v2 strictly filtered by `(mc_version, loader, project_type:mod)`.
pub async fn search_mods(
    query: &str,
    mc_version: &str,
    loader: &str,
) -> Result<Vec<ModrinthSearchHit>> {
    search_modrinth_content(ContentKind::Mod, query, mc_version, Some(loader)).await
}

/// Searches Modrinth v2 filtered by [`ContentKind`] and `mc_version` (plus `loader` for mods).
pub async fn search_modrinth_content(
    kind: ContentKind,
    query: &str,
    mc_version: &str,
    loader: Option<&str>,
) -> Result<Vec<ModrinthSearchHit>> {
    let url = build_modrinth_content_search_url(kind, query, mc_version, loader, 25)?;
    let client = build_modrinth_client()?;
    let resp = client
        .get(url.clone())
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("Modrinth search failed for {url}"), e))?;
    let parsed: ModrinthSearchResponse = resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to decode Modrinth search response", e))?;
    Ok(parsed.hits)
}

/// Parses Modrinth's `POST /v2/version_files/update` response JSON and matches outdated
/// installed mods against their SHA-1 hashes. Entries whose latest primary file hash matches
/// the already-installed file hash are treated as up-to-date and excluded.
pub fn parse_batch_update_response(
    installed: &[InstalledMod],
    response_bytes: &[u8],
    mc_version: &str,
    loader: &str,
) -> Result<BTreeMap<String, ModUpdateInfo>> {
    parse_batch_update_response_with_policy(
        installed,
        response_bytes,
        mc_version,
        loader,
        UpdateChannel::Release,
        &[],
    )
}

/// Parses Modrinth's `POST /v2/version_files/update` response JSON, enforcing
/// `update_channel` (`Release` / `Beta` / `Alpha`) and skipping any mod in `locked_mods`.
pub fn parse_batch_update_response_with_policy(
    installed: &[InstalledMod],
    response_bytes: &[u8],
    mc_version: &str,
    loader: &str,
    update_channel: UpdateChannel,
    locked_mods: &[String],
) -> Result<BTreeMap<String, ModUpdateInfo>> {
    let map: BTreeMap<String, ModrinthVersion> = serde_json::from_slice(response_bytes)
        .map_err(|e| LaunchError::json("failed to parse Modrinth batch update response", e))?;

    let mut installed_by_hash: BTreeMap<String, &InstalledMod> = BTreeMap::new();
    for item in installed {
        if is_mod_locked(locked_mods, &item.filename) {
            continue;
        }
        installed_by_hash.insert(item.sha1.to_ascii_lowercase(), item);
    }

    let mut updates = BTreeMap::new();
    for (hash_key, version) in map {
        let lower_hash = hash_key.to_ascii_lowercase();
        let Some(installed_mod) = installed_by_hash.get(&lower_hash) else {
            continue;
        };
        if !update_channel.allows_version_type(&version.version_type) {
            continue;
        }
        if !version.game_versions.iter().any(|v| v == mc_version)
            || !version
                .loaders
                .iter()
                .any(|l| l.eq_ignore_ascii_case(loader))
        {
            continue;
        }
        let Some(file) = select_primary_modrinth_file(&version.files) else {
            continue;
        };
        let new_file = file.clone();
        let already_latest = new_file
            .hashes
            .get("sha1")
            .is_some_and(|h| h.eq_ignore_ascii_case(&installed_mod.sha1));
        if already_latest {
            continue;
        }

        updates.insert(
            lower_hash.clone(),
            ModUpdateInfo {
                installed_sha1: lower_hash,
                installed_path: installed_mod.path.clone(),
                new_version: version,
                new_file,
                source: "modrinth".to_string(),
                curseforge_mod_id: None,
                curseforge_file: None,
                curseforge_slug: None,
            },
        );
    }

    Ok(updates)
}

/// Checks all installed mods for updates via a single `POST /v2/version_files/update` request.
pub async fn check_mod_updates(
    installed: &[InstalledMod],
    mc_version: &str,
    loader: &str,
) -> Result<BTreeMap<String, ModUpdateInfo>> {
    check_mod_updates_with_policy(
        installed,
        mc_version,
        loader,
        UpdateChannel::Release,
        &[],
    )
    .await
}

/// Checks unlocked installed mods for updates filtered by `update_channel`.
pub async fn check_mod_updates_with_policy(
    installed: &[InstalledMod],
    mc_version: &str,
    loader: &str,
    update_channel: UpdateChannel,
    locked_mods: &[String],
) -> Result<BTreeMap<String, ModUpdateInfo>> {
    let unlocked: Vec<&InstalledMod> = installed
        .iter()
        .filter(|m| !is_mod_locked(locked_mods, &m.filename))
        .collect();
    if unlocked.is_empty() {
        return Ok(BTreeMap::new());
    }

    let url = format!("{MODRINTH_API_BASE}/version_files/update");
    #[derive(Serialize)]
    struct DynamicBatchUpdateRequest<'a> {
        hashes: Vec<&'a str>,
        algorithm: &'static str,
        loaders: [&'a str; 1],
        game_versions: [&'a str; 1],
    }
    let body = DynamicBatchUpdateRequest {
        hashes: unlocked.iter().map(|m| m.sha1.as_str()).collect(),
        algorithm: "sha1",
        loaders: [loader],
        game_versions: [mc_version],
    };

    let client = build_modrinth_client()?;
    let resp = client
        .post(&url)
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .json(&body)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("POST {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("Modrinth update check failed for {url}"), e))?;

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http("failed to read Modrinth update response", e))?;

    let mut updates = parse_batch_update_response_with_policy(
        installed,
        &bytes,
        mc_version,
        loader,
        update_channel,
        locked_mods,
    )?;

    // For manifest-tracked unlocked mods that did not get a channel-compatible update from the
    // batch hash endpoint (e.g. when the latest version on Modrinth is beta/alpha while Release
    // channel is selected, or the mod was installed from a non-indexed build), check their
    // Modrinth project versions directly with channel preference.
    for item in &unlocked {
        let lower_sha1 = item.sha1.to_ascii_lowercase();
        if updates.contains_key(&lower_sha1) {
            continue;
        }
        let Some(ref project_id) = item.project_id else {
            continue;
        };
        if project_id.trim().is_empty() {
            continue;
        }
        let proj_url = build_modrinth_project_versions_url(project_id, mc_version, &[loader]);
        let Ok(resp) = client
            .get(&proj_url)
            .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
            .send()
            .await
        else {
            continue;
        };
        let Ok(resp) = resp.error_for_status() else {
            continue;
        };
        let Ok(versions) = resp.json::<Vec<ModrinthVersion>>().await else {
            continue;
        };
        let allowed_versions: Vec<ModrinthVersion> = versions
            .into_iter()
            .filter(|v| update_channel.allows_version_type(&v.version_type))
            .collect();
        let Some((chosen, file)) = select_latest_modrinth_version_with_channel(
            &allowed_versions,
            mc_version,
            loader,
            update_channel,
        ) else {
            continue;
        };
        let same_version = item
            .version_id
            .as_deref()
            .is_some_and(|vid| vid == chosen.id)
            || file
                .hashes
                .get("sha1")
                .is_some_and(|h| h.eq_ignore_ascii_case(&item.sha1));
        if same_version {
            continue;
        }
        updates.insert(
            lower_sha1.clone(),
            ModUpdateInfo {
                installed_sha1: lower_sha1,
                installed_path: item.path.clone(),
                new_version: chosen.clone(),
                new_file: file.clone(),
                source: "modrinth".to_string(),
                curseforge_mod_id: None,
                curseforge_file: None,
                curseforge_slug: None,
            },
        );
    }

    Ok(updates)
}

/// Unified update check across both Modrinth and CurseForge (when `cf_api_key` is provided),
/// matching the instance's exact `(mc_version, loader, update_channel)` and skipping `locked_mods`.
pub async fn check_unified_mod_updates(
    installed: &[InstalledMod],
    mods_dir: &Path,
    mc_version: &str,
    loader: crate::instances::ModLoader,
    update_channel: UpdateChannel,
    locked_mods: &[String],
    cf_api_key: Option<&str>,
) -> Result<BTreeMap<String, ModUpdateInfo>> {
    let effective_locked = if let Some(instance_dir) = mods_dir.parent() {
        crate::mods_lock::effective_pinned_mod_keys(instance_dir, locked_mods)
    } else {
        locked_mods.to_vec()
    };
    let mut updates = if let Some(mr_loader) = loader.modrinth_loader() {
        check_mod_updates_with_policy(
            installed,
            mc_version,
            mr_loader,
            update_channel,
            &effective_locked,
        )
        .await?
    } else {
        BTreeMap::new()
    };

    if let Some(api_key) = cf_api_key.map(str::trim).filter(|k| !k.is_empty()) {
        if let Ok(cf_updates) = crate::curseforge::check_curseforge_mod_updates(
            api_key,
            installed,
            mods_dir,
            mc_version,
            loader,
            update_channel,
            &effective_locked,
        )
        .await
        {
            let installed_by_sha1: BTreeMap<String, &InstalledMod> = installed
                .iter()
                .map(|m| (m.sha1.to_ascii_lowercase(), m))
                .collect();
            for (sha1_key, (cf_file, mod_id, slug)) in cf_updates {
                let Some(inst) = installed_by_sha1.get(&sha1_key) else {
                    continue;
                };
                let mut hashes = BTreeMap::new();
                if let Some(h) = cf_file.sha1() {
                    hashes.insert("sha1".to_string(), h.to_string());
                }
                let synthetic_file = ModrinthFile {
                    url: cf_file.download_url.clone().unwrap_or_default(),
                    filename: cf_file.file_name.clone(),
                    primary: true,
                    hashes,
                };
                let synthetic_version = ModrinthVersion {
                    id: cf_file.id.to_string(),
                    project_id: format!("cf:{mod_id}"),
                    version_number: if cf_file.display_name.trim().is_empty() {
                        cf_file.file_name.clone()
                    } else {
                        cf_file.display_name.clone()
                    },
                    version_type: cf_file.release_type_str().to_string(),
                    game_versions: cf_file.game_versions.clone(),
                    loaders: vec![loader.as_str().to_ascii_lowercase()],
                    files: vec![synthetic_file.clone()],
                };
                updates.insert(
                    sha1_key.clone(),
                    ModUpdateInfo {
                        installed_sha1: sha1_key,
                        installed_path: inst.path.clone(),
                        new_version: synthetic_version,
                        new_file: synthetic_file,
                        source: "curseforge".to_string(),
                        curseforge_mod_id: Some(mod_id),
                        curseforge_file: Some(cf_file),
                        curseforge_slug: slug,
                    },
                );
            }
        }
    }

    Ok(updates)
}

/// Toggles the per-mod update lock for `mod_filename` in `instance_id`'s `instance.json`.
/// Returns `true` if the mod is now locked, or `false` if unlocked.
pub fn toggle_mod_lock(instance_id: &str, mod_filename: &str) -> Result<bool> {
    let layout = DataLayout::resolve(None)?;
    toggle_mod_lock_in_layout(&layout, instance_id, mod_filename)
}

pub fn toggle_mod_lock_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    mod_filename: &str,
) -> Result<bool> {
    let key = normalize_mod_lock_key(mod_filename);
    if key.is_empty() {
        return Err(LaunchError::Other(
            "mod filename cannot be empty when toggling lock".to_string(),
        ));
    }
    let mut meta = load_instance(layout, instance_id)?;
    let was_locked = is_mod_locked(&meta.locked_mods, &key);
    if was_locked {
        meta.locked_mods
            .retain(|entry| !normalize_mod_lock_key(entry).eq_ignore_ascii_case(&key));
    } else {
        meta.locked_mods.push(key);
    }
    save_instance_metadata(&layout.instance_dir(instance_id), &meta)?;
    Ok(!was_locked)
}

/// Filters `updates` to only those not pinned in `<instance>/.deostone/mods_lock.toml`
/// or listed in `locked_mods`.
pub fn filter_unpinned_mod_updates<'a>(
    updates: &'a [ModUpdateInfo],
    instance_dir: Option<&Path>,
    locked_mods: &[String],
) -> Vec<&'a ModUpdateInfo> {
    let effective_locked = if let Some(dir) = instance_dir {
        crate::mods_lock::effective_pinned_mod_keys(dir, locked_mods)
    } else {
        locked_mods.to_vec()
    };
    updates
        .iter()
        .filter(|upd| {
            let fname = upd
                .installed_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            !is_mod_locked(&effective_locked, fname)
        })
        .collect()
}

/// Applies bulk mod updates for `instance_id`, skipping any mod pinned in
/// `.deostone/mods_lock.toml` or `locked_mods`, and automatically creating a fast
/// pre-upgrade backup (`include_saves = false`) first.
pub async fn update_all_mods(
    instance_id: &str,
    updates: &[ModUpdateInfo],
    locked_mods: &[String],
) -> Result<Vec<PathBuf>> {
    let instance_dir = DataLayout::resolve(None)
        .ok()
        .map(|l| l.instance_dir(instance_id));
    let eligible = filter_unpinned_mod_updates(updates, instance_dir.as_deref(), locked_mods);

    if eligible.is_empty() {
        return Ok(Vec::new());
    }

    create_backup(instance_id, false)?;

    let mut updated_paths = Vec::with_capacity(eligible.len());
    for upd in eligible {
        let dest = update_mod_from_info(upd).await?;
        updated_paths.push(dest);
    }
    Ok(updated_paths)
}

/// Applies a single [`ModUpdateInfo`] (either Modrinth or CurseForge) atomically and updates
/// the unified `.deostone-mod-manifest.json`.
pub async fn update_mod_from_info(upd: &ModUpdateInfo) -> Result<PathBuf> {
    if upd.source == "curseforge" {
        let Some(ref cf_file) = upd.curseforge_file else {
            return Err(LaunchError::MissingField(
                "CurseForge file metadata for update".to_string(),
            ));
        };
        let Some(mod_id) = upd.curseforge_mod_id else {
            return Err(LaunchError::MissingField(
                "CurseForge mod_id for update".to_string(),
            ));
        };
        let Some(url) = cf_file.direct_download_url() else {
            let slug = upd
                .curseforge_slug
                .clone()
                .unwrap_or_else(|| mod_id.to_string());
            let manual_url = crate::curseforge::curseforge_manual_download_url(&slug, cf_file.id);
            return Err(LaunchError::Other(format!(
                "CurseForge author blocked direct API downloads for '{}'. Download manually at {manual_url}",
                cf_file.file_name
            )));
        };
        let parent = upd.installed_path.parent().ok_or_else(|| {
            LaunchError::Other(format!(
                "mod path has no parent directory: {}",
                upd.installed_path.display()
            ))
        })?;
        let client = build_modrinth_client()?;
        let bytes = crate::curseforge::download_cf_file_bytes(&client, url, cf_file, parent).await?;

        let old_filename = upd
            .installed_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let was_disabled = classify_mod_jar_state(&old_filename) == Some(false);
        let dest_name = if was_disabled {
            format!("{}.disabled", cf_file.file_name)
        } else {
            cf_file.file_name.clone()
        };
        let dest = parent.join(dest_name);
        write_atomic(&dest, &bytes).await?;
        if dest != upd.installed_path && upd.installed_path.exists() {
            let _ = tokio::fs::remove_file(&upd.installed_path).await;
        }

        let mut manifest = load_mod_manifest(parent);
        manifest.entries.remove(&mod_manifest_key(&old_filename));
        let entry = crate::curseforge::build_curseforge_manifest_entry(
            &cf_file.file_name,
            mod_id,
            upd.curseforge_slug.clone(),
            cf_file.id,
            &cf_file.display_name,
            cf_file.release_type_str(),
            &bytes,
        );
        manifest
            .entries
            .insert(mod_manifest_key(&cf_file.file_name), entry);
        let _ = save_mod_manifest(parent, &manifest);
        return Ok(dest);
    }

    update_mod(&upd.installed_path, &upd.new_version).await
}

/// Copies one or more user-selected local `.jar` files into `mods_dir` and registers them
/// in `.deostone-mod-manifest.json` with `source = "local"` and SHA-256/SHA-512/SHA-1 hashes.
pub fn import_local_mod_jars(mods_dir: &Path, source_paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;

    let mut manifest = load_mod_manifest(mods_dir);
    let mut imported = Vec::new();

    for src in source_paths {
        if !src.is_file() {
            continue;
        }
        let Some(filename) = src.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !filename.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }

        let bytes = fs::read(src)
            .map_err(|e| LaunchError::io(format!("failed to read {}", src.display()), e))?;
        let dest = mods_dir.join(filename);
        fs::write(&dest, &bytes)
            .map_err(|e| LaunchError::io(format!("failed to write {}", dest.display()), e))?;

        let entry = ModManifestEntry {
            filename: filename.to_string(),
            project_id: String::new(),
            slug: None,
            version_id: "local".to_string(),
            version_number: "local".to_string(),
            version_type: "release".to_string(),
            sha512: Some(sha512_hex(&bytes)),
            sha256: sha256_hex(&bytes),
            sha1: Some(sha1_hex(&bytes)),
            source: Some("local".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: None,
            client_side: None,
            server_side: None,
        };
        manifest.entries.insert(mod_manifest_key(filename), entry);
        imported.push(dest);
    }

    if !imported.is_empty() {
        save_mod_manifest(mods_dir, &manifest)?;
    }
    Ok(imported)
}

/// Downloads, hash-verifies (SHA-512/SHA-1), atomically swaps `old_path` with `new_version`,
/// and updates `.deostone-mod-manifest.json` (including SHA-256) and `.deostone-managed.json`.
/// Preserves whether the mod was enabled (`.jar`) or disabled (`.jar.disabled`).
pub async fn update_mod(old_path: &Path, new_version: &ModrinthVersion) -> Result<PathBuf> {
    let parent = old_path.parent().ok_or_else(|| {
        LaunchError::Other(format!("mod path has no parent directory: {}", old_path.display()))
    })?;
    let file = select_primary_modrinth_file(&new_version.files).ok_or_else(|| {
        LaunchError::MissingField(format!(
            "downloadable file in Modrinth version {}",
            new_version.id
        ))
    })?;

    let client = build_modrinth_client()?;
    let bytes = download_and_verify_hashes(&client, file, parent).await?;

    let old_filename = old_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let was_disabled = classify_mod_jar_state(&old_filename) == Some(false);
    let dest_name = if was_disabled {
        format!("{}.disabled", file.filename)
    } else {
        file.filename.clone()
    };
    let dest = parent.join(dest_name);

    write_atomic(&dest, &bytes).await?;
    if dest != old_path && old_path.exists() {
        let _ = tokio::fs::remove_file(old_path).await;
    }

    // Update `.deostone-mod-manifest.json` with new version metadata and SHA-256/SHA-512 hashes.
    let mut manifest = load_mod_manifest(parent);
    let old_key = mod_manifest_key(&old_filename);
    let prev_entry = manifest.entries.remove(&old_key);
    let resolved_project_id = if !new_version.project_id.trim().is_empty() {
        new_version.project_id.clone()
    } else {
        prev_entry
            .as_ref()
            .map(|e| e.project_id.clone())
            .unwrap_or_default()
    };
    let prev_origin = prev_entry.as_ref().and_then(|e| e.origin);
    let prev_client_side = prev_entry.as_ref().and_then(|e| e.client_side.clone());
    let prev_server_side = prev_entry.as_ref().and_then(|e| e.server_side.clone());
    let entry = ModManifestEntry {
        filename: file.filename.clone(),
        project_id: resolved_project_id,
        slug: prev_entry.and_then(|e| e.slug),
        version_id: new_version.id.clone(),
        version_number: new_version.version_number.clone(),
        version_type: new_version.version_type.clone(),
        sha512: Some(
            file.hashes
                .get("sha512")
                .cloned()
                .unwrap_or_else(|| sha512_hex(&bytes)),
        ),
        sha256: sha256_hex(&bytes),
        sha1: Some(
            file.hashes
                .get("sha1")
                .cloned()
                .unwrap_or_else(|| sha1_hex(&bytes)),
        ),
        source: Some("modrinth".to_string()),
        curseforge_mod_id: None,
        curseforge_file_id: None,
        origin: prev_origin.or(Some(ModOrigin::Personal)),
        download_url: Some(file.url.clone()),
        client_side: prev_client_side,
        server_side: prev_server_side,
    };
    manifest
        .entries
        .insert(mod_manifest_key(&file.filename), entry);
    let _ = save_mod_manifest(parent, &manifest);

    // Keep `.deostone-managed.json` in sync if the updated mod was a managed performance mod.
    let old_base = strip_disabled_suffix(&old_filename);
    let mut managed = load_managed_manifest(parent);
    let mut managed_changed = false;
    for val in managed.values_mut() {
        if val.eq_ignore_ascii_case(old_base) {
            *val = file.filename.clone();
            managed_changed = true;
        }
    }
    if managed_changed {
        if let Ok(json) = serde_json::to_vec_pretty(&managed) {
            let _ = fs::write(parent.join(MANAGED_MANIFEST_FILE), json);
        }
    }

    Ok(dest)
}

/// Installs the latest compatible `(mc_version, loader)` version of `project_id` into
/// `<instance>/mods/` (preferring `release` -> `beta` -> `alpha`), checking for incompatible
/// mods and recursively installing any `dependency_type == "required"` Modrinth dependencies.
pub async fn install_mod(
    mods_dir: &Path,
    project_id: &str,
    mc_version: &str,
    loader: &str,
) -> Result<InstallModOutcome> {
    install_mod_with_channel(mods_dir, project_id, mc_version, loader, UpdateChannel::Release).await
}

/// Installs the latest compatible `(mc_version, loader)` version of `project_id` respecting
/// `channel` (`Release` / `Beta` / `Alpha`), checking `incompatible` dependencies, recursively
/// installing missing `required` dependencies, and persisting `.deostone-mod-manifest.json`.
pub async fn install_mod_with_channel(
    mods_dir: &Path,
    project_id: &str,
    mc_version: &str,
    loader: &str,
    channel: UpdateChannel,
) -> Result<InstallModOutcome> {
    tokio::fs::create_dir_all(mods_dir).await.map_err(|e| {
        LaunchError::io(format!("failed to create {}", mods_dir.display()), e)
    })?;

    let client = build_modrinth_client()?;
    let existing = scan_installed_mods(mods_dir)?;
    let mut existing_hashes: HashSet<String> = existing
        .iter()
        .map(|m| m.sha1.to_ascii_lowercase())
        .collect();
    let mut manifest = load_mod_manifest(mods_dir);
    let mut visited_projects = HashSet::new();
    let mut outcome = InstallModOutcome::default();

    install_project_recursive(
        &client,
        mods_dir,
        project_id,
        mc_version,
        loader,
        channel,
        true,
        &mut visited_projects,
        &mut existing_hashes,
        &mut manifest,
        &mut outcome,
    )
    .await?;

    let _ = save_mod_manifest(mods_dir, &manifest);
    Ok(outcome)
}

/// Canonical Modrinth project ID for Fabric API.
pub const FABRIC_API_MODRINTH_ID: &str = "P7dR8mSH";

/// Returns `true` if an active (enabled `.jar`) `fabric-api` mod is already present in
/// `mods_dir` — checked via `.deostone-mod-manifest.json` (`project_id`/`slug`) or filename.
pub fn is_fabric_api_present(mods_dir: &Path) -> bool {
    if !mods_dir.is_dir() {
        return false;
    }

    let manifest = load_mod_manifest(mods_dir);
    for entry in manifest.entries.values() {
        let is_fapi = entry.project_id.eq_ignore_ascii_case(FABRIC_API_MODRINTH_ID)
            || entry.project_id.eq_ignore_ascii_case("fabric-api")
            || entry
                .slug
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("fabric-api"));
        if is_fapi {
            let active_path = mods_dir.join(strip_disabled_suffix(&entry.filename));
            if active_path.is_file() {
                return true;
            }
        }
    }

    if let Ok(entries) = fs::read_dir(mods_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".jar") {
                continue;
            }
            if lower == "fabric-api.jar"
                || lower.starts_with("fabric-api-")
                || lower.starts_with("fabric-api_")
            {
                return true;
            }
        }
    }

    false
}

/// Ensures `fabric-api` is installed in `<instance_dir>/mods/` for a `>=26.3` Fabric instance
/// when `Bundle Deostone Client` is enabled, resolving the latest compatible build via the
/// Modrinth v2 resolver if missing. Returns `Ok(true)` if `fabric-api` was newly installed,
/// or `Ok(false)` if it was already present.
pub async fn ensure_fabric_api_for_bundled_client(
    instance_dir: &Path,
    mc_version: &str,
    channel: UpdateChannel,
) -> Result<bool> {
    let mods_dir = instance_dir.join("mods");
    if is_fabric_api_present(&mods_dir) {
        return Ok(false);
    }
    let outcome =
        install_mod_with_channel(&mods_dir, "fabric-api", mc_version, "fabric", channel).await?;
    Ok(!outcome.installed_files.is_empty())
}

#[allow(clippy::too_many_arguments)]
fn install_project_recursive<'a>(
    client: &'a Client,
    mods_dir: &'a Path,
    project_id: &'a str,
    mc_version: &'a str,
    loader: &'a str,
    channel: UpdateChannel,
    is_root: bool,
    visited_projects: &'a mut HashSet<String>,
    existing_hashes: &'a mut HashSet<String>,
    manifest: &'a mut ModManifest,
    outcome: &'a mut InstallModOutcome,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(async move {
        let key = project_id.to_ascii_lowercase();
        if !visited_projects.insert(key) {
            return Ok(());
        }

        if !is_root {
            let already_installed_by_id = manifest.entries.values().any(|e| {
                e.project_id.eq_ignore_ascii_case(project_id)
                    || e.slug
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(project_id))
            });
            if already_installed_by_id {
                outcome.skipped_existing += 1;
                return Ok(());
            }
        }

        let url = build_modrinth_project_versions_url(project_id, mc_version, &[loader]);
        let resp = client
            .get(&url)
            .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
            .send()
            .await
            .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
            .error_for_status()
            .map_err(|e| LaunchError::http(format!("Modrinth version lookup failed for {url}"), e))?;
        let detailed_versions: Vec<ModrinthDetailedVersion> = resp
            .json()
            .await
            .map_err(|e| LaunchError::http(format!("failed to decode JSON from {url}"), e))?;

        let base_versions: Vec<ModrinthVersion> = detailed_versions
            .iter()
            .map(|d| d.base.clone())
            .collect();
        let Some((chosen_base, file)) =
            select_latest_modrinth_version_with_channel(&base_versions, mc_version, loader, channel)
        else {
            return Err(LaunchError::VersionNotFound(format!(
                "Modrinth mod '{project_id}' for {mc_version} ({loader})"
            )));
        };

        let resolved_project_id = if !chosen_base.project_id.trim().is_empty() {
            chosen_base.project_id.clone()
        } else {
            project_id.to_string()
        };
        visited_projects.insert(resolved_project_id.to_ascii_lowercase());

        let chosen_detail = detailed_versions
            .iter()
            .find(|d| d.base.id == chosen_base.id);

        if let Some(detail) = chosen_detail {
            if let Some((conflict_pid, conflict_file)) =
                check_incompatible_dependencies_async(client, &detail.dependencies, manifest)
                    .await?
            {
                return Err(LaunchError::Other(format!(
                    "Incompatible mod conflict: '{project_id}' conflicts with already installed mod '{conflict_file}' ({conflict_pid})"
                )));
            }

            for dep in &detail.dependencies {
                if !dep.dependency_type.eq_ignore_ascii_case("required") {
                    continue;
                }
                let dep_project_id = match (&dep.project_id, &dep.version_id) {
                    (Some(pid), _) if !pid.trim().is_empty() => Some(pid.clone()),
                    (_, Some(vid)) if !vid.trim().is_empty() => {
                        fetch_version_project_id(client, vid).await?
                    }
                    _ => None,
                };
                if let Some(dep_pid) = dep_project_id {
                    install_project_recursive(
                        client,
                        mods_dir,
                        &dep_pid,
                        mc_version,
                        loader,
                        channel,
                        false,
                        visited_projects,
                        existing_hashes,
                        manifest,
                        outcome,
                    )
                    .await?;
                }
            }
        }

        let expected_sha1 = file.hashes.get("sha1").map(|s| s.to_ascii_lowercase());
        if let Some(ref hash) = expected_sha1 {
            if existing_hashes.contains(hash) {
                if is_root {
                    outcome.resolved_version_type = Some(chosen_base.version_type.clone());
                }
                outcome.skipped_existing += 1;
                return Ok(());
            }
        }

        let dest = mods_dir.join(&file.filename);
        let bytes = download_and_verify_hashes(client, file, mods_dir).await?;
        let actual_sha1 = sha1_hex(&bytes);
        let actual_sha256 = sha256_hex(&bytes);
        let actual_sha512 = file
            .hashes
            .get("sha512")
            .cloned()
            .unwrap_or_else(|| sha512_hex(&bytes));
        write_atomic(&dest, &bytes).await?;
        existing_hashes.insert(actual_sha1.clone());

        let slug = if !project_id.eq_ignore_ascii_case(&resolved_project_id) {
            Some(project_id.to_string())
        } else {
            None
        };
        let entry = ModManifestEntry {
            filename: file.filename.clone(),
            project_id: resolved_project_id,
            slug,
            version_id: chosen_base.id.clone(),
            version_number: chosen_base.version_number.clone(),
            version_type: chosen_base.version_type.clone(),
            sha512: Some(actual_sha512),
            sha256: actual_sha256,
            sha1: Some(actual_sha1),
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: Some(file.url.clone()),
            client_side: None,
            server_side: None,
        };
        manifest
            .entries
            .insert(mod_manifest_key(&file.filename), entry);

        if is_root {
            outcome.resolved_version_type = Some(chosen_base.version_type.clone());
        }
        outcome
            .resolved_versions
            .insert(file.filename.clone(), chosen_base.version_type.clone());
        outcome.installed_files.push(file.filename.clone());

        Ok(())
    })
}

pub(crate) async fn fetch_version_project_id(client: &Client, version_id: &str) -> Result<Option<String>> {
    let url = format!("{MODRINTH_API_BASE}/version/{version_id}");
    let resp = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("Modrinth version lookup failed for {url}"), e))?;
    let version: ModrinthDetailedVersion = resp
        .json()
        .await
        .map_err(|e| LaunchError::http(format!("failed to decode JSON from {url}"), e))?;
    if version.base.project_id.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(version.base.project_id))
    }
}

pub(crate) async fn download_and_verify_hashes(
    client: &Client,
    file: &ModrinthFile,
    parent_dir: &Path,
) -> Result<Vec<u8>> {
    let resp = client
        .get(&file.url)
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {} failed", file.url), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {}", file.url), e))?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading {}", file.url), e))?;

    if let Some(expected_sha512) = file.hashes.get("sha512") {
        let actual = sha512_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected_sha512) {
            return Err(LaunchError::Sha1Mismatch {
                path: parent_dir.join(&file.filename),
                expected: expected_sha512.clone(),
                actual,
            });
        }
    }

    if let Some(expected_sha1) = file.hashes.get("sha1") {
        let actual = sha1_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected_sha1) {
            return Err(LaunchError::Sha1Mismatch {
                path: parent_dir.join(&file.filename),
                expected: expected_sha1.clone(),
                actual,
            });
        }
    }

    Ok(bytes.to_vec())
}

fn select_primary_pack_file(files: &[ModrinthFile]) -> Option<&ModrinthFile> {
    files
        .iter()
        .find(|f| f.primary && f.filename.to_ascii_lowercase().ends_with(".zip"))
        .or_else(|| {
            files
                .iter()
                .find(|f| f.filename.to_ascii_lowercase().ends_with(".zip"))
        })
        .or_else(|| files.iter().find(|f| f.primary))
        .or_else(|| files.first())
}

/// Selects the latest compatible Modrinth version and primary file for a given [`ContentKind`].
pub fn select_latest_modrinth_content_version<'a>(
    versions: &'a [ModrinthVersion],
    kind: ContentKind,
    game_version: &str,
    loader: Option<&str>,
) -> Option<(&'a ModrinthVersion, &'a ModrinthFile)> {
    match kind {
        ContentKind::Mod => select_latest_modrinth_version_with_channel(
            versions,
            game_version,
            loader.unwrap_or("fabric"),
            UpdateChannel::Release,
        ),
        ContentKind::ResourcePack => {
            let matches_mc = |v: &&ModrinthVersion| {
                v.game_versions.iter().any(|g| g == game_version)
            };
            let chosen = versions
                .iter()
                .filter(matches_mc)
                .find(|v| v.version_type.eq_ignore_ascii_case("release"))
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_mc)
                        .find(|v| v.version_type.eq_ignore_ascii_case("beta"))
                })
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_mc)
                        .find(|v| v.version_type.eq_ignore_ascii_case("alpha"))
                })
                .or_else(|| versions.iter().find(matches_mc))?;
            let file = select_primary_pack_file(&chosen.files)?;
            Some((chosen, file))
        }
        ContentKind::ShaderPack => {
            let matches_iris = |v: &&ModrinthVersion| {
                v.game_versions.iter().any(|g| g == game_version)
                    && v.loaders.iter().any(|l| l.eq_ignore_ascii_case("iris"))
            };
            let matches_mc = |v: &&ModrinthVersion| {
                v.game_versions.iter().any(|g| g == game_version)
            };
            let chosen = versions
                .iter()
                .filter(matches_iris)
                .find(|v| v.version_type.eq_ignore_ascii_case("release"))
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_iris)
                        .find(|v| v.version_type.eq_ignore_ascii_case("beta"))
                })
                .or_else(|| versions.iter().find(matches_iris))
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_mc)
                        .find(|v| v.version_type.eq_ignore_ascii_case("release"))
                })
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_mc)
                        .find(|v| v.version_type.eq_ignore_ascii_case("beta"))
                })
                .or_else(|| versions.iter().find(matches_mc))?;
            let file = select_primary_pack_file(&chosen.files)?;
            Some((chosen, file))
        }
    }
}

/// Installs the latest compatible version of `project_id` for `kind` into `target_dir`.
pub async fn install_content(
    target_dir: &Path,
    kind: ContentKind,
    project_id: &str,
    mc_version: &str,
    loader: Option<&str>,
) -> Result<InstallModOutcome> {
    install_content_with_channel(
        target_dir,
        kind,
        project_id,
        mc_version,
        loader,
        UpdateChannel::Release,
    )
    .await
}

/// Installs the latest compatible version of `project_id` for `kind` respecting `channel`.
pub async fn install_content_with_channel(
    target_dir: &Path,
    kind: ContentKind,
    project_id: &str,
    mc_version: &str,
    loader: Option<&str>,
    channel: UpdateChannel,
) -> Result<InstallModOutcome> {
    if kind == ContentKind::Mod {
        let loader_str = loader.ok_or_else(|| {
            LaunchError::Other("Vanilla instances cannot install loader mods".to_string())
        })?;
        return install_mod_with_channel(target_dir, project_id, mc_version, loader_str, channel)
            .await;
    }

    tokio::fs::create_dir_all(target_dir).await.map_err(|e| {
        LaunchError::io(format!("failed to create {}", target_dir.display()), e)
    })?;

    let client = build_modrinth_client()?;
    let existing = scan_installed_content(target_dir, kind)?;
    let existing_hashes: HashSet<String> = existing
        .iter()
        .map(|m| m.sha1.to_ascii_lowercase())
        .collect();

    let url = build_modrinth_project_versions_url(project_id, mc_version, &[]);
    let resp = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("Modrinth version lookup failed for {url}"), e))?;
    let detailed_versions: Vec<ModrinthDetailedVersion> = resp
        .json()
        .await
        .map_err(|e| LaunchError::http(format!("failed to decode JSON from {url}"), e))?;
    let base_versions: Vec<ModrinthVersion> = detailed_versions
        .iter()
        .map(|d| d.base.clone())
        .collect();

    let Some((chosen, file)) =
        select_latest_modrinth_content_version(&base_versions, kind, mc_version, loader)
    else {
        return Err(LaunchError::VersionNotFound(format!(
            "Modrinth {} '{project_id}' for {mc_version}",
            kind.modrinth_project_type()
        )));
    };

    let mut outcome = InstallModOutcome {
        resolved_version_type: Some(chosen.version_type.clone()),
        ..Default::default()
    };
    if let Some(expected_sha1) = file.hashes.get("sha1").map(|s| s.to_ascii_lowercase()) {
        if existing_hashes.contains(&expected_sha1) {
            outcome.skipped_existing += 1;
            return Ok(outcome);
        }
    }

    let dest = target_dir.join(&file.filename);
    let bytes = download_and_verify_hashes(&client, file, target_dir).await?;
    write_atomic(&dest, &bytes).await?;
    outcome
        .resolved_versions
        .insert(file.filename.clone(), chosen.version_type.clone());
    outcome.installed_files.push(file.filename.clone());
    Ok(outcome)
}

/// Returns `true` when `filename` belongs to Iris Shaders (`iris-*.jar`, `iris_*.jar`, or `iris.jar`).
pub fn is_iris_filename(filename: &str) -> bool {
    let base = strip_disabled_suffix(filename).to_ascii_lowercase();
    base.starts_with("iris-") || base.starts_with("iris_") || base == "iris.jar"
}

/// Returns `true` when `filename` is an Iris `1.12+` (or explicit Vulkan) JAR that supports Vulkan
/// shaders on Minecraft `26.3+` / `26.4+` without forcing OpenGL.
pub fn is_iris_1_12_or_newer(filename: &str) -> bool {
    if !is_iris_filename(filename) {
        return false;
    }
    let base = strip_disabled_suffix(filename).to_ascii_lowercase();
    if base.contains("vulkan") {
        return true;
    }
    let stem = base.strip_suffix(".jar").unwrap_or(&base);
    // Split on `-`, `_`, `+` and inspect the first numeric `<major>.<minor>` token (the Iris version,
    // before any `mc26.x` token).
    for token in stem.split(['-', '_', '+']) {
        if token.starts_with("mc") {
            continue;
        }
        let mut parts = token.split('.');
        let Some(major_str) = parts.next() else {
            continue;
        };
        let Some(minor_str) = parts.next() else {
            continue;
        };
        if let (Ok(major), Ok(minor)) = (major_str.parse::<u32>(), minor_str.parse::<u32>()) {
            return major > 1 || (major == 1 && minor >= 12);
        }
    }
    false
}

/// Returns `true` when Iris Shaders is already present in `installed_mods`.
pub fn has_iris_installed(installed_mods: &[InstalledMod]) -> bool {
    installed_mods.iter().any(|m| is_iris_filename(&m.filename))
}

/// Returns `true` for modern Fabric / NeoForge instances (`1.21.x` or `26.x`) eligible for Iris auto-setup.
pub fn is_modern_iris_eligible(mc_version: &str, loader: &str) -> bool {
    let loader_ok = loader.eq_ignore_ascii_case("fabric") || loader.eq_ignore_ascii_case("neoforge");
    let version_ok = mc_version.starts_with("1.21") || parse_mc_26_minor(mc_version).is_some();
    loader_ok && version_ok
}

/// Returns `true` on MC `26.3` when the installed Iris JAR is OpenGL-only (e.g. Iris `1.11.x`),
/// so `preferredGraphicsBackend` should be pinned to `"opengl"` to avoid Vulkan shader crashes.
/// Iris `1.12+` supports Vulkan and is never force-pinned to OpenGL.
pub fn is_opengl_only_iris_for_26_3(mc_version: &str, iris_filenames: &[String]) -> bool {
    if parse_mc_26_minor(mc_version) != Some(3) {
        return false;
    }
    iris_filenames.iter().any(|name| {
        let lower = name.to_ascii_lowercase();
        is_iris_filename(&lower) && !is_iris_1_12_or_newer(&lower)
    })
}

/// Installs a shader pack into `shaderpacks_dir` and, on modern Fabric/NeoForge (`1.21.x`/`26.x`)
/// instances missing Iris, automatically installs `iris` into `mods_dir` and pins
/// `preferredGraphicsBackend` to `"opengl"` on `26.3` when using OpenGL-only Iris `1.11.x`.
pub async fn install_shader_with_iris_setup(
    shaderpacks_dir: &Path,
    mods_dir: &Path,
    instance_dir: &Path,
    project_id: &str,
    mc_version: &str,
    loader: Option<&str>,
) -> Result<ShaderInstallOutcome> {
    let shader_outcome = install_content(
        shaderpacks_dir,
        ContentKind::ShaderPack,
        project_id,
        mc_version,
        loader,
    )
    .await?;

    let mut result = ShaderInstallOutcome {
        shader_outcome,
        iris_auto_installed: Vec::new(),
        pinned_opengl_for_26_3: false,
    };

    let Some(loader_str) = loader else {
        return Ok(result);
    };
    if !is_modern_iris_eligible(mc_version, loader_str) {
        return Ok(result);
    }

    let existing_mods = scan_installed_mods(mods_dir)?;
    if !has_iris_installed(&existing_mods) {
        let iris_outcome = install_mod(mods_dir, "iris", mc_version, loader_str).await?;
        result.iris_auto_installed = iris_outcome.installed_files;
    }

    let mut iris_files: Vec<String> = existing_mods
        .into_iter()
        .filter(|m| is_iris_filename(&m.filename))
        .map(|m| m.filename)
        .collect();
    for f in &result.iris_auto_installed {
        if is_iris_filename(f) {
            iris_files.push(f.clone());
        }
    }

    if is_opengl_only_iris_for_26_3(mc_version, &iris_files) {
        let mut managed = BTreeMap::new();
        managed.insert("preferredGraphicsBackend".to_string(), "opengl".to_string());
        managed.insert("graphicsApiPreference".to_string(), "prefer_opengl".to_string());
        merge_options_file(&instance_dir.join("options.txt"), &managed)?;
        result.pinned_opengl_for_26_3 = true;
    }

    Ok(result)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendedMod {
    pub slug: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub installed: bool,
}

fn is_slug_or_filename_installed(slug: &str, installed_slugs: &[String]) -> bool {
    let slug_lower = slug.to_ascii_lowercase();
    let dash_prefix = format!("{slug_lower}-");
    let under_prefix = format!("{slug_lower}_");
    let jar_exact = format!("{slug_lower}.jar");
    let jar_disabled = format!("{slug_lower}.jar.disabled");
    installed_slugs.iter().any(|entry| {
        let lower = entry.trim().to_ascii_lowercase();
        lower == slug_lower
            || lower.starts_with(&dash_prefix)
            || lower.starts_with(&under_prefix)
            || lower == jar_exact
            || lower == jar_disabled
    })
}

/// Returns curated, plain-English 1-click mod recommendations for `mc_version` and `loader`,
/// marking each entry as `installed` when a matching slug or JAR filename is present in `installed_slugs`.
pub fn get_recommended_mods(
    mc_version: &str,
    loader: &str,
    installed_slugs: &[String],
) -> Vec<RecommendedMod> {
    let mc = mc_version.trim();
    let loader_lower = loader.trim().to_ascii_lowercase();

    let catalog: &[(&str, &str, &str)] = if is_modern_iris_eligible(mc, &loader_lower) {
        if loader_lower == "fabric" {
            &[
                (
                    "sodium-extra",
                    "Sodium Extra",
                    "Extra Sodium toggles for particles, animations, fog, and weather.",
                ),
                (
                    "reeses-sodium-options",
                    "Reese's Sodium Options",
                    "Cleaner, searchable layout for Sodium video settings.",
                ),
                (
                    "moreculling",
                    "More Culling",
                    "Skips rendering hidden block faces, item frames, and leaves.",
                ),
                (
                    "iris",
                    "Iris Shaders",
                    "Shader support for Sodium with OpenGL/Vulkan routing.",
                ),
                (
                    "modmenu",
                    "Mod Menu",
                    "Adds a Mods button to the main menu for in-game mod configs.",
                ),
                (
                    "simple-voice-chat",
                    "Simple Voice Chat",
                    "Proximity voice chat for SMPs with Opus audio and noise suppression.",
                ),
            ]
        } else {
            &[
                (
                    "sodium-extra",
                    "Sodium Extra",
                    "Extra Sodium toggles for particles, animations, fog, and weather.",
                ),
                (
                    "reeses-sodium-options",
                    "Reese's Sodium Options",
                    "Cleaner, searchable layout for Sodium video settings.",
                ),
                (
                    "moreculling",
                    "More Culling",
                    "Skips rendering hidden block faces, item frames, and leaves.",
                ),
                (
                    "iris",
                    "Iris Shaders",
                    "Shader support for Sodium with OpenGL/Vulkan routing.",
                ),
                (
                    "simple-voice-chat",
                    "Simple Voice Chat",
                    "Proximity voice chat for SMPs with Opus audio and noise suppression.",
                ),
            ]
        }
    } else if mc == "1.8.9" && loader_lower == "ornithe" {
        &[
            (
                "sarcio",
                "Sarcio",
                "Memory leak fixes and frame-time optimizations for 1.8.9.",
            ),
            (
                "soundfix",
                "SoundFix",
                "Fixes 1.8.9 OpenAL audio cutouts on modern Java.",
            ),
        ]
    } else {
        &[]
    };

    catalog
        .iter()
        .map(|&(slug, title, description)| RecommendedMod {
            slug,
            title,
            description,
            installed: is_slug_or_filename_installed(slug, installed_slugs),
        })
        .collect()
}
