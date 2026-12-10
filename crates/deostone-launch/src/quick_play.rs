use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::servers_nbt::{parse_nbt_root, read_servers_dat};

/// Relative path passed to Minecraft `>=1.20`'s `--quickPlayPath` flag.
pub const QUICK_PLAY_LOG_REL_PATH: &str = "quickPlay/log.json";

/// Maximum decompressed `level.dat` size we will read into memory (16 MiB).
const MAX_LEVEL_DAT_BYTES: u64 = 16 * 1024 * 1024;

/// A Quick Play launch target (either a singleplayer world folder or a multiplayer server address).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuickPlayTarget {
    Singleplayer { folder: String },
    Multiplayer { address: String },
}

/// A singleplayer world discovered from `<instance>/saves/*/level.dat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPlayWorld {
    pub folder_name: String,
    pub level_name: String,
    pub last_played_ms: i64,
}

/// A multiplayer server discovered from `<instance>/servers.dat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPlayServer {
    pub name: String,
    pub address: String,
}

/// Most recently played target parsed from `<instance>/quickPlay/log.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPlayResumeEntry {
    pub target: QuickPlayTarget,
    pub display_name: String,
    pub last_played_time: Option<String>,
}

/// Full set of enumerated Quick Play targets for a Minecraft instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPlayTargets {
    pub resume_last: Option<QuickPlayResumeEntry>,
    pub worlds: Vec<QuickPlayWorld>,
    pub servers: Vec<QuickPlayServer>,
}

/// Returns `true` for Minecraft `1.20+` and `26.x+` versions that support modern Quick Play flags
/// (`--quickPlaySingleplayer`, `--quickPlayMultiplayer`, `--quickPlayPath`).
pub fn is_quick_play_modern_version(mc_version: &str) -> bool {
    let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    major >= 26 || major > 1 || (major == 1 && minor >= 20)
}

/// Returns `true` when singleplayer Quick Play is supported by `mc_version` (`>= 1.20`).
pub fn supports_singleplayer_quick_play(mc_version: &str) -> bool {
    is_quick_play_modern_version(mc_version)
}

/// Splits a multiplayer address (`host`, `host:port`, `[ipv6]`, `[ipv6]:port`) into `(host, port)`.
/// Defaults port to `"25565"` if omitted or non-numeric.
pub fn split_legacy_server_host_port(address: &str) -> Option<(String, String)> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (host, port) = if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((h, p)) = rest.split_once("]:") {
            let p = p.trim();
            if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                (h.trim(), p)
            } else {
                (h.trim(), "25565")
            }
        } else {
            (trimmed.trim_matches(|c| c == '[' || c == ']'), "25565")
        }
    } else if let Some((h, p)) = trimmed.rsplit_once(':') {
        let p = p.trim();
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            (h.trim(), p)
        } else {
            (trimmed, "25565")
        }
    } else {
        (trimmed, "25565")
    };

    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port.to_string()))
}

/// Builds version-aware Quick Play CLI arguments for Minecraft.
///
/// - **MC `>= 1.20` (`1.20+`, `1.21.x`, `26.3`, `26.4`):**
///   Appends `--quickPlayMultiplayer <host[:port]>` or `--quickPlaySingleplayer <world_folder>`,
///   plus `--quickPlayPath quickPlay/log.json`.
/// - **MC `< 1.20` (e.g. `1.8.9`):**
///   Translates multiplayer targets to `--server <host> --port <port>` (defaulting port to `25565`).
///   Never emits singleplayer Quick Play flags or `--quickPlayPath`.
pub fn build_quick_play_target_args(
    mc_version: &str,
    target: Option<&QuickPlayTarget>,
) -> Vec<String> {
    let Some(target) = target else {
        return Vec::new();
    };

    if is_quick_play_modern_version(mc_version) {
        match target {
            QuickPlayTarget::Multiplayer { address } => {
                let trimmed = address.trim();
                if trimmed.is_empty() {
                    return Vec::new();
                }
                vec![
                    "--quickPlayMultiplayer".to_string(),
                    trimmed.to_string(),
                    "--quickPlayPath".to_string(),
                    QUICK_PLAY_LOG_REL_PATH.to_string(),
                ]
            }
            QuickPlayTarget::Singleplayer { folder } => {
                let trimmed = folder.trim();
                if trimmed.is_empty() {
                    return Vec::new();
                }
                vec![
                    "--quickPlaySingleplayer".to_string(),
                    trimmed.to_string(),
                    "--quickPlayPath".to_string(),
                    QUICK_PLAY_LOG_REL_PATH.to_string(),
                ]
            }
        }
    } else {
        match target {
            QuickPlayTarget::Multiplayer { address } => {
                let Some((host, port)) = split_legacy_server_host_port(address) else {
                    return Vec::new();
                };
                vec![
                    "--server".to_string(),
                    host,
                    "--port".to_string(),
                    port,
                ]
            }
            // Legacy MC (< 1.20) does not support singleplayer Quick Play flags.
            QuickPlayTarget::Singleplayer { .. } => Vec::new(),
        }
    }
}

/// Reads a single GZip-compressed (or uncompressed fallback) `level.dat` and extracts
/// `(Data.LevelName, Data.LastPlayed)`.
pub fn read_level_dat_metadata(level_dat_path: &Path) -> Option<(Option<String>, Option<i64>)> {
    let file = File::open(level_dat_path).ok()?;
    let mut raw_bytes = Vec::new();
    file.take(MAX_LEVEL_DAT_BYTES)
        .read_to_end(&mut raw_bytes)
        .ok()?;
    if raw_bytes.is_empty() {
        return None;
    }

    let nbt_bytes = if raw_bytes.len() >= 2 && raw_bytes[0] == 0x1F && raw_bytes[1] == 0x8B {
        let decoder = GzDecoder::new(raw_bytes.as_slice());
        let mut decompressed = Vec::new();
        decoder
            .take(MAX_LEVEL_DAT_BYTES)
            .read_to_end(&mut decompressed)
            .ok()?;
        decompressed
    } else {
        raw_bytes
    };

    let root = parse_nbt_root(&nbt_bytes).ok()?;
    let data = root.get("Data").unwrap_or(&root);
    let level_name = data
        .get("LevelName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let last_played = data.get("LastPlayed").and_then(|v| v.as_i64());
    Some((level_name, last_played))
}

/// Enumerates singleplayer worlds from `<instance>/saves/*/level.dat`, sorted newest first.
pub fn read_singleplayer_worlds(instance_dir: &Path) -> Vec<QuickPlayWorld> {
    let saves_dir = instance_dir.join("saves");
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
        let folder_name = entry.file_name().to_string_lossy().to_string();
        let fallback_mtime_ms = fs::metadata(&level_dat)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        let (level_name, last_played_ms) = match read_level_dat_metadata(&level_dat) {
            Some((name_opt, played_opt)) => (
                name_opt.unwrap_or_else(|| folder_name.clone()),
                played_opt.unwrap_or(fallback_mtime_ms),
            ),
            None => (folder_name.clone(), fallback_mtime_ms),
        };

        worlds.push(QuickPlayWorld {
            folder_name,
            level_name,
            last_played_ms,
        });
    }

    worlds.sort_by(|a, b| {
        b.last_played_ms
            .cmp(&a.last_played_ms)
            .then_with(|| a.level_name.to_lowercase().cmp(&b.level_name.to_lowercase()))
            .then_with(|| a.folder_name.cmp(&b.folder_name))
    });
    worlds
}

/// Enumerates multiplayer servers from `<instance>/servers.dat` using the existing NBT parser.
pub fn read_multiplayer_servers(instance_dir: &Path) -> Vec<QuickPlayServer> {
    let servers_path = instance_dir.join("servers.dat");
    let Ok(entries) = read_servers_dat(&servers_path) else {
        return Vec::new();
    };

    entries
        .into_iter()
        .filter_map(|entry| {
            let address = entry.ip()?.trim().to_string();
            if address.is_empty() {
                return None;
            }
            let name = entry
                .name()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| address.clone());
            Some(QuickPlayServer { name, address })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct QuickPlayLogEntryJson {
    #[serde(rename = "type")]
    entry_type: String,
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default, rename = "lastPlayedTime")]
    last_played_time: Option<String>,
}

/// Parses `<instance>/quickPlay/log.json` (Minecraft 1.20+ Quick Play log) and returns the
/// most recently played valid singleplayer world or multiplayer server.
pub fn read_quick_play_resume_last(instance_dir: &Path) -> Option<QuickPlayResumeEntry> {
    let log_path = instance_dir.join(QUICK_PLAY_LOG_REL_PATH);
    let raw = fs::read_to_string(&log_path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut entries: Vec<QuickPlayLogEntryJson> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).ok()?
    } else {
        vec![serde_json::from_str(trimmed).ok()?]
    };

    // Keep original index as tie-breaker (later entries in log win if timestamps are missing/equal).
    let mut indexed: Vec<(usize, QuickPlayLogEntryJson)> = entries.drain(..).enumerate().collect();
    indexed.sort_by(|(idx_a, a), (idx_b, b)| {
        let ts_a = a.last_played_time.as_deref().unwrap_or("");
        let ts_b = b.last_played_time.as_deref().unwrap_or("");
        ts_b.cmp(ts_a).then_with(|| idx_b.cmp(idx_a))
    });

    for (_, entry) in indexed {
        let id = entry.id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        let kind = entry.entry_type.trim().to_ascii_lowercase();
        let target = match kind.as_str() {
            "singleplayer" => {
                // Skip worlds that were deleted since the log was written.
                if !instance_dir.join("saves").join(&id).is_dir() {
                    continue;
                }
                QuickPlayTarget::Singleplayer { folder: id.clone() }
            }
            "multiplayer" => QuickPlayTarget::Multiplayer {
                address: id.clone(),
            },
            _ => continue,
        };
        let display_name = entry
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or(id);
        return Some(QuickPlayResumeEntry {
            target,
            display_name,
            last_played_time: entry.last_played_time,
        });
    }

    None
}

/// Enumerates all Quick Play targets (Resume Last, singleplayer worlds, multiplayer servers)
/// for an instance directory.
pub fn enumerate_quick_play_targets(instance_dir: &Path) -> QuickPlayTargets {
    QuickPlayTargets {
        resume_last: read_quick_play_resume_last(instance_dir),
        worlds: read_singleplayer_worlds(instance_dir),
        servers: read_multiplayer_servers(instance_dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::servers_nbt::{NbtValue, ServerNbtEntry, encode_nbt_root, write_servers_dat_atomic};
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;
    use uuid::Uuid;

    fn make_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("deostone-qp-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_gzip_level_dat(world_dir: &Path, level_name: &str, last_played: i64) {
        fs::create_dir_all(world_dir).unwrap();
        let root = NbtValue::Compound(vec![(
            "Data".to_string(),
            NbtValue::Compound(vec![
                ("LevelName".to_string(), NbtValue::String(level_name.to_string())),
                ("LastPlayed".to_string(), NbtValue::Long(last_played)),
            ]),
        )]);
        let nbt_bytes = encode_nbt_root(&root).unwrap();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&nbt_bytes).unwrap();
        let gz = encoder.finish().unwrap();
        fs::write(world_dir.join("level.dat"), gz).unwrap();
    }

    #[test]
    fn test_quick_play_args_legacy_vs_modern() {
        // Legacy 1.8.9 multiplayer splits host:port and defaults to 25565
        assert_eq!(
            build_quick_play_target_args(
                "1.8.9",
                Some(&QuickPlayTarget::Multiplayer {
                    address: "mc.hypixel.net".into(),
                })
            ),
            vec!["--server", "mc.hypixel.net", "--port", "25565"]
        );
        assert_eq!(
            build_quick_play_target_args(
                "1.8.9",
                Some(&QuickPlayTarget::Multiplayer {
                    address: "play.example.com:25570".into(),
                })
            ),
            vec!["--server", "play.example.com", "--port", "25570"]
        );
        assert_eq!(
            build_quick_play_target_args(
                "1.8.9",
                Some(&QuickPlayTarget::Multiplayer {
                    address: "[::1]:25566".into(),
                })
            ),
            vec!["--server", "::1", "--port", "25566"]
        );

        // Legacy <1.20 must NOT emit singleplayer Quick Play flags
        assert!(build_quick_play_target_args(
            "1.8.9",
            Some(&QuickPlayTarget::Singleplayer {
                folder: "Survival".into(),
            })
        )
        .is_empty());
        assert!(build_quick_play_target_args(
            "1.19.4",
            Some(&QuickPlayTarget::Singleplayer {
                folder: "Survival".into(),
            })
        )
        .is_empty());

        // Modern >=1.20 (1.20, 1.21.11, 26.3, 26.4) emits --quickPlay* + --quickPlayPath
        for ver in ["1.20", "1.21.11", "26.3", "26.4"] {
            assert_eq!(
                build_quick_play_target_args(
                    ver,
                    Some(&QuickPlayTarget::Multiplayer {
                        address: "mc.hypixel.net:25565".into(),
                    })
                ),
                vec![
                    "--quickPlayMultiplayer",
                    "mc.hypixel.net:25565",
                    "--quickPlayPath",
                    "quickPlay/log.json",
                ]
            );
            assert_eq!(
                build_quick_play_target_args(
                    ver,
                    Some(&QuickPlayTarget::Singleplayer {
                        folder: "My World".into(),
                    })
                ),
                vec![
                    "--quickPlaySingleplayer",
                    "My World",
                    "--quickPlayPath",
                    "quickPlay/log.json",
                ]
            );
        }
    }

    #[test]
    fn test_enumerate_quick_play_targets_worlds_servers_and_resume() {
        let dir = make_temp_dir("enum");
        write_gzip_level_dat(&dir.join("saves").join("old_world"), "Old Base", 1_700_000_000_000);
        write_gzip_level_dat(&dir.join("saves").join("new_world"), "Fresh SMP", 1_750_000_000_000);

        write_servers_dat_atomic(
            &dir.join("servers.dat"),
            &[
                ServerNbtEntry::new("Hypixel", "mc.hypixel.net"),
                ServerNbtEntry::new("Local", "127.0.0.1:25566"),
            ],
        )
        .unwrap();

        fs::create_dir_all(dir.join("quickPlay")).unwrap();
        fs::write(
            dir.join("quickPlay").join("log.json"),
            r#"[
                {"type":"singleplayer","id":"deleted_world","name":"Gone","lastPlayedTime":"2026-10-01T12:00:00Z"},
                {"type":"singleplayer","id":"new_world","name":"Fresh SMP","lastPlayedTime":"2026-09-15T10:30:00Z"},
                {"type":"multiplayer","id":"mc.hypixel.net:25565","name":"Hypixel","lastPlayedTime":"2026-08-01T08:00:00Z"}
            ]"#,
        )
        .unwrap();

        let targets = enumerate_quick_play_targets(&dir);
        assert_eq!(targets.worlds.len(), 2);
        assert_eq!(targets.worlds[0].folder_name, "new_world");
        assert_eq!(targets.worlds[0].level_name, "Fresh SMP");
        assert_eq!(targets.worlds[1].folder_name, "old_world");

        assert_eq!(targets.servers.len(), 2);
        assert_eq!(targets.servers[0].name, "Hypixel");
        assert_eq!(targets.servers[0].address, "mc.hypixel.net");

        // Deleted world entry is skipped; next newest valid entry ("new_world") is chosen.
        let resume = targets.resume_last.expect("resume_last should be present");
        assert_eq!(
            resume.target,
            QuickPlayTarget::Singleplayer {
                folder: "new_world".into()
            }
        );
        assert_eq!(resume.display_name, "Fresh SMP");

        let _ = fs::remove_dir_all(&dir);
    }
}
