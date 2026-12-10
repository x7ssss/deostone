use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::bisect::{FabricModGraph, strip_disabled_suffix};
use crate::error::{LaunchError, Result};
use crate::instances::normalize_mod_lock_key;
use crate::mod_manager::InstalledMod;

pub const MODS_LOCK_REL_PATH: &str = ".deostone/mods_lock.toml";

/// Per-mod lock/pin metadata entry persisted in `<instance>/.deostone/mods_lock.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModLockEntry {
    pub jar_name: String,
    pub mod_id: String,
    pub sha512: String,
    pub source_project_id: String,
    pub pinned: bool,
}

/// Container for `<instance>/.deostone/mods_lock.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModsLockFile {
    /// Keyed by normalized canonical jar filename (lowercase, without `.disabled`).
    pub entries: BTreeMap<String, ModLockEntry>,
}

impl ModsLockFile {
    pub fn is_pinned(&self, jar_name: &str) -> bool {
        let key = normalize_mod_lock_key(jar_name);
        self.entries.get(&key).is_some_and(|e| e.pinned)
    }

    pub fn upsert(&mut self, entry: ModLockEntry) {
        let key = normalize_mod_lock_key(&entry.jar_name);
        if !key.is_empty() {
            self.entries.insert(key, entry);
        }
    }

    pub fn pinned_keys(&self) -> Vec<String> {
        self.entries
            .values()
            .filter(|e| e.pinned)
            .map(|e| normalize_mod_lock_key(&e.jar_name))
            .collect()
    }
}

pub fn mods_lock_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(MODS_LOCK_REL_PATH)
}

pub fn load_mods_lock(instance_dir: &Path) -> ModsLockFile {
    let path = mods_lock_path(instance_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return ModsLockFile::default();
    };
    parse_mods_lock_toml(&raw)
}

pub fn save_mods_lock(instance_dir: &Path, lock: &ModsLockFile) -> Result<()> {
    let path = mods_lock_path(instance_dir);
    let content = serialize_mods_lock_toml(lock);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| LaunchError::io(format!("failed to create {}", parent.display()), e))?;
    }
    let tmp = path.with_extension("toml.part");
    fs::write(&tmp, content.as_bytes())
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to finalize {}", path.display()), e))?;
    Ok(())
}

/// Toggles the `pinned` flag for `installed` in `<instance>/.deostone/mods_lock.toml`,
/// populating `jar_name`, `mod_id`, `sha512`, and `source_project_id`.
/// Returns the new `pinned` state (`true` = pinned, `false` = unpinned).
pub fn toggle_mod_pin(
    instance_dir: &Path,
    installed: &InstalledMod,
    mod_id: Option<&str>,
) -> Result<bool> {
    let mut lock = load_mods_lock(instance_dir);
    let canonical = strip_disabled_suffix(&installed.filename).to_string();
    let key = normalize_mod_lock_key(&canonical);
    let next_pinned = !lock.entries.get(&key).is_some_and(|e| e.pinned);

    let existing = lock.entries.get(&key).cloned().unwrap_or_default();
    let entry = ModLockEntry {
        jar_name: canonical,
        mod_id: mod_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or(existing.mod_id),
        sha512: installed
            .sha512
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or(existing.sha512),
        source_project_id: installed
            .project_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or(existing.source_project_id),
        pinned: next_pinned,
    };
    lock.upsert(entry);
    save_mods_lock(instance_dir, &lock)?;
    Ok(next_pinned)
}

/// Returns the combined set of pinned/locked mod keys from `<instance>/.deostone/mods_lock.toml`
/// and legacy `instance.json`'s `locked_mods`, deduplicated and normalized.
pub fn effective_pinned_mod_keys(instance_dir: &Path, legacy_locked: &[String]) -> Vec<String> {
    let lock = load_mods_lock(instance_dir);
    let mut keys = BTreeSet::new();
    for k in legacy_locked {
        let norm = normalize_mod_lock_key(k);
        if !norm.is_empty() {
            keys.insert(norm);
        }
    }
    for k in lock.pinned_keys() {
        if !k.is_empty() {
            keys.insert(k);
        }
    }
    keys.into_iter().collect()
}

/// Classifies library-only mods in `<instance>/mods/` using the `fabric.mod.json`
/// dependency graph (`custom.modmenu.badges` containing `"library"` OR only referenced as
/// a dependency of another installed mod).
pub fn classify_instance_library_mods(instance_dir: &Path) -> BTreeSet<String> {
    let graph = FabricModGraph::from_mods_dir(&instance_dir.join("mods"));
    graph.classify_library_mods()
}

fn escape_toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_toml_string(raw: &str) -> String {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn serialize_mods_lock_toml(lock: &ModsLockFile) -> String {
    let mut out = String::from("# Deostone per-mod update lockfile\n");
    for entry in lock.entries.values() {
        out.push_str("\n[[mods]]\n");
        out.push_str(&format!(
            "jar_name = \"{}\"\n",
            escape_toml_string(&entry.jar_name)
        ));
        out.push_str(&format!(
            "mod_id = \"{}\"\n",
            escape_toml_string(&entry.mod_id)
        ));
        out.push_str(&format!(
            "sha512 = \"{}\"\n",
            escape_toml_string(&entry.sha512)
        ));
        out.push_str(&format!(
            "source_project_id = \"{}\"\n",
            escape_toml_string(&entry.source_project_id)
        ));
        out.push_str(&format!("pinned = {}\n", entry.pinned));
    }
    out
}

pub fn parse_mods_lock_toml(raw: &str) -> ModsLockFile {
    let mut lock = ModsLockFile::default();
    let mut current: Option<ModLockEntry> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "[[mods]]" {
            if let Some(entry) = current.take() {
                lock.upsert(entry);
            }
            current = Some(ModLockEntry::default());
            continue;
        }
        let Some(ref mut entry) = current else {
            continue;
        };
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "jar_name" => entry.jar_name = unescape_toml_string(val),
            "mod_id" => entry.mod_id = unescape_toml_string(val),
            "sha512" => entry.sha512 = unescape_toml_string(val),
            "source_project_id" => entry.source_project_id = unescape_toml_string(val),
            "pinned" => entry.pinned = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if let Some(entry) = current.take() {
        lock.upsert(entry);
    }
    lock
}
