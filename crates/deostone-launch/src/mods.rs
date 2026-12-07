use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

use crate::downloader::{build_http_client, fetch_json, sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::mod_manager::{ModrinthDetailedVersion, fetch_version_project_id};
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

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthVersion {
    pub id: String,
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

/// Selects the latest compatible Modrinth version and primary file matching `game_version`
/// and `loader`, preferring `"release"` versions before `"beta"`/`"alpha"`.
pub fn select_latest_modrinth_version<'a>(
    versions: &'a [ModrinthVersion],
    game_version: &str,
    loader: &str,
) -> Option<(&'a ModrinthVersion, &'a ModrinthFile)> {
    let matches_target = |v: &&ModrinthVersion| {
        v.game_versions.iter().any(|g| g == game_version)
            && v.loaders.iter().any(|l| l.eq_ignore_ascii_case(loader))
    };

    let chosen = versions
        .iter()
        .filter(matches_target)
        .find(|v| v.version_type.eq_ignore_ascii_case("release"))
        .or_else(|| versions.iter().find(matches_target))?;

    let file = select_primary_modrinth_file(&chosen.files)?;
    Some((chosen, file))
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

        let api_url = format!("{MODRINTH_API_BASE}/project/{slug}/version");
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
        let selected = select_latest_modrinth_version(&base_versions, mc_version, loader).or_else(|| {
            if loader == "ornithe" && slug == SLUG_SPARK {
                select_latest_modrinth_version(&base_versions, mc_version, "fabric")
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
        if let Some(detail) = chosen_detail {
            if !detail.project_id.trim().is_empty() {
                visited.insert(detail.project_id.to_ascii_lowercase());
            }
        }

        let dest = mods_dir.join(&file.filename);
        let disabled_path = mods_dir.join(format!("{}.disabled", file.filename));
        let expected_sha512 = file.hashes.get("sha512").map(String::as_str);
        let expected_sha1 = file.hashes.get("sha1").map(String::as_str);

        let mut kept_disabled = false;
        if verify_mod_file(&dest, expected_sha512, expected_sha1).await? {
            cached += 1;
        } else if verify_mod_file(&disabled_path, expected_sha512, expected_sha1).await? {
            if respect_disabled {
                kept_disabled = true;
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
            }
            cached += 1;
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
                        if !visited.contains(&dep_key)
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

/// Computes lowercase SHA-1 hex for a byte slice.
pub fn sha512_hex(bytes: &[u8]) -> String {
    let digest = Sha512::digest(bytes);
    let mut out = String::with_capacity(128);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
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
    dirs.push(PathBuf::from(rel_libs_dir));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join(rel_libs_dir));
            dirs.push(parent.join("bundled-mods"));
            dirs.push(parent.to_path_buf());
        }
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel_libs_dir));
    dirs
}

/// Default local directories searched for a locally built `deostone-client-*.jar`.
pub fn default_deostone_client_search_dirs() -> Vec<PathBuf> {
    default_mod_search_dirs("mods/deostone-client/build/libs")
}

/// Default local directories searched for a locally built `deostone-client-modern-*.jar`.
pub fn default_deostone_client_modern_search_dirs() -> Vec<PathBuf> {
    default_mod_search_dirs("mods/deostone-client-modern/build/libs")
}

fn find_newest_prefixed_jar(prefix: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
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
            let replace = match &best {
                None => true,
                Some((best_time, best_path)) => {
                    mtime > *best_time || (mtime == *best_time && path > *best_path)
                }
            };
            if replace {
                best = Some((mtime, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Searches `search_dirs` for the newest compiled `deostone-client-*.jar`
/// (ignoring `-sources.jar` and `-dev.jar`).
pub fn find_newest_deostone_client_jar(search_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_newest_prefixed_jar("deostone-client-", search_dirs)
}

/// Searches `search_dirs` for the newest compiled `deostone-client-modern-*.jar`
/// (ignoring `-sources.jar` and `-dev.jar`).
pub fn find_newest_deostone_client_modern_jar(search_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_newest_prefixed_jar("deostone-client-modern-", search_dirs)
}

fn sync_local_prefixed_mod(
    prefix: &str,
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    let Some(src_jar) = find_newest_prefixed_jar(prefix, search_dirs) else {
        return Ok(None);
    };
    let Some(target_name) = src_jar.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };

    let mods_dir = instance_dir.join("mods");
    fs::create_dir_all(&mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to create {}", mods_dir.display()), e))?;

    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let prefix_matches = if prefix == "deostone-client-" {
                lower.starts_with(prefix) && !lower.starts_with("deostone-client-modern-")
            } else {
                lower.starts_with(prefix)
            };
            if prefix_matches
                && (lower.ends_with(".jar") || lower.ends_with(".jar.disabled"))
            {
                let _ = fs::remove_file(&path);
            }
        }
    }

    let dest = mods_dir.join(target_name);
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
    Ok(Some(dest))
}

/// If a locally built `deostone-client-*.jar` exists in `search_dirs`, copies the newest
/// non-sources/non-dev JAR into `<instance_dir>/mods/` and removes any older
/// `deostone-client-*.jar` files in that directory.
pub fn sync_local_deostone_client_mod(
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    sync_local_prefixed_mod("deostone-client-", instance_dir, search_dirs)
}

/// If a locally built `deostone-client-modern-*.jar` exists in `search_dirs`, copies the newest
/// non-sources/non-dev JAR into `<instance_dir>/mods/` and removes any older
/// `deostone-client-modern-*.jar` files in that directory.
pub fn sync_local_deostone_client_modern_mod(
    instance_dir: &Path,
    search_dirs: &[PathBuf],
) -> Result<Option<PathBuf>> {
    sync_local_prefixed_mod("deostone-client-modern-", instance_dir, search_dirs)
}
