use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::read::GzDecoder;

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};
use crate::instances::{list_instances, load_instance};
use crate::servers_nbt::parse_nbt_root;

/// Safety cap when reading/decompressing a single `level.dat` file (16 MiB).
const MAX_LEVEL_DAT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldVersionRelation {
    Same,
    Upgrade,
    Downgrade,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldVersionAssessment {
    pub relation: WorldVersionRelation,
    pub is_high_risk: bool,
    pub requires_confirmation: bool,
    pub notice: String,
}

/// Parsed metadata extracted from a Minecraft world's `level.dat` NBT file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LevelDatMetadata {
    pub level_name: Option<String>,
    pub version_name: Option<String>,
    pub data_version: Option<i32>,
    pub game_type: Option<i32>,
    pub last_played_ms: Option<i64>,
    pub seed: Option<i64>,
}

/// A scanned world inside a single instance's `<instance>/saves/` directory with parsed `level.dat`
/// metadata and total disk usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedWorld {
    pub folder_name: String,
    pub level_name: String,
    pub version_name: Option<String>,
    pub data_version: Option<i32>,
    pub game_mode: String,
    pub last_played_ms: Option<i64>,
    pub seed: Option<i64>,
    pub size_bytes: u64,
}

/// Maps Minecraft's `Data.GameType` integer to a human-readable game mode label.
pub fn format_game_type(game_type: Option<i32>) -> &'static str {
    match game_type {
        Some(0) => "Survival",
        Some(1) => "Creative",
        Some(2) => "Adventure",
        Some(3) => "Spectator",
        _ => "Unknown",
    }
}

/// Parses raw (GZip-compressed or uncompressed) `level.dat` bytes into [`LevelDatMetadata`].
///
/// Extracts `Data.LevelName`, `Data.Version.Name`, `Data.DataVersion`, `Data.GameType`,
/// `Data.LastPlayed`, and seed (`Data.WorldGenSettings.seed` first for modern `1.16+` / `26.x`,
/// falling back to `Data.RandomSeed` for legacy `1.8.9`).
pub fn parse_level_dat_bytes(raw_bytes: &[u8]) -> Result<LevelDatMetadata> {
    if raw_bytes.is_empty() {
        return Err(LaunchError::Other("level.dat is empty".into()));
    }

    let nbt_bytes = if raw_bytes.len() >= 2 && raw_bytes[0] == 0x1F && raw_bytes[1] == 0x8B {
        let decoder = GzDecoder::new(raw_bytes);
        let mut decompressed = Vec::new();
        decoder
            .take(MAX_LEVEL_DAT_BYTES)
            .read_to_end(&mut decompressed)
            .map_err(|e| LaunchError::io("failed to gunzip level.dat", e))?;
        decompressed
    } else {
        raw_bytes.to_vec()
    };

    let root = parse_nbt_root(&nbt_bytes)?;
    let data = root.get("Data").unwrap_or(&root);

    let level_name = data
        .get("LevelName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let version_name = data
        .get("Version")
        .and_then(|v| v.get("Name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let data_version = data
        .get("DataVersion")
        .and_then(|v| v.as_i64())
        .and_then(|n| i32::try_from(n).ok());

    let game_type = data
        .get("GameType")
        .and_then(|v| v.as_i64())
        .and_then(|n| i32::try_from(n).ok());

    let last_played_ms = data.get("LastPlayed").and_then(|v| v.as_i64());

    // Modern (1.16+ / 26.x): Data.WorldGenSettings.seed; legacy (1.8.9): Data.RandomSeed.
    let seed = data
        .get("WorldGenSettings")
        .and_then(|w| w.get("seed"))
        .and_then(|v| v.as_i64())
        .or_else(|| data.get("RandomSeed").and_then(|v| v.as_i64()));

    Ok(LevelDatMetadata {
        level_name,
        version_name,
        data_version,
        game_type,
        last_played_ms,
        seed,
    })
}

/// Reads and parses `<world>/level.dat` into [`LevelDatMetadata`].
pub fn inspect_level_dat(level_dat_path: &Path) -> Result<LevelDatMetadata> {
    let file = File::open(level_dat_path).map_err(|e| {
        LaunchError::io(
            format!("failed to open {}", level_dat_path.display()),
            e,
        )
    })?;
    let mut raw_bytes = Vec::new();
    file.take(MAX_LEVEL_DAT_BYTES)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| {
            LaunchError::io(
                format!("failed to read {}", level_dat_path.display()),
                e,
            )
        })?;
    parse_level_dat_bytes(&raw_bytes)
}

/// Scans `<instance_dir>/saves/*/` for valid worlds (`level.dat`), extracting NBT metadata and
/// computing each world's total disk size. Sorted newest-played first.
pub fn scan_instance_worlds(instance_dir: &Path) -> Vec<InspectedWorld> {
    let saves_dir = instance_dir.join("saves");
    if !saves_dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&saves_dir) else {
        return Vec::new();
    };

    let mut worlds = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let level_dat = path.join("level.dat");
        if !level_dat.is_file() {
            continue;
        }
        let Some(folder_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let meta = inspect_level_dat(&level_dat).unwrap_or_default();
        let level_name = meta
            .level_name
            .clone()
            .unwrap_or_else(|| folder_name.clone());
        let fallback_ms = modified_secs(&level_dat).saturating_mul(1000) as i64;
        let last_played_ms = meta.last_played_ms.or(if fallback_ms > 0 {
            Some(fallback_ms)
        } else {
            None
        });
        let size_bytes = dir_size_bytes(&path);

        worlds.push(InspectedWorld {
            folder_name,
            level_name,
            version_name: meta.version_name,
            data_version: meta.data_version,
            game_mode: format_game_type(meta.game_type).to_string(),
            last_played_ms,
            seed: meta.seed,
            size_bytes,
        });
    }

    worlds.sort_by(|a, b| {
        b.last_played_ms
            .unwrap_or(0)
            .cmp(&a.last_played_ms.unwrap_or(0))
            .then_with(|| {
                a.folder_name
                    .to_ascii_lowercase()
                    .cmp(&b.folder_name.to_ascii_lowercase())
            })
    });
    worlds
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedWorld {
    pub world_dir: String,
    pub source_instance_id: String,
    pub source_instance_name: String,
    pub source_mc_version: String,
    pub last_modified_secs: u64,
    pub size_bytes: u64,
    pub assessment: WorldVersionAssessment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldImportResult {
    pub source_instance_id: String,
    pub source_instance_name: String,
    pub target_instance_id: String,
    pub source_world_dir: String,
    pub imported_world_dir: String,
    pub destination_path: PathBuf,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub assessment: WorldVersionAssessment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedMcVersion {
    numeric: Vec<u32>,
    prerelease: Option<String>,
}

fn parse_mc_version(raw: &str) -> Option<ParsedMcVersion> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (core, rest) = match trimmed.find(['-', '+']) {
        Some(idx) => (&trimmed[..idx], Some(&trimmed[idx..])),
        None => (trimmed, None),
    };

    let mut numeric = Vec::new();
    for part in core.split('.') {
        if part.is_empty() {
            return None;
        }
        numeric.push(part.parse::<u32>().ok()?);
    }
    if numeric.len() < 2 {
        return None;
    }

    // Only `-...` denotes a pre-release/rc/snapshot suffix; `+...` is build metadata.
    let prerelease = rest
        .and_then(|r| r.strip_prefix('-'))
        .map(|s| s.split('+').next().unwrap_or(s).to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    Some(ParsedMcVersion {
        numeric,
        prerelease,
    })
}

/// Compares two Minecraft version strings (e.g. `1.8.9`, `1.21.11`, `26.3`, `26.4`, `26.4-rc1`).
/// Returns `None` if either version cannot be parsed into a comparable release tuple and they differ.
pub fn compare_mc_versions(source: &str, target: &str) -> Option<Ordering> {
    let src_trim = source.trim();
    let tgt_trim = target.trim();
    if src_trim.eq_ignore_ascii_case(tgt_trim) {
        return Some(Ordering::Equal);
    }

    let src = parse_mc_version(src_trim)?;
    let tgt = parse_mc_version(tgt_trim)?;

    let max_len = src.numeric.len().max(tgt.numeric.len());
    for i in 0..max_len {
        let a = src.numeric.get(i).copied().unwrap_or(0);
        let b = tgt.numeric.get(i).copied().unwrap_or(0);
        match a.cmp(&b) {
            Ordering::Equal => continue,
            non_eq => return Some(non_eq),
        }
    }

    // Same numeric core: a full release is newer than a pre-release/rc.
    match (&src.prerelease, &tgt.prerelease) {
        (None, None) => Some(Ordering::Equal),
        (None, Some(_)) => Some(Ordering::Greater),
        (Some(_), None) => Some(Ordering::Less),
        (Some(a), Some(b)) => Some(a.cmp(b)),
    }
}

/// Evaluates whether copying a world from `source_mc_version` to `target_mc_version` is a
/// same-version copy, a safe one-way upgrade, or a high-risk downgrade.
pub fn assess_world_import_version(
    source_mc_version: &str,
    target_mc_version: &str,
    source_instance_name: &str,
) -> WorldVersionAssessment {
    match compare_mc_versions(source_mc_version, target_mc_version) {
        Some(Ordering::Equal) => WorldVersionAssessment {
            relation: WorldVersionRelation::Same,
            is_high_risk: false,
            requires_confirmation: false,
            notice: format!(
                "Same Minecraft version ({}). Original stays intact in {}.",
                target_mc_version.trim(),
                source_instance_name
            ),
        },
        Some(Ordering::Less) => WorldVersionAssessment {
            relation: WorldVersionRelation::Upgrade,
            is_high_risk: false,
            requires_confirmation: false,
            notice: format!(
                "World will be upgraded one-way on first load; original stays intact in {}.",
                source_instance_name
            ),
        },
        Some(Ordering::Greater) => WorldVersionAssessment {
            relation: WorldVersionRelation::Downgrade,
            is_high_risk: true,
            requires_confirmation: true,
            notice: "Downgrading worlds causes chunk corruption.".to_string(),
        },
        None => WorldVersionAssessment {
            relation: WorldVersionRelation::Unknown,
            is_high_risk: false,
            requires_confirmation: false,
            notice: format!(
                "Could not compare {} -> {}; original stays intact in {}.",
                source_mc_version.trim(),
                target_mc_version.trim(),
                source_instance_name
            ),
        },
    }
}

fn validate_world_dir_name(world_dir: &str) -> Result<&str> {
    let trimmed = world_dir.trim();
    if trimmed.is_empty() {
        return Err(LaunchError::Other("world folder name cannot be empty".into()));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed),
        _ => Err(LaunchError::Other(format!(
            "invalid world folder name '{world_dir}'"
        ))),
    }
}

fn sanitize_folder_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for ch in label.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out.trim().trim_matches('.').trim().to_string()
}

/// Resolves a collision-safe destination directory name inside `target_saves_dir`.
///
/// - If `<world_dir>` does not exist, returns `<world_dir>`.
/// - Otherwise tries `<world_dir> (from <source_instance_label>)`.
/// - If that also exists, appends a numeric suffix (` (from <label> 2)`, `3`, ...).
pub fn resolve_collision_safe_world_name(
    target_saves_dir: &Path,
    world_dir: &str,
    source_instance_label: &str,
) -> String {
    if !target_saves_dir.join(world_dir).exists() {
        return world_dir.to_string();
    }

    let safe_source = sanitize_folder_label(source_instance_label);
    if !safe_source.is_empty() {
        let candidate = format!("{world_dir} (from {safe_source})");
        if !target_saves_dir.join(&candidate).exists() {
            return candidate;
        }
        for idx in 2..=9999u32 {
            let numbered = format!("{world_dir} (from {safe_source} {idx})");
            if !target_saves_dir.join(&numbered).exists() {
                return numbered;
            }
        }
    }

    for idx in 2..=9999u32 {
        let numbered = format!("{world_dir} ({idx})");
        if !target_saves_dir.join(&numbered).exists() {
            return numbered;
        }
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{world_dir} ({ts})")
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        } else if ft.is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn modified_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn copy_world_dir_recursive(src: &Path, dst: &Path) -> Result<(usize, u64)> {
    fs::create_dir_all(dst)
        .map_err(|e| LaunchError::io(format!("failed to create {}", dst.display()), e))?;

    let mut files_copied = 0usize;
    let mut bytes_copied = 0u64;

    let entries = fs::read_dir(src)
        .map_err(|e| LaunchError::io(format!("failed to read {}", src.display()), e))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| LaunchError::io(format!("failed to read entry in {}", src.display()), e))?;
        let ft = entry
            .file_type()
            .map_err(|e| LaunchError::io(format!("failed to inspect {}", entry.path().display()), e))?;
        if ft.is_symlink() {
            continue;
        }

        let name = entry.file_name();
        // Skip active Minecraft world lock file so the copied world starts clean.
        if name.to_string_lossy().eq_ignore_ascii_case("session.lock") {
            continue;
        }

        let src_path = entry.path();
        let dst_path = dst.join(&name);

        if ft.is_dir() {
            let (sub_files, sub_bytes) = copy_world_dir_recursive(&src_path, &dst_path)?;
            files_copied += sub_files;
            bytes_copied = bytes_copied.saturating_add(sub_bytes);
        } else if ft.is_file() {
            let copied = fs::copy(&src_path, &dst_path).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to copy world file {} -> {}",
                        src_path.display(),
                        dst_path.display()
                    ),
                    e,
                )
            })?;
            files_copied += 1;
            bytes_copied = bytes_copied.saturating_add(copied);
        }
    }

    Ok((files_copied, bytes_copied))
}

/// Scans all other Deostone instances in `layout` for worlds (`<instance>/saves/<world_dir>`
/// containing `level.dat`) that can be safely copied into `target_instance_id`.
pub fn scan_importable_worlds_in_layout(
    layout: &DataLayout,
    target_instance_id: &str,
) -> Result<Vec<ScannedWorld>> {
    let target_meta = load_instance(layout, target_instance_id)?;
    let instances = list_instances(layout)?;
    let mut worlds = Vec::new();

    for inst in instances {
        if inst.id == target_meta.id {
            continue;
        }
        let saves_dir = layout.instance_dir(&inst.id).join("saves");
        if !saves_dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&saves_dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let level_dat = path.join("level.dat");
            if !level_dat.is_file() {
                continue;
            }
            let Some(world_dir) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let last_modified_secs = {
                let level_ts = modified_secs(&level_dat);
                if level_ts > 0 {
                    level_ts
                } else {
                    modified_secs(&path)
                }
            };
            let size_bytes = dir_size_bytes(&path);
            let assessment = assess_world_import_version(
                &inst.mc_version,
                &target_meta.mc_version,
                &inst.name,
            );

            worlds.push(ScannedWorld {
                world_dir: world_dir.to_string(),
                source_instance_id: inst.id.clone(),
                source_instance_name: inst.name.clone(),
                source_mc_version: inst.mc_version.clone(),
                last_modified_secs,
                size_bytes,
                assessment,
            });
        }
    }

    worlds.sort_by(|a, b| {
        b.last_modified_secs
            .cmp(&a.last_modified_secs)
            .then_with(|| a.world_dir.to_ascii_lowercase().cmp(&b.world_dir.to_ascii_lowercase()))
            .then_with(|| a.source_instance_name.cmp(&b.source_instance_name))
    });

    Ok(worlds)
}

/// Scans all other Deostone instances in the default data layout for importable worlds.
pub fn scan_importable_worlds(target_instance_id: &str) -> Result<Vec<ScannedWorld>> {
    let layout = DataLayout::resolve(None)?;
    scan_importable_worlds_in_layout(&layout, target_instance_id)
}

/// Safely copies `<source_instance>/saves/<world_dir>` into `<target_instance>/saves/`
/// inside `layout` without modifying or deleting the original world.
///
/// If the operation is a Minecraft version downgrade (`source > target`), `allow_downgrade`
/// must be `true` or an error is returned.
pub fn import_world_in_layout(
    layout: &DataLayout,
    source_instance: &str,
    world_dir: &str,
    target_instance: &str,
    allow_downgrade: bool,
) -> Result<WorldImportResult> {
    let safe_world_dir = validate_world_dir_name(world_dir)?;
    let source_meta = load_instance(layout, source_instance)?;
    let target_meta = load_instance(layout, target_instance)?;

    if source_meta.id == target_meta.id {
        return Err(LaunchError::Other(
            "source and target instance must be different".into(),
        ));
    }

    let src_world_path = layout
        .instance_dir(&source_meta.id)
        .join("saves")
        .join(safe_world_dir);
    if !src_world_path.is_dir() || !src_world_path.join("level.dat").is_file() {
        return Err(LaunchError::Other(format!(
            "world '{}' (with level.dat) was not found in instance '{}'",
            safe_world_dir, source_meta.name
        )));
    }

    let assessment = assess_world_import_version(
        &source_meta.mc_version,
        &target_meta.mc_version,
        &source_meta.name,
    );
    if assessment.requires_confirmation && !allow_downgrade {
        return Err(LaunchError::Other(
            "Downgrading worlds causes chunk corruption. Enable the downgrade confirmation toggle to copy anyway."
                .into(),
        ));
    }

    let target_saves_dir = layout.instance_dir(&target_meta.id).join("saves");
    fs::create_dir_all(&target_saves_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create {}", target_saves_dir.display()),
            e,
        )
    })?;

    let dest_world_dir =
        resolve_collision_safe_world_name(&target_saves_dir, safe_world_dir, &source_meta.name);
    let destination_path = target_saves_dir.join(&dest_world_dir);

    let (files_copied, bytes_copied) = copy_world_dir_recursive(&src_world_path, &destination_path)?;

    Ok(WorldImportResult {
        source_instance_id: source_meta.id,
        source_instance_name: source_meta.name,
        target_instance_id: target_meta.id,
        source_world_dir: safe_world_dir.to_string(),
        imported_world_dir: dest_world_dir,
        destination_path,
        files_copied,
        bytes_copied,
        assessment,
    })
}

/// Safely copies `<source_instance>/saves/<world_dir>` into `<target_instance>/saves/`
/// in the default data layout. Rejects version downgrades unless confirmed via
/// [`import_world_with_confirmation`].
pub fn import_world(
    source_instance: &str,
    world_dir: &str,
    target_instance: &str,
) -> Result<WorldImportResult> {
    import_world_with_confirmation(source_instance, world_dir, target_instance, false)
}

/// Safely copies `<source_instance>/saves/<world_dir>` into `<target_instance>/saves/`
/// in the default data layout, allowing downgrades only when `allow_downgrade` is `true`.
pub fn import_world_with_confirmation(
    source_instance: &str,
    world_dir: &str,
    target_instance: &str,
    allow_downgrade: bool,
) -> Result<WorldImportResult> {
    let layout = DataLayout::resolve(None)?;
    import_world_in_layout(
        &layout,
        source_instance,
        world_dir,
        target_instance,
        allow_downgrade,
    )
}

/// Formats a byte count into a concise human-readable string (e.g. `14.2 MB`).
pub fn format_world_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats a UNIX timestamp (seconds) as a concise relative age string (e.g. `2h ago`, `5d ago`).
pub fn format_world_modified_age(last_modified_secs: u64) -> String {
    if last_modified_secs == 0 {
        return "Unknown".to_string();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now <= last_modified_secs {
        return "Just now".to_string();
    }
    let delta = now - last_modified_secs;
    if delta < 60 {
        "Just now".to_string()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 86400 * 30 {
        format!("{}d ago", delta / 86400)
    } else if delta < 86400 * 365 {
        format!("{}mo ago", delta / (86400 * 30))
    } else {
        format!("{}y ago", delta / (86400 * 365))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::{ModLoader, create_instance};
    use crate::launcher::LaunchProfileKind;

    fn temp_layout(tag: &str) -> DataLayout {
        let unique = format!(
            "deostone-worlds-test-{}-{}",
            tag,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        DataLayout::resolve(Some(root)).unwrap()
    }

    #[test]
    fn mc_version_comparison_handles_upgrade_same_downgrade() {
        assert_eq!(compare_mc_versions("26.3", "26.4"), Some(Ordering::Less));
        assert_eq!(compare_mc_versions("26.3", "26.3.1"), Some(Ordering::Less));
        assert_eq!(compare_mc_versions("1.21.11", "26.1"), Some(Ordering::Less));
        assert_eq!(compare_mc_versions("1.8.9", "1.20.1"), Some(Ordering::Less));
        assert_eq!(compare_mc_versions("26.4-rc1", "26.4"), Some(Ordering::Less));

        assert_eq!(compare_mc_versions("26.4", "26.4"), Some(Ordering::Equal));
        assert_eq!(compare_mc_versions("26.3.0", "26.3"), Some(Ordering::Equal));

        assert_eq!(compare_mc_versions("26.4", "26.3"), Some(Ordering::Greater));
        assert_eq!(compare_mc_versions("26.1", "1.21.11"), Some(Ordering::Greater));
        assert_eq!(compare_mc_versions("26.4", "26.4-pre1"), Some(Ordering::Greater));

        let upg = assess_world_import_version("26.3", "26.4", "Survival 26.3");
        assert_eq!(upg.relation, WorldVersionRelation::Upgrade);
        assert!(!upg.is_high_risk);
        assert!(!upg.requires_confirmation);
        assert!(upg.notice.contains("upgraded one-way"));
        assert!(upg.notice.contains("Survival 26.3"));

        let same = assess_world_import_version("26.4", "26.4", "Survival 26.4");
        assert_eq!(same.relation, WorldVersionRelation::Same);
        assert!(!same.is_high_risk);
        assert!(!same.requires_confirmation);

        let down = assess_world_import_version("26.4", "26.3", "Survival 26.4");
        assert_eq!(down.relation, WorldVersionRelation::Downgrade);
        assert!(down.is_high_risk);
        assert!(down.requires_confirmation);
        assert!(down.notice.contains("chunk corruption"));
    }

    #[test]
    fn collision_safe_world_naming_never_overwrites() {
        let dir = std::env::temp_dir().join(format!(
            "deostone-world-collision-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        assert_eq!(
            resolve_collision_safe_world_name(&dir, "MyWorld", "Fabric 26.3"),
            "MyWorld"
        );

        fs::create_dir_all(dir.join("MyWorld")).unwrap();
        assert_eq!(
            resolve_collision_safe_world_name(&dir, "MyWorld", "Fabric 26.3"),
            "MyWorld (from Fabric 26.3)"
        );

        fs::create_dir_all(dir.join("MyWorld (from Fabric 26.3)")).unwrap();
        assert_eq!(
            resolve_collision_safe_world_name(&dir, "MyWorld", "Fabric 26.3"),
            "MyWorld (from Fabric 26.3 2)"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_and_import_world_copies_safely_and_guards_downgrade() {
        let layout = temp_layout("copy-and-guard");
        let src = create_instance(
            &layout,
            "Survival 26.3",
            "26.3",
            ModLoader::Fabric,
            LaunchProfileKind::Performance,
        )
        .unwrap();
        let dst = create_instance(
            &layout,
            "Survival 26.4",
            "26.4",
            ModLoader::Fabric,
            LaunchProfileKind::Performance,
        )
        .unwrap();

        let src_world = layout.instance_dir(&src.id).join("saves").join("MainWorld");
        fs::create_dir_all(src_world.join("region")).unwrap();
        fs::write(src_world.join("level.dat"), b"fake-level-dat").unwrap();
        fs::write(src_world.join("region/r.0.0.mca"), b"chunk-bytes").unwrap();
        fs::write(src_world.join("session.lock"), b"lock").unwrap();

        // Also create an invalid folder without level.dat (must be ignored by scanner)
        fs::create_dir_all(layout.instance_dir(&src.id).join("saves").join("NotAWorld")).unwrap();

        // Scan from dst (26.4) -> sees MainWorld as Upgrade
        let scanned = scan_importable_worlds_in_layout(&layout, &dst.id).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].world_dir, "MainWorld");
        assert_eq!(scanned[0].source_instance_id, src.id);
        assert_eq!(scanned[0].source_mc_version, "26.3");
        assert_eq!(scanned[0].assessment.relation, WorldVersionRelation::Upgrade);
        assert!(scanned[0].size_bytes >= (b"fake-level-dat".len() + b"chunk-bytes".len()) as u64);

        // First copy succeeds into MainWorld and preserves original
        let res1 = import_world_in_layout(&layout, &src.id, "MainWorld", &dst.id, false).unwrap();
        assert_eq!(res1.imported_world_dir, "MainWorld");
        assert!(res1.destination_path.join("level.dat").is_file());
        assert!(res1.destination_path.join("region/r.0.0.mca").is_file());
        assert!(!res1.destination_path.join("session.lock").exists());
        assert!(src_world.join("level.dat").is_file(), "original must stay intact");

        // Second copy collides and appends " (from Survival 26.3)"
        let res2 = import_world_in_layout(&layout, &src.id, "MainWorld", &dst.id, false).unwrap();
        assert_eq!(res2.imported_world_dir, "MainWorld (from Survival 26.3)");
        assert!(res2.destination_path.join("level.dat").is_file());

        // Downgrade (26.4 -> 26.3) blocked when allow_downgrade == false
        let err = import_world_in_layout(&layout, &dst.id, "MainWorld", &src.id, false)
            .expect_err("downgrade without confirmation must fail");
        assert!(err.to_string().contains("chunk corruption"));

        // Downgrade succeeds when allow_downgrade == true, with collision-safe name
        let down_res =
            import_world_in_layout(&layout, &dst.id, "MainWorld", &src.id, true).unwrap();
        assert_eq!(down_res.assessment.relation, WorldVersionRelation::Downgrade);
        assert_eq!(down_res.imported_world_dir, "MainWorld (from Survival 26.4)");
        assert!(down_res.destination_path.join("level.dat").is_file());

        let _ = fs::remove_dir_all(&layout.root);
    }
}
