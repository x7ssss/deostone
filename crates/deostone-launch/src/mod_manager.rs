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
    ModrinthFile, ModrinthVersion, select_latest_modrinth_version, select_primary_modrinth_file,
};
use crate::options::merge_options_file;

pub const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";
pub const MODRINTH_USER_AGENT: &str = "deostone-launcher/1.0 (https://github.com/deostone)";
pub const MODRINTH_SEARCH_FACETS: &str =
    r#"[["versions:1.8.9"],["categories:ornithe"],["project_type:mod"]]"#;

const MANAGED_MANIFEST_FILE: &str = ".deostone-managed.json";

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
    pub project_id: String,
    #[serde(default)]
    pub dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Clone)]
pub struct ModUpdateInfo {
    pub installed_sha1: String,
    pub installed_path: PathBuf,
    pub new_version: ModrinthVersion,
    pub new_file: ModrinthFile,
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
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthSearchResponse {
    pub hits: Vec<ModrinthSearchHit>,
}

#[derive(Debug, Clone, Default)]
pub struct InstallModOutcome {
    pub installed_files: Vec<String>,
    pub skipped_existing: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ShaderInstallOutcome {
    pub shader_outcome: InstallModOutcome,
    pub iris_auto_installed: Vec<String>,
    pub pinned_opengl_for_26_3: bool,
}

fn build_modrinth_client() -> Result<Client> {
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

        items.push(InstalledMod {
            path,
            filename,
            size_bytes,
            sha1,
            enabled,
            is_core,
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

    parse_batch_update_response_with_policy(
        installed,
        &bytes,
        mc_version,
        loader,
        update_channel,
        locked_mods,
    )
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

/// Applies bulk mod updates for `instance_id`, skipping any mod in `locked_mods` and
/// automatically creating a fast pre-upgrade backup (`include_saves = false`) first.
pub async fn update_all_mods(
    instance_id: &str,
    updates: &[ModUpdateInfo],
    locked_mods: &[String],
) -> Result<Vec<PathBuf>> {
    let eligible: Vec<&ModUpdateInfo> = updates
        .iter()
        .filter(|upd| {
            let fname = upd
                .installed_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            !is_mod_locked(locked_mods, fname)
        })
        .collect();

    if eligible.is_empty() {
        return Ok(Vec::new());
    }

    create_backup(instance_id, false)?;

    let mut updated_paths = Vec::with_capacity(eligible.len());
    for upd in eligible {
        let dest = update_mod(&upd.installed_path, &upd.new_version).await?;
        updated_paths.push(dest);
    }
    Ok(updated_paths)
}

/// Downloads, SHA-1 verifies, and atomically swaps `old_path` with `new_version`.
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
    let bytes = download_and_verify_sha1(&client, file, parent).await?;

    let was_disabled = old_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| classify_mod_jar_state(n) == Some(false));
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

    Ok(dest)
}

/// Installs the latest compatible `(mc_version, loader)` version of `project_id` into
/// `<instance>/mods/` and recursively installs any `dependency_type == "required"` Modrinth
/// dependencies not already present.
pub async fn install_mod(
    mods_dir: &Path,
    project_id: &str,
    mc_version: &str,
    loader: &str,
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
    let mut visited_projects = HashSet::new();
    let mut outcome = InstallModOutcome::default();

    install_project_recursive(
        &client,
        mods_dir,
        project_id,
        mc_version,
        loader,
        &mut visited_projects,
        &mut existing_hashes,
        &mut outcome,
    )
    .await?;

    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn install_project_recursive<'a>(
    client: &'a Client,
    mods_dir: &'a Path,
    project_id: &'a str,
    mc_version: &'a str,
    loader: &'a str,
    visited_projects: &'a mut HashSet<String>,
    existing_hashes: &'a mut HashSet<String>,
    outcome: &'a mut InstallModOutcome,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(async move {
        let key = project_id.to_ascii_lowercase();
        if !visited_projects.insert(key) {
            return Ok(());
        }

        let url = format!("{MODRINTH_API_BASE}/project/{project_id}/version");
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
            select_latest_modrinth_version(&base_versions, mc_version, loader)
        else {
            return Err(LaunchError::VersionNotFound(format!(
                "Modrinth mod '{project_id}' for {mc_version} ({loader})"
            )));
        };

        let chosen_detail = detailed_versions
            .iter()
            .find(|d| d.base.id == chosen_base.id);

        if let Some(detail) = chosen_detail {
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
                        visited_projects,
                        existing_hashes,
                        outcome,
                    )
                    .await?;
                }
            }
        }

        let expected_sha1 = file.hashes.get("sha1").map(|s| s.to_ascii_lowercase());
        if let Some(ref hash) = expected_sha1 {
            if existing_hashes.contains(hash) {
                outcome.skipped_existing += 1;
                return Ok(());
            }
        }

        let dest = mods_dir.join(&file.filename);
        let bytes = download_and_verify_sha1(client, file, mods_dir).await?;
        let actual_sha1 = sha1_hex(&bytes);
        write_atomic(&dest, &bytes).await?;
        existing_hashes.insert(actual_sha1);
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
    if version.project_id.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(version.project_id))
    }
}

async fn download_and_verify_sha1(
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
        ContentKind::Mod => {
            select_latest_modrinth_version(versions, game_version, loader.unwrap_or("fabric"))
        }
        ContentKind::ResourcePack => {
            let matches_mc = |v: &&ModrinthVersion| {
                v.game_versions.iter().any(|g| g == game_version)
            };
            let chosen = versions
                .iter()
                .filter(matches_mc)
                .find(|v| v.version_type.eq_ignore_ascii_case("release"))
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
                .or_else(|| versions.iter().find(matches_iris))
                .or_else(|| {
                    versions
                        .iter()
                        .filter(matches_mc)
                        .find(|v| v.version_type.eq_ignore_ascii_case("release"))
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
    if kind == ContentKind::Mod {
        let loader_str = loader.ok_or_else(|| {
            LaunchError::Other("Vanilla instances cannot install loader mods".to_string())
        })?;
        return install_mod(target_dir, project_id, mc_version, loader_str).await;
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

    let url = format!("{MODRINTH_API_BASE}/project/{project_id}/version");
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

    let Some((_chosen, file)) =
        select_latest_modrinth_content_version(&base_versions, kind, mc_version, loader)
    else {
        return Err(LaunchError::VersionNotFound(format!(
            "Modrinth {} '{project_id}' for {mc_version}",
            kind.modrinth_project_type()
        )));
    };

    let mut outcome = InstallModOutcome::default();
    if let Some(expected_sha1) = file.hashes.get("sha1").map(|s| s.to_ascii_lowercase()) {
        if existing_hashes.contains(&expected_sha1) {
            outcome.skipped_existing += 1;
            return Ok(outcome);
        }
    }

    let dest = target_dir.join(&file.filename);
    let bytes = download_and_verify_sha1(&client, file, target_dir).await?;
    write_atomic(&dest, &bytes).await?;
    outcome.installed_files.push(file.filename.clone());
    Ok(outcome)
}

/// Returns `true` when `filename` belongs to Iris Shaders (`iris-*.jar`, `iris_*.jar`, or `iris.jar`).
pub fn is_iris_filename(filename: &str) -> bool {
    let base = strip_disabled_suffix(filename).to_ascii_lowercase();
    base.starts_with("iris-") || base.starts_with("iris_") || base == "iris.jar"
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
pub fn is_opengl_only_iris_for_26_3(mc_version: &str, iris_filenames: &[String]) -> bool {
    if parse_mc_26_minor(mc_version) != Some(3) {
        return false;
    }
    iris_filenames.iter().any(|name| {
        let lower = name.to_ascii_lowercase();
        is_iris_filename(&lower) && (lower.contains("1.11") || !lower.contains("vulkan"))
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
