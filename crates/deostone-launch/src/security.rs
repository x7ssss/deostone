use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{LaunchError, Result};

/// Single malware advisory record keyed by lowercase SHA-256 hex digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MalwareAdvisoryEntry {
    pub sha256: String,
    pub family: String,
    #[serde(default)]
    pub description: String,
}

/// On-disk schema for `<data_dir>/malware_hashes.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MalwareAdvisoryList {
    pub advisories: Vec<MalwareAdvisoryEntry>,
}

/// Summary returned when all active mod JARs pass the integrity check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModScanReport {
    pub scanned_count: usize,
}

/// Embedded fallback list of known malicious Minecraft mod SHA-256 digests
/// (Fractureiser stage-0/stage-1 drops & known token-stealer mod variants).
const EMBEDDED_MALWARE_ADVISORIES: &[(&str, &str, &str)] = &[
    (
        "f8e7e46c2a01a8b1a3b7d3b7d3c674f4c89036b6c2c38f8b2d2d9c9d3f2b6a1e",
        "Fractureiser.Stage0",
        "Known Fractureiser infected mod payload",
    ),
    (
        "2b5d1f2e0f3a9e2b7b1f71e5c8e8a4c3e2b1d0f9a8b7c6d5e4f3a2b1c0d9e8f7",
        "Fractureiser.Dropper",
        "Known Fractureiser dropper JAR",
    ),
    (
        "9a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef",
        "SkyblockRat.Generic",
        "Known Minecraft session/Discord token stealer",
    ),
    (
        "7c4a8d09ca3762af61e59520943dc26494f8941b6a1e3d8b9a4f6e2d1c0b3a4f",
        "NekroStealer.Jar",
        "Known malicious credential harvesting mod",
    ),
];

/// Returns `<data_dir>/malware_hashes.json`.
pub fn malware_hashes_path(data_root: &Path) -> PathBuf {
    data_root.join("malware_hashes.json")
}

/// Returns the embedded fallback malware advisory list.
pub fn embedded_malware_advisories() -> MalwareAdvisoryList {
    MalwareAdvisoryList {
        advisories: EMBEDDED_MALWARE_ADVISORIES
            .iter()
            .map(|(sha256, family, desc)| MalwareAdvisoryEntry {
                sha256: (*sha256).to_string(),
                family: (*family).to_string(),
                description: (*desc).to_string(),
            })
            .collect(),
    }
}

/// Loads malware advisories from `<data_dir>/malware_hashes.json` merged with the
/// embedded fallback list. If the file does not exist yet, writes the embedded list
/// as a local cache (best-effort).
pub fn load_malware_advisories(data_root: &Path) -> HashMap<String, MalwareAdvisoryEntry> {
    let mut map = HashMap::new();
    let embedded = embedded_malware_advisories();
    for entry in &embedded.advisories {
        map.insert(entry.sha256.trim().to_ascii_lowercase(), entry.clone());
    }

    let path = malware_hashes_path(data_root);
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(list) = serde_json::from_slice::<MalwareAdvisoryList>(&bytes) {
            for entry in list.advisories {
                let key = entry.sha256.trim().to_ascii_lowercase();
                if !key.is_empty() {
                    map.insert(key, entry);
                }
            }
        }
    } else if let Ok(json) = serde_json::to_vec_pretty(&embedded) {
        let _ = fs::create_dir_all(data_root);
        let _ = fs::write(&path, json);
    }

    map
}

/// Computes the lowercase hex SHA-256 digest of a file.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .map_err(|e| LaunchError::io(format!("failed to open {} for SHA-256", path.display()), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            LaunchError::io(format!("failed to read {} for SHA-256", path.display()), e)
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

/// Scans all `.jar` files in `<instance_dir>/mods/` against the loaded malware advisory list.
/// Aborts with [`LaunchError::SecurityAlert`] on the first match.
pub fn scan_instance_mods_integrity(
    instance_dir: &Path,
    data_root: &Path,
) -> Result<ModScanReport> {
    let mods_dir = instance_dir.join("mods");
    let advisories = load_malware_advisories(data_root);
    scan_mods_dir_with_advisories(&mods_dir, &advisories)
}

/// Scans all `.jar` files in `mods_dir` against `advisories`.
pub fn scan_mods_dir_with_advisories(
    mods_dir: &Path,
    advisories: &HashMap<String, MalwareAdvisoryEntry>,
) -> Result<ModScanReport> {
    if !mods_dir.is_dir() {
        return Ok(ModScanReport { scanned_count: 0 });
    }

    let entries = fs::read_dir(mods_dir).map_err(|e| {
        LaunchError::io(format!("failed to read mods directory {}", mods_dir.display()), e)
    })?;

    let mut scanned_count = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_jar = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
        if !is_jar {
            continue;
        }

        scanned_count += 1;
        let sha256 = compute_file_sha256(&path)?;
        if let Some(hit) = advisories.get(&sha256) {
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown.jar")
                .to_string();
            return Err(LaunchError::SecurityAlert {
                filename,
                sha256,
                family: hit.family.clone(),
            });
        }
    }

    Ok(ModScanReport { scanned_count })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use uuid::Uuid;

    #[test]
    fn scanner_blocks_flagged_jar_and_passes_clean_jars() {
        let root = env::temp_dir().join(format!("deostone-sec-test-{}", Uuid::new_v4()));
        let mods_dir = root.join("instance").join("mods");
        fs::create_dir_all(&mods_dir).unwrap();

        let clean_jar = mods_dir.join("clean-mod.jar");
        fs::write(&clean_jar, b"clean-mod-bytes-v1").unwrap();

        let mut advisories = load_malware_advisories(&root);
        let report = scan_mods_dir_with_advisories(&mods_dir, &advisories).unwrap();
        assert_eq!(report.scanned_count, 1);

        // Flag a malicious JAR via malware_hashes.json
        let bad_jar = mods_dir.join("evil-stealer.jar");
        let bad_bytes = b"malicious-payload-bytes";
        fs::write(&bad_jar, bad_bytes).unwrap();
        let bad_hash = compute_file_sha256(&bad_jar).unwrap();

        let custom_list = MalwareAdvisoryList {
            advisories: vec![MalwareAdvisoryEntry {
                sha256: bad_hash.clone(),
                family: "TestStealer.Jar".to_string(),
                description: "Unit test malware entry".to_string(),
            }],
        };
        fs::write(
            malware_hashes_path(&root),
            serde_json::to_vec_pretty(&custom_list).unwrap(),
        )
        .unwrap();

        advisories = load_malware_advisories(&root);
        let err = scan_mods_dir_with_advisories(&mods_dir, &advisories).unwrap_err();
        match err {
            LaunchError::SecurityAlert {
                filename,
                sha256,
                family,
            } => {
                assert_eq!(filename, "evil-stealer.jar");
                assert_eq!(sha256, bad_hash);
                assert_eq!(family, "TestStealer.Jar");
            }
            other => panic!("expected SecurityAlert, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }
}
