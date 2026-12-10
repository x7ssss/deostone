use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{LaunchError, Result};
use crate::instances::{DEFAULT_MAX_BACKUP_BYTES, DEFAULT_MAX_BACKUPS_PER_WORLD};

/// Zstandard compression level used for world backups (fast + strong ratio).
pub const WORLD_BACKUP_ZSTD_LEVEL: i32 = 3;

/// Manifest filename stored inside `<instance>/backups/.manifest.json`.
pub const WORLD_BACKUP_MANIFEST_FILE: &str = ".manifest.json";

/// Lightweight mtime fingerprint used for fast dirty-checking before archiving a world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldFingerprint {
    pub level_dat_mtime_ns: u128,
    pub max_region_mtime_ns: u128,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldBackupManifestEntry {
    pub fingerprint: WorldFingerprint,
    pub last_backup_file: String,
    pub updated_at_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldBackupManifest {
    #[serde(default)]
    pub worlds: BTreeMap<String, WorldBackupManifestEntry>,
}

/// Summary statistics for all `.tar.zst` world backups in an instance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorldBackupStats {
    pub backup_count: usize,
    pub total_bytes: u64,
    pub world_count: usize,
}

/// Result of running a pre-launch or manual world backup pass on an instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldBackupReport {
    pub backed_up_worlds: Vec<String>,
    pub skipped_unchanged: Vec<String>,
    pub skipped_locked: Vec<String>,
    pub pruned_files: usize,
    pub total_backups: usize,
    pub total_bytes: u64,
}

/// Returns `<instance>/backups`.
pub fn instance_world_backups_dir(instance_dir: &Path) -> PathBuf {
    instance_dir.join("backups")
}

/// Returns `<instance>/backups/.manifest.json`.
pub fn world_backup_manifest_path(instance_dir: &Path) -> PathBuf {
    instance_world_backups_dir(instance_dir).join(WORLD_BACKUP_MANIFEST_FILE)
}

fn file_mtime_ns(path: &Path) -> u128 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn scan_region_dir_max_mtime_ns(region_dir: &Path) -> u128 {
    let Ok(entries) = fs::read_dir(region_dir) else {
        return 0;
    };
    let mut max_ns = 0u128;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mca"))
        {
            let mtime = file_mtime_ns(&path);
            if mtime > max_ns {
                max_ns = mtime;
            }
        }
    }
    max_ns
}

/// Computes the fast dirty-check fingerprint `(level.dat mtime, max(region/*.mca mtime))`
/// (also checking Nether `DIM-1/region/*.mca` and End `DIM1/region/*.mca` if present).
pub fn compute_world_fingerprint(world_dir: &Path) -> WorldFingerprint {
    let level_dat_mtime_ns = file_mtime_ns(&world_dir.join("level.dat"));
    let mut max_region_mtime_ns = scan_region_dir_max_mtime_ns(&world_dir.join("region"));
    for dim in ["DIM-1", "DIM1"] {
        let dim_max = scan_region_dir_max_mtime_ns(&world_dir.join(dim).join("region"));
        if dim_max > max_region_mtime_ns {
            max_region_mtime_ns = dim_max;
        }
    }
    WorldFingerprint {
        level_dat_mtime_ns,
        max_region_mtime_ns,
    }
}

/// Checks whether `<world_dir>/session.lock` is currently locked by another running process.
/// Returns `false` if `session.lock` does not exist or can be exclusively locked & unlocked.
pub fn is_world_session_locked(world_dir: &Path) -> bool {
    let lock_path = world_dir.join("session.lock");
    if !lock_path.exists() {
        return false;
    }

    let file = match OpenOptions::new().read(true).write(true).open(&lock_path) {
        Ok(f) => f,
        Err(err) => {
            // Sharing violation / lock violation / permission denied indicates an active lock.
            #[cfg(windows)]
            if matches!(err.raw_os_error(), Some(32) | Some(33)) {
                return true;
            }
            return err.kind() == std::io::ErrorKind::PermissionDenied;
        }
    };

    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(TryLockError::WouldBlock) => true,
        Err(_) => true,
    }
}

/// Loads `<instance>/backups/.manifest.json`, returning an empty manifest if absent or unreadable.
pub fn load_world_backup_manifest(instance_dir: &Path) -> WorldBackupManifest {
    let path = world_backup_manifest_path(instance_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return WorldBackupManifest::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Atomically saves `<instance>/backups/.manifest.json`.
pub fn save_world_backup_manifest(
    instance_dir: &Path,
    manifest: &WorldBackupManifest,
) -> Result<()> {
    let backups_dir = instance_world_backups_dir(instance_dir);
    fs::create_dir_all(&backups_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create world backups dir {}", backups_dir.display()),
            e,
        )
    })?;
    let path = world_backup_manifest_path(instance_dir);
    let tmp = backups_dir.join(format!(".manifest-{}.tmp", Uuid::new_v4()));
    let json = serde_json::to_string_pretty(manifest).map_err(|e| {
        LaunchError::Other(format!("failed to serialize world backup manifest: {e}"))
    })?;
    fs::write(&tmp, json).map_err(|e| {
        LaunchError::io(format!("failed to write {}", tmp.display()), e)
    })?;
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(LaunchError::io(
            format!("failed to rename {} -> {}", tmp.display(), path.display()),
            err,
        ));
    }
    Ok(())
}

fn current_utc_timestamp_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil_from_days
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

    format!("{year:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}")
}

fn allocate_world_backup_path(world_backups_dir: &Path) -> PathBuf {
    let stamp = current_utc_timestamp_stamp();
    let candidate = world_backups_dir.join(format!("{stamp}.tar.zst"));
    if !candidate.exists() {
        return candidate;
    }
    for seq in 1..=999u32 {
        let with_seq = world_backups_dir.join(format!("{stamp}-{seq:03}.tar.zst"));
        if !with_seq.exists() {
            return with_seq;
        }
    }
    world_backups_dir.join(format!("{stamp}-{}.tar.zst", Uuid::new_v4().simple()))
}

fn append_world_dir_to_tar<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    dir: &Path,
    archive_prefix: &Path,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| LaunchError::io(format!("failed to read world dir {}", dir.display()), e))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Strictly exclude session.lock from every world archive.
        if name_str.eq_ignore_ascii_case("session.lock") {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }

        let src_path = entry.path();
        let rel_path = if archive_prefix.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            archive_prefix.join(&name)
        };

        if ft.is_dir() {
            append_world_dir_to_tar(builder, &src_path, &rel_path)?;
        } else if ft.is_file() {
            let mut file = File::open(&src_path).map_err(|e| {
                LaunchError::io(
                    format!("failed to open {} for world backup", src_path.display()),
                    e,
                )
            })?;
            builder.append_file(&rel_path, &mut file).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to archive {} into tar stream",
                        src_path.display()
                    ),
                    e,
                )
            })?;
        }
    }
    Ok(())
}

/// Streams a single world directory through `tar` + `zstd` (compression level 3) into `dest_path`
/// via an atomic `.tmp` rename, strictly excluding `session.lock`, and verifies the resulting
/// archive is non-empty.
pub fn backup_world_to_tar_zst(world_dir: &Path, dest_path: &Path) -> Result<u64> {
    let parent = dest_path.parent().ok_or_else(|| {
        LaunchError::Other(format!(
            "backup destination has no parent directory: {}",
            dest_path.display()
        ))
    })?;
    fs::create_dir_all(parent).map_err(|e| {
        LaunchError::io(format!("failed to create {}", parent.display()), e)
    })?;

    let tmp_path = parent.join(format!(".tmp-world-{}.tar.zst", Uuid::new_v4()));

    let write_result = (|| -> Result<u64> {
        let out_file = File::create(&tmp_path).map_err(|e| {
            LaunchError::io(
                format!("failed to create temp backup {}", tmp_path.display()),
                e,
            )
        })?;
        let encoder = zstd::stream::write::Encoder::new(out_file, WORLD_BACKUP_ZSTD_LEVEL)
            .map_err(|e| {
                LaunchError::io(
                    format!("failed to initialize zstd encoder for {}", tmp_path.display()),
                    e,
                )
            })?;
        let mut tar_builder = tar::Builder::new(encoder);
        append_world_dir_to_tar(&mut tar_builder, world_dir, Path::new(""))?;

        let encoder = tar_builder.into_inner().map_err(|e| {
            LaunchError::io(
                format!("failed to finish tar archive {}", tmp_path.display()),
                e,
            )
        })?;
        let finished_file = encoder.finish().map_err(|e| {
            LaunchError::io(
                format!("failed to finish zstd stream {}", tmp_path.display()),
                e,
            )
        })?;
        let _ = finished_file.sync_all();
        drop(finished_file);

        let size = fs::metadata(&tmp_path)
            .map_err(|e| {
                LaunchError::io(
                    format!("failed to stat temp backup {}", tmp_path.display()),
                    e,
                )
            })?
            .len();
        if size == 0 {
            return Err(LaunchError::Other(format!(
                "generated world backup archive is empty: {}",
                tmp_path.display()
            )));
        }
        Ok(size)
    })();

    let size = match write_result {
        Ok(sz) => sz,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    if let Err(err) = fs::rename(&tmp_path, dest_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(LaunchError::io(
            format!(
                "failed to atomically rename world backup {} -> {}",
                tmp_path.display(),
                dest_path.display()
            ),
            err,
        ));
    }

    Ok(size)
}

#[derive(Debug, Clone)]
struct ArchiveRecord {
    filename: String,
    path: PathBuf,
    size_bytes: u64,
}

fn list_world_archive_records(world_backups_dir: &Path) -> Vec<ArchiveRecord> {
    let Ok(entries) = fs::read_dir(world_backups_dir) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        if !filename.ends_with(".tar.zst") || filename.starts_with('.') {
            continue;
        }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        records.push(ArchiveRecord {
            filename,
            path,
            size_bytes,
        });
    }
    // Sort oldest first by timestamp filename (`YYYYMMDD-HHMMSS[-NNN].tar.zst`).
    records.sort_by(|a, b| a.filename.cmp(&b.filename));
    records
}

/// Prunes oldest `.tar.zst` archives exceeding `max_backups_per_world` per world and/or
/// total instance backup size exceeding `max_backup_bytes`.
/// Never deletes archives listed in `protected_paths`.
pub fn prune_world_backups(
    backups_dir: &Path,
    max_backups_per_world: usize,
    max_backup_bytes: u64,
    protected_paths: &HashSet<PathBuf>,
) -> Result<usize> {
    if !backups_dir.is_dir() {
        return Ok(0);
    }

    let mut pruned = 0usize;
    let mut all_remaining: Vec<ArchiveRecord> = Vec::new();

    let Ok(world_dirs) = fs::read_dir(backups_dir) else {
        return Ok(0);
    };

    for entry in world_dirs.flatten() {
        let world_bdir = entry.path();
        if !world_bdir.is_dir() {
            continue;
        }
        let mut records = list_world_archive_records(&world_bdir);

        // Pass 1: Per-world count retention (oldest first).
        if max_backups_per_world > 0 && records.len() > max_backups_per_world {
            let mut to_remove = records.len() - max_backups_per_world;
            let mut kept = Vec::with_capacity(records.len());
            for rec in records {
                if to_remove > 0 && !protected_paths.contains(&rec.path) {
                    if fs::remove_file(&rec.path).is_ok() {
                        pruned += 1;
                        to_remove -= 1;
                        continue;
                    }
                }
                kept.push(rec);
            }
            records = kept;
        }

        all_remaining.extend(records);
    }

    // Pass 2: Instance-wide total byte ceiling (oldest first across all worlds).
    if max_backup_bytes > 0 {
        all_remaining.sort_by(|a, b| {
            a.filename
                .cmp(&b.filename)
                .then_with(|| a.path.cmp(&b.path))
        });
        let mut total_bytes: u64 = all_remaining.iter().map(|r| r.size_bytes).sum();
        for rec in all_remaining {
            if total_bytes <= max_backup_bytes {
                break;
            }
            if protected_paths.contains(&rec.path) {
                continue;
            }
            if fs::remove_file(&rec.path).is_ok() {
                total_bytes = total_bytes.saturating_sub(rec.size_bytes);
                pruned += 1;
            }
        }
    }

    Ok(pruned)
}

/// Computes current `.tar.zst` world backup count and total disk usage for an instance.
pub fn world_backup_stats(instance_dir: &Path) -> WorldBackupStats {
    let backups_dir = instance_world_backups_dir(instance_dir);
    let Ok(world_dirs) = fs::read_dir(&backups_dir) else {
        return WorldBackupStats::default();
    };
    let mut stats = WorldBackupStats::default();
    for entry in world_dirs.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let records = list_world_archive_records(&path);
        if !records.is_empty() {
            stats.world_count += 1;
            stats.backup_count += records.len();
            stats.total_bytes = stats
                .total_bytes
                .saturating_add(records.iter().map(|r| r.size_bytes).sum::<u64>());
        }
    }
    stats
}

/// Formats a byte count into a compact human-readable label (e.g. `42.5 MB`, `1.2 GB`).
pub fn format_backup_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Backs up all changed singleplayer worlds in `<instance>/saves/*/` to
/// `<instance>/backups/<world>/<timestamp>.tar.zst` (skipping locked or unchanged worlds),
/// updates `<instance>/backups/.manifest.json`, and runs retention pruning only after new
/// archives are written and verified non-empty.
pub fn backup_instance_worlds(
    instance_dir: &Path,
    max_backups_per_world: usize,
    max_backup_bytes: u64,
) -> Result<WorldBackupReport> {
    let effective_max_per_world = if max_backups_per_world == 0 {
        DEFAULT_MAX_BACKUPS_PER_WORLD
    } else {
        max_backups_per_world
    };
    let effective_max_bytes = if max_backup_bytes == 0 {
        DEFAULT_MAX_BACKUP_BYTES
    } else {
        max_backup_bytes
    };

    let saves_dir = instance_dir.join("saves");
    let backups_dir = instance_world_backups_dir(instance_dir);
    let mut report = WorldBackupReport::default();

    let Ok(entries) = fs::read_dir(&saves_dir) else {
        let stats = world_backup_stats(instance_dir);
        report.total_backups = stats.backup_count;
        report.total_bytes = stats.total_bytes;
        return Ok(report);
    };

    let mut world_entries: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.is_dir() && path.join("level.dat").is_file() {
                Some((e.file_name().to_string_lossy().to_string(), path))
            } else {
                None
            }
        })
        .collect();
    world_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut manifest = load_world_backup_manifest(instance_dir);
    let mut manifest_changed = false;
    let mut protected_paths = HashSet::new();

    for (world_name, world_dir) in world_entries {
        if is_world_session_locked(&world_dir) {
            report.skipped_locked.push(world_name);
            continue;
        }

        let fingerprint = compute_world_fingerprint(&world_dir);
        let world_bdir = backups_dir.join(&world_name);

        if let Some(prev) = manifest.worlds.get(&world_name) {
            let prev_path = world_bdir.join(&prev.last_backup_file);
            let prev_exists_non_empty = fs::metadata(&prev_path)
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false);
            if prev.fingerprint == fingerprint && prev_exists_non_empty {
                report.skipped_unchanged.push(world_name);
                continue;
            }
        }

        fs::create_dir_all(&world_bdir).map_err(|e| {
            LaunchError::io(
                format!("failed to create world backup dir {}", world_bdir.display()),
                e,
            )
        })?;
        let dest_path = allocate_world_backup_path(&world_bdir);
        let _size = backup_world_to_tar_zst(&world_dir, &dest_path)?;

        let filename = dest_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        manifest.worlds.insert(
            world_name.clone(),
            WorldBackupManifestEntry {
                fingerprint,
                last_backup_file: filename,
                updated_at_secs: now_secs,
            },
        );
        manifest_changed = true;
        protected_paths.insert(dest_path);
        report.backed_up_worlds.push(world_name);
    }

    if manifest_changed {
        save_world_backup_manifest(instance_dir, &manifest)?;
        // Only prune after new archives are written and verified non-empty.
        report.pruned_files = prune_world_backups(
            &backups_dir,
            effective_max_per_world,
            effective_max_bytes,
            &protected_paths,
        )?;
    }

    let stats = world_backup_stats(instance_dir);
    report.total_backups = stats.backup_count;
    report.total_bytes = stats.total_bytes;
    Ok(report)
}

/// Creates a `.tar.zst` backup for a single named world folder (`<instance>/saves/<world_folder>`)
/// using Deostone's `zstd` backup engine, updates `.manifest.json`, and prunes old archives.
pub fn backup_single_world(
    instance_dir: &Path,
    world_folder: &str,
    max_backups_per_world: usize,
    max_backup_bytes: u64,
) -> Result<PathBuf> {
    let trimmed = world_folder.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
    {
        return Err(LaunchError::Other(format!(
            "invalid world folder name '{world_folder}'"
        )));
    }
    let world_dir = instance_dir.join("saves").join(trimmed);
    if !world_dir.is_dir() || !world_dir.join("level.dat").is_file() {
        return Err(LaunchError::Other(format!(
            "world '{trimmed}' not found in {}",
            instance_dir.join("saves").display()
        )));
    }
    if is_world_session_locked(&world_dir) {
        return Err(LaunchError::Other(format!(
            "world '{trimmed}' is currently locked by a running Minecraft session"
        )));
    }

    let effective_max_per_world = if max_backups_per_world == 0 {
        DEFAULT_MAX_BACKUPS_PER_WORLD
    } else {
        max_backups_per_world
    };
    let effective_max_bytes = if max_backup_bytes == 0 {
        DEFAULT_MAX_BACKUP_BYTES
    } else {
        max_backup_bytes
    };

    let backups_dir = instance_world_backups_dir(instance_dir);
    let world_bdir = backups_dir.join(trimmed);
    fs::create_dir_all(&world_bdir).map_err(|e| {
        LaunchError::io(
            format!("failed to create world backup dir {}", world_bdir.display()),
            e,
        )
    })?;

    let fingerprint = compute_world_fingerprint(&world_dir);
    let dest_path = allocate_world_backup_path(&world_bdir);
    let _size = backup_world_to_tar_zst(&world_dir, &dest_path)?;

    let filename = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut manifest = load_world_backup_manifest(instance_dir);
    manifest.worlds.insert(
        trimmed.to_string(),
        WorldBackupManifestEntry {
            fingerprint,
            last_backup_file: filename,
            updated_at_secs: now_secs,
        },
    );
    save_world_backup_manifest(instance_dir, &manifest)?;

    let mut protected_paths = HashSet::new();
    protected_paths.insert(dest_path.clone());
    let _ = prune_world_backups(
        &backups_dir,
        effective_max_per_world,
        effective_max_bytes,
        &protected_paths,
    )?;

    Ok(dest_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    fn make_temp_instance(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("deostone-wb-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(dir.join("saves")).unwrap();
        dir
    }

    fn create_sample_world(instance_dir: &Path, name: &str, payload: &[u8]) -> PathBuf {
        let world_dir = instance_dir.join("saves").join(name);
        fs::create_dir_all(world_dir.join("region")).unwrap();
        fs::write(world_dir.join("level.dat"), b"fake-level-dat").unwrap();
        fs::write(world_dir.join("session.lock"), b"lock-timestamp").unwrap();
        fs::write(world_dir.join("region").join("r.0.0.mca"), payload).unwrap();
        world_dir
    }

    fn list_tar_zst_entries(archive_path: &Path) -> Vec<String> {
        let file = File::open(archive_path).unwrap();
        let decoder = zstd::stream::read::Decoder::new(file).unwrap();
        let mut archive = tar::Archive::new(decoder);
        archive
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn test_world_backup_excludes_session_lock_and_respects_active_lock() {
        let instance_dir = make_temp_instance("session-lock");
        let world_dir = create_sample_world(&instance_dir, "Survival", b"chunk-data-1");

        // 1) Normal backup strictly excludes session.lock
        let report = backup_instance_worlds(&instance_dir, 5, DEFAULT_MAX_BACKUP_BYTES).unwrap();
        assert_eq!(report.backed_up_worlds, vec!["Survival"]);
        assert!(report.skipped_locked.is_empty());

        let world_bdir = instance_world_backups_dir(&instance_dir).join("Survival");
        let archives = list_world_archive_records(&world_bdir);
        assert_eq!(archives.len(), 1);
        let entries = list_tar_zst_entries(&archives[0].path);
        assert!(entries.iter().any(|e| e == "level.dat"));
        assert!(entries.iter().any(|e| e == "region/r.0.0.mca"));
        assert!(
            !entries.iter().any(|e| e.to_ascii_lowercase().contains("session.lock")),
            "session.lock must never appear in backup archive, got: {entries:?}"
        );

        // 2) Active OS lock on session.lock causes world to be skipped cleanly
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(world_dir.join("session.lock"))
            .unwrap();
        lock_file.lock().unwrap();
        assert!(is_world_session_locked(&world_dir));

        let report_locked =
            backup_instance_worlds(&instance_dir, 5, DEFAULT_MAX_BACKUP_BYTES).unwrap();
        assert!(report_locked.backed_up_worlds.is_empty());
        assert_eq!(report_locked.skipped_locked, vec!["Survival"]);

        let _ = lock_file.unlock();
        drop(lock_file);
        let _ = fs::remove_dir_all(&instance_dir);
    }

    #[test]
    fn test_world_backup_dirty_check_skips_unchanged_and_backs_up_modified() {
        let instance_dir = make_temp_instance("dirty-check");
        let world_dir = create_sample_world(&instance_dir, "Hardcore", b"initial-region-data");

        // First run backs up
        let r1 = backup_instance_worlds(&instance_dir, 5, DEFAULT_MAX_BACKUP_BYTES).unwrap();
        assert_eq!(r1.backed_up_worlds, vec!["Hardcore"]);
        assert!(r1.skipped_unchanged.is_empty());

        // Second run with no changes skips immediately
        let r2 = backup_instance_worlds(&instance_dir, 5, DEFAULT_MAX_BACKUP_BYTES).unwrap();
        assert!(r2.backed_up_worlds.is_empty());
        assert_eq!(r2.skipped_unchanged, vec!["Hardcore"]);
        assert_eq!(r2.total_backups, 1);

        // Modify region/*.mca with a bumped mtime -> dirty check triggers new backup
        let mca_path = world_dir.join("region").join("r.0.0.mca");
        {
            let mut f = OpenOptions::new().write(true).truncate(true).open(&mca_path).unwrap();
            f.write_all(b"updated-region-data-v2").unwrap();
            let future = SystemTime::now() + Duration::from_secs(5);
            f.set_modified(future).unwrap();
        }

        let r3 = backup_instance_worlds(&instance_dir, 5, DEFAULT_MAX_BACKUP_BYTES).unwrap();
        assert_eq!(r3.backed_up_worlds, vec!["Hardcore"]);
        assert_eq!(r3.total_backups, 2);

        let _ = fs::remove_dir_all(&instance_dir);
    }

    #[test]
    fn test_world_backup_retention_pruning_by_count_and_bytes() {
        let instance_dir = make_temp_instance("retention");
        let backups_dir = instance_world_backups_dir(&instance_dir);
        let w1_dir = backups_dir.join("WorldA");
        let w2_dir = backups_dir.join("WorldB");
        fs::create_dir_all(&w1_dir).unwrap();
        fs::create_dir_all(&w2_dir).unwrap();

        // Seed 4 archives for WorldA (100 bytes each) and 2 for WorldB (100 bytes each)
        for name in [
            "20260101-000001.tar.zst",
            "20260101-000002.tar.zst",
            "20260101-000003.tar.zst",
            "20260101-000004.tar.zst",
        ] {
            fs::write(w1_dir.join(name), vec![b'A'; 100]).unwrap();
        }
        for name in ["20260101-000002.tar.zst", "20260101-000005.tar.zst"] {
            fs::write(w2_dir.join(name), vec![b'B'; 100]).unwrap();
        }

        // 1) Prune by max_backups_per_world = 2 (no tight byte cap yet)
        let protected = HashSet::new();
        let pruned_count = prune_world_backups(&backups_dir, 2, 10_000, &protected).unwrap();
        assert_eq!(pruned_count, 2);
        let w1_left: Vec<String> = list_world_archive_records(&w1_dir)
            .into_iter()
            .map(|r| r.filename)
            .collect();
        assert_eq!(
            w1_left,
            vec!["20260101-000003.tar.zst", "20260101-000004.tar.zst"]
        );

        // 2) Now 4 archives remain (400 bytes total). Enforce byte ceiling of 250 bytes.
        // Oldest remaining across both worlds are WorldB/000002 and WorldA/000003 -> both pruned!
        let pruned_bytes = prune_world_backups(&backups_dir, 5, 250, &protected).unwrap();
        assert_eq!(pruned_bytes, 2);
        let stats = world_backup_stats(&instance_dir);
        assert_eq!(stats.backup_count, 2);
        assert!(stats.total_bytes <= 250);
        assert!(w1_dir.join("20260101-000004.tar.zst").exists());
        assert!(w2_dir.join("20260101-000005.tar.zst").exists());

        let _ = fs::remove_dir_all(&instance_dir);
    }
}
