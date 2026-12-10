use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::config::{DeostoneConfig, load_config, save_config};
use crate::downloader::{DataLayout, sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::instances::{ModLoader, UpdateChannel};
use crate::mod_manager::{
    MODRINTH_USER_AGENT, ModManifest, ModManifestEntry, ModOrigin, load_mod_manifest,
    mod_manifest_key, save_mod_manifest,
};
use crate::mods::{sha256_hex, sha512_hex};

pub const CF_API_KEY_ENV: &str = "DEOSTONE_CF_API_KEY";
pub const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com/v1";
pub const CURSEFORGE_MINECRAFT_GAME_ID: u32 = 432;
pub const CURSEFORGE_MODS_CLASS_ID: u32 = 6;
pub const CURSEFORGE_CONSOLE_URL: &str = "https://console.curseforge.com/";

/// CurseForge `relationType` for a required dependency.
pub const CF_RELATION_REQUIRED: u8 = 3;
/// CurseForge `relationType` for an incompatible mod conflict.
pub const CF_RELATION_INCOMPATIBLE: u8 = 5;

/// Resolves the CurseForge API key from `DEOSTONE_CF_API_KEY` env var first,
/// falling back to `config.curseforge_api_key`. Never logs the key.
pub fn resolve_curseforge_api_key(config: &DeostoneConfig) -> Option<String> {
    if let Ok(env_val) = env::var(CF_API_KEY_ENV) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    config
        .curseforge_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Persists `curseforge_api_key` into `<data_dir>/config.json` (clearing it when empty).
pub fn save_curseforge_api_key(layout: &DataLayout, api_key: &str) -> Result<()> {
    let mut cfg = load_config(layout);
    let trimmed = api_key.trim();
    cfg.curseforge_api_key = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    save_config(layout, &cfg)
}

/// Maps Deostone's [`ModLoader`] to CurseForge's `modLoaderType` integer ID.
/// (`Forge=1`, `Fabric=4`, `Quilt=5`, `NeoForge=6`).
pub fn curseforge_loader_type(loader: ModLoader) -> Option<u32> {
    match loader {
        ModLoader::Forge => Some(1),
        ModLoader::Fabric => Some(4),
        ModLoader::Quilt => Some(5),
        ModLoader::NeoForge => Some(6),
        ModLoader::Ornithe | ModLoader::Vanilla => None,
    }
}

/// Maps CurseForge's `releaseType` (`1=Release`, `2=Beta`, `3=Alpha`) to Deostone's
/// canonical lowercase version type string (`"release"` / `"beta"` / `"alpha"`).
pub fn curseforge_release_type_str(release_type: u8) -> &'static str {
    match release_type {
        1 => "release",
        2 => "beta",
        _ => "alpha",
    }
}

/// Constructs the official CurseForge browser download URL for mods that block
/// third-party API downloads (`downloadUrl == null`).
pub fn curseforge_manual_download_url(slug: &str, file_id: u64) -> String {
    let clean_slug = slug.trim().trim_matches('/');
    format!("https://www.curseforge.com/minecraft/mc-mods/{clean_slug}/download/{file_id}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurseForgeHash {
    pub value: String,
    /// `1` = SHA-1, `2` = MD5
    pub algo: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurseForgeDependency {
    #[serde(rename = "modId")]
    pub mod_id: u64,
    /// `3` = RequiredDependency, `5` = Incompatible
    #[serde(rename = "relationType")]
    pub relation_type: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurseForgeFile {
    pub id: u64,
    #[serde(rename = "modId")]
    pub mod_id: u64,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    /// `1` = Release, `2` = Beta, `3` = Alpha
    #[serde(rename = "releaseType", default = "default_release_type")]
    pub release_type: u8,
    #[serde(rename = "fileDate", default)]
    pub file_date: String,
    #[serde(rename = "downloadUrl", default)]
    pub download_url: Option<String>,
    #[serde(rename = "gameVersions", default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub hashes: Vec<CurseForgeHash>,
    #[serde(default)]
    pub dependencies: Vec<CurseForgeDependency>,
}

fn default_release_type() -> u8 {
    1
}

impl CurseForgeFile {
    pub fn sha1(&self) -> Option<&str> {
        self.hashes
            .iter()
            .find(|h| h.algo == 1 && !h.value.trim().is_empty())
            .map(|h| h.value.as_str())
    }

    pub fn release_type_str(&self) -> &'static str {
        curseforge_release_type_str(self.release_type)
    }

    pub fn direct_download_url(&self) -> Option<&str> {
        self.download_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Checks whether this file matches `mc_version` and `loader`.
    pub fn matches_game_and_loader(&self, mc_version: &str, loader: ModLoader) -> bool {
        let mc_ok = self.game_versions.iter().any(|v| v == mc_version);
        if !mc_ok {
            return false;
        }
        let Some(loader_tag) = curseforge_loader_tag(loader) else {
            return false;
        };
        let has_any_loader_tag = self.game_versions.iter().any(|v| {
            let low = v.to_ascii_lowercase();
            matches!(
                low.as_str(),
                "fabric" | "quilt" | "neoforge" | "forge"
            )
        });
        if !has_any_loader_tag {
            // Some legacy CurseForge files omit explicit loader strings in `gameVersions`
            // even when returned for a `modLoaderType` query.
            return true;
        }
        self.game_versions
            .iter()
            .any(|v| v.eq_ignore_ascii_case(loader_tag))
    }
}

fn curseforge_loader_tag(loader: ModLoader) -> Option<&'static str> {
    match loader {
        ModLoader::Forge => Some("Forge"),
        ModLoader::Fabric => Some("Fabric"),
        ModLoader::Quilt => Some("Quilt"),
        ModLoader::NeoForge => Some("NeoForge"),
        ModLoader::Ornithe | ModLoader::Vanilla => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurseForgeSearchMod {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(rename = "downloadCount", default)]
    pub download_count: u64,
    #[serde(rename = "latestFiles", default)]
    pub latest_files: Vec<CurseForgeFile>,
}

#[derive(Debug, Deserialize)]
struct CurseForgeListResponse<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct CurseForgeSingleResponse<T> {
    data: T,
}

/// Metadata for a CurseForge mod file whose author disabled third-party API downloads
/// (`downloadUrl == null`), requiring browser download + Downloads-folder auto-import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedCurseForgeDownload {
    pub mod_id: u64,
    pub slug: String,
    pub file_id: u64,
    pub filename: String,
    pub browser_url: String,
    pub expected_sha1: Option<String>,
    pub release_type: String,
    pub display_name: String,
}

/// Outcome of installing a CurseForge mod (and any required dependencies).
#[derive(Debug, Clone, Default)]
pub struct CurseForgeInstallOutcome {
    pub installed_files: Vec<String>,
    pub skipped_existing: usize,
    pub resolved_version_type: Option<String>,
    pub blocked_downloads: Vec<BlockedCurseForgeDownload>,
}

/// Parses a CurseForge `GET /v1/mods/search` JSON response body.
pub fn parse_curseforge_search_response(bytes: &[u8]) -> Result<Vec<CurseForgeSearchMod>> {
    let parsed: CurseForgeListResponse<CurseForgeSearchMod> =
        serde_json::from_slice(bytes)
            .map_err(|e| LaunchError::json("failed to parse CurseForge search response", e))?;
    Ok(parsed.data)
}

/// Parses a CurseForge `GET /v1/mods/{modId}/files` JSON response body.
pub fn parse_curseforge_files_response(bytes: &[u8]) -> Result<Vec<CurseForgeFile>> {
    let parsed: CurseForgeListResponse<CurseForgeFile> = serde_json::from_slice(bytes)
        .map_err(|e| LaunchError::json("failed to parse CurseForge files response", e))?;
    Ok(parsed.data)
}

/// Selects the best compatible CurseForge file for `(mc_version, loader)`, ranking by
/// `releaseType` (`1` Release -> `2` Beta -> `3` Alpha) and newest `fileDate` / `id`.
/// When `strict_channel` is `true` (used for update checks), files outside `channel` are excluded.
pub fn select_best_curseforge_file<'a>(
    files: &'a [CurseForgeFile],
    mc_version: &str,
    loader: ModLoader,
    channel: UpdateChannel,
    strict_channel: bool,
) -> Option<&'a CurseForgeFile> {
    let compatible: Vec<&'a CurseForgeFile> = files
        .iter()
        .filter(|f| f.matches_game_and_loader(mc_version, loader))
        .filter(|f| {
            if strict_channel {
                channel.allows_version_type(f.release_type_str())
            } else {
                true
            }
        })
        .collect();

    if compatible.is_empty() {
        return None;
    }

    // Channel priority order:
    // Release -> prefer 1, then 2, then 3
    // Beta -> prefer 1 or 2 (newest), then 3
    // Alpha -> newest across 1, 2, 3
    let pick_newest = |candidates: &[&'a CurseForgeFile]| -> Option<&'a CurseForgeFile> {
        candidates
            .iter()
            .copied()
            .max_by(|a, b| a.file_date.cmp(&b.file_date).then_with(|| a.id.cmp(&b.id)))
    };

    match channel {
        UpdateChannel::Release => {
            for target_rt in [1u8, 2u8, 3u8] {
                let tier: Vec<&'a CurseForgeFile> = compatible
                    .iter()
                    .copied()
                    .filter(|f| f.release_type == target_rt)
                    .collect();
                if let Some(best) = pick_newest(&tier) {
                    return Some(best);
                }
            }
            pick_newest(&compatible)
        }
        UpdateChannel::Beta => {
            let rel_or_beta: Vec<&'a CurseForgeFile> = compatible
                .iter()
                .copied()
                .filter(|f| f.release_type == 1 || f.release_type == 2)
                .collect();
            if let Some(best) = pick_newest(&rel_or_beta) {
                return Some(best);
            }
            pick_newest(&compatible)
        }
        UpdateChannel::Alpha => pick_newest(&compatible),
    }
}

/// Checks a CurseForge file's `dependencies` for any `relationType == 5` (Incompatible)
/// mod already present in `manifest`.
pub fn find_incompatible_curseforge_mod(
    dependencies: &[CurseForgeDependency],
    manifest: &ModManifest,
) -> Option<(u64, String)> {
    for dep in dependencies {
        if dep.relation_type != CF_RELATION_INCOMPATIBLE {
            continue;
        }
        if let Some(entry) = manifest
            .entries
            .values()
            .find(|e| e.curseforge_mod_id == Some(dep.mod_id))
        {
            return Some((dep.mod_id, entry.filename.clone()));
        }
    }
    None
}

fn build_cf_client() -> Result<Client> {
    Client::builder()
        .user_agent(MODRINTH_USER_AGENT)
        .build()
        .map_err(|e| LaunchError::http("failed to build CurseForge HTTP client", e))
}

/// Searches CurseForge Mods (`gameId=432`, `classId=6`) filtered by `mc_version` and `loader`.
pub async fn search_curseforge_mods(
    api_key: &str,
    query: &str,
    mc_version: &str,
    loader: ModLoader,
) -> Result<Vec<CurseForgeSearchMod>> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(LaunchError::Other(
            "CurseForge API key is not configured.".to_string(),
        ));
    }
    let Some(loader_id) = curseforge_loader_type(loader) else {
        return Err(LaunchError::Other(format!(
            "CurseForge does not support loader '{}'",
            loader.as_str()
        )));
    };

    let client = build_cf_client()?;
    let url = format!("{CURSEFORGE_API_BASE}/mods/search");
    let resp = client
        .get(&url)
        .header("x-api-key", key)
        .header(reqwest::header::ACCEPT, "application/json")
        .query(&[
            ("gameId", CURSEFORGE_MINECRAFT_GAME_ID.to_string()),
            ("classId", CURSEFORGE_MODS_CLASS_ID.to_string()),
            ("gameVersion", mc_version.to_string()),
            ("modLoaderType", loader_id.to_string()),
            ("searchFilter", query.trim().to_string()),
            ("sortField", "2".to_string()),
            ("sortOrder", "desc".to_string()),
            ("pageSize", "25".to_string()),
        ])
        .send()
        .await
        .map_err(|e| LaunchError::http("CurseForge search request failed", e))?
        .error_for_status()
        .map_err(|e| LaunchError::http("CurseForge search returned an error", e))?;

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http("failed to read CurseForge search response", e))?;
    parse_curseforge_search_response(&bytes)
}

/// Fetches a single CurseForge mod's metadata (including its `slug`).
pub async fn fetch_curseforge_mod(api_key: &str, mod_id: u64) -> Result<CurseForgeSearchMod> {
    let client = build_cf_client()?;
    fetch_curseforge_mod_with_client(&client, api_key, mod_id).await
}

async fn fetch_curseforge_mod_with_client(
    client: &Client,
    api_key: &str,
    mod_id: u64,
) -> Result<CurseForgeSearchMod> {
    let url = format!("{CURSEFORGE_API_BASE}/mods/{mod_id}");
    let resp = client
        .get(&url)
        .header("x-api-key", api_key.trim())
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("CurseForge mod lookup failed for {mod_id}"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("CurseForge mod {mod_id} returned an error"), e))?;
    let parsed: CurseForgeSingleResponse<CurseForgeSearchMod> = resp
        .json()
        .await
        .map_err(|e| LaunchError::http(format!("failed to decode CurseForge mod {mod_id}"), e))?;
    Ok(parsed.data)
}

/// Fetches compatible files for a CurseForge mod filtered by `(mc_version, loader)`.
pub async fn fetch_curseforge_mod_files(
    api_key: &str,
    mod_id: u64,
    mc_version: &str,
    loader: ModLoader,
) -> Result<Vec<CurseForgeFile>> {
    let client = build_cf_client()?;
    fetch_curseforge_mod_files_with_client(&client, api_key, mod_id, mc_version, loader).await
}

async fn fetch_curseforge_mod_files_with_client(
    client: &Client,
    api_key: &str,
    mod_id: u64,
    mc_version: &str,
    loader: ModLoader,
) -> Result<Vec<CurseForgeFile>> {
    let Some(loader_id) = curseforge_loader_type(loader) else {
        return Err(LaunchError::Other(format!(
            "CurseForge does not support loader '{}'",
            loader.as_str()
        )));
    };
    let url = format!("{CURSEFORGE_API_BASE}/mods/{mod_id}/files");
    let resp = client
        .get(&url)
        .header("x-api-key", api_key.trim())
        .header(reqwest::header::ACCEPT, "application/json")
        .query(&[
            ("gameVersion", mc_version.to_string()),
            ("modLoaderType", loader_id.to_string()),
            ("pageSize", "50".to_string()),
        ])
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("CurseForge files lookup failed for {mod_id}"), e))?
        .error_for_status()
        .map_err(|e| {
            LaunchError::http(format!("CurseForge files for {mod_id} returned an error"), e)
        })?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http("failed to read CurseForge files response", e))?;
    parse_curseforge_files_response(&bytes)
}

/// Installs a CurseForge mod and recursively resolves any `relationType == 3` required
/// dependencies (with cycle guard) while blocking `relationType == 5` incompatible conflicts.
/// Any file with `downloadUrl == null` is returned in `outcome.blocked_downloads` for
/// browser download + Downloads-folder auto-import.
pub async fn install_curseforge_mod(
    api_key: &str,
    mods_dir: &Path,
    mod_id: u64,
    mc_version: &str,
    loader: ModLoader,
    channel: UpdateChannel,
) -> Result<CurseForgeInstallOutcome> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(LaunchError::Other(
            "CurseForge API key is not configured.".to_string(),
        ));
    }
    fs::create_dir_all(mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;

    let client = build_cf_client()?;
    let mut manifest = load_mod_manifest(mods_dir);
    let mut visited: HashSet<u64> = HashSet::new();
    let mut outcome = CurseForgeInstallOutcome::default();

    install_cf_recursive(
        &client,
        key,
        mods_dir,
        mod_id,
        mc_version,
        loader,
        channel,
        true,
        &mut visited,
        &mut manifest,
        &mut outcome,
    )
    .await?;

    save_mod_manifest(mods_dir, &manifest)?;
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn install_cf_recursive<'a>(
    client: &'a Client,
    api_key: &'a str,
    mods_dir: &'a Path,
    mod_id: u64,
    mc_version: &'a str,
    loader: ModLoader,
    channel: UpdateChannel,
    is_root: bool,
    visited: &'a mut HashSet<u64>,
    manifest: &'a mut ModManifest,
    outcome: &'a mut CurseForgeInstallOutcome,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(async move {
        if !visited.insert(mod_id) {
            return Ok(());
        }

        if !is_root
            && manifest
                .entries
                .values()
                .any(|e| e.curseforge_mod_id == Some(mod_id))
        {
            outcome.skipped_existing += 1;
            return Ok(());
        }

        let mod_info = fetch_curseforge_mod_with_client(client, api_key, mod_id).await?;
        let files =
            fetch_curseforge_mod_files_with_client(client, api_key, mod_id, mc_version, loader)
                .await?;
        let Some(chosen) =
            select_best_curseforge_file(&files, mc_version, loader, channel, false)
        else {
            return Err(LaunchError::VersionNotFound(format!(
                "CurseForge mod '{}' ({mod_id}) for {mc_version} ({})",
                mod_info.name,
                loader.as_str()
            )));
        };

        if let Some((conflict_id, conflict_file)) =
            find_incompatible_curseforge_mod(&chosen.dependencies, manifest)
        {
            return Err(LaunchError::Other(format!(
                "Incompatible CurseForge mod conflict: '{}' conflicts with already installed '{}' (modId {conflict_id})",
                mod_info.name, conflict_file
            )));
        }

        for dep in &chosen.dependencies {
            if dep.relation_type == CF_RELATION_REQUIRED {
                install_cf_recursive(
                    client,
                    api_key,
                    mods_dir,
                    dep.mod_id,
                    mc_version,
                    loader,
                    channel,
                    false,
                    visited,
                    manifest,
                    outcome,
                )
                .await?;
            }
        }

        let release_str = chosen.release_type_str().to_string();
        if is_root {
            outcome.resolved_version_type = Some(release_str.clone());
        }

        let Some(download_url) = chosen.direct_download_url() else {
            let slug = if !mod_info.slug.trim().is_empty() {
                mod_info.slug.clone()
            } else {
                mod_id.to_string()
            };
            outcome.blocked_downloads.push(BlockedCurseForgeDownload {
                mod_id,
                slug: slug.clone(),
                file_id: chosen.id,
                filename: chosen.file_name.clone(),
                browser_url: curseforge_manual_download_url(&slug, chosen.id),
                expected_sha1: chosen.sha1().map(String::from),
                release_type: release_str,
                display_name: chosen.display_name.clone(),
            });
            return Ok(());
        };

        let bytes = download_cf_file_bytes(client, download_url, chosen, mods_dir).await?;
        let dest = mods_dir.join(&chosen.file_name);
        write_atomic(&dest, &bytes).await?;

        let entry = build_curseforge_manifest_entry(
            &chosen.file_name,
            mod_id,
            Some(mod_info.slug.clone()),
            chosen.id,
            &chosen.display_name,
            &release_str,
            &bytes,
        );
        manifest
            .entries
            .insert(mod_manifest_key(&chosen.file_name), entry);
        outcome.installed_files.push(chosen.file_name.clone());

        Ok(())
    })
}

pub(crate) async fn download_cf_file_bytes(
    client: &Client,
    url: &str,
    file: &CurseForgeFile,
    mods_dir: &Path,
) -> Result<Vec<u8>> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {url}"), e))?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading {url}"), e))?;

    if let Some(expected_sha1) = file.sha1() {
        let actual = sha1_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected_sha1) {
            return Err(LaunchError::Sha1Mismatch {
                path: mods_dir.join(&file.file_name),
                expected: expected_sha1.to_string(),
                actual,
            });
        }
    }
    Ok(bytes.to_vec())
}

pub(crate) fn build_curseforge_manifest_entry(
    filename: &str,
    mod_id: u64,
    slug: Option<String>,
    file_id: u64,
    display_name: &str,
    release_type: &str,
    bytes: &[u8],
) -> ModManifestEntry {
    ModManifestEntry {
        filename: filename.to_string(),
        project_id: format!("cf:{mod_id}"),
        slug: slug.filter(|s| !s.trim().is_empty()),
        version_id: file_id.to_string(),
        version_number: if display_name.trim().is_empty() {
            filename.to_string()
        } else {
            display_name.to_string()
        },
        version_type: release_type.to_string(),
        sha512: Some(sha512_hex(bytes)),
        sha256: sha256_hex(bytes),
        sha1: Some(sha1_hex(bytes)),
        source: Some("curseforge".to_string()),
        curseforge_mod_id: Some(mod_id),
        curseforge_file_id: Some(file_id),
        origin: Some(ModOrigin::Personal),
        download_url: None,
        client_side: None,
        server_side: None,
    }
}

/// Resolves the user's `Downloads` directory for blocked CurseForge auto-import.
pub fn user_downloads_dir() -> Option<PathBuf> {
    dirs::download_dir()
}

/// Checks `downloads_dir` once for `pending.filename`. If present, complete (not partial),
/// and matching `expected_sha1` (when provided), moves it into `mods_dir` and registers it
/// in `.deostone-mod-manifest.json`.
pub fn try_import_downloaded_curseforge_file(
    downloads_dir: &Path,
    mods_dir: &Path,
    pending: &BlockedCurseForgeDownload,
) -> Result<Option<PathBuf>> {
    let candidate = downloads_dir.join(&pending.filename);
    if !candidate.is_file() {
        return Ok(None);
    }

    // Avoid importing while Chrome/Edge/Firefox still holds a sidecar partial file.
    for ext in [".crdownload", ".part", ".tmp"] {
        let partial = downloads_dir.join(format!("{}{ext}", pending.filename));
        if partial.exists() {
            return Ok(None);
        }
    }

    let Ok(bytes) = fs::read(&candidate) else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }

    if let Some(ref expected) = pending.expected_sha1 {
        let actual = sha1_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            // File may still be flushing to disk; keep polling rather than failing immediately.
            return Ok(None);
        }
    }

    fs::create_dir_all(mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;
    let dest = mods_dir.join(&pending.filename);
    fs::write(&dest, &bytes)
        .map_err(|e| LaunchError::io(format!("failed to write {}", dest.display()), e))?;
    let _ = fs::remove_file(&candidate);

    let mut manifest = load_mod_manifest(mods_dir);
    let entry = build_curseforge_manifest_entry(
        &pending.filename,
        pending.mod_id,
        Some(pending.slug.clone()),
        pending.file_id,
        &pending.display_name,
        &pending.release_type,
        &bytes,
    );
    manifest
        .entries
        .insert(mod_manifest_key(&pending.filename), entry);
    save_mod_manifest(mods_dir, &manifest)?;

    Ok(Some(dest))
}

/// Polls `downloads_dir` until `pending.filename` appears and is imported into `mods_dir`,
/// or `cancel` is set (`Ok(None)`), or `timeout` elapses (`Err`).
pub async fn poll_and_import_curseforge_download(
    downloads_dir: PathBuf,
    mods_dir: PathBuf,
    pending: BlockedCurseForgeDownload,
    cancel: Arc<AtomicBool>,
    poll_interval: Duration,
    timeout: Duration,
) -> Result<Option<PathBuf>> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if let Some(imported) =
            try_import_downloaded_curseforge_file(&downloads_dir, &mods_dir, &pending)?
        {
            return Ok(Some(imported));
        }
        if Instant::now() >= deadline {
            return Err(LaunchError::Other(format!(
                "Timed out waiting for '{}' in Downloads",
                pending.filename
            )));
        }
        tokio::time::sleep(poll_interval).await;
    }
}

/// Checks CurseForge for updates to installed, unlocked CurseForge mods tracked in `mods_dir`'s
/// unified manifest. Returns `BTreeMap<installed_sha1, (CurseForgeFile, mod_id, Option<slug>)>`.
pub async fn check_curseforge_mod_updates(
    api_key: &str,
    installed: &[crate::mod_manager::InstalledMod],
    mods_dir: &Path,
    mc_version: &str,
    loader: ModLoader,
    channel: UpdateChannel,
    locked_mods: &[String],
) -> Result<BTreeMap<String, (CurseForgeFile, u64, Option<String>)>> {
    let key = api_key.trim();
    if key.is_empty() || curseforge_loader_type(loader).is_none() {
        return Ok(BTreeMap::new());
    }

    let manifest = load_mod_manifest(mods_dir);
    let client = build_cf_client()?;
    let mut updates = BTreeMap::new();

    for item in installed {
        if crate::instances::is_mod_locked(locked_mods, &item.filename) {
            continue;
        }
        let mkey = mod_manifest_key(&item.filename);
        let Some(entry) = manifest.entries.get(&mkey) else {
            continue;
        };
        if entry.source.as_deref() != Some("curseforge") && entry.curseforge_mod_id.is_none() {
            continue;
        }
        let Some(mod_id) = entry.curseforge_mod_id else {
            continue;
        };

        let Ok(files) =
            fetch_curseforge_mod_files_with_client(&client, key, mod_id, mc_version, loader).await
        else {
            continue;
        };
        let Some(best) = select_best_curseforge_file(&files, mc_version, loader, channel, true)
        else {
            continue;
        };

        let same_file = entry.curseforge_file_id == Some(best.id)
            || best
                .sha1()
                .is_some_and(|h| h.eq_ignore_ascii_case(&item.sha1));
        if same_file {
            continue;
        }

        updates.insert(
            item.sha1.to_ascii_lowercase(),
            (best.clone(), mod_id, entry.slug.clone()),
        );
    }

    Ok(updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_curseforge_search_json_and_ranks_release_types() {
        let json = br#"{
            "data": [
                {
                    "id": 394468,
                    "slug": "sodium",
                    "name": "Sodium",
                    "summary": "Modern rendering engine",
                    "downloadCount": 42000000,
                    "latestFiles": [
                        {
                            "id": 1001,
                            "modId": 394468,
                            "displayName": "sodium-0.9.1-alpha.1",
                            "fileName": "sodium-0.9.1-alpha.1.jar",
                            "releaseType": 3,
                            "fileDate": "2026-04-03T12:00:00Z",
                            "downloadUrl": "https://edge.forgecdn.net/files/sodium-alpha.jar",
                            "gameVersions": ["26.4", "Fabric"],
                            "hashes": [{ "value": "aaa", "algo": 1 }],
                            "dependencies": []
                        },
                        {
                            "id": 1002,
                            "modId": 394468,
                            "displayName": "sodium-0.9.0",
                            "fileName": "sodium-0.9.0.jar",
                            "releaseType": 1,
                            "fileDate": "2026-04-01T12:00:00Z",
                            "downloadUrl": "https://edge.forgecdn.net/files/sodium-release.jar",
                            "gameVersions": ["26.4", "Fabric"],
                            "hashes": [{ "value": "bbb", "algo": 1 }],
                            "dependencies": [{ "modId": 306612, "relationType": 3 }]
                        },
                        {
                            "id": 1003,
                            "modId": 394468,
                            "displayName": "sodium-0.9.1-beta.1",
                            "fileName": "sodium-0.9.1-beta.1.jar",
                            "releaseType": 2,
                            "fileDate": "2026-04-02T12:00:00Z",
                            "downloadUrl": null,
                            "gameVersions": ["26.4", "Fabric"],
                            "hashes": [{ "value": "ccc", "algo": 1 }],
                            "dependencies": []
                        }
                    ]
                }
            ]
        }"#;

        let mods = parse_curseforge_search_response(json).unwrap();
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].id, 394468);
        assert_eq!(mods[0].slug, "sodium");
        assert_eq!(mods[0].latest_files.len(), 3);

        // Release channel prefers releaseType=1 even if beta/alpha have newer dates.
        let rel = select_best_curseforge_file(
            &mods[0].latest_files,
            "26.4",
            ModLoader::Fabric,
            UpdateChannel::Release,
            false,
        )
        .unwrap();
        assert_eq!(rel.id, 1002);
        assert_eq!(rel.release_type_str(), "release");

        // Beta channel picks newest across Release+Beta (id 1003).
        let beta = select_best_curseforge_file(
            &mods[0].latest_files,
            "26.4",
            ModLoader::Fabric,
            UpdateChannel::Beta,
            false,
        )
        .unwrap();
        assert_eq!(beta.id, 1003);
        assert_eq!(beta.release_type_str(), "beta");
        assert!(beta.direct_download_url().is_none());

        // Alpha channel picks newest across all (id 1001).
        let alpha = select_best_curseforge_file(
            &mods[0].latest_files,
            "26.4",
            ModLoader::Fabric,
            UpdateChannel::Alpha,
            false,
        )
        .unwrap();
        assert_eq!(alpha.id, 1001);
        assert_eq!(alpha.release_type_str(), "alpha");
    }

    #[test]
    fn generates_blocked_download_fallback_url_and_auto_imports() {
        let url = curseforge_manual_download_url("jei", 543210);
        assert_eq!(
            url,
            "https://www.curseforge.com/minecraft/mc-mods/jei/download/543210"
        );

        let root = std::env::temp_dir().join(format!(
            "deostone-cf-import-test-{}",
            uuid::Uuid::new_v4()
        ));
        let dl_dir = root.join("Downloads");
        let mods_dir = root.join("mods");
        fs::create_dir_all(&dl_dir).unwrap();
        fs::create_dir_all(&mods_dir).unwrap();

        let payload = b"fake-curseforge-jar-content";
        let expected_sha1 = sha1_hex(payload);
        let pending = BlockedCurseForgeDownload {
            mod_id: 238222,
            slug: "jei".into(),
            file_id: 543210,
            filename: "jei-26.4-fabric.jar".into(),
            browser_url: url,
            expected_sha1: Some(expected_sha1.clone()),
            release_type: "release".into(),
            display_name: "jei-26.4-fabric.jar".into(),
        };

        // Not present yet -> Ok(None)
        assert!(
            try_import_downloaded_curseforge_file(&dl_dir, &mods_dir, &pending)
                .unwrap()
                .is_none()
        );

        // Place file in Downloads -> auto-imports, verifies SHA-1, removes from Downloads, registers manifest
        let dl_file = dl_dir.join(&pending.filename);
        fs::write(&dl_file, payload).unwrap();
        let imported = try_import_downloaded_curseforge_file(&dl_dir, &mods_dir, &pending)
            .unwrap()
            .unwrap();
        assert_eq!(imported, mods_dir.join(&pending.filename));
        assert!(imported.is_file());
        assert!(!dl_file.exists());

        let manifest = load_mod_manifest(&mods_dir);
        let entry = manifest
            .entries
            .get(&mod_manifest_key(&pending.filename))
            .unwrap();
        assert_eq!(entry.source.as_deref(), Some("curseforge"));
        assert_eq!(entry.curseforge_mod_id, Some(238222));
        assert_eq!(entry.curseforge_file_id, Some(543210));
        assert_eq!(entry.sha1.as_deref(), Some(expected_sha1.as_str()));
        assert_eq!(entry.sha256, sha256_hex(payload));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unified_manifest_serialization_roundtrip_and_backcompat() {
        // Legacy entry without `source` / `curseforge_mod_id` / `curseforge_file_id` still parses.
        let legacy_json = r#"{
            "entries": {
                "sodium.jar": {
                    "filename": "sodium.jar",
                    "project_id": "AANobbMI",
                    "version_id": "v1",
                    "version_number": "0.9.0",
                    "version_type": "release",
                    "sha256": "abc"
                }
            }
        }"#;
        let parsed: ModManifest = serde_json::from_str(legacy_json).unwrap();
        let legacy = parsed.entries.get("sodium.jar").unwrap();
        assert_eq!(legacy.source, None);
        assert_eq!(legacy.curseforge_mod_id, None);
        assert_eq!(legacy.curseforge_file_id, None);

        // Unified entry round-trips cleanly.
        let cf_entry = build_curseforge_manifest_entry(
            "jei.jar",
            238222,
            Some("jei".into()),
            999,
            "JEI 19",
            "beta",
            b"bytes",
        );
        let mut m = ModManifest::default();
        m.entries.insert("jei.jar".into(), cf_entry);
        let serialized = serde_json::to_string(&m).unwrap();
        assert!(serialized.contains(r#""source":"curseforge""#));
        assert!(serialized.contains(r#""curseforge_mod_id":238222"#));
        assert!(serialized.contains(r#""curseforge_file_id":999"#));
        let roundtrip: ModManifest = serde_json::from_str(&serialized).unwrap();
        assert_eq!(roundtrip, m);
    }
}
