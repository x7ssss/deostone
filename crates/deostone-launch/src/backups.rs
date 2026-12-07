use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};

pub const DEFAULT_BACKUP_RETENTION: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    pub filename: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub timestamp_label: String,
}

/// Resolves `<data_dir>/backups/<instance_id>`.
pub fn instance_backups_dir(layout: &DataLayout, instance_id: &str) -> PathBuf {
    layout.root.join("backups").join(instance_id)
}

/// Creates a compressed backup archive of `instance.json`, `options.txt`, `config/`, and `mods/`
/// (plus `saves/` when `include_saves` is `true`) at `<data_dir>/backups/<instance_id>/<YYYYMMDD-HHMMSS>.zip`,
/// using a temporary file + atomic rename, and prunes older backups beyond `DEFAULT_BACKUP_RETENTION` (5).
pub fn create_backup(instance_id: &str, include_saves: bool) -> Result<PathBuf> {
    let layout = DataLayout::resolve(None)?;
    create_backup_in_layout(&layout, instance_id, include_saves)
}

pub fn create_backup_in_layout(
    layout: &DataLayout,
    instance_id: &str,
    include_saves: bool,
) -> Result<PathBuf> {
    let instance_dir = layout.instance_dir(instance_id);
    let backups_dir = instance_backups_dir(layout, instance_id);
    create_backup_in_dir(
        &instance_dir,
        &backups_dir,
        include_saves,
        DEFAULT_BACKUP_RETENTION,
    )
}

pub fn create_backup_in_dir(
    instance_dir: &Path,
    backups_dir: &Path,
    include_saves: bool,
    retention: usize,
) -> Result<PathBuf> {
    if !instance_dir.is_dir() {
        return Err(LaunchError::Other(format!(
            "instance directory does not exist: {}",
            instance_dir.display()
        )));
    }

    fs::create_dir_all(backups_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create backups dir {}", backups_dir.display()),
            e,
        )
    })?;

    let final_path = allocate_backup_path(backups_dir);
    let tmp_path = backups_dir.join(format!(".tmp-backup-{}.zip", Uuid::new_v4()));

    let write_res = write_backup_zip(&tmp_path, instance_dir, include_saves);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(LaunchError::io(
            format!(
                "failed to atomically rename backup {} -> {}",
                tmp_path.display(),
                final_path.display()
            ),
            err,
        ));
    }

    if retention > 0 {
        prune_old_backups(backups_dir, retention)?;
    }

    Ok(final_path)
}

fn write_backup_zip(zip_path: &Path, instance_dir: &Path, include_saves: bool) -> Result<()> {
    let file = File::create(zip_path).map_err(|e| {
        LaunchError::io(
            format!("failed to create temp backup {}", zip_path.display()),
            e,
        )
    })?;
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for rel_file in ["instance.json", "options.txt"] {
        let src = instance_dir.join(rel_file);
        if src.is_file() {
            add_file_to_zip(&mut writer, &src, rel_file, opts, zip_path)?;
        }
    }

    for rel_dir in ["config", "mods"] {
        let src_dir = instance_dir.join(rel_dir);
        if src_dir.is_dir() {
            add_dir_recursive_to_zip(&mut writer, &src_dir, rel_dir, opts, zip_path)?;
        }
    }

    if include_saves {
        let saves_dir = instance_dir.join("saves");
        if saves_dir.is_dir() {
            add_dir_recursive_to_zip(&mut writer, &saves_dir, "saves", opts, zip_path)?;
        }
    }

    let finished = writer.finish().map_err(|e| LaunchError::Zip {
        path: zip_path.to_path_buf(),
        source: e,
    })?;
    let _ = finished.sync_all();
    Ok(())
}

fn add_file_to_zip(
    writer: &mut ZipWriter<File>,
    src: &Path,
    archive_name: &str,
    opts: SimpleFileOptions,
    zip_path: &Path,
) -> Result<()> {
    writer
        .start_file(archive_name, opts)
        .map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: e,
        })?;
    let mut f = File::open(src)
        .map_err(|e| LaunchError::io(format!("failed to open {} for backup", src.display()), e))?;
    io::copy(&mut f, writer).map_err(|e| {
        LaunchError::io(
            format!("failed to write {} into backup archive", src.display()),
            e,
        )
    })?;
    Ok(())
}

fn add_dir_recursive_to_zip(
    writer: &mut ZipWriter<File>,
    dir: &Path,
    archive_prefix: &str,
    opts: SimpleFileOptions,
    zip_path: &Path,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| LaunchError::io(format!("failed to read dir {}", dir.display()), e))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let rel_name = format!("{archive_prefix}/{name_str}");
        if path.is_dir() {
            add_dir_recursive_to_zip(writer, &path, &rel_name, opts, zip_path)?;
        } else if path.is_file() {
            add_file_to_zip(writer, &path, &rel_name, opts, zip_path)?;
        }
    }
    Ok(())
}

fn allocate_backup_path(backups_dir: &Path) -> PathBuf {
    let stamp = current_utc_backup_stamp();
    let candidate = backups_dir.join(format!("{stamp}.zip"));
    if !candidate.exists() {
        return candidate;
    }
    for seq in 1..=999 {
        let with_seq = backups_dir.join(format!("{stamp}-{seq:03}.zip"));
        if !with_seq.exists() {
            return with_seq;
        }
    }
    backups_dir.join(format!("{stamp}-{}.zip", Uuid::new_v4().simple()))
}

fn current_utc_backup_stamp() -> String {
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

    format!("{year:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}")
}

fn format_timestamp_label(filename: &str) -> String {
    let stem = filename.strip_suffix(".zip").unwrap_or(filename);
    // Expected: YYYYMMDD-HHMMSS or YYYYMMDD-HHMMSS-NNN
    if stem.len() >= 15 && stem.as_bytes().get(8) == Some(&b'-') {
        let y = &stem[0..4];
        let m = &stem[4..6];
        let d = &stem[6..8];
        let hh = &stem[9..11];
        let mm = &stem[11..13];
        let ss = &stem[13..15];
        return format!("{y}-{m}-{d} {hh}:{mm}:{ss} UTC");
    }
    stem.to_string()
}

fn backup_sort_key(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

fn prune_old_backups(backups_dir: &Path, keep: usize) -> Result<()> {
    let backups = list_backups_in_dir(backups_dir)?;
    for old in backups.into_iter().skip(keep) {
        fs::remove_file(&old.path).map_err(|e| {
            LaunchError::io(
                format!("failed to prune old backup {}", old.path.display()),
                e,
            )
        })?;
    }
    Ok(())
}

/// Lists all backup `.zip` archives for `instance_id`, ordered newest-first.
pub fn list_backups(instance_id: &str) -> Result<Vec<BackupInfo>> {
    let layout = DataLayout::resolve(None)?;
    let backups_dir = instance_backups_dir(&layout, instance_id);
    list_backups_in_dir(&backups_dir)
}

pub fn list_backups_in_dir(backups_dir: &Path) -> Result<Vec<BackupInfo>> {
    if !backups_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let entries = fs::read_dir(backups_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to read backups dir {}", backups_dir.display()),
            e,
        )
    })?;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !name.to_ascii_lowercase().ends_with(".zip") {
            continue;
        }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        out.push(BackupInfo {
            filename: name.to_string(),
            timestamp_label: format_timestamp_label(name),
            path,
            size_bytes,
        });
    }

    // Sort newest first by file stem (so `YYYYMMDD-HHMMSS-001` > `YYYYMMDD-HHMMSS`).
    out.sort_by(|a, b| backup_sort_key(&b.path).cmp(&backup_sort_key(&a.path)));
    Ok(out)
}

/// Validates a zip entry path against Zip-Slip traversal and absolute/drive paths.
pub fn validate_backup_entry_path(raw_name: &str) -> Result<PathBuf> {
    if raw_name.is_empty() || raw_name.contains('\0') {
        return Err(LaunchError::Other(format!(
            "unsafe backup archive entry path: '{raw_name}'"
        )));
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(LaunchError::Other(format!(
            "zip-slip rejected absolute backup entry path: '{raw_name}'"
        )));
    }
    let normalized = raw_name.replace('\\', "/");
    let rel = Path::new(&normalized);
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') {
                    return Err(LaunchError::Other(format!(
                        "zip-slip rejected drive-prefixed backup entry path: '{raw_name}'"
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LaunchError::Other(format!(
                    "zip-slip rejected traversal backup entry path: '{raw_name}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(LaunchError::Other(format!(
            "empty backup archive entry path: '{raw_name}'"
        )));
    }
    Ok(clean)
}

/// Restores a backup `.zip` archive into `instance_id`'s instance directory with Zip-Slip sanitization.
pub fn restore_backup(instance_id: &str, backup_path: &Path) -> Result<()> {
    let layout = DataLayout::resolve(None)?;
    let instance_dir = layout.instance_dir(instance_id);
    restore_backup_in_dir(&instance_dir, backup_path)
}

pub fn restore_backup_in_dir(instance_dir: &Path, backup_path: &Path) -> Result<()> {
    if !backup_path.is_file() {
        return Err(LaunchError::Other(format!(
            "backup archive does not exist: {}",
            backup_path.display()
        )));
    }

    let file = File::open(backup_path).map_err(|e| {
        LaunchError::io(
            format!("failed to open backup archive {}", backup_path.display()),
            e,
        )
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: backup_path.to_path_buf(),
        source: e,
    })?;

    // First pass: validate EVERY entry before modifying instance_dir.
    let mut has_mods = false;
    let mut has_config = false;
    let mut has_saves = false;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: backup_path.to_path_buf(),
            source: e,
        })?;
        if let Some(mode) = entry.unix_mode() {
            // S_IFLNK = 0o120000
            if (mode & 0o170000) == 0o120000 {
                return Err(LaunchError::Other(format!(
                    "zip-slip rejected symlink entry in backup: '{}'",
                    entry.name()
                )));
            }
        }
        let rel = validate_backup_entry_path(entry.name())?;
        if rel.starts_with("mods") {
            has_mods = true;
        } else if rel.starts_with("config") {
            has_config = true;
        } else if rel.starts_with("saves") {
            has_saves = true;
        }
    }

    fs::create_dir_all(instance_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create instance dir {}", instance_dir.display()),
            e,
        )
    })?;

    // Clear backed-up directories present in the archive so broken/added files don't linger.
    for (present, subdir) in [(has_mods, "mods"), (has_config, "config"), (has_saves, "saves")] {
        if present {
            let target = instance_dir.join(subdir);
            if target.is_dir() {
                fs::remove_dir_all(&target).map_err(|e| {
                    LaunchError::io(
                        format!("failed to clear {} before restore", target.display()),
                        e,
                    )
                })?;
            }
        }
    }

    // Second pass: extract validated entries.
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: backup_path.to_path_buf(),
            source: e,
        })?;
        let rel = validate_backup_entry_path(entry.name())?;
        let dest = instance_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&dest).map_err(|e| {
                LaunchError::io(format!("failed to create dir {}", dest.display()), e)
            })?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create dir {}", parent.display()), e)
            })?;
        }
        let mut out = File::create(&dest).map_err(|e| {
            LaunchError::io(format!("failed to write restored file {}", dest.display()), e)
        })?;
        io::copy(&mut entry, &mut out).map_err(|e| {
            LaunchError::io(
                format!("failed to extract {} from backup", dest.display()),
                e,
            )
        })?;
    }

    Ok(())
}
