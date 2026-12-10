use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};

use crate::downloader::{build_http_client, fetch_json, sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::instances::{ModLoader, UpdateChannel};
use crate::mod_manager::{
    ModManifestEntry, ModOrigin, ModrinthDetailedVersion, check_incompatible_dependencies_async,
    fetch_version_project_id, load_mod_manifest, mod_manifest_key, save_mod_manifest,
};
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

pub const REQUIRED_PERFORMANCE_MODS: &[&str] = &["osl", "moehreag-legacy-lwjgl3", "argentum"];
pub const SLUG_SARCIO: &str = "sarcio";
pub const SLUG_DYNAMIC_FPS: &str = "legacydynamicfps";
pub const SLUG_SPARK: &str = "spark";
pub const OPTIONAL_MOD_SLUGS: &[&str] = &[
    SLUG_SARCIO,
    SLUG_DYNAMIC_FPS,
    SLUG_SPARK,
];
pub const PERFORMANCE_MOD_SLUGS: &[&str] = &[
    "osl",
    "moehreag-legacy-lwjgl3",
    "argentum",
    SLUG_SARCIO,
    SLUG_DYNAMIC_FPS,
];

const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";
const MANAGED_MANIFEST_FILE: &str = ".deostone-managed.json";

/// Optional Modrinth module toggles for the `Deostone Performance` (Ornithe 1.8.9) stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSelection {
    pub sarcio: bool,
    pub dynamic_fps: bool,
    pub spark: bool,
}

impl Default for ModSelection {
    fn default() -> Self {
        Self {
            sarcio: true,
            dynamic_fps: true,
            spark: false,
        }
    }
}

/// Computes `(enabled_slugs, disabled_slugs)` for the Performance profile.
pub fn build_mod_plan(selection: ModSelection) -> (Vec<&'static str>, Vec<&'static str>) {
    build_mod_plan_with_rescue(selection, false)
}

/// Computes `(enabled_slugs, disabled_slugs)` for the Performance profile,
/// excluding `argentum` when `rescue_mode` is active so OpenGL 2.1 GPUs boot cleanly.
pub fn build_mod_plan_with_rescue(
    selection: ModSelection,
    rescue_mode: bool,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let mut enabled: Vec<&'static str> = if rescue_mode {
        vec!["osl", "moehreag-legacy-lwjgl3"]
    } else {
        REQUIRED_PERFORMANCE_MODS.to_vec()
    };
    let mut disabled = Vec::new();
    if rescue_mode {
        disabled.push("argentum");
    }

    for (slug, on) in [
        (SLUG_SARCIO, selection.sarcio),
        (SLUG_DYNAMIC_FPS, selection.dynamic_fps),
        (SLUG_SPARK, selection.spark),
    ] {
        if on {
            enabled.push(slug);
        } else {
            disabled.push(slug);
        }
    }

    (enabled, disabled)
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModrinthVersion {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    pub version_number: String,
    pub version_type: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub files: Vec<ModrinthFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthFile {
    pub hashes: BTreeMap<String, String>,
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
}

/// Selects the primary `.jar` file from a [`ModrinthVersion`]'s file list.
pub(crate) fn select_primary_modrinth_file(files: &[ModrinthFile]) -> Option<&ModrinthFile> {
    files
        .iter()
        .find(|f| f.primary)
        .or_else(|| {
            files
                .iter()
                .find(|f| f.filename.ends_with(".jar") && !f.filename.ends_with("-sources.jar"))
        })
        .or_else(|| files.first())
}

/// Builds the Modrinth v2 `/project/{id}/version` URL filtered by exact `game_versions` and `loaders`.
pub fn build_modrinth_project_versions_url(
    project_id: &str,
    mc_version: &str,
    loaders: &[&str],
) -> String {
    let base = format!("{MODRINTH_API_BASE}/project/{project_id}/version");
    let game_versions_json = serde_json::to_string(&[mc_version]).unwrap_or_default();
    let mut params: Vec<(&str, String)> = Vec::new();
    if !mc_version.trim().is_empty() {
        params.push(("game_versions", game_versions_json));
    }
    if !loaders.is_empty() {
        if let Ok(loaders_json) = serde_json::to_string(loaders) {
            params.push(("loaders", loaders_json));
        }
    }
    if params.is_empty() {
        return base;
    }
    reqwest::Url::parse_with_params(&base, params)
        .map(|u| u.to_string())
        .unwrap_or(base)
}

/// Selects the latest compatible Modrinth version and primary file matching `game_version`
/// and `loader`, ranking by release channel preference:
/// - `UpdateChannel::Release`: prefers `release` -> `beta` -> `alpha` (fallback only if no release exists)
/// - `UpdateChannel::Beta`: prefers newest `release`/`beta` -> `alpha`
/// - `UpdateChannel::Alpha`: picks newest matching version of any channel (`release`/`beta`/`alpha`)
pub fn select_latest_modrinth_version_with_channel<'a>(
    versions: &'a [ModrinthVersion],
    game_version: &str,
    loader: &str,
    channel: UpdateChannel,
) -> Option<(&'a ModrinthVersion, &'a ModrinthFile)> {
    let matches_target = |v: &&ModrinthVersion| {
        v.game_versions.iter().any(|g| g == game_version)
            && v.loaders.iter().any(|l| l.eq_ignore_ascii_case(loader))
    };

    let chosen = match channel {
        UpdateChannel::Release => versions
            .iter()
            .filter(matches_target)
            .find(|v| v.version_type.eq_ignore_ascii_case("release"))
            .or_else(|| {
                versions
                    .iter()
                    .filter(matches_target)
                    .find(|v| v.version_type.eq_ignore_ascii_case("beta"))
            })
            .or_else(|| {
                versions
                    .iter()
                    .filter(matches_target)
                    .find(|v| v.version_type.eq_ignore_ascii_case("alpha"))
            })
            .or_else(|| versions.iter().find(matches_target))?,
        UpdateChannel::Beta => versions
            .iter()
            .filter(matches_target)
            .find(|v| {
                v.version_type.eq_ignore_ascii_case("release")
                    || v.version_type.eq_ignore_ascii_case("beta")
            })
            .or_else(|| {
                versions
                    .iter()
                    .filter(matches_target)
                    .find(|v| v.version_type.eq_ignore_ascii_case("alpha"))
            })
            .or_else(|| versions.iter().find(matches_target))?,
        UpdateChannel::Alpha => versions.iter().find(matches_target)?,
    };

    let file = select_primary_modrinth_file(&chosen.files)?;
    Some((chosen, file))
}

/// Selects the latest compatible Modrinth version and primary file matching `game_version`
/// and `loader`, preferring `"release"` versions before `"beta"` and `"alpha"`.
pub fn select_latest_modrinth_version<'a>(
    versions: &'a [ModrinthVersion],
    game_version: &str,
    loader: &str,
) -> Option<(&'a ModrinthVersion, &'a ModrinthFile)> {
    select_latest_modrinth_version_with_channel(versions, game_version, loader, UpdateChannel::Release)
}

/// Disables any active `.jar` files in `mods_dir` belonging to `disabled_slugs` by
/// renaming them to `.jar.disabled` so toggled-off mods do not load on launch.
pub fn disable_mod_jars(mods_dir: &Path, disabled_slugs: &[&str]) -> Result<usize> {
    if !mods_dir.exists() || disabled_slugs.is_empty() {
        return Ok(0);
    }

    let managed = load_managed_map(mods_dir);
    let mut disabled_count = 0usize;

    let entries = fs::read_dir(mods_dir).map_err(|e| {
        LaunchError::io(format!("failed to list {}", mods_dir.display()), e)
    })?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }

        let matches_disabled = disabled_slugs.iter().any(|&slug| {
            managed.get(slug).is_some_and(|recorded| recorded == fname)
                || filename_matches_slug(fname, slug)
        });

        if matches_disabled {
            let disabled_path = mods_dir.join(format!("{fname}.disabled"));
            if disabled_path.exists() {
                let _ = fs::remove_file(&disabled_path);
            }
            fs::rename(&path, &disabled_path).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to disable mod {} -> {}",
                        path.display(),
                        disabled_path.display()
                    ),
                    e,
                )
            })?;
            disabled_count += 1;
        }
    }

    Ok(disabled_count)
}

fn filename_matches_slug(filename: &str, slug: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    match slug {
        SLUG_SARCIO => lower.starts_with("sarcio-") || lower.starts_with("sarcio_"),
        SLUG_DYNAMIC_FPS => {
            lower.starts_with("dynamic-fps-")
                || lower.starts_with("legacydynamicfps-")
                || lower.starts_with("dynamic_fps-")
        }
        SLUG_SPARK => lower.starts_with("spark-") || lower.starts_with("spark_"),
        other => {
            let prefix = other.to_ascii_lowercase();
            lower.starts_with(&format!("{prefix}-")) || lower.starts_with(&format!("{prefix}_"))
        }
    }
}

/// Ensures all required + selected optional mods are present and hash-verified under
/// `<instance_dir>/mods/`, and disables any toggled-off optional mod JARs.
pub async fn ensure_performance_mods_with_selection(
    instance_dir: &Path,
    mc_version: &str,
    selection: ModSelection,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    ensure_performance_mods_for_profile(instance_dir, mc_version, selection, false, progress).await
}

/// Ensures performance mods for `mc_version`, excluding `argentum` (and disabling any
/// existing `argentum-*.jar`) when `rescue_mode` is active.
pub async fn ensure_performance_mods_for_profile(
    instance_dir: &Path,
    mc_version: &str,
    selection: ModSelection,
    rescue_mode: bool,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    let mods_dir = instance_dir.join("mods");
    tokio::fs::create_dir_all(&mods_dir).await.map_err(|e| {
        LaunchError::io(format!("failed to create mods directory {}", mods_dir.display()), e)
    })?;

    let (enabled_slugs, mut disabled_slugs) = build_mod_plan_with_rescue(selection, rescue_mode);
    disabled_slugs.push("axolotlclient");
    disable_mod_jars(&mods_dir, &disabled_slugs)?;
    ensure_performance_mods(instance_dir, mc_version, &enabled_slugs, progress).await
}

/// Ensures the specified `slugs` for `mc_version` + Ornithe are present and hash-verified
/// under `<instance_dir>/mods/`. Returns `(downloaded, cached)` counts.
pub async fn ensure_performance_mods(
    instance_dir: &Path,
    mc_version: &str,
    slugs: &[&str],
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    ensure_modrinth_mods_for_loader(
        instance_dir,
        mc_version,
        "ornithe",
        slugs,
        false,
        false,
        progress,
    )
    .await
}

/// Shared Modrinth v2 mod provisioner for a given `mc_version` and `loader` (`"ornithe"` or `"fabric"`).
/// When `graceful_missing` is `true`, slugs without a matching build on Modrinth (or 404s) are
/// skipped gracefully instead of aborting launch. When `respect_disabled` is `true`, existing
/// `.jar.disabled` files stay disabled.
pub(crate) async fn ensure_modrinth_mods_for_loader(
    instance_dir: &Path,
    mc_version: &str,
    loader: &str,
    slugs: &[&str],
    graceful_missing: bool,
    respect_disabled: bool,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    let mods_dir = instance_dir.join("mods");
    tokio::fs::create_dir_all(&mods_dir).await.map_err(|e| {
        LaunchError::io(format!("failed to create mods directory {}", mods_dir.display()), e)
    })?;

    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: "modrinth".to_string(),
        },
    );

    let client = build_http_client()?;
    let mut downloaded = 0usize;
    let mut cached = 0usize;
    let mut managed = load_managed_map(&mods_dir);
    let mut mod_manifest = load_mod_manifest(&mods_dir);
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = slugs.iter().map(|s| (*s).to_string()).collect();
    let mut completed = 0usize;
    let mut total = queue.len();

    emit_progress(
        progress,
        LaunchProgress::DownloadingFiles {
            stage: "mods".to_string(),
            completed: 0,
            total,
        },
    );

    while let Some(slug) = queue.pop_front() {
        let visit_key = slug.to_ascii_lowercase();
        if !visited.insert(visit_key) {
            continue;
        }

        let query_loaders: Vec<&str> = if loader == "ornithe" && slug == SLUG_SPARK {
            vec!["ornithe", "fabric"]
        } else {
            vec![loader]
        };
        let api_url = build_modrinth_project_versions_url(&slug, mc_version, &query_loaders);
        let detailed_versions: Vec<ModrinthDetailedVersion> = match fetch_json(&client, &api_url).await {
            Ok(v) => v,
            Err(err) if graceful_missing => {
                eprintln!("[mods] note: failed to query '{slug}' for {mc_version} ({loader}): {err}; skipping");
                completed += 1;
                emit_progress(
                    progress,
                    LaunchProgress::DownloadingFiles {
                        stage: "mods".to_string(),
                        completed,
                        total,
                    },
                );
                continue;
            }
            Err(err) => return Err(err),
        };

        let base_versions: Vec<ModrinthVersion> = detailed_versions
            .iter()
            .map(|d| d.base.clone())
            .collect();
        let selected = select_latest_modrinth_version_with_channel(
            &base_versions,
            mc_version,
            loader,
            UpdateChannel::Release,
        )
        .or_else(|| {
            if loader == "ornithe" && slug == SLUG_SPARK {
                select_latest_modrinth_version_with_channel(
                    &base_versions,
                    mc_version,
                    "fabric",
                    UpdateChannel::Release,
                )
            } else {
                None
            }
        });

        let Some((chosen_base, file)) = selected else {
            if graceful_missing || slug == SLUG_SPARK {
                eprintln!(
                    "[mods] note: no {mc_version} {loader} build of '{slug}' exists on Modrinth; skipping gracefully"
                );
                completed += 1;
                emit_progress(
                    progress,
                    LaunchProgress::DownloadingFiles {
                        stage: "mods".to_string(),
                        completed,
                        total,
                    },
                );
                continue;
            }
            return Err(LaunchError::VersionNotFound(format!(
                "Modrinth mod '{slug}' for {mc_version} ({loader})"
            )));
        };

        let chosen_detail = detailed_versions
            .iter()
            .find(|d| d.base.id == chosen_base.id);
        let resolved_project_id = if !chosen_base.project_id.trim().is_empty() {
            chosen_base.project_id.clone()
        } else {
            slug.clone()
        };
        visited.insert(resolved_project_id.to_ascii_lowercase());

        if let Some(detail) = chosen_detail {
            if let Some((conflict_pid, conflict_file)) =
                check_incompatible_dependencies_async(&client, &detail.dependencies, &mod_manifest)
                    .await?
            {
                if graceful_missing {
                    eprintln!(
                        "[mods] note: skipping '{slug}' because it is incompatible with installed mod '{conflict_file}' ({conflict_pid})"
                    );
                    completed += 1;
                    emit_progress(
                        progress,
                        LaunchProgress::DownloadingFiles {
                            stage: "mods".to_string(),
                            completed,
                            total,
                        },
                    );
                    continue;
                }
                return Err(LaunchError::Other(format!(
                    "Incompatible mod conflict: '{slug}' conflicts with installed mod '{conflict_file}' ({conflict_pid})"
                )));
            }
        }

        let dest = mods_dir.join(&file.filename);
        let disabled_path = mods_dir.join(format!("{}.disabled", file.filename));
        let expected_sha512 = file.hashes.get("sha512").map(String::as_str);
        let expected_sha1 = file.hashes.get("sha1").map(String::as_str);

        let mut kept_disabled = false;
        let file_bytes: Option<Vec<u8>> =
            if verify_mod_file(&dest, expected_sha512, expected_sha1).await? {
                cached += 1;
                tokio::fs::read(&dest).await.ok()
            } else if verify_mod_file(&disabled_path, expected_sha512, expected_sha1).await? {
                if respect_disabled {
                    kept_disabled = true;
                    cached += 1;
                    tokio::fs::read(&disabled_path).await.ok()
                } else {
                    tokio::fs::rename(&disabled_path, &dest).await.map_err(|e| {
                        LaunchError::io(
                            format!(
                                "failed to re-enable mod {} -> {}",
                                disabled_path.display(),
                                dest.display()
                            ),
                            e,
                        )
                    })?;
                    cached += 1;
                    tokio::fs::read(&dest).await.ok()
                }
            } else {
                let resp = client
                    .get(&file.url)
                    .send()
                    .await
                    .map_err(|e| LaunchError::http(format!("GET {} failed", file.url), e))?
                    .error_for_status()
                    .map_err(|e| LaunchError::http(format!("HTTP error for {}", file.url), e))?;
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| LaunchError::http(format!("failed reading {}", file.url), e))?;

                verify_mod_bytes(&dest, &bytes, expected_sha512, expected_sha1)?;
                write_atomic(&dest, &bytes).await?;
                downloaded += 1;
                Some(bytes.to_vec())
            };

        if let Some(ref bytes) = file_bytes {
            let entry = ModManifestEntry {
                filename: file.filename.clone(),
                project_id: resolved_project_id.clone(),
                slug: Some(slug.clone()),
                version_id: chosen_base.id.clone(),
                version_number: chosen_base.version_number.clone(),
                version_type: chosen_base.version_type.clone(),
                sha512: Some(
                    file.hashes
                        .get("sha512")
                        .cloned()
                        .unwrap_or_else(|| sha512_hex(bytes)),
                ),
                sha256: sha256_hex(bytes),
                sha1: Some(
                    file.hashes
                        .get("sha1")
                        .cloned()
                        .unwrap_or_else(|| sha1_hex(bytes)),
                ),
                source: Some("modrinth".to_string()),
                curseforge_mod_id: None,
                curseforge_file_id: None,
                origin: Some(ModOrigin::Personal),
                download_url: Some(file.url.clone()),
                client_side: None,
                server_side: None,
            };
            mod_manifest
                .entries
                .insert(mod_manifest_key(&file.filename), entry);
        }

        if !kept_disabled {
            if let Some(detail) = chosen_detail {
                for dep in &detail.dependencies {
                    if !dep.dependency_type.eq_ignore_ascii_case("required") {
                        continue;
                    }
                    let dep_project_id = match (&dep.project_id, &dep.version_id) {
                        (Some(pid), _) if !pid.trim().is_empty() => Some(pid.clone()),
                        (_, Some(vid)) if !vid.trim().is_empty() => {
                            fetch_version_project_id(&client, vid).await.ok().flatten()
                        }
                        _ => None,
                    };
                    if let Some(dep_pid) = dep_project_id {
                        let dep_key = dep_pid.to_ascii_lowercase();
                        let already_installed = mod_manifest
                            .entries
                            .values()
                            .any(|e| e.project_id.eq_ignore_ascii_case(&dep_pid));
                        if !already_installed
                            && !visited.contains(&dep_key)
                            && !queue.iter().any(|q| q.eq_ignore_ascii_case(&dep_pid))
                        {
                            queue.push_back(dep_pid);
                            total += 1;
                        }
                    }
                }
            }
        }

        managed.insert(slug, file.filename.clone());
        completed += 1;

        emit_progress(
            progress,
            LaunchProgress::DownloadingFiles {
                stage: "mods".to_string(),
                completed,
                total,
            },
        );
    }

    let _ = save_managed_map(&mods_dir, &managed);
    let _ = save_mod_manifest(&mods_dir, &mod_manifest);
    Ok((downloaded, cached))
}

fn load_managed_map(mods_dir: &Path) -> BTreeMap<String, String> {
    let path = mods_dir.join(MANAGED_MANIFEST_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return BTreeMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_managed_map(mods_dir: &Path, map: &BTreeMap<String, String>) -> Result<()> {
    let path = mods_dir.join(MANAGED_MANIFEST_FILE);
    let json = serde_json::to_vec_pretty(map)
        .map_err(|e| LaunchError::json("failed to serialize managed mods manifest", e))?;
    fs::write(&path, json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", path.display()), e))?;
    Ok(())
}

async fn verify_mod_file(
    path: &Path,
    expected_sha512: Option<&str>,
    expected_sha1: Option<&str>,
) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
    Ok(verify_mod_bytes(path, &bytes, expected_sha512, expected_sha1).is_ok())
}

fn verify_mod_bytes(
    path: &Path,
    bytes: &[u8],
    expected_sha512: Option<&str>,
    expected_sha1: Option<&str>,
) -> Result<()> {
    if let Some(expected) = expected_sha512 {
        let actual = sha512_hex(bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(LaunchError::Sha1Mismatch {
                path: path.to_path_buf(),
                expected: expected.to_string(),
                actual,
            });
        }
    }
    if let Some(expected) = expected_sha1 {
        let actual = sha1_hex(bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(LaunchError::Sha1Mismatch {
                path: path.to_path_buf(),
                expected: expected.to_string(),
                actual,
            });
        }
    }
    Ok(())
}

/// Computes lowercase SHA-512 hex for a byte slice.
pub fn sha512_hex(bytes: &[u8]) -> String {
    let digest = Sha512::digest(bytes);
    let mut out = String::with_capacity(128);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Computes lowercase SHA-256 hex for a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Built-in Deostone Client mod flavor matched by `(mc_version, loader)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeostoneClientFlavor {
    /// `1.8.9` + `Ornithe` -> `deostone-client-*.jar`
    Legacy189,
    /// `>=26.4` + `Fabric` -> `deostone-client-modern-*.jar`
    Modern264,
}

impl DeostoneClientFlavor {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Legacy189 => "deostone-client-",
            Self::Modern264 => "deostone-client-modern-",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Legacy189 => "deostone-client",
            Self::Modern264 => "deostone-client-modern",
        }
    }

    pub fn default_search_dirs(self) -> Vec<PathBuf> {
        match self {
            Self::Legacy189 => default_deostone_client_search_dirs(),
            Self::Modern264 => default_deostone_client_modern_search_dirs(),
        }
    }
}

/// Returns true for Minecraft `>= 26.3` (e.g. `26.3`, `26.3.1`, `26.4`, `27.0`).
pub fn is_mc_26_3_or_newer(mc_version: &str) -> bool {
    let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 26 || (major == 26 && minor >= 3)
}

/// Returns true for Minecraft `>= 26.4` (e.g. `26.4`, `26.4.1`, `27.0`).
pub fn is_mc_26_4_or_newer(mc_version: &str) -> bool {
    let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 26 || (major == 26 && minor >= 4)
}

/// Returns the built-in Deostone Client flavor for `(mc_version, loader)`, or `None`
/// for unsupported combinations (`1.12.2`, `1.20.1`, `1.21.11`, `26.3`, Vanilla, NeoForge, Quilt, etc.).
pub fn deostone_client_flavor_for(
    mc_version: &str,
    loader: ModLoader,
) -> Option<DeostoneClientFlavor> {
    let trimmed = mc_version.trim();
    match loader {
        ModLoader::Ornithe if trimmed == "1.8.9" => Some(DeostoneClientFlavor::Legacy189),
        ModLoader::Fabric if is_mc_26_4_or_newer(trimmed) => Some(DeostoneClientFlavor::Modern264),
        _ => None,
    }
}

/// Returns `true` when `(mc_version, loader)` supports automatic Deostone Client bundling.
pub fn supports_bundled_deostone_client(mc_version: &str, loader: ModLoader) -> bool {
    deostone_client_flavor_for(mc_version, loader).is_some()
}

/// Returns true if `file_name` matches a managed JAR (active or `.disabled`) for `prefix`.
fn matches_managed_prefixed_jar(prefix: &str, file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let prefix_matches = if prefix == "deostone-client-" {
        lower.starts_with(prefix) && !lower.starts_with("deostone-client-modern-")
    } else {
        lower.starts_with(prefix)
    };
    prefix_matches && (lower.ends_with(".jar") || lower.ends_with(".jar.disabled"))
}

/// Returns true if `file_name` looks like a compiled mod JAR matching `prefix`
/// (excluding `-sources.jar` and `-dev.jar` artifacts).
fn is_bundled_prefixed_jar_name(prefix: &str, file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if prefix == "deostone-client-" && lower.starts_with("deostone-client-modern-") {
        return false;
    }
    lower.starts_with(prefix)
        && lower.ends_with(".jar")
        && !lower.ends_with("-sources.jar")
        && !lower.ends_with("-dev.jar")
}

fn default_mod_search_dirs(rel_libs_dir: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // 1. Packaged release paths next to the launcher executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("bundled-mods"));
            dirs.push(parent.join("mods"));
        }
    }
    // 2. Local workspace dev paths
    dirs.push(PathBuf::from(rel_libs_dir));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join(rel_libs_dir));
        }
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel_libs_dir));
    dirs
}

/// Default local directories searched for a built `deostone-client-*.jar`
/// (packaged release paths first, then local workspace dev paths).
pub fn default_deostone_client_search_dirs() -> Vec<PathBuf> {
    default_mod_search_dirs("mods/deostone-client/build/libs")
}

/// Default local directories searched for a built `deostone-client-modern-*.jar`
/// (packaged release paths first, then local workspace dev paths).
pub fn default_deostone_client_modern_search_dirs() -> Vec<PathBuf> {
    default_mod_search_dirs("mods/deostone-client-modern/build/libs")
}

fn find_newest_prefixed_jar(prefix: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut best_in_dir: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_bundled_prefixed_jar_name(prefix, name) {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            let replace = match &best_in_dir {
                None => true,
                Some((best_time, best_path)) => {
                    mtime > *best_time || (mtime == *best_time && path > *best_path)
                }
            };
            if replace {
                best_in_dir = Some((mtime, path));
            }
        }
        if let Some((_, path)) = best_in_dir {
            return Some(path);
        }
    }
    None
}

/// Searches `search_dirs` in priority order for the newest compiled `deostone-client-*.jar`
/// (ignoring `-sources.jar` and `-dev.jar`).
pub fn find_newest_deostone_client_jar(search_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_newest_prefixed_jar("deostone-client-", search_dirs)
}

/// Searches `search_dirs` in priority order for the newest compiled `deostone-client-modern-*.jar`
/// (ignoring `-sources.jar` and `-dev.jar`).
pub fn find_newest_deostone_client_modern_jar(search_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_newest_prefixed_jar("deostone-client-modern-", search_dirs)
}

fn extract_bundled_version_number(prefix: &str, filename: &str) -> String {
    let lower = filename.to_ascii_lowercase();
    let trimmed = if lower.starts_with(prefix) && lower.ends_with(".jar") {
        &filename[prefix.len()..filename.len() - 4]
    } else {
        "bundled"
    };
    if trimmed.is_empty() {
        "bundled".to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_same_filename(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn sweep_prefixed_jars_in_mods_dir(
    mods_dir: &Path,
    prefix: &str,
    keep_filename: Option<&str>,
    manifest: &mut crate::mod_manager::ModManifest,
) -> Result<(Vec<String>, bool)> {
    let mut removed = Vec::new();
    let mut manifest_changed = false;
    if !mods_dir.is_dir() {
        return Ok((removed, manifest_changed));
    }

    let entries = fs::read_dir(mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", mods_dir.display()), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !matches_managed_prefixed_jar(prefix, name) {
            continue;
        }
        if keep_filename.is_some_and(|keep| is_same_filename(name, keep)) {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(LaunchError::io(
                    format!("failed to remove stale bundled mod {}", path.display()),
                    e,
                ));
            }
        }
        if manifest.entries.remove(&mod_manifest_key(name)).is_some() {
            manifest_changed = true;
        }
        removed.push(name.to_string());
    }

    Ok((removed, manifest_changed))
}

/// Sweeps and deletes all stale `deostone-client-*.jar` or `deostone-client-modern-*.jar`
/// files (active or `.disabled`, regardless of version/MC suffix) in `<instance_dir>/mods/`
/// except `keep_filename` (if specified), and prunes their entries from `.deostone-mod-manifest.json`.
pub fn sweep_stale_bundled_client_jars(
    instance_dir: &Path,
    flavor: DeostoneClientFlavor,
    keep_filename: Option<&str>,
) -> Result<Vec<String>> {
    let mods_dir = instance_dir.join("mods");
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut manifest = load_mod_manifest(&mods_dir);
    let (removed, manifest_changed) =
        sweep_prefixed_jars_in_mods_dir(&mods_dir, flavor.prefix(), keep_filename, &mut manifest)?;
    if manifest_changed {
        save_mod_manifest(&mods_dir, &manifest)?;
    }
    Ok(removed)
}

fn sync_local_prefixed_mod(
    prefix: &str,
    slug: &str,
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    let Some(src_jar) = find_newest_prefixed_jar(prefix, search_dirs) else {
        eprintln!(
            "[deostone] warning: bundled {slug} JAR not found in packaged or workspace paths; continuing launch without it."
        );
        return Ok(None);
    };
    let Some(target_name) = src_jar.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };

    let src_bytes = fs::read(&src_jar).map_err(|e| {
        LaunchError::io(
            format!("failed to read bundled mod {}", src_jar.display()),
            e,
        )
    })?;
    let src_sha256 = sha256_hex(&src_bytes);
    let src_sha1 = sha1_hex(&src_bytes);
    let src_sha512 = sha512_hex(&src_bytes);

    let mods_dir = instance_dir.join("mods");
    fs::create_dir_all(&mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;

    let mut manifest = load_mod_manifest(&mods_dir);
    // Always sweep and delete all older bundled client JARs with different filenames/suffixes
    // (e.g., `+mc26.3` -> `+mc26.4`) before checking or copying the target JAR so duplicates
    // can never collide on launch.
    let (_swept, mut manifest_changed) =
        sweep_prefixed_jars_in_mods_dir(&mods_dir, prefix, Some(target_name), &mut manifest)?;

    let dest = mods_dir.join(target_name);
    let dest_in_sync = dest.is_file()
        && fs::read(&dest)
            .ok()
            .is_some_and(|existing_bytes| sha256_hex(&existing_bytes) == src_sha256);

    if !dest_in_sync {
        if dest.exists() {
            match fs::remove_file(&dest) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(LaunchError::io(
                        format!("failed to replace bundled mod {}", dest.display()),
                        e,
                    ));
                }
            }
        }
        fs::copy(&src_jar, &dest).map_err(|e| {
            LaunchError::io(
                format!(
                    "failed to copy local mod {} -> {}",
                    src_jar.display(),
                    dest.display()
                ),
                e,
            )
        })?;
    }

    let target_key = mod_manifest_key(target_name);
    // Prune any stale manifest entries for this bundled client slug under different filenames
    let stale_keys: Vec<String> = manifest
        .entries
        .iter()
        .filter(|(k, v)| {
            *k != &target_key
                && (v.project_id.eq_ignore_ascii_case(slug)
                    || v.slug.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(slug)))
        })
        .map(|(k, _)| k.clone())
        .collect();
    for k in stale_keys {
        manifest.entries.remove(&k);
        manifest_changed = true;
    }

    let desired_entry = ModManifestEntry {
        filename: target_name.to_string(),
        project_id: slug.to_string(),
        slug: Some(slug.to_string()),
        version_id: "bundled-local".to_string(),
        version_number: extract_bundled_version_number(prefix, target_name),
        version_type: "release".to_string(),
        sha512: Some(src_sha512),
        sha256: src_sha256,
        sha1: Some(src_sha1),
        source: Some("local".to_string()),
        curseforge_mod_id: None,
        curseforge_file_id: None,
        origin: Some(ModOrigin::Managed),
        download_url: None,
        client_side: Some("required".to_string()),
        server_side: Some("unsupported".to_string()),
    };
    if manifest.entries.get(&target_key) != Some(&desired_entry) {
        manifest.entries.insert(target_key, desired_entry);
        manifest_changed = true;
    }
    if manifest_changed {
        save_mod_manifest(&mods_dir, &manifest)?;
    }

    Ok(Some(dest))
}

/// Removes any managed Deostone Client JARs for `flavor` from `<instance_dir>/mods/`
/// and cleans their entries from `.deostone-mod-manifest.json`.
pub fn remove_managed_deostone_client_mod(
    instance_dir: &Path,
    flavor: DeostoneClientFlavor,
) -> Result<usize> {
    let mods_dir = instance_dir.join("mods");
    if !mods_dir.is_dir() {
        return Ok(0);
    }

    let prefix = flavor.prefix();
    let slug = flavor.slug();
    let mut removed = 0usize;
    let mut manifest = load_mod_manifest(&mods_dir);
    let mut manifest_changed = false;

    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if matches_managed_prefixed_jar(prefix, name) {
                fs::remove_file(&path).map_err(|e| {
                    LaunchError::io(format!("failed to remove {}", path.display()), e)
                })?;
                removed += 1;
                if manifest.entries.remove(&mod_manifest_key(name)).is_some() {
                    manifest_changed = true;
                }
            }
        }
    }

    let stale_keys: Vec<String> = manifest
        .entries
        .iter()
        .filter(|(_, v)| {
            v.project_id.eq_ignore_ascii_case(slug)
                || v.slug.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(slug))
                || matches_managed_prefixed_jar(prefix, &v.filename)
        })
        .map(|(k, _)| k.clone())
        .collect();
    for k in stale_keys {
        manifest.entries.remove(&k);
        manifest_changed = true;
    }

    if manifest_changed {
        save_mod_manifest(&mods_dir, &manifest)?;
    }

    Ok(removed)
}

/// Synchronizes or removes the built-in Deostone Client JAR for `(mc_version, loader)`
/// using explicit `search_dirs`.
/// - Unsupported `(mc_version, loader)` combos do nothing and return `Ok(None)`.
/// - Supported combos with `bundle_enabled == false` remove any managed Deostone Client JAR
///   and clean its manifest entry.
/// - Supported combos with `bundle_enabled == true` sync via SHA-256 and update the manifest.
pub fn sync_bundled_deostone_client_with_search_dirs(
    instance_dir: &Path,
    mc_version: &str,
    loader: ModLoader,
    bundle_enabled: bool,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    let Some(flavor) = deostone_client_flavor_for(mc_version, loader) else {
        return Ok(None);
    };
    if !bundle_enabled {
        let _ = remove_managed_deostone_client_mod(instance_dir, flavor)?;
        return Ok(None);
    }
    sync_local_prefixed_mod(flavor.prefix(), flavor.slug(), instance_dir, search_dirs)
}

/// Synchronizes or removes the built-in Deostone Client JAR for `(mc_version, loader)`
/// using default discovery paths (packaged release paths first, then local workspace dev paths).
pub fn sync_bundled_deostone_client(
    instance_dir: &Path,
    mc_version: &str,
    loader: ModLoader,
    bundle_enabled: bool,
) -> Result<Option<PathBuf>> {
    let Some(flavor) = deostone_client_flavor_for(mc_version, loader) else {
        return Ok(None);
    };
    if !bundle_enabled {
        let _ = remove_managed_deostone_client_mod(instance_dir, flavor)?;
        return Ok(None);
    }
    let search_dirs = flavor.default_search_dirs();
    sync_local_prefixed_mod(flavor.prefix(), flavor.slug(), instance_dir, &search_dirs)
}

/// If a locally built `deostone-client-*.jar` exists in `search_dirs`, copies the newest
/// non-sources/non-dev JAR into `<instance_dir>/mods/` (when missing or SHA-256 differs),
/// removes any stale `deostone-client-*.jar` files, and updates `.deostone-mod-manifest.json`.
pub fn sync_local_deostone_client_mod(
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    sync_local_prefixed_mod("deostone-client-", "deostone-client", instance_dir, search_dirs)
}

/// If a locally built `deostone-client-modern-*.jar` exists in `search_dirs`, copies the newest
/// non-sources/non-dev JAR into `<instance_dir>/mods/` (when missing or SHA-256 differs),
/// removes any stale `deostone-client-modern-*.jar` files, and updates `.deostone-mod-manifest.json`.
pub fn sync_local_deostone_client_modern_mod(
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    sync_local_prefixed_mod(
        "deostone-client-modern-",
        "deostone-client-modern",
        instance_dir,
        search_dirs,
    )
}

#[cfg(test)]
mod bundled_sweep_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "deostone-bundled-sweep-{}-{}",
            tag,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sweeps_all_stale_modern_client_jars_across_mc_suffixes() {
        let root = temp_dir("modern");
        let instance_dir = root.join("inst");
        let mods_dir = instance_dir.join("mods");
        let search_dir = root.join("bundled-mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::create_dir_all(&search_dir).unwrap();

        // Pre-populate stale modern client JARs with older suffixes + disabled + unrelated mod
        fs::write(mods_dir.join("deostone-client-modern-0.1.0+mc26.3.jar"), b"old-26-3").unwrap();
        fs::write(
            mods_dir.join("deostone-client-modern-0.1.0+mc26.2.jar.disabled"),
            b"old-26-2-disabled",
        )
        .unwrap();
        fs::write(mods_dir.join("sodium-fabric-0.9.0.jar"), b"unrelated-mod").unwrap();

        // Newer bundled JAR for 26.4
        let newer = search_dir.join("deostone-client-modern-0.1.0+mc26.4.jar");
        fs::write(&newer, b"new-26-4-bytes").unwrap();

        let copied = sync_bundled_deostone_client_with_search_dirs(
            &instance_dir,
            "26.4",
            ModLoader::Fabric,
            true,
            &[search_dir.clone()],
        )
        .unwrap()
        .expect("should copy newer jar");

        assert_eq!(
            copied.file_name().and_then(|n| n.to_str()),
            Some("deostone-client-modern-0.1.0+mc26.4.jar")
        );
        assert!(!mods_dir.join("deostone-client-modern-0.1.0+mc26.3.jar").exists());
        assert!(!mods_dir.join("deostone-client-modern-0.1.0+mc26.2.jar.disabled").exists());
        assert!(mods_dir.join("deostone-client-modern-0.1.0+mc26.4.jar").is_file());
        assert!(mods_dir.join("sodium-fabric-0.9.0.jar").is_file());

        // Even if an older duplicate sneaks in while the current JAR already matches SHA-256,
        // the next sync must still sweep the stale duplicate without leaving two client JARs.
        fs::write(mods_dir.join("deostone-client-modern-0.0.9+mc26.3.jar"), b"stray-old").unwrap();
        let resynced = sync_bundled_deostone_client_with_search_dirs(
            &instance_dir,
            "26.4",
            ModLoader::Fabric,
            true,
            &[search_dir],
        )
        .unwrap();
        assert!(resynced.is_some());
        assert!(!mods_dir.join("deostone-client-modern-0.0.9+mc26.3.jar").exists());
        assert!(mods_dir.join("deostone-client-modern-0.1.0+mc26.4.jar").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sweeps_all_stale_legacy_client_jars_without_touching_other_mods() {
        let root = temp_dir("legacy");
        let instance_dir = root.join("inst");
        let mods_dir = instance_dir.join("mods");
        let search_dir = root.join("bundled-mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::create_dir_all(&search_dir).unwrap();

        fs::write(mods_dir.join("deostone-client-0.1.0.jar"), b"old-189").unwrap();
        fs::write(mods_dir.join("deostone-client-0.1.1.jar.disabled"), b"old-189-dis").unwrap();
        fs::write(mods_dir.join("argentum-0.2.0.jar"), b"other-mod").unwrap();

        let newer = search_dir.join("deostone-client-0.2.0.jar");
        fs::write(&newer, b"new-189-bytes").unwrap();

        let copied = sync_bundled_deostone_client_with_search_dirs(
            &instance_dir,
            "1.8.9",
            ModLoader::Ornithe,
            true,
            &[search_dir],
        )
        .unwrap()
        .expect("should copy newer legacy jar");

        assert_eq!(
            copied.file_name().and_then(|n| n.to_str()),
            Some("deostone-client-0.2.0.jar")
        );
        assert!(!mods_dir.join("deostone-client-0.1.0.jar").exists());
        assert!(!mods_dir.join("deostone-client-0.1.1.jar.disabled").exists());
        assert!(mods_dir.join("deostone-client-0.2.0.jar").is_file());
        assert!(mods_dir.join("argentum-0.2.0.jar").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsupported_26_3_with_stale_26_4_jar_does_not_block_or_reinject() {
        let root = temp_dir("stale-263");
        let instance_dir = root.join("inst");
        let mods_dir = instance_dir.join("mods");
        let search_dir = root.join("bundled-mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::create_dir_all(&search_dir).unwrap();

        let stale_jar = mods_dir.join("deostone-client-modern-0.1.0+mc26.4.jar");
        fs::write(&stale_jar, b"stale-26-4-bytes").unwrap();
        fs::write(
            search_dir.join("deostone-client-modern-0.2.0+mc26.4.jar"),
            b"newer-26-4-bytes",
        )
        .unwrap();

        let synced = sync_bundled_deostone_client_with_search_dirs(
            &instance_dir,
            "26.3",
            ModLoader::Fabric,
            true,
            &[search_dir],
        )
        .unwrap();
        assert!(synced.is_none());
        assert!(!mods_dir.join("deostone-client-modern-0.2.0+mc26.4.jar").exists());
        assert_eq!(fs::read(&stale_jar).unwrap(), b"stale-26-4-bytes");

        let _ = fs::remove_dir_all(&root);
    }
}
