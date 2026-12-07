use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::ZipArchive;

use crate::error::{LaunchError, Result};

/// Split native subdirectories required by modern 26.3+ Mojang JVM arguments.
pub const SPLIT_NATIVE_SUBDIRS: &[&str] = &["java", "jna", "lwjgl", "netty"];

/// Pre-creates the split native subdirectories (`java/`, `jna/`, `lwjgl/`, `netty/`)
/// inside `natives_dir`.
pub fn ensure_split_native_subdirs(natives_dir: &Path) -> Result<()> {
    for sub in SPLIT_NATIVE_SUBDIRS {
        let dir = natives_dir.join(sub);
        fs::create_dir_all(&dir).map_err(|e| {
            LaunchError::io(
                format!("failed to create split native directory {}", dir.display()),
                e,
            )
        })?;
    }
    Ok(())
}

/// Specification for a native classifier JAR to extract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeJarSpec {
    pub path: PathBuf,
    pub exclude_prefixes: Vec<String>,
}

/// RAII guard that removes the ephemeral per-launch natives directory on drop.
pub struct EphemeralNativesGuard {
    natives_root: PathBuf,
    dir: PathBuf,
}

impl EphemeralNativesGuard {
    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// Explicitly cleans up the ephemeral directory and sweeps any stale siblings.
    pub fn cleanup(self) {
        let _ = fs::remove_dir_all(&self.dir);
        sweep_orphaned_natives(&self.natives_root);
    }
}

impl Drop for EphemeralNativesGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Generates a unique ephemeral natives directory path under `<instance>/natives/<timestamp>-<uuid>/`.
pub fn allocate_ephemeral_natives_dir(instance_dir: &Path) -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id = Uuid::new_v4();
    instance_dir
        .join("natives")
        .join(format!("{millis}-{id}"))
}

/// Best-effort sweep of orphaned `<instance>/natives/*` directories, ignoring locked files.
pub fn sweep_orphaned_natives(natives_root: &Path) {
    let entries = match fs::read_dir(natives_root) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Sweeps orphaned native folders, creates a fresh ephemeral directory, and extracts
/// only platform native libraries (skipping `META-INF/` and directory entries).
pub fn prepare_ephemeral_natives(
    instance_dir: &Path,
    native_jars: &[NativeJarSpec],
) -> Result<EphemeralNativesGuard> {
    let natives_root = instance_dir.join("natives");
    sweep_orphaned_natives(&natives_root);

    let ephemeral_dir = allocate_ephemeral_natives_dir(instance_dir);
    fs::create_dir_all(&ephemeral_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create ephemeral natives directory {}", ephemeral_dir.display()),
            e,
        )
    })?;
    ensure_split_native_subdirs(&ephemeral_dir)?;

    let guard = EphemeralNativesGuard {
        natives_root,
        dir: ephemeral_dir.clone(),
    };

    for spec in native_jars {
        extract_native_jar(&spec.path, &ephemeral_dir, &spec.exclude_prefixes)?;
    }

    Ok(guard)
}

/// Extracts a single native JAR into `dest_dir`, excluding `META-INF/` and directory entries.
pub fn extract_native_jar(
    jar_path: &Path,
    dest_dir: &Path,
    exclude_prefixes: &[String],
) -> Result<usize> {
    let file = File::open(jar_path).map_err(|e| {
        LaunchError::io(format!("failed to open native jar {}", jar_path.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: jar_path.to_path_buf(),
        source: e,
    })?;

    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: jar_path.to_path_buf(),
            source: e,
        })?;

        if entry.is_dir() {
            continue;
        }

        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };

        let normalized = rel_path.to_string_lossy().replace('\\', "/");
        if should_exclude_entry(&normalized, exclude_prefixes) {
            continue;
        }

        let out_path = dest_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create directory {}", parent.display()), e)
            })?;
        }

        let mut out_file = File::create(&out_path).map_err(|e| {
            LaunchError::io(format!("failed to create native file {}", out_path.display()), e)
        })?;
        io::copy(&mut entry, &mut out_file).map_err(|e| {
            LaunchError::io(format!("failed to extract native file {}", out_path.display()), e)
        })?;
        extracted += 1;
    }

    Ok(extracted)
}

fn should_exclude_entry(normalized_path: &str, extra_excludes: &[String]) -> bool {
    let lower = normalized_path.to_ascii_lowercase();
    if lower == "meta-inf" || lower.starts_with("meta-inf/") {
        return true;
    }
    extra_excludes.iter().any(|prefix| {
        let p = prefix.trim_start_matches('/').to_ascii_lowercase();
        !p.is_empty() && (lower == p.trim_end_matches('/') || lower.starts_with(&p))
    })
}
