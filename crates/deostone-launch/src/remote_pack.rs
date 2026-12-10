use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};

use crate::downloader::{sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::instances::{
    InstanceMetadata, ModLoader, instance_meta_path, save_instance_metadata,
};
use crate::mod_manager::{
    MODRINTH_USER_AGENT, ModManifestEntry, ModOrigin, is_managed_deostone_client_filename,
    load_mod_manifest, mod_manifest_key, save_mod_manifest, scan_installed_mods,
};
use crate::mods::{sha256_hex, sha512_hex};

/// Default filename suggested when exporting an SMP pack manifest.
pub const REMOTE_PACK_FILENAME: &str = "deostone-pack.json";

/// Short timeout for fetching `deostone-pack.json` so offline/unreachable hosts never block launch.
const MANIFEST_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MANIFEST_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const ASSET_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);

fn default_true() -> bool {
    true
}

mod serde_loader_lowercase {
    use crate::instances::ModLoader;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(loader: &ModLoader, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let label = match loader {
            ModLoader::Fabric => "fabric",
            ModLoader::NeoForge => "neoforge",
            ModLoader::Quilt => "quilt",
            ModLoader::Ornithe => "ornithe",
            ModLoader::Forge => "forge",
            ModLoader::Vanilla => "vanilla",
        };
        serializer.serialize_str(label)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<ModLoader, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "fabric" => Ok(ModLoader::Fabric),
            "neoforge" | "neo-forge" => Ok(ModLoader::NeoForge),
            "quilt" => Ok(ModLoader::Quilt),
            "ornithe" => Ok(ModLoader::Ornithe),
            "forge" => Ok(ModLoader::Forge),
            "vanilla" => Ok(ModLoader::Vanilla),
            other => Err(serde::de::Error::custom(format!(
                "unsupported pack loader '{other}' (expected fabric, neoforge, quilt, or ornithe)"
            ))),
        }
    }
}

/// Overwrite policy for optional config files distributed via `deostone-pack.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigOverwritePolicy {
    /// Only write the config file if it does not already exist in the instance.
    #[default]
    IfMissing,
    /// Non-destructively merge missing keys into an existing config file without
    /// overwriting existing user values or touching `options.txt` / keybinds.
    MergeKeys,
}

/// Single mod entry inside `deostone-pack.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePackMod {
    pub filename: String,
    pub url: String,
    pub sha512: String,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mod_id: Option<String>,
}

/// Optional config file entry inside `deostone-pack.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePackConfig {
    pub relative_path: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub overwrite_policy: ConfigOverwritePolicy,
}

/// Static JSON schema (`deostone-pack.json`) hosted on GitHub Pages, S3, or any static URL
/// for single-link private SMP delta-sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePackManifest {
    pub name: String,
    pub pack_version: String,
    pub mc_version: String,
    #[serde(with = "serde_loader_lowercase")]
    pub loader: ModLoader,
    pub loader_version: String,
    #[serde(default)]
    pub mods: Vec<RemotePackMod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configs: Vec<RemotePackConfig>,
}

/// Summary returned by [`sync_remote_pack`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemotePackSyncReport {
    pub pack_name: Option<String>,
    pub pack_version: Option<String>,
    pub added_or_updated_mods: Vec<String>,
    pub removed_mods: Vec<String>,
    pub unchanged_mods: Vec<String>,
    pub configs_applied: usize,
    pub configs_skipped: usize,
    /// `true` when the manifest URL was offline/unreachable and launch should proceed
    /// with existing local mods.
    pub offline_fallback: bool,
    pub warnings: Vec<String>,
}

/// Summary returned by [`export_smp_pack_manifest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPackReport {
    pub output_path: PathBuf,
    pub manifest: RemotePackManifest,
    pub exported_mod_count: usize,
    pub skipped_managed_mods: Vec<String>,
    pub skipped_excluded_mods: Vec<String>,
    pub skipped_local_mods: Vec<String>,
}

fn validate_http_url(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw.trim())
        .map_err(|e| LaunchError::Other(format!("invalid remote URL '{}': {e}", raw.trim())))?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed),
        scheme => Err(LaunchError::Other(format!(
            "unsupported URL scheme '{scheme}' (expected http or https)"
        ))),
    }
}

/// Validates a mod filename from a remote pack manifest.
/// Must be a plain `.jar` filename with no directory separators or traversal segments.
pub fn validate_pack_mod_filename(filename: &str) -> Result<String> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains(':')
    {
        return Err(LaunchError::Other(format!(
            "unsafe mod filename in pack manifest: '{filename}'"
        )));
    }
    if !trimmed.to_ascii_lowercase().ends_with(".jar") {
        return Err(LaunchError::Other(format!(
            "pack mod filename must end with .jar: '{filename}'"
        )));
    }
    if is_managed_deostone_client_filename(trimmed) {
        return Err(LaunchError::Other(format!(
            "pack manifest cannot override Deostone's managed client mod: '{filename}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates a config `relative_path` from `deostone-pack.json`.
/// Rejects path traversal, absolute paths, `options.txt`, `optionsof.txt`, `instance.json`,
/// `servers.dat`, and `.deostone*` internal files.
pub fn validate_pack_config_relative_path(relative_path: &str) -> Result<PathBuf> {
    let normalized = relative_path.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return Err(LaunchError::Other(format!(
            "invalid config relative_path '{relative_path}'"
        )));
    }
    let path = Path::new(&normalized);
    let mut clean = PathBuf::new();
    let mut components = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.contains(':') || s.is_empty() {
                    return Err(LaunchError::Other(format!(
                        "invalid config path segment '{s}' in '{relative_path}'"
                    )));
                }
                components.push(s.to_ascii_lowercase());
                clean.push(seg);
            }
            _ => {
                return Err(LaunchError::Other(format!(
                    "unsafe config relative_path '{relative_path}'"
                )));
            }
        }
    }
    if components.is_empty() {
        return Err(LaunchError::Other(format!(
            "empty config relative_path '{relative_path}'"
        )));
    }
    let first = components[0].as_str();
    let last = components.last().map(String::as_str).unwrap_or("");
    if first == "options.txt"
        || first == "optionsof.txt"
        || first == "instance.json"
        || first == "servers.dat"
        || first == "mods"
        || first.starts_with(".deostone")
        || last == "options.txt"
        || last == "optionsof.txt"
        || last.starts_with(".deostone")
    {
        return Err(LaunchError::Other(format!(
            "protected file cannot be modified by remote pack config: '{relative_path}'"
        )));
    }
    Ok(clean)
}

fn build_pack_client(timeout: Duration) -> Result<Client> {
    Client::builder()
        .user_agent(MODRINTH_USER_AGENT)
        .connect_timeout(MANIFEST_CONNECT_TIMEOUT)
        .timeout(timeout)
        .build()
        .map_err(|e| LaunchError::http("failed to build remote pack HTTP client", e))
}

/// Parses a `deostone-pack.json` payload into [`RemotePackManifest`].
pub fn parse_remote_pack_manifest(json_str: &str) -> Result<RemotePackManifest> {
    let manifest: RemotePackManifest = serde_json::from_str(json_str)
        .map_err(|e| LaunchError::json("failed to parse deostone-pack.json", e))?;
    if manifest.name.trim().is_empty() {
        return Err(LaunchError::MissingField("pack manifest 'name'".to_string()));
    }
    if manifest.pack_version.trim().is_empty() {
        return Err(LaunchError::MissingField(
            "pack manifest 'pack_version'".to_string(),
        ));
    }
    Ok(manifest)
}

/// Synchronizes `instance_dir` against a remote `deostone-pack.json` URL.
///
/// - Uses a short timeout; if the host is offline or unreachable, returns
///   `Ok(RemotePackSyncReport { offline_fallback: true, .. })` so launch proceeds normally.
/// - Computes SHA-512 delta against `"pack"` mods ONLY:
///   - Downloads added/updated `"pack"` JARs (verifying `sha512`).
///   - Removes dropped `"pack"` JARs.
///   - NEVER touches, deletes, or overwrites `"personal"` or `"managed"` mods or `options.txt`.
/// - Applies `configs` strictly according to `overwrite_policy`.
pub async fn sync_remote_pack(instance_dir: &Path, url: &str) -> Result<RemotePackSyncReport> {
    sync_remote_pack_with_timeout(instance_dir, url, MANIFEST_FETCH_TIMEOUT).await
}

/// Same as [`sync_remote_pack`] with a configurable manifest fetch timeout (useful for tests).
pub async fn sync_remote_pack_with_timeout(
    instance_dir: &Path,
    url: &str,
    manifest_timeout: Duration,
) -> Result<RemotePackSyncReport> {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return Ok(RemotePackSyncReport::default());
    }

    let parsed_url = match validate_http_url(trimmed_url) {
        Ok(u) => u,
        Err(err) => {
            return Ok(RemotePackSyncReport {
                offline_fallback: true,
                warnings: vec![format!("Remote pack URL skipped: {err}")],
                ..Default::default()
            });
        }
    };

    let fetch_client = build_pack_client(manifest_timeout)?;
    let response = match fetch_client.get(parsed_url.clone()).send().await {
        Ok(resp) => resp,
        Err(err) => {
            return Ok(RemotePackSyncReport {
                offline_fallback: true,
                warnings: vec![format!(
                    "Remote pack manifest unreachable ({}); launching with existing local mods",
                    err
                )],
                ..Default::default()
            });
        }
    };

    if !response.status().is_success() {
        return Ok(RemotePackSyncReport {
            offline_fallback: true,
            warnings: vec![format!(
                "Remote pack manifest returned HTTP {}; launching with existing local mods",
                response.status().as_u16()
            )],
            ..Default::default()
        });
    }

    let body = match response.text().await {
        Ok(text) => text,
        Err(err) => {
            return Ok(RemotePackSyncReport {
                offline_fallback: true,
                warnings: vec![format!(
                    "Failed reading remote pack manifest ({}); launching with existing local mods",
                    err
                )],
                ..Default::default()
            });
        }
    };

    let manifest = parse_remote_pack_manifest(&body)?;
    let download_client = build_pack_client(ASSET_DOWNLOAD_TIMEOUT)?;
    apply_remote_pack_manifest(&download_client, instance_dir, &manifest).await
}

/// Applies an already-parsed [`RemotePackManifest`] to `instance_dir` using `client` for
/// downloading added/updated `"pack"` mods and configs.
pub async fn apply_remote_pack_manifest(
    client: &Client,
    instance_dir: &Path,
    manifest: &RemotePackManifest,
) -> Result<RemotePackSyncReport> {
    let mods_dir = instance_dir.join("mods");
    tokio::fs::create_dir_all(&mods_dir)
        .await
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;

    let mut report = RemotePackSyncReport {
        pack_name: Some(manifest.name.clone()),
        pack_version: Some(manifest.pack_version.clone()),
        ..Default::default()
    };

    let mut mod_manifest = load_mod_manifest(&mods_dir);
    let installed_on_disk = scan_installed_mods(&mods_dir)?;

    // Build lookup of on-disk files by canonical lowercase key -> (actual_filename, sha512)
    let mut disk_by_key: HashMap<String, (String, PathBuf, String)> = HashMap::new();
    for item in &installed_on_disk {
        let key = mod_manifest_key(&item.filename);
        let file_sha512 = if let Some(ref h) = item.sha512 {
            h.to_ascii_lowercase()
        } else if let Ok(bytes) = fs::read(&item.path) {
            sha512_hex(&bytes)
        } else {
            String::new()
        };
        disk_by_key.insert(key, (item.filename.clone(), item.path.clone(), file_sha512));
    }

    // Collect protected personal & managed mod keys and sha512s.
    // Any mod on disk that is NOT explicitly tagged `ModOrigin::Pack` is protected.
    let mut protected_keys: HashSet<String> = HashSet::new();
    let mut protected_sha512s: HashSet<String> = HashSet::new();
    let mut existing_pack_by_sha512: HashMap<String, String> = HashMap::new(); // sha512 -> manifest_key

    for (key, (actual_name, _, file_sha512)) in &disk_by_key {
        let origin = if is_managed_deostone_client_filename(actual_name) {
            ModOrigin::Managed
        } else {
            mod_manifest
                .entries
                .get(key)
                .map(ModManifestEntry::effective_origin)
                .unwrap_or(ModOrigin::Personal)
        };
        if origin == ModOrigin::Pack {
            if !file_sha512.is_empty() {
                existing_pack_by_sha512.insert(file_sha512.clone(), key.clone());
            }
        } else {
            protected_keys.insert(key.clone());
            if !file_sha512.is_empty() {
                protected_sha512s.insert(file_sha512.clone());
            }
        }
    }

    let mut desired_sha512s: HashSet<String> = HashSet::new();
    let mut desired_keys: HashSet<String> = HashSet::new();

    for pack_mod in &manifest.mods {
        let clean_name = match validate_pack_mod_filename(&pack_mod.filename) {
            Ok(name) => name,
            Err(err) => {
                report.warnings.push(err.to_string());
                continue;
            }
        };
        let expected_sha512 = pack_mod.sha512.trim().to_ascii_lowercase();
        if expected_sha512.len() != 128 || !expected_sha512.chars().all(|c| c.is_ascii_hexdigit()) {
            report.warnings.push(format!(
                "Skipped pack mod '{clean_name}': invalid SHA-512 hash"
            ));
            continue;
        }
        let key = mod_manifest_key(&clean_name);
        desired_sha512s.insert(expected_sha512.clone());
        desired_keys.insert(key.clone());

        // Never overwrite or touch a personal or managed mod.
        if protected_keys.contains(&key) || protected_sha512s.contains(&expected_sha512) {
            report.warnings.push(format!(
                "Kept existing personal/managed mod '{clean_name}' untouched"
            ));
            report.unchanged_mods.push(clean_name);
            continue;
        }

        // Already installed as a pack mod with matching SHA-512?
        if existing_pack_by_sha512.contains_key(&expected_sha512) {
            report.unchanged_mods.push(clean_name);
            continue;
        }

        // Download and verify SHA-512.
        let mod_url = match validate_http_url(&pack_mod.url) {
            Ok(u) => u,
            Err(err) => {
                if pack_mod.required {
                    return Err(err);
                }
                report.warnings.push(format!("Skipped optional mod '{clean_name}': {err}"));
                continue;
            }
        };

        let bytes = match download_bytes_checked(client, &mod_url).await {
            Ok(b) => b,
            Err(err) => {
                if pack_mod.required {
                    return Err(LaunchError::Other(format!(
                        "failed to download required pack mod '{clean_name}': {err}"
                    )));
                }
                report.warnings.push(format!(
                    "Skipped optional pack mod '{clean_name}': {err}"
                ));
                continue;
            }
        };

        let actual_sha512 = sha512_hex(&bytes);
        if !actual_sha512.eq_ignore_ascii_case(&expected_sha512) {
            let msg = format!(
                "SHA-512 mismatch for pack mod '{clean_name}': expected {expected_sha512}, got {actual_sha512}"
            );
            if pack_mod.required {
                return Err(LaunchError::Other(msg));
            }
            report.warnings.push(msg);
            continue;
        }

        let dest = mods_dir.join(&clean_name);
        write_atomic(&dest, &bytes).await?;

        let entry = ModManifestEntry {
            filename: clean_name.clone(),
            project_id: pack_mod
                .mod_id
                .clone()
                .unwrap_or_else(|| manifest.name.clone()),
            slug: pack_mod.mod_id.clone(),
            version_id: manifest.pack_version.clone(),
            version_number: manifest.pack_version.clone(),
            version_type: "release".to_string(),
            sha512: Some(actual_sha512),
            sha256: sha256_hex(&bytes),
            sha1: Some(sha1_hex(&bytes)),
            source: Some("pack".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Pack),
            download_url: Some(pack_mod.url.clone()),
            client_side: None,
            server_side: None,
        };
        mod_manifest.entries.insert(key, entry);
        report.added_or_updated_mods.push(clean_name);
    }

    // Remove dropped `"pack"` mods ONLY (never touch `"personal"` or `"managed"`).
    let dropped_keys: Vec<(String, String)> = mod_manifest
        .entries
        .iter()
        .filter(|(key, entry)| {
            if entry.effective_origin() != ModOrigin::Pack {
                return false;
            }
            if protected_keys.contains(*key) {
                return false;
            }
            let entry_sha512 = entry
                .sha512
                .as_deref()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            !desired_keys.contains(*key)
                && (entry_sha512.is_empty() || !desired_sha512s.contains(&entry_sha512))
        })
        .map(|(k, e)| (k.clone(), e.filename.clone()))
        .collect();

    for (key, filename) in dropped_keys {
        if is_managed_deostone_client_filename(&filename) {
            continue;
        }
        let enabled_path = mods_dir.join(&filename);
        let disabled_path = mods_dir.join(format!("{filename}.disabled"));
        if enabled_path.is_file() {
            let _ = tokio::fs::remove_file(&enabled_path).await;
        }
        if disabled_path.is_file() {
            let _ = tokio::fs::remove_file(&disabled_path).await;
        }
        mod_manifest.entries.remove(&key);
        report.removed_mods.push(filename);
    }

    save_mod_manifest(&mods_dir, &mod_manifest)?;

    // Apply optional configs strictly according to `overwrite_policy`.
    for cfg in &manifest.configs {
        let rel = match validate_pack_config_relative_path(&cfg.relative_path) {
            Ok(p) => p,
            Err(err) => {
                report.warnings.push(err.to_string());
                report.configs_skipped += 1;
                continue;
            }
        };
        let dest = instance_dir.join(&rel);
        let exists = dest.is_file();

        if exists && cfg.overwrite_policy == ConfigOverwritePolicy::IfMissing {
            report.configs_skipped += 1;
            continue;
        }

        let cfg_url = match validate_http_url(&cfg.url) {
            Ok(u) => u,
            Err(err) => {
                report.warnings.push(format!(
                    "Skipped config '{}': {err}",
                    cfg.relative_path
                ));
                report.configs_skipped += 1;
                continue;
            }
        };

        let bytes = match download_bytes_checked(client, &cfg_url).await {
            Ok(b) => b,
            Err(err) => {
                report.warnings.push(format!(
                    "Skipped config '{}': {err}",
                    cfg.relative_path
                ));
                report.configs_skipped += 1;
                continue;
            }
        };

        let expected_sha256 = cfg.sha256.trim().to_ascii_lowercase();
        let actual_sha256 = sha256_hex(&bytes);
        if !expected_sha256.is_empty() && !actual_sha256.eq_ignore_ascii_case(&expected_sha256) {
            report.warnings.push(format!(
                "Skipped config '{}': SHA-256 mismatch (expected {expected_sha256}, got {actual_sha256})",
                cfg.relative_path
            ));
            report.configs_skipped += 1;
            continue;
        }

        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }

        if !exists {
            write_atomic(&dest, &bytes).await?;
            report.configs_applied += 1;
        } else {
            // MergeKeys on existing file: non-destructive key merge preserving user values.
            match merge_config_keys_non_destructive(&dest, &bytes).await {
                Ok(true) => report.configs_applied += 1,
                Ok(false) => report.configs_skipped += 1,
                Err(err) => {
                    report.warnings.push(format!(
                        "Could not merge config '{}': {err}",
                        cfg.relative_path
                    ));
                    report.configs_skipped += 1;
                }
            }
        }
    }

    // Update `last_synced_pack_version` in `instance.json` if present.
    let meta_path = instance_meta_path(instance_dir);
    if meta_path.is_file() {
        if let Ok(raw) = fs::read(&meta_path) {
            if let Ok(mut meta) = serde_json::from_slice::<InstanceMetadata>(&raw) {
                if meta.last_synced_pack_version.as_deref() != Some(manifest.pack_version.as_str())
                {
                    meta.last_synced_pack_version = Some(manifest.pack_version.clone());
                    let _ = save_instance_metadata(instance_dir, &meta);
                }
            }
        }
    }

    Ok(report)
}

async fn download_bytes_checked(client: &Client, url: &Url) -> Result<Vec<u8>> {
    let resp = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("failed to download {url}"), e))?;
    if !resp.status().is_success() {
        return Err(LaunchError::Other(format!(
            "HTTP {} downloading {url}",
            resp.status().as_u16()
        )));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading body from {url}"), e))?;
    Ok(bytes.to_vec())
}

async fn merge_config_keys_non_destructive(dest: &Path, remote_bytes: &[u8]) -> Result<bool> {
    let existing_bytes = tokio::fs::read(dest)
        .await
        .map_err(|e| LaunchError::io(format!("failed to read {}", dest.display()), e))?;

    let is_json = dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));

    if is_json {
        let mut local_val: serde_json::Value = serde_json::from_slice(&existing_bytes)
            .map_err(|e| LaunchError::json("existing JSON config invalid", e))?;
        let remote_val: serde_json::Value = serde_json::from_slice(remote_bytes)
            .map_err(|e| LaunchError::json("remote JSON config invalid", e))?;
        let changed = merge_json_missing_keys(&mut local_val, &remote_val);
        if changed {
            let out = serde_json::to_vec_pretty(&local_val)
                .map_err(|e| LaunchError::json("failed serializing merged JSON config", e))?;
            write_atomic(dest, &out).await?;
        }
        return Ok(changed);
    }

    let existing_text = String::from_utf8_lossy(&existing_bytes);
    let remote_text = String::from_utf8_lossy(remote_bytes);

    let mut existing_keys: HashSet<String> = HashSet::new();
    for line in existing_text.lines() {
        if let Some(k) = extract_kv_key(line) {
            existing_keys.insert(k);
        }
    }

    let mut additions = Vec::new();
    for line in remote_text.lines() {
        let Some(k) = extract_kv_key(line) else {
            continue;
        };
        if k.starts_with("key_") || k.starts_with("key.") {
            continue;
        }
        if !existing_keys.contains(&k) {
            existing_keys.insert(k);
            additions.push(line.to_string());
        }
    }

    if additions.is_empty() {
        return Ok(false);
    }

    let mut merged = existing_text.into_owned();
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    for line in additions {
        merged.push_str(&line);
        merged.push('\n');
    }
    write_atomic(dest, merged.as_bytes()).await?;
    Ok(true)
}

fn extract_kv_key(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || trimmed.starts_with('[')
    {
        return None;
    }
    let sep = trimmed.find('=').or_else(|| trimmed.find(':'))?;
    let key = trimmed[..sep].trim();
    if key.is_empty() {
        None
    } else {
        Some(key.to_string())
    }
}

fn merge_json_missing_keys(local: &mut serde_json::Value, remote: &serde_json::Value) -> bool {
    let (Some(local_obj), Some(remote_obj)) = (local.as_object_mut(), remote.as_object()) else {
        return false;
    };
    let mut changed = false;
    for (k, v) in remote_obj {
        match local_obj.get_mut(k) {
            None => {
                local_obj.insert(k.clone(), v.clone());
                changed = true;
            }
            Some(existing) if existing.is_object() && v.is_object() => {
                if merge_json_missing_keys(existing, v) {
                    changed = true;
                }
            }
            Some(_) => {}
        }
    }
    changed
}

fn percent_encode_filename(filename: &str) -> String {
    let mut out = String::with_capacity(filename.len());
    for b in filename.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            other => {
                out.push_str(&format!("%{other:02X}"));
            }
        }
    }
    out
}

fn resolve_export_download_url(entry: &ModManifestEntry) -> Option<String> {
    if let Some(ref url) = entry.download_url {
        let trimmed = url.trim();
        if !trimmed.is_empty() && validate_http_url(trimmed).is_ok() {
            return Some(trimmed.to_string());
        }
    }
    let encoded = percent_encode_filename(&entry.filename);
    match entry.source_label() {
        "modrinth"
            if !entry.project_id.trim().is_empty()
                && !entry.version_id.trim().is_empty()
                && entry.version_id != "local"
                && entry.version_id != "bundled-local" =>
        {
            Some(format!(
                "https://cdn.modrinth.com/data/{}/versions/{}/{}",
                entry.project_id.trim(),
                entry.version_id.trim(),
                encoded
            ))
        }
        "curseforge" => entry.curseforge_file_id.map(|fid| {
            format!(
                "https://edge.forgecdn.net/files/{}/{}/{}",
                fid / 1000,
                fid % 1000,
                encoded
            )
        }),
        _ => None,
    }
}

/// Scans an instance's Modrinth/CurseForge/Pack mods (skipping Deostone's managed client mod
/// and any `excluded_filenames`) and writes a ready-to-host `deostone-pack.json` file.
pub fn export_smp_pack_manifest(
    instance_dir: &Path,
    output_path: &Path,
    pack_name: Option<&str>,
    pack_version: Option<&str>,
    excluded_filenames: &HashSet<String>,
) -> Result<ExportPackReport> {
    let meta_path = instance_meta_path(instance_dir);
    let meta_bytes = fs::read(&meta_path)
        .map_err(|e| LaunchError::io(format!("failed to read {}", meta_path.display()), e))?;
    let meta: InstanceMetadata = serde_json::from_slice(&meta_bytes)
        .map_err(|e| LaunchError::json(format!("failed to parse {}", meta_path.display()), e))?;

    let mods_dir = instance_dir.join("mods");
    let mod_manifest = load_mod_manifest(&mods_dir);
    let installed = scan_installed_mods(&mods_dir)?;

    let excluded_lower: HashSet<String> = excluded_filenames
        .iter()
        .map(|s| mod_manifest_key(s))
        .collect();

    let mut exported_mods: BTreeMap<String, RemotePackMod> = BTreeMap::new();
    let mut skipped_managed_mods = Vec::new();
    let mut skipped_excluded_mods = Vec::new();
    let mut skipped_local_mods = Vec::new();

    for item in installed {
        if !item.enabled {
            continue;
        }
        if item.origin == ModOrigin::Managed || is_managed_deostone_client_filename(&item.filename) {
            skipped_managed_mods.push(item.filename);
            continue;
        }
        let key = mod_manifest_key(&item.filename);
        if excluded_lower.contains(&key) {
            skipped_excluded_mods.push(item.filename);
            continue;
        }

        let Some(entry) = mod_manifest.entries.get(&key) else {
            skipped_local_mods.push(item.filename);
            continue;
        };
        let Some(url) = resolve_export_download_url(entry) else {
            skipped_local_mods.push(item.filename);
            continue;
        };

        let sha512 = if let Some(ref h) = entry.sha512 {
            h.to_ascii_lowercase()
        } else {
            let bytes = fs::read(&item.path).map_err(|e| {
                LaunchError::io(format!("failed to hash {}", item.path.display()), e)
            })?;
            sha512_hex(&bytes)
        };

        let mod_id = entry
            .slug
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if !entry.project_id.trim().is_empty() {
                    Some(entry.project_id.clone())
                } else {
                    None
                }
            });

        exported_mods.insert(
            key,
            RemotePackMod {
                filename: item.filename,
                url,
                sha512,
                required: true,
                mod_id,
            },
        );
    }

    let manifest = RemotePackManifest {
        name: pack_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| meta.name.clone()),
        pack_version: pack_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "1.0.0".to_string()),
        mc_version: meta.mc_version.clone(),
        loader: meta.loader,
        loader_version: meta
            .loader_version
            .clone()
            .unwrap_or_else(|| "latest".to_string()),
        mods: exported_mods.into_values().collect(),
        configs: Vec::new(),
    };

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
    }
    let json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| LaunchError::json("failed to serialize deostone-pack.json", e))?;
    fs::write(output_path, json).map_err(|e| {
        LaunchError::io(format!("failed to write {}", output_path.display()), e)
    })?;

    Ok(ExportPackReport {
        output_path: output_path.to_path_buf(),
        exported_mod_count: manifest.mods.len(),
        manifest,
        skipped_managed_mods,
        skipped_excluded_mods,
        skipped_local_mods,
    })
}
