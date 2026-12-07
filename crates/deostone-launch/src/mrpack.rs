use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::backups::create_backup_in_layout;
use crate::downloader::{
    DataLayout, MAX_CONCURRENT_DOWNLOADS, build_http_client, sha1_hex, write_atomic,
};
use crate::error::{LaunchError, Result};
use crate::instances::{
    InstanceMetadata, ModLoader, create_instance_with_loader_version, load_instance,
};
use crate::launcher::LaunchProfileKind;
use crate::mod_manager::{MODRINTH_API_BASE, MODRINTH_USER_AGENT};
use crate::mods::{ModrinthVersion, sha512_hex};
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};
use crate::security::compute_file_sha256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrpackIndex {
    pub format_version: u32,
    pub game: String,
    #[serde(default)]
    pub version_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub files: Vec<MrpackFile>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrpackFile {
    pub path: String,
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<MrpackEnv>,
    #[serde(default)]
    pub downloads: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MrpackEnv {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MrpackExportSummary {
    pub output_path: PathBuf,
    pub modrinth_files: usize,
    pub override_files: usize,
}

#[derive(Debug, Clone)]
pub struct ExportCandidateFile {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub sha512: String,
    pub sha1: String,
    pub file_size: u64,
}

#[derive(Debug, Clone)]
pub struct MrpackImportSummary {
    pub instance: InstanceMetadata,
    pub downloaded_files: usize,
    pub cached_blobs: usize,
    pub skipped_unsupported: usize,
    pub overrides_extracted: usize,
}

pub const PACK_BASELINE_FILENAME: &str = ".deostone_pack_baseline.json";

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackBaseline {
    pub pack_name: String,
    pub pack_version_id: String,
    #[serde(default)]
    pub override_hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub pack_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSummary {
    pub added_mods: usize,
    pub removed_mods: usize,
    pub updated_overrides: usize,
    pub preserved_user_configs: Vec<String>,
    pub backup_path: PathBuf,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn load_pack_baseline(instance_dir: &Path) -> Result<Option<PackBaseline>> {
    let path = instance_dir.join(PACK_BASELINE_FILENAME);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path)
        .map_err(|e| LaunchError::io(format!("failed reading {}", path.display()), e))?;
    let baseline: PackBaseline = serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed parsing {}", path.display()), e))?;
    Ok(Some(baseline))
}

pub fn save_pack_baseline(instance_dir: &Path, baseline: &PackBaseline) -> Result<()> {
    let path = instance_dir.join(PACK_BASELINE_FILENAME);
    let bytes = serde_json::to_vec_pretty(baseline)
        .map_err(|e| LaunchError::json("failed serializing pack baseline", e))?;
    fs::write(&path, bytes)
        .map_err(|e| LaunchError::io(format!("failed writing {}", path.display()), e))?;
    Ok(())
}

/// Validates a relative path from `.mrpack` `files[]` or `overrides/`, strictly blocking
/// Zip-Slip (`..`, leading `/` or `\`, Windows drive prefixes, and NUL bytes).
pub fn validate_mrpack_rel_path(raw: &str) -> Result<PathBuf> {
    if raw.contains('\0') {
        return Err(LaunchError::Other("Zip-Slip: NUL byte in path".to_string()));
    }
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return Err(LaunchError::Other(format!(
            "Zip-Slip: invalid or absolute path '{raw}'"
        )));
    }
    // Block Windows drive-letter prefixes (e.g., `C:...`) even on Unix hosts.
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(LaunchError::Other(format!(
            "Zip-Slip: drive prefix not allowed in '{raw}'"
        )));
    }

    let mut clean = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(LaunchError::Other(format!(
                "Zip-Slip: parent directory traversal rejected in '{raw}'"
            )));
        }
        clean.push(seg);
    }

    if clean.as_os_str().is_empty()
        || !clean
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(LaunchError::Other(format!(
            "Zip-Slip: unsafe path '{raw}'"
        )));
    }

    Ok(clean)
}

/// Returns `false` when `file.env.client` explicitly marks the file as `"unsupported"`.
pub fn should_include_mrpack_file(file: &MrpackFile) -> bool {
    !file
        .env
        .as_ref()
        .and_then(|e| e.client.as_deref())
        .is_some_and(|c| c.eq_ignore_ascii_case("unsupported"))
}

/// Resolves `(mc_version, ModLoader, Option<loader_version>)` from `.mrpack` `dependencies`,
/// supporting `fabric-loader`, `neoforge` (plus legacy `neo-forge` alias), `forge`, and
/// `ornithe-loader`.
pub fn resolve_mrpack_loader_and_mc(
    deps: &BTreeMap<String, String>,
) -> Result<(String, ModLoader, Option<String>)> {
    let mc_version = deps
        .get("minecraft")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LaunchError::MissingField("mrpack dependencies.minecraft".to_string()))?;

    if let Some(ver) = deps.get("fabric-loader") {
        return Ok((mc_version, ModLoader::Fabric, Some(ver.clone())));
    }
    if let Some(ver) = deps.get("quilt-loader") {
        return Ok((mc_version, ModLoader::Quilt, Some(ver.clone())));
    }
    if let Some(ver) = deps.get("neoforge").or_else(|| deps.get("neo-forge")) {
        return Ok((mc_version, ModLoader::NeoForge, Some(ver.clone())));
    }
    if let Some(ver) = deps.get("forge") {
        return Ok((mc_version, ModLoader::Forge, Some(ver.clone())));
    }
    if let Some(ver) = deps.get("ornithe-loader").or_else(|| deps.get("ornithe")) {
        return Ok((mc_version, ModLoader::Ornithe, Some(ver.clone())));
    }

    Ok((mc_version, ModLoader::Vanilla, None))
}

/// Parses `modrinth.index.json` bytes and validates `formatVersion == 1` and `game == "minecraft"`.
pub fn parse_mrpack_index(bytes: &[u8]) -> Result<MrpackIndex> {
    let idx: MrpackIndex = serde_json::from_slice(bytes)
        .map_err(|e| LaunchError::json("failed parsing modrinth.index.json", e))?;
    if idx.format_version != 1 {
        return Err(LaunchError::Other(format!(
            "unsupported mrpack formatVersion: {} (expected 1)",
            idx.format_version
        )));
    }
    if !idx.game.eq_ignore_ascii_case("minecraft") {
        return Err(LaunchError::Other(format!(
            "unsupported mrpack game: '{}' (expected minecraft)",
            idx.game
        )));
    }
    Ok(idx)
}

/// Imports a `.mrpack` modpack into a new managed instance cleanly:
/// - Validates all file & override paths against Zip-Slip
/// - Skips `env.client == "unsupported"` files
/// - Downloads files concurrently into shared `<data_dir>/blobs/sha512/<sha512>` with
///   SHA-1 / SHA-512 verification and hardlinks/copies them into `<instance>/`
/// - Applies `overrides/` followed by `client-overrides/`
pub async fn import_mrpack(
    layout: &DataLayout,
    mrpack_path: &Path,
    instance_name_override: Option<&str>,
    progress: Option<&ProgressCallback>,
) -> Result<MrpackImportSummary> {
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: "mrpack".to_string(),
        },
    );

    let file = File::open(mrpack_path).map_err(|e| {
        LaunchError::io(format!("failed to open {}", mrpack_path.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: mrpack_path.to_path_buf(),
        source: e,
    })?;

    let index_bytes = {
        let mut entry = archive.by_name("modrinth.index.json").map_err(|e| LaunchError::Zip {
            path: mrpack_path.to_path_buf(),
            source: e,
        })?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).map_err(|e| {
            LaunchError::io("failed reading modrinth.index.json", e)
        })?;
        buf
    };

    let index = parse_mrpack_index(&index_bytes)?;
    let (mc_version, loader, loader_version) = resolve_mrpack_loader_and_mc(&index.dependencies)?;

    let desired_name = instance_name_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(index.name.trim());
    let preset = if loader == ModLoader::Vanilla {
        LaunchProfileKind::Vanilla
    } else {
        LaunchProfileKind::Performance
    };

    let instance = create_instance_with_loader_version(
        layout,
        desired_name,
        &mc_version,
        loader,
        loader_version,
        preset,
    )?;
    let instance_dir = instance.instance_dir(layout);
    let blobs_dir = layout.root.join("blobs").join("sha512");
    fs::create_dir_all(&blobs_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", blobs_dir.display()), e)
    })?;

    let mut download_jobs: Vec<(PathBuf, MrpackFile)> = Vec::new();
    let mut pack_files: Vec<String> = Vec::new();
    let mut skipped_unsupported = 0usize;
    for mr_file in &index.files {
        if !should_include_mrpack_file(mr_file) {
            skipped_unsupported += 1;
            continue;
        }
        let rel = validate_mrpack_rel_path(&mr_file.path)?;
        pack_files.push(normalize_rel_key(&rel));
        download_jobs.push((instance_dir.join(rel), mr_file.clone()));
    }

    let (downloaded_files, cached_blobs) =
        download_and_materialize_mrpack_files(download_jobs, &blobs_dir, progress).await?;

    // Apply `overrides/` first, then `client-overrides/`, recording SHA-256 baseline hashes.
    let mut override_hashes = BTreeMap::new();
    let mut overrides_extracted = extract_mrpack_overrides_prefix(
        &mut archive,
        mrpack_path,
        "overrides/",
        &instance_dir,
        &mut override_hashes,
    )?;
    overrides_extracted += extract_mrpack_overrides_prefix(
        &mut archive,
        mrpack_path,
        "client-overrides/",
        &instance_dir,
        &mut override_hashes,
    )?;

    let baseline = PackBaseline {
        pack_name: index.name.clone(),
        pack_version_id: index.version_id.clone(),
        override_hashes,
        pack_files,
    };
    save_pack_baseline(&instance_dir, &baseline)?;

    Ok(MrpackImportSummary {
        instance,
        downloaded_files,
        cached_blobs,
        skipped_unsupported,
        overrides_extracted,
    })
}

fn normalize_rel_key(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

async fn download_and_materialize_mrpack_files(
    download_jobs: Vec<(PathBuf, MrpackFile)>,
    blobs_dir: &Path,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    let total = download_jobs.len();
    emit_progress(
        progress,
        LaunchProgress::DownloadingFiles {
            stage: "mods".to_string(),
            completed: 0,
            total,
        },
    );

    if total == 0 {
        return Ok((0, 0));
    }

    let client = build_http_client()?;
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS));
    let mut set = JoinSet::new();

    for (dest, mr_file) in download_jobs {
        let client = client.clone();
        let sem = Arc::clone(&semaphore);
        let blobs_root = blobs_dir.to_path_buf();
        set.spawn(async move {
            let _permit = sem
                .acquire()
                .await
                .map_err(|_| LaunchError::Other("download semaphore closed".to_string()))?;

            let expected_sha512 = mr_file.hashes.get("sha512").map(String::as_str);
            let expected_sha1 = mr_file.hashes.get("sha1").map(String::as_str);

            let blob_path = expected_sha512.map(|h| blobs_root.join(h.to_ascii_lowercase()));

            let mut was_cached = false;
            if let Some(ref bp) = blob_path {
                if bp.is_file() {
                    if let Ok(bytes) = tokio::fs::read(bp).await {
                        if verify_mrpack_bytes(bp, &bytes, expected_sha512, expected_sha1).is_ok() {
                            was_cached = true;
                            materialize_blob_to_dest(bp, &bytes, &dest)?;
                        }
                    }
                }
            }

            if !was_cached {
                let bytes = download_mrpack_file(&client, &mr_file, &dest).await?;
                verify_mrpack_bytes(&dest, &bytes, expected_sha512, expected_sha1)?;
                let target_blob = if let Some(bp) = blob_path {
                    bp
                } else {
                    blobs_root.join(sha512_hex(&bytes))
                };
                write_atomic(&target_blob, &bytes).await?;
                materialize_blob_to_dest(&target_blob, &bytes, &dest)?;
            }

            Ok::<bool, LaunchError>(was_cached)
        });
    }

    let mut downloaded_files = 0usize;
    let mut cached_blobs = 0usize;
    let mut done = 0usize;
    while let Some(res) = set.join_next().await {
        let was_cached = res.map_err(|e| LaunchError::Other(format!("mrpack join error: {e}")))??;
        if was_cached {
            cached_blobs += 1;
        } else {
            downloaded_files += 1;
        }
        done += 1;
        emit_progress(
            progress,
            LaunchProgress::DownloadingFiles {
                stage: "mods".to_string(),
                completed: done,
                total,
            },
        );
    }

    Ok((downloaded_files, cached_blobs))
}

fn read_mrpack_index_from_archive(
    archive: &mut ZipArchive<File>,
    mrpack_path: &Path,
) -> Result<MrpackIndex> {
    let index_bytes = {
        let mut entry = archive.by_name("modrinth.index.json").map_err(|e| LaunchError::Zip {
            path: mrpack_path.to_path_buf(),
            source: e,
        })?;
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| LaunchError::io("failed reading modrinth.index.json", e))?;
        buf
    };
    parse_mrpack_index(&index_bytes)
}

fn collect_mrpack_overrides_map(
    archive: &mut ZipArchive<File>,
    zip_path: &Path,
) -> Result<BTreeMap<String, (PathBuf, Vec<u8>)>> {
    let mut entries = BTreeMap::new();
    for prefix in ["overrides/", "client-overrides/"] {
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: e,
            })?;
            if entry.is_dir() {
                continue;
            }
            let raw_name = entry.name().replace('\\', "/");
            let Some(sub_raw) = raw_name.strip_prefix(prefix) else {
                continue;
            };
            if sub_raw.trim().is_empty() {
                continue;
            }
            let safe_rel = validate_mrpack_rel_path(sub_raw)?;
            let rel_key = normalize_rel_key(&safe_rel);
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).map_err(|e| {
                LaunchError::io(format!("failed reading override {raw_name}"), e)
            })?;
            entries.insert(rel_key, (safe_rel, buf));
        }
    }
    Ok(entries)
}

/// Updates an existing managed instance from a newer `.mrpack` archive using a config-safe 3-way diff:
/// 1. Creates an automatic pre-update backup (`create_backup(instance_id, false)` equivalent).
/// 2. Reconciles `mods/` (and other pack manifest files) against the new `modrinth.index.json`,
///    downloading new/updated files into `blobs/sha512/`, removing files that belonged to the old
///    pack manifest, and leaving user-added manual JARs untouched.
/// 3. Compares each new `overrides/` + `client-overrides/` file against `.deostone_pack_baseline.json`:
///    missing or unedited files are updated; user-edited files are preserved when
///    `overwrite_modified_configs` is `false`.
/// 4. Updates `.deostone_pack_baseline.json` with the new pack's baseline hashes.
pub async fn update_instance_from_mrpack(
    instance_id: &str,
    new_mrpack_path: &Path,
    overwrite_modified_configs: bool,
) -> Result<UpdateSummary> {
    let layout = DataLayout::resolve(None)?;
    update_instance_from_mrpack_in_layout(
        &layout,
        instance_id,
        new_mrpack_path,
        overwrite_modified_configs,
        None,
    )
    .await
}

pub async fn update_instance_from_mrpack_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    new_mrpack_path: &Path,
    overwrite_modified_configs: bool,
    progress: Option<&ProgressCallback>,
) -> Result<UpdateSummary> {
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: "mrpack-update".to_string(),
        },
    );

    let instance = load_instance(layout, instance_id)?;
    let instance_dir = instance.instance_dir(layout);

    let file = File::open(new_mrpack_path).map_err(|e| {
        LaunchError::io(format!("failed to open {}", new_mrpack_path.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: new_mrpack_path.to_path_buf(),
        source: e,
    })?;
    let index = read_mrpack_index_from_archive(&mut archive, new_mrpack_path)?;
    let _ = resolve_mrpack_loader_and_mc(&index.dependencies)?;

    // Step 1: Automatic pre-update backup before touching any files.
    let backup_path = create_backup_in_layout(layout, instance_id, false)?;

    let old_baseline = load_pack_baseline(&instance_dir)?.unwrap_or_default();
    let old_pack_files: BTreeSet<String> = old_baseline.pack_files.into_iter().collect();

    // Step 2: Reconcile pack manifest files (mods/ etc.) while preserving user-added JARs.
    let mut new_pack_files: BTreeSet<String> = BTreeSet::new();
    let mut download_jobs: Vec<(PathBuf, MrpackFile)> = Vec::new();
    for mr_file in &index.files {
        if !should_include_mrpack_file(mr_file) {
            continue;
        }
        let rel = validate_mrpack_rel_path(&mr_file.path)?;
        let rel_key = normalize_rel_key(&rel);
        new_pack_files.insert(rel_key);
        download_jobs.push((instance_dir.join(rel), mr_file.clone()));
    }

    let mut removed_mods = 0usize;
    for old_rel in &old_pack_files {
        if !new_pack_files.contains(old_rel) {
            if let Ok(safe_rel) = validate_mrpack_rel_path(old_rel) {
                let target = instance_dir.join(safe_rel);
                if target.is_file() {
                    fs::remove_file(&target).map_err(|e| {
                        LaunchError::io(format!("failed removing old pack file {}", target.display()), e)
                    })?;
                    removed_mods += 1;
                }
            }
        }
    }

    let added_mods = new_pack_files
        .iter()
        .filter(|rel| !old_pack_files.contains(*rel))
        .count();

    let blobs_dir = layout.root.join("blobs").join("sha512");
    fs::create_dir_all(&blobs_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", blobs_dir.display()), e)
    })?;
    download_and_materialize_mrpack_files(download_jobs, &blobs_dir, progress).await?;

    // Step 3: 3-way diff for overrides/ + client-overrides/.
    let new_overrides = collect_mrpack_overrides_map(&mut archive, new_mrpack_path)?;
    let mut new_override_hashes = BTreeMap::new();
    let mut updated_overrides = 0usize;
    let mut preserved_user_configs = Vec::new();

    for (rel_key, (safe_rel, new_bytes)) in new_overrides {
        let new_sha256 = sha256_hex(&new_bytes);
        new_override_hashes.insert(rel_key.clone(), new_sha256.clone());

        let dest = instance_dir.join(safe_rel);
        if !dest.is_file() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    LaunchError::io(format!("failed to create {}", parent.display()), e)
                })?;
            }
            fs::write(&dest, &new_bytes).map_err(|e| {
                LaunchError::io(format!("failed writing override {}", dest.display()), e)
            })?;
            updated_overrides += 1;
            continue;
        }

        let disk_sha256 = compute_file_sha256(&dest)?;
        let matches_baseline = old_baseline
            .override_hashes
            .get(&rel_key)
            .is_some_and(|base| base.eq_ignore_ascii_case(&disk_sha256));

        if matches_baseline || (old_baseline.override_hashes.get(&rel_key).is_none() && disk_sha256.eq_ignore_ascii_case(&new_sha256)) {
            if !disk_sha256.eq_ignore_ascii_case(&new_sha256) {
                fs::write(&dest, &new_bytes).map_err(|e| {
                    LaunchError::io(format!("failed writing override {}", dest.display()), e)
                })?;
                updated_overrides += 1;
            }
        } else if overwrite_modified_configs {
            fs::write(&dest, &new_bytes).map_err(|e| {
                LaunchError::io(format!("failed writing override {}", dest.display()), e)
            })?;
            updated_overrides += 1;
        } else {
            preserved_user_configs.push(rel_key);
        }
    }

    // Step 4: Update `.deostone_pack_baseline.json` with the new pack's hashes.
    let new_baseline = PackBaseline {
        pack_name: index.name,
        pack_version_id: index.version_id,
        override_hashes: new_override_hashes,
        pack_files: new_pack_files.into_iter().collect(),
    };
    save_pack_baseline(&instance_dir, &new_baseline)?;

    Ok(UpdateSummary {
        added_mods,
        removed_mods,
        updated_overrides,
        preserved_user_configs,
        backup_path,
    })
}

async fn download_mrpack_file(
    client: &reqwest::Client,
    mr_file: &MrpackFile,
    dest: &Path,
) -> Result<Vec<u8>> {
    if mr_file.downloads.is_empty() {
        return Err(LaunchError::MissingField(format!(
            "download URLs for {}",
            mr_file.path
        )));
    }
    let mut last_err = None;
    for url in &mr_file.downloads {
        match client
            .get(url)
            .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
            .send()
            .await
            .and_then(|r| r.error_for_status())
        {
            Ok(resp) => match resp.bytes().await {
                Ok(b) => return Ok(b.to_vec()),
                Err(e) => last_err = Some(LaunchError::http(format!("failed reading {url}"), e)),
            },
            Err(e) => last_err = Some(LaunchError::http(format!("GET {url} failed"), e)),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        LaunchError::MissingField(format!("download URL for {}", dest.display()))
    }))
}

fn verify_mrpack_bytes(
    path: &Path,
    bytes: &[u8],
    expected_sha512: Option<&str>,
    expected_sha1: Option<&str>,
) -> Result<()> {
    if let Some(sha512) = expected_sha512 {
        let actual = sha512_hex(bytes);
        if !actual.eq_ignore_ascii_case(sha512) {
            return Err(LaunchError::Sha1Mismatch {
                path: path.to_path_buf(),
                expected: sha512.to_string(),
                actual,
            });
        }
    }
    if let Some(sha1) = expected_sha1 {
        let actual = sha1_hex(bytes);
        if !actual.eq_ignore_ascii_case(sha1) {
            return Err(LaunchError::Sha1Mismatch {
                path: path.to_path_buf(),
                expected: sha1.to_string(),
                actual,
            });
        }
    }
    Ok(())
}

fn materialize_blob_to_dest(blob_path: &Path, bytes: &[u8], dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create {}", parent.display()), e)
        })?;
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    if fs::hard_link(blob_path, dest).is_ok() {
        return Ok(());
    }
    fs::write(dest, bytes)
        .map_err(|e| LaunchError::io(format!("failed writing {}", dest.display()), e))?;
    Ok(())
}

fn extract_mrpack_overrides_prefix(
    archive: &mut ZipArchive<File>,
    zip_path: &Path,
    prefix: &str,
    instance_dir: &Path,
    override_hashes: &mut BTreeMap<String, String>,
) -> Result<usize> {
    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: e,
        })?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");
        let Some(sub_raw) = raw_name.strip_prefix(prefix) else {
            continue;
        };
        if sub_raw.trim().is_empty() {
            continue;
        }
        let safe_rel = validate_mrpack_rel_path(sub_raw)?;
        let rel_key = normalize_rel_key(&safe_rel);
        let dest = instance_dir.join(safe_rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).map_err(|e| {
            LaunchError::io(format!("failed reading override {raw_name}"), e)
        })?;
        override_hashes.insert(rel_key, sha256_hex(&buf));
        fs::write(&dest, &buf).map_err(|e| {
            LaunchError::io(format!("failed writing override {}", dest.display()), e)
        })?;
        extracted += 1;
    }
    Ok(extracted)
}

fn collect_export_candidates(instance_dir: &Path) -> Result<Vec<ExportCandidateFile>> {
    let mut candidates = Vec::new();
    let folders = [
        ("mods", &["jar"][..]),
        ("resourcepacks", &["zip", "jar"][..]),
        ("shaderpacks", &["zip", "jar"][..]),
    ];

    for (folder, exts) in folders {
        let dir = instance_dir.join(folder);
        if !dir.is_dir() {
            continue;
        }
        collect_candidates_in_dir(&dir, instance_dir, exts, &mut candidates)?;
    }

    candidates.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(candidates)
}

fn collect_candidates_in_dir(
    dir: &Path,
    instance_dir: &Path,
    allowed_exts: &[&str],
    out: &mut Vec<ExportCandidateFile>,
) -> Result<()> {
    let entries = fs::read_dir(dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| LaunchError::io(format!("failed reading entry in {}", dir.display()), e))?;
        let path = entry.path();
        if path.is_dir() {
            collect_candidates_in_dir(&path, instance_dir, allowed_exts, out)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let matches_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| allowed_exts.iter().any(|a| a.eq_ignore_ascii_case(ext)));
        if !matches_ext {
            continue;
        }
        let bytes = fs::read(&path)
            .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
        let rel = path
            .strip_prefix(instance_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(ExportCandidateFile {
            abs_path: path,
            rel_path: rel,
            sha512: sha512_hex(&bytes),
            sha1: sha1_hex(&bytes),
            file_size: bytes.len() as u64,
        });
    }
    Ok(())
}

fn collect_override_dir(
    dir: &Path,
    instance_dir: &Path,
    out: &mut Vec<(PathBuf, String)>,
) -> Result<()> {
    let entries = fs::read_dir(dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", dir.display()), e))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| LaunchError::io(format!("failed reading entry in {}", dir.display()), e))?;
        let path = entry.path();
        if path.is_dir() {
            collect_override_dir(&path, instance_dir, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(instance_dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, format!("overrides/{rel}")));
        }
    }
    Ok(())
}

pub fn build_mrpack_export_plan(
    instance: &InstanceMetadata,
    candidates: &[ExportCandidateFile],
    resolved_by_sha512: &BTreeMap<String, ModrinthVersion>,
) -> (MrpackIndex, Vec<(PathBuf, String)>) {
    let mut dependencies = BTreeMap::new();
    dependencies.insert("minecraft".to_string(), instance.mc_version.clone());
    let loader_key = match instance.loader {
        ModLoader::Fabric => Some("fabric-loader"),
        ModLoader::Quilt => Some("quilt-loader"),
        ModLoader::NeoForge => Some("neoforge"),
        ModLoader::Forge => Some("forge"),
        ModLoader::Ornithe => Some("ornithe-loader"),
        ModLoader::Vanilla => None,
    };
    if let Some(key) = loader_key {
        dependencies.insert(
            key.to_string(),
            instance
                .loader_version
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "*".to_string()),
        );
    }

    let mut files = Vec::new();
    let mut overrides = Vec::new();

    for cand in candidates {
        let key = cand.sha512.to_ascii_lowercase();
        let matched_url = resolved_by_sha512.get(&key).and_then(|ver| {
            ver.files
                .iter()
                .find(|f| {
                    f.hashes
                        .get("sha512")
                        .is_some_and(|h| h.eq_ignore_ascii_case(&cand.sha512))
                        || f.primary
                })
                .or_else(|| ver.files.first())
                .map(|f| f.url.clone())
                .filter(|u| !u.trim().is_empty())
        });

        if let Some(url) = matched_url {
            let mut hashes = BTreeMap::new();
            hashes.insert("sha512".to_string(), cand.sha512.clone());
            hashes.insert("sha1".to_string(), cand.sha1.clone());
            files.push(MrpackFile {
                path: cand.rel_path.clone(),
                hashes,
                env: None,
                downloads: vec![url],
                file_size: Some(cand.file_size),
            });
        } else {
            overrides.push((cand.abs_path.clone(), format!("overrides/{}", cand.rel_path)));
        }
    }

    let index = MrpackIndex {
        format_version: 1,
        game: "minecraft".to_string(),
        version_id: "1.0.0".to_string(),
        name: instance.name.clone(),
        summary: Some(format!(
            "Exported from Deostone ({} {})",
            instance.mc_version,
            instance.loader.as_str()
        )),
        files,
        dependencies,
    };

    (index, overrides)
}

async fn resolve_hashes_modrinth(
    hashes: &[String],
) -> Result<BTreeMap<String, ModrinthVersion>> {
    if hashes.is_empty() {
        return Ok(BTreeMap::new());
    }

    #[derive(Serialize)]
    struct VersionFilesRequest<'a> {
        hashes: &'a [String],
        algorithm: &'static str,
    }

    let url = format!("{MODRINTH_API_BASE}/version_files");
    let client = build_http_client()?;
    let resp = client
        .post(&url)
        .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
        .json(&VersionFilesRequest {
            hashes,
            algorithm: "sha512",
        })
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("POST {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("Modrinth version_files failed for {url}"), e))?;

    let raw: BTreeMap<String, ModrinthVersion> = resp
        .json()
        .await
        .map_err(|e| LaunchError::http("failed to parse Modrinth version_files response", e))?;

    Ok(raw
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .collect())
}

/// Exports an instance to a Modrinth `.mrpack` archive:
/// - Hashes all `.jar` files in `mods/` (plus optional `resourcepacks/` and `shaderpacks/`)
///   with SHA-512 and SHA-1
/// - Batch-resolves hashes via `POST https://api.modrinth.com/v2/version_files`
/// - Emits `modrinth.index.json` (`formatVersion: 1`, `game: "minecraft"`) and copies
///   unmatched JARs + `config/` + `options.txt` into `overrides/` (skipping `saves/`,
///   `logs/`, `crash-reports/`, and `natives/`).
pub async fn export_mrpack(
    layout: &DataLayout,
    instance_id: &str,
    output_path: &Path,
) -> Result<MrpackExportSummary> {
    let instance = load_instance(layout, instance_id)?;
    let instance_dir = instance.instance_dir(layout);
    let candidates = collect_export_candidates(&instance_dir)?;

    let hashes: Vec<String> = candidates.iter().map(|c| c.sha512.clone()).collect();
    let resolved = resolve_hashes_modrinth(&hashes).await?;

    let (index, mut overrides) = build_mrpack_export_plan(&instance, &candidates, &resolved);

    let config_dir = instance_dir.join("config");
    if config_dir.is_dir() {
        collect_override_dir(&config_dir, &instance_dir, &mut overrides)?;
    }
    for opt_file in ["options.txt", "optionsof.txt"] {
        let p = instance_dir.join(opt_file);
        if p.is_file() {
            overrides.push((p, format!("overrides/{opt_file}")));
        }
    }
    overrides.sort_by(|a, b| a.1.cmp(&b.1));

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
    }

    let tmp_path = output_path.with_extension("mrpack.part");
    let file = File::create(&tmp_path).map_err(|e| {
        LaunchError::io(format!("failed to create {}", tmp_path.display()), e)
    })?;
    let mut writer = ZipWriter::new(file);
    let zip_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let index_json = serde_json::to_vec_pretty(&index)
        .map_err(|e| LaunchError::json("failed to serialize modrinth.index.json", e))?;
    writer
        .start_file("modrinth.index.json", zip_opts)
        .map_err(|e| LaunchError::Zip {
            path: tmp_path.clone(),
            source: e,
        })?;
    writer.write_all(&index_json).map_err(|e| {
        LaunchError::io("failed writing modrinth.index.json to archive", e)
    })?;

    for (src_path, archive_rel) in &overrides {
        let bytes = fs::read(src_path)
            .map_err(|e| LaunchError::io(format!("failed reading {}", src_path.display()), e))?;
        writer
            .start_file(archive_rel, zip_opts)
            .map_err(|e| LaunchError::Zip {
                path: tmp_path.clone(),
                source: e,
            })?;
        writer.write_all(&bytes).map_err(|e| {
            LaunchError::io(format!("failed writing {archive_rel} to archive"), e)
        })?;
    }

    let finished = writer.finish().map_err(|e| LaunchError::Zip {
        path: tmp_path.clone(),
        source: e,
    })?;
    drop(finished);

    if output_path.exists() {
        let _ = fs::remove_file(output_path);
    }
    fs::rename(&tmp_path, output_path).map_err(|e| {
        LaunchError::io(
            format!(
                "failed to finalize {} -> {}",
                tmp_path.display(),
                output_path.display()
            ),
            e,
        )
    })?;

    Ok(MrpackExportSummary {
        output_path: output_path.to_path_buf(),
        modrinth_files: index.files.len(),
        override_files: overrides.len(),
    })
}
