use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::SharedPoolsConfig;
use crate::error::{LaunchError, Result};
use crate::security::compute_file_sha256;

const POOL_DIR_NAME: &str = "pool";
const BLOBS_DIR_NAME: &str = "blobs";
const INDEX_FILE_NAME: &str = "index.json";
const SCREENSHOTS_DIR_NAME: &str = "screenshots";
const ACTIVE_SESSIONS_DIR_NAME: &str = ".active-sessions";
const OVERLAY_ROOT_DIR_NAME: &str = ".deostone-overlay";

/// Number of attempts for Windows handle-lag retry loop during instance deletion.
pub const SAFE_DELETE_MAX_ATTEMPTS: usize = 6;
/// Delay between Windows handle-lag retry attempts during instance deletion.
pub const SAFE_DELETE_RETRY_DELAY: Duration = Duration::from_millis(500);

/// Kind of pooled content pack stored in the content-addressed pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PoolKind {
    ResourcePacks,
    ShaderPacks,
}

impl PoolKind {
    pub fn subdir_name(self) -> &'static str {
        match self {
            Self::ResourcePacks => "resourcepacks",
            Self::ShaderPacks => "shaderpacks",
        }
    }
}

/// Strategy used to materialize a pooled asset inside an instance directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkStrategy {
    /// Same-volume NTFS hardlink (zero bytes duplicated, zero elevated privileges).
    HardLink,
    /// Unprivileged NTFS directory junction (zero bytes duplicated, zero elevated privileges).
    Junction,
    /// Cross-drive opportunistic symlink (only when OS permits without UAC).
    Symlink,
    /// Verified full-file copy fallback (e.g., cross-drive without symlink privilege).
    VerifiedCopy,
}

impl LinkStrategy {
    pub fn status_note(self) -> Option<&'static str> {
        match self {
            Self::VerifiedCopy => Some("Copied (cross-drive)"),
            _ => None,
        }
    }
}

/// Summary returned when materializing shared pools into an instance before launch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PoolMaterializeReport {
    pub hardlinked: usize,
    pub junctioned: usize,
    pub symlinked: usize,
    pub verified_copies: usize,
    pub screenshots_strategy: Option<LinkStrategy>,
}

impl PoolMaterializeReport {
    pub fn record(&mut self, strategy: LinkStrategy) {
        match strategy {
            LinkStrategy::HardLink => self.hardlinked += 1,
            LinkStrategy::Junction => self.junctioned += 1,
            LinkStrategy::Symlink => self.symlinked += 1,
            LinkStrategy::VerifiedCopy => self.verified_copies += 1,
        }
    }

    /// Returns a subtle user-facing status note when a cross-drive copy fallback occurred.
    pub fn status_note(&self) -> Option<&'static str> {
        if self.verified_copies > 0 {
            Some("Copied (cross-drive)")
        } else {
            None
        }
    }
}

/// Cached stat metadata for a previously ingested `.zip` file so repeated
/// cross-instance pool scans are fast stat-only no-ops when unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolIngestCacheEntry {
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    pub sha256: String,
}

/// Summary returned by [`sync_all_instances_to_pool`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PoolSyncReport {
    pub instances_scanned: usize,
    pub resource_packs_ingested: usize,
    pub shader_packs_ingested: usize,
    pub screenshots_migrated: usize,
}

/// Lightweight pool index stored at `<data_dir>/pool/index.json` mapping original
/// `.zip` filenames to immutable lowercase SHA-256 blob hashes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PoolIndex {
    pub resourcepacks: BTreeMap<String, String>,
    pub shaderpacks: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ingest_cache: BTreeMap<String, PoolIngestCacheEntry>,
}

impl PoolIndex {
    pub fn map_for(&self, kind: PoolKind) -> &BTreeMap<String, String> {
        match kind {
            PoolKind::ResourcePacks => &self.resourcepacks,
            PoolKind::ShaderPacks => &self.shaderpacks,
        }
    }

    pub fn map_for_mut(&mut self, kind: PoolKind) -> &mut BTreeMap<String, String> {
        match kind {
            PoolKind::ResourcePacks => &mut self.resourcepacks,
            PoolKind::ShaderPacks => &mut self.shaderpacks,
        }
    }

    pub fn upsert(&mut self, kind: PoolKind, filename: String, sha256: String) {
        self.map_for_mut(kind)
            .insert(filename, sha256.to_ascii_lowercase());
    }

    pub fn referenced_hashes(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        for hash in self.resourcepacks.values().chain(self.shaderpacks.values()) {
            set.insert(hash.to_ascii_lowercase());
        }
        set
    }
}

/// Returns `<data_root>/pool`.
pub fn pool_root_dir(data_root: &Path) -> PathBuf {
    data_root.join(POOL_DIR_NAME)
}

/// Returns `<data_root>/pool/blobs`.
pub fn pool_blobs_dir(data_root: &Path) -> PathBuf {
    pool_root_dir(data_root).join(BLOBS_DIR_NAME)
}

/// Returns `<data_root>/pool/blobs/<sha256>.zip`.
pub fn pool_blob_path(data_root: &Path, sha256: &str) -> PathBuf {
    pool_blobs_dir(data_root).join(format!("{}.zip", sha256.to_ascii_lowercase()))
}

/// Returns `<data_root>/pool/index.json`.
pub fn pool_index_path(data_root: &Path) -> PathBuf {
    pool_root_dir(data_root).join(INDEX_FILE_NAME)
}

/// Returns `<data_root>/pool/screenshots`.
pub fn pool_screenshots_dir(data_root: &Path) -> PathBuf {
    pool_root_dir(data_root).join(SCREENSHOTS_DIR_NAME)
}

/// Returns `<data_root>/pool/<resourcepacks|shaderpacks>`.
pub fn pool_kind_dir(data_root: &Path, kind: PoolKind) -> PathBuf {
    pool_root_dir(data_root).join(kind.subdir_name())
}

/// Returns `<data_root>/pool/.active-sessions`.
pub fn pool_active_sessions_dir(data_root: &Path) -> PathBuf {
    pool_root_dir(data_root).join(ACTIVE_SESSIONS_DIR_NAME)
}

/// Returns `<instance_dir>/.deostone-overlay/shaderpacks-upper`.
pub fn instance_shader_overlay_upper(instance_dir: &Path) -> PathBuf {
    instance_dir
        .join(OVERLAY_ROOT_DIR_NAME)
        .join("shaderpacks-upper")
}

/// Returns `<instance_dir>/.deostone-overlay/shaderpacks-work`.
pub fn instance_shader_overlay_work(instance_dir: &Path) -> PathBuf {
    instance_dir
        .join(OVERLAY_ROOT_DIR_NAME)
        .join("shaderpacks-work")
}

/// RAII session marker recording that a Deostone child process is actively running.
/// Prevents [`gc_unreferenced_blobs`] from removing blobs while instances are live.
pub struct PoolSessionGuard {
    marker_path: PathBuf,
}

impl PoolSessionGuard {
    pub fn acquire(data_root: &Path) -> Result<Self> {
        Self::acquire_for_account(data_root, None)
    }

    pub fn acquire_for_account(data_root: &Path, account_uuid: Option<&str>) -> Result<Self> {
        let dir = pool_active_sessions_dir(data_root);
        fs::create_dir_all(&dir).map_err(|e| {
            LaunchError::io(
                format!("failed to create active sessions dir {}", dir.display()),
                e,
            )
        })?;
        let pid = std::process::id();
        let marker_path = dir.join(format!("{pid}-{}.lock", Uuid::new_v4()));
        let mut contents = format!("{pid}\n");
        if let Some(uuid) = account_uuid.map(normalize_session_uuid).filter(|u| !u.is_empty()) {
            contents.push_str(&format!("account_uuid={uuid}\n"));
        }
        fs::write(&marker_path, contents).map_err(|e| {
            LaunchError::io(
                format!(
                    "failed to write active session marker {}",
                    marker_path.display()
                ),
                e,
            )
        })?;
        Ok(Self { marker_path })
    }
}

fn normalize_session_uuid(uuid: &str) -> String {
    uuid.trim()
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Returns `true` if another active Deostone child session marker is present for the
/// given account UUID (ignoring dashes and ASCII case).
pub fn has_active_session_for_account(data_root: &Path, account_uuid: &str) -> bool {
    let target = normalize_session_uuid(account_uuid);
    if target.is_empty() {
        return false;
    }
    let dir = pool_active_sessions_dir(data_root);
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let needle = format!("account_uuid={target}");
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(".lock"))
        {
            continue;
        }
        if let Ok(content) = fs::read_to_string(entry.path()) {
            if content.lines().any(|line| line.trim().eq_ignore_ascii_case(&needle)) {
                return true;
            }
        }
    }
    false
}

impl Drop for PoolSessionGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.marker_path);
    }
}

/// Returns `true` if any active Deostone child session markers are present.
pub fn has_active_child_processes(data_root: &Path) -> bool {
    let dir = pool_active_sessions_dir(data_root);
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(".lock"))
    })
}

/// Loads `<data_root>/pool/index.json`, returning an empty index if missing.
pub fn load_pool_index(data_root: &Path) -> PoolIndex {
    let path = pool_index_path(data_root);
    let Ok(bytes) = fs::read(path) else {
        return PoolIndex::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Atomically writes `<data_root>/pool/index.json`.
pub fn save_pool_index(data_root: &Path, index: &PoolIndex) -> Result<()> {
    let root = pool_root_dir(data_root);
    fs::create_dir_all(&root).map_err(|e| {
        LaunchError::io(format!("failed to create pool dir {}", root.display()), e)
    })?;
    let path = pool_index_path(data_root);
    let json = serde_json::to_vec_pretty(index)
        .map_err(|e| LaunchError::json("failed to serialize pool index.json", e))?;
    let tmp = root.join(format!("index.{}.json.part", Uuid::new_v4()));
    fs::write(&tmp, json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to save {}", path.display()), e))?;
    Ok(())
}

/// Returns `true` if `filename` is a pooled `.zip` pack (case-insensitive) and not a
/// per-instance shader config file like `<pack>.zip.txt`.
pub fn is_poolable_zip_filename(filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    lower.ends_with(".zip") && !lower.starts_with('.')
}

/// Stores a `.zip` pack as an immutable content-addressed blob under
/// `<data_root>/pool/blobs/<sha256>.zip`, updates `<data_root>/pool/index.json`,
/// and ensures `<data_root>/pool/<kind>/<filename>` points to the immutable blob.
///
/// Existing blobs are never overwritten, preventing Windows `ZipFile` read-lock collisions.
pub fn ingest_zip_into_pool(
    data_root: &Path,
    kind: PoolKind,
    source_zip: &Path,
    filename: Option<&str>,
) -> Result<String> {
    let mut index = load_pool_index(data_root);
    let mut index_dirty = false;
    let sha256 = ingest_zip_into_pool_with_index(
        data_root,
        kind,
        source_zip,
        filename,
        &mut index,
        &mut index_dirty,
    )?;
    if index_dirty {
        save_pool_index(data_root, &index)?;
    }
    Ok(sha256)
}

fn ingest_zip_into_pool_with_index(
    data_root: &Path,
    kind: PoolKind,
    source_zip: &Path,
    filename: Option<&str>,
    index: &mut PoolIndex,
    index_dirty: &mut bool,
) -> Result<String> {
    let effective_name = filename
        .map(ToOwned::to_owned)
        .or_else(|| {
            source_zip
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .ok_or_else(|| {
            LaunchError::Other(format!(
                "cannot determine filename for pooled pack {}",
                source_zip.display()
            ))
        })?;

    if !is_poolable_zip_filename(&effective_name) {
        return Err(LaunchError::Other(format!(
            "refusing to pool non-zip pack '{effective_name}'"
        )));
    }

    let sha256 = compute_file_sha256(source_zip)?;
    let blobs_dir = pool_blobs_dir(data_root);
    fs::create_dir_all(&blobs_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool blobs dir {}", blobs_dir.display()),
            e,
        )
    })?;

    let blob_path = pool_blob_path(data_root, &sha256);
    if !blob_path.exists() {
        let tmp = blobs_dir.join(format!("{sha256}.{}.part", Uuid::new_v4()));
        fs::copy(source_zip, &tmp).map_err(|e| {
            LaunchError::io(
                format!(
                    "failed to copy {} into pool blob staging {}",
                    source_zip.display(),
                    tmp.display()
                ),
                e,
            )
        })?;
        // Immutable blob contract: never overwrite an existing blob.
        if blob_path.exists() {
            let _ = fs::remove_file(&tmp);
        } else if let Err(err) = fs::rename(&tmp, &blob_path) {
            let _ = fs::remove_file(&tmp);
            if !blob_path.exists() {
                return Err(LaunchError::io(
                    format!("failed to commit pool blob {}", blob_path.display()),
                    err,
                ));
            }
        }
    }

    if index.map_for(kind).get(&effective_name).map(String::as_str) != Some(sha256.as_str()) {
        index.upsert(kind, effective_name.clone(), sha256.clone());
        *index_dirty = true;
    }

    // Maintain a same-volume hardlinked view under `<data_root>/pool/<kind>/<filename>`
    // so Linux `bwrap` mounts (`--ro-bind` / `--overlay-src`) see original filenames directly.
    let view_dir = pool_kind_dir(data_root, kind);
    fs::create_dir_all(&view_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool view dir {}", view_dir.display()),
            e,
        )
    })?;
    let view_path = view_dir.join(&effective_name);
    ensure_same_volume_hardlink_or_copy(&blob_path, &view_path, &sha256)?;

    Ok(sha256)
}

fn file_size_and_mtime(meta: &fs::Metadata) -> Option<(u64, u64, u32)> {
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((meta.len(), dur.as_secs(), dur.subsec_nanos()))
}

fn instance_uses_shared_pools(instance_dir: &Path) -> bool {
    #[derive(Deserialize)]
    struct InstancePoolFlag {
        #[serde(default = "default_true")]
        use_shared_pools: bool,
    }
    fn default_true() -> bool {
        true
    }
    let meta_path = crate::instances::instance_meta_path(instance_dir);
    let Ok(bytes) = fs::read(&meta_path) else {
        return true;
    };
    serde_json::from_slice::<InstancePoolFlag>(&bytes)
        .map(|m| m.use_shared_pools)
        .unwrap_or(true)
}

fn instance_cache_key(instance_dir: &Path, kind: PoolKind, filename: &str) -> String {
    let inst_name = instance_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| instance_dir.to_string_lossy().into_owned());
    format!("{inst_name}/{}/{filename}", kind.subdir_name())
}

fn is_file_cached_with_hash(
    path: &Path,
    cache_key: &str,
    expected_sha256: &str,
    index: &PoolIndex,
) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let Some((size, mtime_secs, mtime_nanos)) = file_size_and_mtime(&meta) else {
        return false;
    };
    let Some(cached) = index.ingest_cache.get(cache_key) else {
        return false;
    };
    cached.size == size
        && cached.mtime_secs == mtime_secs
        && cached.mtime_nanos == mtime_nanos
        && cached.sha256.eq_ignore_ascii_case(expected_sha256)
}

fn record_file_ingest_cache(
    path: &Path,
    cache_key: String,
    sha256: String,
    index: &mut PoolIndex,
    index_dirty: &mut bool,
) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    let Some((size, mtime_secs, mtime_nanos)) = file_size_and_mtime(&meta) else {
        return;
    };
    let entry = PoolIngestCacheEntry {
        size,
        mtime_secs,
        mtime_nanos,
        sha256: sha256.to_ascii_lowercase(),
    };
    if index.ingest_cache.get(&cache_key) != Some(&entry) {
        index.ingest_cache.insert(cache_key, entry);
        *index_dirty = true;
    }
}

fn ingest_pack_dir_with_index(
    data_root: &Path,
    instance_dir: &Path,
    kind: PoolKind,
    index: &mut PoolIndex,
    index_dirty: &mut bool,
) -> Result<usize> {
    let pack_dir = instance_dir.join(kind.subdir_name());
    if !pack_dir.is_dir() {
        return Ok(0);
    }
    let Ok(entries) = fs::read_dir(&pack_dir) else {
        return Ok(0);
    };
    let mut ingested = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !meta.is_file() || !is_poolable_zip_filename(&name) {
            continue;
        }
        let cache_key = instance_cache_key(instance_dir, kind, &name);
        if let Some(indexed_hash) = index.map_for(kind).get(&name) {
            if is_file_cached_with_hash(&path, &cache_key, indexed_hash, index)
                && pool_blob_path(data_root, indexed_hash).is_file()
                && pool_kind_dir(data_root, kind).join(&name).is_file()
            {
                continue;
            }
        }
        let sha256 = ingest_zip_into_pool_with_index(
            data_root,
            kind,
            &path,
            Some(&name),
            index,
            index_dirty,
        )?;
        record_file_ingest_cache(&path, cache_key, sha256, index, index_dirty);
        ingested += 1;
    }
    Ok(ingested)
}

/// Scans every instance under `<data_dir>/instances/` that has `use_shared_pools` enabled
/// and ingests all enabled shared-pool assets into `<data_dir>/pool/`:
///
/// - When `share_shader_packs` is ON: ingests `.zip` files (never `.zip.txt`) from each
///   opted-in instance's `shaderpacks/` into `pool/blobs/<sha256>.zip` + `index.json`.
/// - When `share_resource_packs` is ON: ingests `.zip` files from each opted-in instance's
///   `resourcepacks/` into `pool/blobs/<sha256>.zip` + `index.json`.
/// - When `share_screenshots` is ON: migrates local screenshots from each opted-in instance's
///   `screenshots/` into `pool/screenshots/` (and on Windows replaces emptied local folders
///   with an NTFS junction so source instances keep seeing their screenshots).
///
/// Repeated calls are fast stat-only no-ops for `.zip` files already indexed with matching
/// `(size, mtime)` and intact pool blobs.
pub fn sync_all_instances_to_pool(
    data_dir: &Path,
    config: SharedPoolsConfig,
) -> Result<PoolSyncReport> {
    let mut report = PoolSyncReport::default();
    if !config.any_enabled() {
        return Ok(report);
    }

    let instances_root = data_dir.join("instances");
    if !instances_root.is_dir() {
        return Ok(report);
    }

    let entries = fs::read_dir(&instances_root).map_err(|e| {
        LaunchError::io(
            format!(
                "failed to read instances directory {}",
                instances_root.display()
            ),
            e,
        )
    })?;

    let mut index = load_pool_index(data_dir);
    let mut index_dirty = false;
    let pool_shots = pool_screenshots_dir(data_dir);

    for entry in entries.flatten() {
        let inst_dir = entry.path();
        let Ok(meta) = fs::symlink_metadata(&inst_dir) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() || is_windows_reparse_point(&inst_dir) {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if dir_name.starts_with('.') {
            continue;
        }
        if !instance_uses_shared_pools(&inst_dir) {
            continue;
        }

        report.instances_scanned += 1;

        if config.share_resource_packs {
            report.resource_packs_ingested += ingest_pack_dir_with_index(
                data_dir,
                &inst_dir,
                PoolKind::ResourcePacks,
                &mut index,
                &mut index_dirty,
            )?;
        }

        if config.share_shader_packs {
            report.shader_packs_ingested += ingest_pack_dir_with_index(
                data_dir,
                &inst_dir,
                PoolKind::ShaderPacks,
                &mut index,
                &mut index_dirty,
            )?;
        }

        if config.share_screenshots {
            let inst_shots = inst_dir.join(SCREENSHOTS_DIR_NAME);
            if let Ok(shots_meta) = fs::symlink_metadata(&inst_shots) {
                let already_linked =
                    shots_meta.file_type().is_symlink() || is_windows_reparse_point(&inst_shots);
                if shots_meta.is_dir() && !already_linked {
                    report.screenshots_migrated +=
                        migrate_local_files_into_pool_no_overwrite(&inst_shots, &pool_shots)?;
                    #[cfg(windows)]
                    {
                        let _ = link_screenshots_dir_windows(data_dir, &inst_dir)?;
                    }
                }
            }
        }
    }

    if index_dirty {
        save_pool_index(data_dir, &index)?;
    }

    Ok(report)
}

/// Returns `true` when an I/O error indicates CoW reflink (`FICLONE`) is unsupported
/// on the source/destination filesystem (`EXDEV`, `EOPNOTSUPP`, `EINVAL`, or `ErrorKind::Unsupported`).
pub fn is_reflink_unsupported_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
    ) {
        return true;
    }
    #[cfg(unix)]
    {
        // EXDEV=18, EINVAL=22, ENOTSUP=45 (macOS/BSD), EOPNOTSUPP=95 (Linux)
        if let Some(code) = err.raw_os_error() {
            if matches!(code, 18 | 22 | 45 | 95) {
                return true;
            }
        }
    }
    false
}

/// Probe-and-latch helper for Btrfs/XFS `FICLONE` CoW file copying.
///
/// Probes `reflink_copy::reflink_or_copy` on the first file; if the filesystem falls back to
/// copy (`Ok(Some(_))`) or returns `EXDEV`/`EOPNOTSUPP`/`EINVAL`, latches to `std::fs::copy`
/// for all remaining files so bulk copies never pay repeated failing ioctls.
#[derive(Debug, Default)]
pub struct CowCopyLatch {
    latched_to_copy: bool,
}

impl CowCopyLatch {
    pub fn new() -> Self {
        Self {
            latched_to_copy: false,
        }
    }

    pub fn is_latched_to_copy(&self) -> bool {
        self.latched_to_copy
    }

    pub fn copy_file(&mut self, src: &Path, dst: &Path) -> Result<()> {
        self.copy_file_with_probe(src, dst, |s, d| reflink_copy::reflink_or_copy(s, d))
    }

    pub fn copy_file_with_probe<F>(&mut self, src: &Path, dst: &Path, mut probe_op: F) -> Result<()>
    where
        F: FnMut(&Path, &Path) -> std::io::Result<Option<u64>>,
    {
        if !self.latched_to_copy {
            match probe_op(src, dst) {
                Ok(None) => return Ok(()),
                Ok(Some(_)) => {
                    self.latched_to_copy = true;
                    return Ok(());
                }
                Err(e) if is_reflink_unsupported_error(&e) => {
                    self.latched_to_copy = true;
                }
                Err(e) => {
                    return Err(LaunchError::io(
                        format!("failed to copy {} -> {}", src.display(), dst.display()),
                        e,
                    ));
                }
            }
        }
        fs::copy(src, dst).map_err(|e| {
            LaunchError::io(
                format!("failed to copy {} -> {}", src.display(), dst.display()),
                e,
            )
        })?;
        Ok(())
    }
}

/// Recursively copies `src` into `dst` using Btrfs/XFS `FICLONE` CoW reflinks with a
/// probe-and-latch fallback to `std::fs::copy` on unsupported filesystems.
///
/// Never sets `chattr +C` (NOCOW) on any directory or file.
pub fn copy_dir_cow(src: &Path, dst: &Path) -> Result<()> {
    let mut latch = CowCopyLatch::new();
    copy_dir_cow_inner(src, dst, &mut latch, &mut |s, d| {
        reflink_copy::reflink_or_copy(s, d)
    })
}

/// Testable variant of [`copy_dir_cow`] accepting a custom reflink probe closure and returning
/// whether the latch tripped to `std::fs::copy`.
pub fn copy_dir_cow_with_probe<F>(src: &Path, dst: &Path, mut probe_op: F) -> Result<bool>
where
    F: FnMut(&Path, &Path) -> std::io::Result<Option<u64>>,
{
    let mut latch = CowCopyLatch::new();
    copy_dir_cow_inner(src, dst, &mut latch, &mut probe_op)?;
    Ok(latch.is_latched_to_copy())
}

fn copy_dir_cow_inner<F>(
    src: &Path,
    dst: &Path,
    latch: &mut CowCopyLatch,
    probe_op: &mut F,
) -> Result<()>
where
    F: FnMut(&Path, &Path) -> std::io::Result<Option<u64>>,
{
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
            copy_dir_cow_inner(&path, &target, latch, probe_op)?;
        } else if path.is_file() {
            latch.copy_file_with_probe(&path, &target, |s, d| probe_op(s, d))?;
        }
    }
    Ok(())
}

fn ensure_same_volume_hardlink_or_copy(blob: &Path, dest: &Path, expected_sha256: &str) -> Result<()> {
    if dest.exists() {
        if let Ok(existing_hash) = compute_file_sha256(dest) {
            if existing_hash.eq_ignore_ascii_case(expected_sha256) {
                return Ok(());
            }
        }
        let _ = fs::remove_file(dest);
    }
    if fs::hard_link(blob, dest).is_ok() {
        return Ok(());
    }
    reflink_copy::reflink_or_copy(blob, dest).map_err(|e| {
        LaunchError::io(
            format!(
                "failed to materialize pool view {} -> {}",
                blob.display(),
                dest.display()
            ),
            e,
        )
    })?;
    Ok(())
}

/// Garbage-collects unreferenced `.zip` blobs from `<data_root>/pool/blobs/`.
///
/// Refuses to delete anything while any Deostone child process session is active.
pub fn gc_unreferenced_blobs(data_root: &Path) -> Result<usize> {
    if has_active_child_processes(data_root) {
        return Ok(0);
    }
    let blobs_dir = pool_blobs_dir(data_root);
    if !blobs_dir.is_dir() {
        return Ok(0);
    }
    let referenced = load_pool_index(data_root).referenced_hashes();
    let mut removed = 0usize;
    let entries = fs::read_dir(&blobs_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to read pool blobs dir {}", blobs_dir.display()),
            e,
        )
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".zip") else {
            continue;
        };
        if !referenced.contains(&stem.to_ascii_lowercase()) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Verified full-file copy fallback used when hardlink and symlink cannot be created.
pub fn verified_copy_blob(blob: &Path, dest: &Path) -> Result<LinkStrategy> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(
                format!("failed to create destination dir {}", parent.display()),
                e,
            )
        })?;
    }
    let expected_hash = compute_file_sha256(blob)?;
    let tmp = dest.with_extension("zip.part");
    reflink_copy::reflink_or_copy(blob, &tmp).map_err(|e| {
        LaunchError::io(
            format!("failed to copy {} -> {}", blob.display(), tmp.display()),
            e,
        )
    })?;
    let actual_hash = compute_file_sha256(&tmp)?;
    if !actual_hash.eq_ignore_ascii_case(&expected_hash) {
        let _ = fs::remove_file(&tmp);
        return Err(LaunchError::Other(format!(
            "verified copy hash mismatch for {} (expected {expected_hash}, got {actual_hash})",
            dest.display()
        )));
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        LaunchError::io(
            format!("failed to commit verified copy {}", dest.display()),
            e,
        )
    })?;
    Ok(LinkStrategy::VerifiedCopy)
}

/// 4-tier Windows unprivileged linking cascade for a `.zip` blob:
/// 1. Same-volume `fs::hard_link(blob, dest)` -> [`LinkStrategy::HardLink`]
/// 2. Cross-drive opportunistic `symlink_file(blob, dest)` (silently catching
///    `ERROR_PRIVILEGE_NOT_HELD` / os error `1314`, never prompting UAC) -> [`LinkStrategy::Symlink`]
/// 3. Verified `fs::copy` fallback -> [`LinkStrategy::VerifiedCopy`]
#[cfg(windows)]
pub fn link_zip_blob_windows(blob: &Path, dest: &Path) -> Result<LinkStrategy> {
    link_zip_blob_windows_with_ops(
        blob,
        dest,
        |src, dst| fs::hard_link(src, dst),
        |src, dst| std::os::windows::fs::symlink_file(src, dst),
    )
}

/// Internal testable implementation of the Windows `.zip` 4-tier fallback cascade.
#[cfg(any(windows, test))]
pub(crate) fn link_zip_blob_windows_with_ops<FHard, FSym>(
    blob: &Path,
    dest: &Path,
    hard_link_op: FHard,
    symlink_op: FSym,
) -> Result<LinkStrategy>
where
    FHard: Fn(&Path, &Path) -> std::io::Result<()>,
    FSym: Fn(&Path, &Path) -> std::io::Result<()>,
{
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(
                format!("failed to create destination dir {}", parent.display()),
                e,
            )
        })?;
    }

    // Never overwrite through an existing hardlink/symlink; unlink first.
    if let Ok(meta) = fs::symlink_metadata(dest) {
        if meta.is_file() || meta.file_type().is_symlink() {
            let _ = fs::remove_file(dest);
        }
    }

    // Tier 1: Same-volume hardlink (zero bytes, zero privileges)
    if hard_link_op(blob, dest).is_ok() {
        return Ok(LinkStrategy::HardLink);
    }

    // Tier 3 (for cross-drive .zip): Opportunistic symlink_file, silently catching 1314
    match symlink_op(blob, dest) {
        Ok(()) => return Ok(LinkStrategy::Symlink),
        Err(err) => {
            // Silently swallow ERROR_PRIVILEGE_NOT_HELD (1314) and other symlink failures.
            let _is_privilege_denied = err.raw_os_error() == Some(1314);
        }
    }

    // Tier 4: Verified full-file copy fallback
    verified_copy_blob(blob, dest)
}

/// Tier 2 (for unpacked folder packs & screenshots on Windows): creates an unprivileged
/// NTFS directory junction (`junction::create`).
#[cfg(windows)]
pub fn link_dir_junction_windows(pool_dir: &Path, dest: &Path) -> Result<LinkStrategy> {
    fs::create_dir_all(pool_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool directory {}", pool_dir.display()),
            e,
        )
    })?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(
                format!("failed to create parent directory {}", parent.display()),
                e,
            )
        })?;
    }
    if junction::exists(dest).unwrap_or(false) {
        if let Ok(target) = junction::get_target(dest) {
            if paths_match_canonical(&target, pool_dir) {
                return Ok(LinkStrategy::Junction);
            }
        }
        // Strip stale junction without recursing into its target.
        fs::remove_dir(dest).map_err(|e| {
            LaunchError::io(
                format!("failed to remove stale junction {}", dest.display()),
                e,
            )
        })?;
    }
    junction::create(pool_dir, dest).map_err(|e| {
        LaunchError::io(
            format!(
                "failed to create NTFS junction {} -> {}",
                dest.display(),
                pool_dir.display()
            ),
            e,
        )
    })?;
    Ok(LinkStrategy::Junction)
}

#[cfg(windows)]
fn paths_match_canonical(a: &Path, b: &Path) -> bool {
    let ca = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

/// Migrates any existing local files from `local_dir` into `pool_dir` without overwriting
/// existing pool filenames.
pub fn migrate_local_files_into_pool_no_overwrite(local_dir: &Path, pool_dir: &Path) -> Result<usize> {
    fs::create_dir_all(pool_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool dir {}", pool_dir.display()),
            e,
        )
    })?;
    if !local_dir.is_dir() {
        return Ok(0);
    }
    let mut moved = 0usize;
    let entries = fs::read_dir(local_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to read local dir {}", local_dir.display()),
            e,
        )
    })?;
    for entry in entries.flatten() {
        let src = entry.path();
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let dest = pool_dir.join(entry.file_name());
        if dest.exists() {
            // Do not overwrite duplicate in pool; remove local copy only if identical.
            if let (Ok(h1), Ok(h2)) = (compute_file_sha256(&src), compute_file_sha256(&dest)) {
                if h1.eq_ignore_ascii_case(&h2) {
                    let _ = fs::remove_file(&src);
                }
            }
            continue;
        }
        if fs::rename(&src, &dest).is_err() {
            fs::copy(&src, &dest).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to migrate {} -> {}",
                        src.display(),
                        dest.display()
                    ),
                    e,
                )
            })?;
            let _ = fs::remove_file(&src);
        }
        moved += 1;
    }
    Ok(moved)
}

/// Links `<instance_dir>/screenshots` to `<data_root>/pool/screenshots` via NTFS junction,
/// migrating any existing local screenshots into the pool first without overwriting duplicates.
#[cfg(windows)]
pub fn link_screenshots_dir_windows(
    data_root: &Path,
    instance_dir: &Path,
) -> Result<LinkStrategy> {
    let pool_shots = pool_screenshots_dir(data_root);
    fs::create_dir_all(&pool_shots).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool screenshots dir {}", pool_shots.display()),
            e,
        )
    })?;

    let inst_shots = instance_dir.join(SCREENSHOTS_DIR_NAME);
    if junction::exists(&inst_shots).unwrap_or(false) {
        return link_dir_junction_windows(&pool_shots, &inst_shots);
    }

    if let Ok(meta) = fs::symlink_metadata(&inst_shots) {
        if meta.is_dir() && !meta.file_type().is_symlink() {
            migrate_local_files_into_pool_no_overwrite(&inst_shots, &pool_shots)?;
            // Only replace with junction if directory is now empty (no conflicting non-identical files).
            let is_empty = fs::read_dir(&inst_shots)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if is_empty {
                fs::remove_dir(&inst_shots).map_err(|e| {
                    LaunchError::io(
                        format!(
                            "failed to replace empty local screenshots dir {}",
                            inst_shots.display()
                        ),
                        e,
                    )
                })?;
            } else {
                // Keep local dir untouched if user has conflicting non-identical files/subdirs.
                return Ok(LinkStrategy::VerifiedCopy);
            }
        }
    }

    link_dir_junction_windows(&pool_shots, &inst_shots)
}

/// Materializes shared pools for an instance before launch.
///
/// - On Windows:
///   - Keeps `<instance>/resourcepacks/` and `<instance>/shaderpacks/` as real directories
///     so Iris/OptiFine `<pack>.zip.txt` shader configs stay strictly isolated per instance.
///   - Ingests local `.zip` files into immutable `<pool>/blobs/<sha256>.zip` and populates
///     pooled `.zip` files via the 4-tier cascade (`HardLink` -> `Symlink` -> `VerifiedCopy`),
///     and unpacked folder packs via `Junction`.
///   - Links `<instance>/screenshots/` to `<pool>/screenshots/` via NTFS junction.
/// - On Linux:
///   - Ensures pool views and overlay dirs exist, ingests local `.zip`s & screenshots into
///     the pool, and validates all host mount paths via `symlink_metadata()` (CWE-61 guard)
///     so `bwrap` can safely mount them (`--ro-bind`, `--bind`, `--overlay-src` / `--overlay`).
pub fn prepare_instance_pools(
    data_root: &Path,
    instance_dir: &Path,
    effective: SharedPoolsConfig,
) -> Result<PoolMaterializeReport> {
    let mut report = PoolMaterializeReport::default();
    if !effective.any_enabled() {
        return Ok(report);
    }

    // Auto-ingest enabled assets from all opted-in instances before linking the target
    // instance (fast stat-only no-op when files are already indexed).
    let _ = sync_all_instances_to_pool(data_root, effective)?;

    #[cfg(windows)]
    {
        if effective.share_resource_packs {
            materialize_pack_dir_windows(
                data_root,
                instance_dir,
                PoolKind::ResourcePacks,
                &mut report,
            )?;
        }
        if effective.share_shader_packs {
            materialize_pack_dir_windows(
                data_root,
                instance_dir,
                PoolKind::ShaderPacks,
                &mut report,
            )?;
        }
        if effective.share_screenshots {
            let strat = link_screenshots_dir_windows(data_root, instance_dir)?;
            report.screenshots_strategy = Some(strat);
            report.record(strat);
        }
    }

    #[cfg(not(windows))]
    {
        let bwrap_ready = crate::linux_preflight::is_bwrap_usable();
        if effective.share_resource_packs {
            prepare_pack_dir_posix(data_root, instance_dir, PoolKind::ResourcePacks)?;
            if !bwrap_ready {
                materialize_pack_dir_posix_fallback(
                    data_root,
                    instance_dir,
                    PoolKind::ResourcePacks,
                    &mut report,
                )?;
            }
        }
        if effective.share_shader_packs {
            prepare_pack_dir_posix(data_root, instance_dir, PoolKind::ShaderPacks)?;
            if bwrap_ready {
                let upper = instance_shader_overlay_upper(instance_dir);
                let work = instance_shader_overlay_work(instance_dir);
                fs::create_dir_all(&upper).map_err(|e| {
                    LaunchError::io(
                        format!("failed to create shader overlay upper {}", upper.display()),
                        e,
                    )
                })?;
                fs::create_dir_all(&work).map_err(|e| {
                    LaunchError::io(
                        format!("failed to create shader overlay work {}", work.display()),
                        e,
                    )
                })?;
            } else {
                materialize_pack_dir_posix_fallback(
                    data_root,
                    instance_dir,
                    PoolKind::ShaderPacks,
                    &mut report,
                )?;
            }
        }
        if effective.share_screenshots {
            let pool_shots = pool_screenshots_dir(data_root);
            let inst_shots = instance_dir.join(SCREENSHOTS_DIR_NAME);
            fs::create_dir_all(&pool_shots).map_err(|e| {
                LaunchError::io(
                    format!("failed to create pool screenshots dir {}", pool_shots.display()),
                    e,
                )
            })?;
            fs::create_dir_all(&inst_shots).map_err(|e| {
                LaunchError::io(
                    format!("failed to create instance screenshots dir {}", inst_shots.display()),
                    e,
                )
            })?;
            migrate_local_files_into_pool_no_overwrite(&inst_shots, &pool_shots)?;
        }
        if bwrap_ready {
            validate_bwrap_pool_mount_paths(data_root, instance_dir, effective)?;
        }
    }

    Ok(report)
}

#[cfg(windows)]
fn materialize_pack_dir_windows(
    data_root: &Path,
    instance_dir: &Path,
    kind: PoolKind,
    report: &mut PoolMaterializeReport,
) -> Result<()> {
    let inst_dir = instance_dir.join(kind.subdir_name());
    fs::create_dir_all(&inst_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create instance pack dir {}", inst_dir.display()),
            e,
        )
    })?;
    let pool_view = pool_kind_dir(data_root, kind);
    fs::create_dir_all(&pool_view).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool pack dir {}", pool_view.display()),
            e,
        )
    })?;

    // Step 1: Ingest any local `.zip` files into the immutable blob store (leaving `.zip.txt`
    // and other config files strictly untouched in the instance directory). Fast no-op if
    // already indexed by `sync_all_instances_to_pool`.
    let mut index = load_pool_index(data_root);
    let mut index_dirty = false;
    let _ = ingest_pack_dir_with_index(data_root, instance_dir, kind, &mut index, &mut index_dirty)?;

    // Step 2: Populate all indexed `.zip` blobs into `<instance>/<kind>/` via 4-tier cascade.
    let entries: Vec<(String, String)> = index
        .map_for(kind)
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (filename, sha256) in entries {
        let blob = pool_blob_path(data_root, &sha256);
        if !blob.is_file() {
            continue;
        }
        let dest = inst_dir.join(&filename);
        let cache_key = instance_cache_key(instance_dir, kind, &filename);
        if dest.exists() {
            if is_file_cached_with_hash(&dest, &cache_key, &sha256, &index) {
                continue;
            }
            if let Ok(existing_hash) = compute_file_sha256(&dest) {
                if existing_hash.eq_ignore_ascii_case(&sha256) {
                    record_file_ingest_cache(&dest, cache_key, sha256, &mut index, &mut index_dirty);
                    continue;
                }
            }
        }
        let strategy = link_zip_blob_windows(&blob, &dest)?;
        record_file_ingest_cache(&dest, cache_key, sha256, &mut index, &mut index_dirty);
        report.record(strategy);
    }
    if index_dirty {
        save_pool_index(data_root, &index)?;
    }

    // Step 3: Link any unpacked folder packs present in `<pool>/<kind>/` via NTFS junction.
    if let Ok(entries) = fs::read_dir(&pool_view) {
        for entry in entries.flatten() {
            let pool_entry = entry.path();
            let Ok(meta) = fs::symlink_metadata(&pool_entry) else {
                continue;
            };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                let dest = inst_dir.join(entry.file_name());
                if dest.exists() && !junction::exists(&dest).unwrap_or(false) {
                    continue;
                }
                let strategy = link_dir_junction_windows(&pool_entry, &dest)?;
                report.record(strategy);
            }
        }
    }

    Ok(())
}

#[cfg(not(windows))]
fn prepare_pack_dir_posix(data_root: &Path, instance_dir: &Path, kind: PoolKind) -> Result<()> {
    let inst_dir = instance_dir.join(kind.subdir_name());
    fs::create_dir_all(&inst_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create instance pack dir {}", inst_dir.display()),
            e,
        )
    })?;
    let pool_view = pool_kind_dir(data_root, kind);
    fs::create_dir_all(&pool_view).map_err(|e| {
        LaunchError::io(
            format!("failed to create pool pack dir {}", pool_view.display()),
            e,
        )
    })?;

    let mut index = load_pool_index(data_root);
    let mut index_dirty = false;
    let _ = ingest_pack_dir_with_index(data_root, instance_dir, kind, &mut index, &mut index_dirty)?;
    if index_dirty {
        save_pool_index(data_root, &index)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn materialize_pack_dir_posix_fallback(
    data_root: &Path,
    instance_dir: &Path,
    kind: PoolKind,
    report: &mut PoolMaterializeReport,
) -> Result<()> {
    let inst_dir = instance_dir.join(kind.subdir_name());
    let pool_view = pool_kind_dir(data_root, kind);
    let Ok(entries) = fs::read_dir(&pool_view) else {
        return Ok(());
    };
    let mut cow_latch = CowCopyLatch::new();
    for entry in entries.flatten() {
        let src = entry.path();
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        let dest = inst_dir.join(entry.file_name());
        if dest.exists() {
            continue;
        }
        if meta.is_dir() {
            copy_dir_cow(&src, &dest)?;
            report.record(LinkStrategy::VerifiedCopy);
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        if fs::hard_link(&src, &dest).is_ok() {
            report.record(LinkStrategy::HardLink);
        } else {
            cow_latch.copy_file(&src, &dest)?;
            report.record(LinkStrategy::VerifiedCopy);
        }
    }
    Ok(())
}

/// Validates that no existing component along `path` is a symlink (or reparse point on Windows)
/// using `std::fs::symlink_metadata()` (NEVER `metadata()`).
///
/// Mitigates CWE-61 / CVE-2026-90616 symlink-escape attacks before constructing `bwrap` mounts.
pub fn validate_no_symlink_components(path: &Path) -> Result<()> {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp.as_os_str());
        // Skip drive prefixes / root markers that don't represent user-controlled symlinks.
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        match fs::symlink_metadata(&prefix) {
            Ok(meta) => {
                let is_link = meta.file_type().is_symlink() || is_windows_reparse_point(&prefix);
                if is_link {
                    return Err(LaunchError::Other(format!(
                        "Refusing sandbox mount (CWE-61 / CVE-2026-90616 guard): path '{}' resolves through unexpected symlink at '{}'",
                        path.display(),
                        prefix.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Non-existent tail component cannot be a symlink.
                break;
            }
            Err(err) => {
                return Err(LaunchError::io(
                    format!("failed to lstat mount path component {}", prefix.display()),
                    err,
                ));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_windows_reparse_point(path: &Path) -> bool {
    junction::exists(path).unwrap_or(false)
}

#[cfg(not(windows))]
fn is_windows_reparse_point(_path: &Path) -> bool {
    false
}

/// Validates every host mount path required for Linux `bwrap` shared pool mounts using
/// [`validate_no_symlink_components`].
pub fn validate_bwrap_pool_mount_paths(
    data_root: &Path,
    instance_dir: &Path,
    pools: SharedPoolsConfig,
) -> Result<()> {
    if !pools.any_enabled() {
        return Ok(());
    }
    validate_no_symlink_components(data_root)?;
    validate_no_symlink_components(&pool_root_dir(data_root))?;
    validate_no_symlink_components(instance_dir)?;

    if pools.share_resource_packs {
        validate_no_symlink_components(&pool_kind_dir(data_root, PoolKind::ResourcePacks))?;
        validate_no_symlink_components(&instance_dir.join(PoolKind::ResourcePacks.subdir_name()))?;
    }
    if pools.share_screenshots {
        validate_no_symlink_components(&pool_screenshots_dir(data_root))?;
        validate_no_symlink_components(&instance_dir.join(SCREENSHOTS_DIR_NAME))?;
    }
    if pools.share_shader_packs {
        validate_no_symlink_components(&pool_kind_dir(data_root, PoolKind::ShaderPacks))?;
        validate_no_symlink_components(&instance_shader_overlay_upper(instance_dir))?;
        validate_no_symlink_components(&instance_shader_overlay_work(instance_dir))?;
        validate_no_symlink_components(&instance_dir.join(PoolKind::ShaderPacks.subdir_name()))?;
    }
    Ok(())
}

/// Safely deletes an instance directory without EVER recursing into shared pool targets.
///
/// On Windows:
/// 1. Walks the directory using `symlink_metadata()` (never following junctions/symlinks).
/// 2. Strips every NTFS junction with `std::fs::remove_dir(&link)` (removing ONLY the reparse
///    point) and unlinks file symlinks/hardlinks with `std::fs::remove_file`.
/// 3. Calls `std::fs::remove_dir_all` with a Windows handle-lag retry loop (up to 6 attempts
///    spaced 500 ms apart).
pub fn safe_remove_instance_dir(dir: &Path) -> Result<()> {
    if !dir.exists() && fs::symlink_metadata(dir).is_err() {
        return Ok(());
    }

    strip_reparse_points_and_links(dir)?;

    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..SAFE_DELETE_MAX_ATTEMPTS {
        match fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                let retryable = is_retryable_delete_error(&err);
                last_err = Some(err);
                if !retryable || attempt + 1 >= SAFE_DELETE_MAX_ATTEMPTS {
                    break;
                }
                std::thread::sleep(SAFE_DELETE_RETRY_DELAY);
            }
        }
    }

    let err = last_err.unwrap_or_else(|| std::io::Error::other("unknown delete failure"));
    Err(LaunchError::io(
        format!("failed to delete instance directory {}", dir.display()),
        err,
    ))
}

fn is_retryable_delete_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(windows)]
    {
        // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_DIR_NOT_EMPTY (145)
        if matches!(err.raw_os_error(), Some(5 | 32 | 145)) {
            return true;
        }
    }
    false
}

fn strip_reparse_points_and_links(dir: &Path) -> Result<()> {
    let Ok(root_meta) = fs::symlink_metadata(dir) else {
        return Ok(());
    };
    #[cfg(windows)]
    if junction::exists(dir).unwrap_or(false) || root_meta.file_type().is_symlink() {
        if root_meta.is_dir() || junction::exists(dir).unwrap_or(false) {
            fs::remove_dir(dir).map_err(|e| {
                LaunchError::io(format!("failed to strip junction {}", dir.display()), e)
            })?;
        } else {
            fs::remove_file(dir).map_err(|e| {
                LaunchError::io(format!("failed to unlink {}", dir.display()), e)
            })?;
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    if root_meta.file_type().is_symlink() {
        fs::remove_file(dir).map_err(|e| {
            LaunchError::io(format!("failed to unlink {}", dir.display()), e)
        })?;
        return Ok(());
    }

    if !root_meta.is_dir() {
        return Ok(());
    }

    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };

            #[cfg(windows)]
            {
                if junction::exists(&path).unwrap_or(false) {
                    // CRITICAL: remove_dir strips ONLY the junction reparse point,
                    // never recursing into the shared pool target!
                    fs::remove_dir(&path).map_err(|e| {
                        LaunchError::io(
                            format!("failed to strip NTFS junction {}", path.display()),
                            e,
                        )
                    })?;
                    continue;
                }
                if meta.file_type().is_symlink() {
                    if meta.is_dir() {
                        let _ = fs::remove_dir(&path);
                    } else {
                        let _ = fs::remove_file(&path);
                    }
                    continue;
                }
                if meta.is_file() {
                    // Unlink hardlinks / regular files cleanly before remove_dir_all.
                    let _ = fs::remove_file(&path);
                    continue;
                }
            }

            #[cfg(not(windows))]
            {
                if meta.file_type().is_symlink() {
                    let _ = fs::remove_file(&path);
                    continue;
                }
            }

            if meta.is_dir() {
                stack.push(path);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn content_addressed_blob_indexing_and_gc_guard() {
        let root = temp_dir("deostone-pool-idx");
        let src_dir = temp_dir("deostone-pool-src");
        let pack_a = src_dir.join("Faithful.zip");
        let pack_b = src_dir.join("BSL_v8.zip");
        fs::write(&pack_a, b"PK\x03\x04resource-pack-bytes").unwrap();
        fs::write(&pack_b, b"PK\x03\x04shader-pack-bytes").unwrap();

        let hash_a = ingest_zip_into_pool(&root, PoolKind::ResourcePacks, &pack_a, None).unwrap();
        let hash_b = ingest_zip_into_pool(&root, PoolKind::ShaderPacks, &pack_b, None).unwrap();

        assert!(pool_blob_path(&root, &hash_a).is_file());
        assert!(pool_blob_path(&root, &hash_b).is_file());
        assert!(pool_kind_dir(&root, PoolKind::ResourcePacks).join("Faithful.zip").is_file());
        assert!(pool_kind_dir(&root, PoolKind::ShaderPacks).join("BSL_v8.zip").is_file());

        let idx = load_pool_index(&root);
        assert_eq!(idx.resourcepacks.get("Faithful.zip"), Some(&hash_a));
        assert_eq!(idx.shaderpacks.get("BSL_v8.zip"), Some(&hash_b));

        // Add an unreferenced orphan blob and verify GC is blocked while a child session is active.
        let orphan_blob = pool_blob_path(&root, "0000000000000000000000000000000000000000000000000000000000000000");
        fs::write(&orphan_blob, b"orphan").unwrap();
        {
            let _guard = PoolSessionGuard::acquire(&root).unwrap();
            assert!(has_active_child_processes(&root));
            assert_eq!(gc_unreferenced_blobs(&root).unwrap(), 0);
            assert!(orphan_blob.exists());
        }
        assert!(!has_active_child_processes(&root));
        assert_eq!(gc_unreferenced_blobs(&root).unwrap(), 1);
        assert!(!orphan_blob.exists());
        assert!(pool_blob_path(&root, &hash_a).exists());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn windows_fallback_cascade_selects_hardlink_symlink_or_verified_copy() {
        let root = temp_dir("deostone-pool-cascade");
        let blob = root.join("blob.zip");
        fs::write(&blob, b"PK\x03\x04zip-content").unwrap();

        // 1. Hardlink succeeds -> HardLink
        let dest1 = root.join("out1.zip");
        let strat1 = link_zip_blob_windows_with_ops(
            &blob,
            &dest1,
            |s, d| fs::hard_link(s, d),
            |_, _| unreachable!("symlink should not be called when hardlink succeeds"),
        )
        .unwrap();
        assert_eq!(strat1, LinkStrategy::HardLink);
        assert_eq!(strat1.status_note(), None);

        // 2. Hardlink fails (cross-drive EXDEV), symlink succeeds -> Symlink
        let dest2 = root.join("out2.zip");
        let strat2 = link_zip_blob_windows_with_ops(
            &blob,
            &dest2,
            |_, _| Err(std::io::Error::from_raw_os_error(17)),
            |s, d| fs::copy(s, d).map(|_| ()),
        )
        .unwrap();
        assert_eq!(strat2, LinkStrategy::Symlink);
        assert_eq!(strat2.status_note(), None);

        // 3. Hardlink fails, symlink fails with ERROR_PRIVILEGE_NOT_HELD (1314) -> VerifiedCopy
        let dest3 = root.join("out3.zip");
        let strat3 = link_zip_blob_windows_with_ops(
            &blob,
            &dest3,
            |_, _| Err(std::io::Error::from_raw_os_error(17)),
            |_, _| Err(std::io::Error::from_raw_os_error(1314)),
        )
        .unwrap();
        assert_eq!(strat3, LinkStrategy::VerifiedCopy);
        assert_eq!(strat3.status_note(), Some("Copied (cross-drive)"));
        assert_eq!(fs::read(&dest3).unwrap(), b"PK\x03\x04zip-content");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn windows_safe_instance_deletion_preserves_shared_pool_files() {
        let data_root = temp_dir("deostone-pool-del-root");
        let inst_dir = data_root.join("instances").join("test-inst");
        fs::create_dir_all(inst_dir.join("shaderpacks")).unwrap();
        fs::create_dir_all(inst_dir.join("resourcepacks")).unwrap();
        fs::create_dir_all(inst_dir.join("screenshots")).unwrap();

        // Seed local shaderpack + per-instance config + screenshot
        let local_shader = inst_dir.join("shaderpacks").join("Complementary.zip");
        let local_cfg = inst_dir.join("shaderpacks").join("Complementary.zip.txt");
        let local_shot = inst_dir.join("screenshots").join("2026-01-01.png");
        fs::write(&local_shader, b"PK\x03\x04shader-data").unwrap();
        fs::write(&local_cfg, b"SHADOW_QUALITY=2\n").unwrap();
        fs::write(&local_shot, b"\x89PNG-fake-shot").unwrap();

        // Seed an unpacked folder resource pack in the pool
        let pool_folder_pack = pool_kind_dir(&data_root, PoolKind::ResourcePacks).join("UnpackedPack");
        fs::create_dir_all(&pool_folder_pack).unwrap();
        let pool_pack_mcmeta = pool_folder_pack.join("pack.mcmeta");
        fs::write(&pool_pack_mcmeta, b"{\"pack\":{}}").unwrap();

        let pools = SharedPoolsConfig {
            share_resource_packs: true,
            share_shader_packs: true,
            share_screenshots: true,
        };
        let report = prepare_instance_pools(&data_root, &inst_dir, pools).unwrap();
        assert_eq!(report.screenshots_strategy, Some(LinkStrategy::Junction));
        assert!(junction::exists(inst_dir.join("screenshots")).unwrap());
        assert!(junction::exists(inst_dir.join("resourcepacks").join("UnpackedPack")).unwrap());
        // Shaderpacks dir stays a real directory so `.zip.txt` stays isolated
        assert!(!junction::exists(inst_dir.join("shaderpacks")).unwrap_or(false));
        assert!(local_cfg.is_file());

        let idx = load_pool_index(&data_root);
        let shader_hash = idx.shaderpacks.get("Complementary.zip").unwrap().clone();
        let blob_path = pool_blob_path(&data_root, &shader_hash);
        let pool_shot = pool_screenshots_dir(&data_root).join("2026-01-01.png");
        assert!(blob_path.is_file());
        assert!(pool_shot.is_file());

        // CRITICAL: Delete the instance and verify ALL shared pool files survive intact!
        safe_remove_instance_dir(&inst_dir).unwrap();
        assert!(!inst_dir.exists());
        assert!(blob_path.is_file(), "pool blob must survive instance deletion");
        assert!(pool_shot.is_file(), "pool screenshot must survive instance deletion");
        assert!(
            pool_pack_mcmeta.is_file(),
            "pool unpacked folder pack must survive instance deletion"
        );

        let _ = fs::remove_dir_all(&data_root);
    }

    #[test]
    fn lstat_symlink_escape_guard_rejects_symlink_or_junction_component() {
        let root = temp_dir("deostone-pool-cwe61");
        let real_target = root.join("real-target");
        fs::create_dir_all(&real_target).unwrap();

        // Clean real directory passes
        assert!(validate_no_symlink_components(&real_target).is_ok());

        let link_path = root.join("sneaky-link");
        #[cfg(windows)]
        junction::create(&real_target, &link_path).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real_target, &link_path).unwrap();

        let child_inside_link = link_path.join("resourcepacks");
        let err = validate_no_symlink_components(&child_inside_link).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("CWE-61") && msg.contains("unexpected symlink"),
            "unexpected error message: {msg}"
        );

        #[cfg(windows)]
        let _ = fs::remove_dir(&link_path);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn syncing_target_instance_auto_ingests_other_opted_in_instances_and_isolates_shader_configs() {
        let data_root = temp_dir("deostone-pool-auto-ingest");
        let inst_a = data_root.join("instances").join("inst_a");
        let inst_b = data_root.join("instances").join("inst_b");
        let inst_opted_out = data_root.join("instances").join("inst_opted_out");

        fs::create_dir_all(inst_a.join("shaderpacks")).unwrap();
        fs::create_dir_all(inst_a.join("resourcepacks")).unwrap();
        fs::create_dir_all(inst_a.join("screenshots")).unwrap();
        fs::create_dir_all(&inst_b).unwrap();
        fs::create_dir_all(inst_opted_out.join("shaderpacks")).unwrap();

        // Mark inst_opted_out with use_shared_pools = false
        fs::write(
            inst_opted_out.join("instance.json"),
            r#"{"id":"inst_opted_out","name":"Opted Out","mc_version":"1.21.4","loader":"fabric","use_shared_pools":false}"#,
        )
        .unwrap();

        // Seed inst_a with a shader .zip + per-instance .zip.txt, resource pack .zip, and screenshot
        let inst_a_shader = inst_a.join("shaderpacks").join("BSL_v8.zip");
        let inst_a_shader_cfg = inst_a.join("shaderpacks").join("BSL_v8.zip.txt");
        let inst_a_rp = inst_a.join("resourcepacks").join("Faithful.zip");
        let inst_a_shot = inst_a.join("screenshots").join("2026-06-01.png");
        fs::write(&inst_a_shader, b"PK\x03\x04bsl-shader-bytes").unwrap();
        fs::write(&inst_a_shader_cfg, b"BLOOM=true\n").unwrap();
        fs::write(&inst_a_rp, b"PK\x03\x04faithful-rp-bytes").unwrap();
        fs::write(&inst_a_shot, b"\x89PNG-inst-a-shot").unwrap();

        // Seed opted-out instance with a private shader that must NOT be ingested
        fs::write(
            inst_opted_out.join("shaderpacks").join("PrivateShader.zip"),
            b"PK\x03\x04private-shader",
        )
        .unwrap();

        let pools = SharedPoolsConfig {
            share_resource_packs: true,
            share_shader_packs: true,
            share_screenshots: true,
        };

        // Syncing inst_b ALONE (without ever launching inst_a) must auto-ingest inst_a's assets
        let report = prepare_instance_pools(&data_root, &inst_b, pools).unwrap();

        let idx = load_pool_index(&data_root);
        let shader_hash = idx
            .shaderpacks
            .get("BSL_v8.zip")
            .expect("inst_a shader .zip must be auto-ingested into pool index");
        let rp_hash = idx
            .resourcepacks
            .get("Faithful.zip")
            .expect("inst_a resource pack .zip must be auto-ingested into pool index");
        assert!(
            !idx.shaderpacks.contains_key("BSL_v8.zip.txt"),
            ".zip.txt shader config must never be indexed in pool"
        );
        assert!(
            !idx.shaderpacks.contains_key("PrivateShader.zip"),
            "opted-out instance packs must not be ingested"
        );
        assert!(pool_blob_path(&data_root, shader_hash).is_file());
        assert!(pool_blob_path(&data_root, rp_hash).is_file());
        assert!(pool_screenshots_dir(&data_root).join("2026-06-01.png").is_file());

        // .zip.txt must stay strictly isolated in inst_a
        assert!(inst_a_shader_cfg.is_file());
        assert!(!inst_b.join("shaderpacks").join("BSL_v8.zip.txt").exists());

        #[cfg(windows)]
        {
            assert!(
                report.hardlinked >= 2,
                "expected shader + resource pack hardlinked into inst_b, got {report:?}"
            );
            assert_eq!(report.screenshots_strategy, Some(LinkStrategy::Junction));
            assert_eq!(
                fs::read(inst_b.join("shaderpacks").join("BSL_v8.zip")).unwrap(),
                b"PK\x03\x04bsl-shader-bytes"
            );
            assert_eq!(
                fs::read(inst_b.join("resourcepacks").join("Faithful.zip")).unwrap(),
                b"PK\x03\x04faithful-rp-bytes"
            );
            assert_eq!(
                fs::read(inst_b.join("screenshots").join("2026-06-01.png")).unwrap(),
                b"\x89PNG-inst-a-shot"
            );
            // inst_a also keeps seeing its screenshot via the NTFS junction
            assert_eq!(
                fs::read(inst_a.join("screenshots").join("2026-06-01.png")).unwrap(),
                b"\x89PNG-inst-a-shot"
            );
        }
        #[cfg(not(windows))]
        let _ = report;

        // Second cross-instance sync must be a fast stat-only no-op
        let noop_report = sync_all_instances_to_pool(&data_root, pools).unwrap();
        assert_eq!(noop_report.shader_packs_ingested, 0);
        assert_eq!(noop_report.resource_packs_ingested, 0);
        assert_eq!(noop_report.screenshots_migrated, 0);

        safe_remove_instance_dir(&inst_a).unwrap();
        safe_remove_instance_dir(&inst_b).unwrap();
        let _ = fs::remove_dir_all(&data_root);
    }
}
