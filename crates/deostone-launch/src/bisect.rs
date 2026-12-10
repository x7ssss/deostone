use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{LaunchError, Result};
use crate::world_backups::backup_instance_worlds;

pub const BISECT_STATE_REL_PATH: &str = ".deostone/bisect.json";

/// Built-in runtime/loader mod IDs that are not standalone mod JARs in `mods/`.
const BUILTIN_MOD_IDS: &[&str] = &[
    "minecraft",
    "java",
    "fabricloader",
    "fabric-loader",
    "quilt_loader",
    "ornithe",
    "mixinextras",
    "org_ow2_asm_asm",
];

/// Well-known user-facing mods that other mods frequently depend on (e.g. Iris -> Sodium),
/// so they should not be auto-hidden as "library-only" unless they declare the `library` badge.
const USER_FACING_ROOT_MOD_IDS: &[&str] = &[
    "sodium",
    "iris",
    "lithium",
    "argentum",
    "deostone-client",
    "deostone_client",
    "modmenu",
    "optifine",
    "immediatelyfast",
    "entityculling",
    "ferritecore",
    "c2me",
];

/// Parsed metadata from a mod JAR's `fabric.mod.json` (also supports `.jar.disabled`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FabricModInfo {
    /// Canonical enabled filename (without `.disabled` suffix).
    pub canonical_filename: String,
    /// Mod ID from `fabric.mod.json` (lowercased).
    pub mod_id: Option<String>,
    /// Additional IDs provided by this mod (`provides` array + embedded `jars` IDs).
    pub provides: Vec<String>,
    /// Required dependency mod IDs from `depends` (lowercased, excluding built-ins).
    pub depends: Vec<String>,
    /// Whether `custom.modmenu.badges` contains `"library"`.
    pub has_library_badge: bool,
    /// Whether the mod declares any entrypoints.
    pub has_entrypoints: bool,
}

/// Cached dependency graph built from `fabric.mod.json` across `<instance>/mods/`.
#[derive(Debug, Clone, Default)]
pub struct FabricModGraph {
    /// Map from canonical `.jar` filename -> parsed metadata.
    pub mods: BTreeMap<String, FabricModInfo>,
    /// Map from lowercased mod ID (or `provides` alias) -> canonical `.jar` filenames providing it.
    pub providers: HashMap<String, Vec<String>>,
}

impl FabricModGraph {
    /// Scans `<mods_dir>` for all `*.jar` and `*.jar.disabled` files and parses their
    /// `fabric.mod.json` metadata.
    pub fn from_mods_dir(mods_dir: &Path) -> Self {
        let mut graph = Self::default();
        let Ok(entries) = fs::read_dir(mods_dir) else {
            return graph;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(canonical) = canonical_jar_filename(name) else {
                continue;
            };
            let info = parse_fabric_mod_jar(&path, &canonical);
            graph.insert(info);
        }
        graph
    }

    pub fn insert(&mut self, info: FabricModInfo) {
        let canonical = info.canonical_filename.clone();
        if let Some(ref id) = info.mod_id {
            self.providers
                .entry(id.clone())
                .or_default()
                .push(canonical.clone());
        }
        for alias in &info.provides {
            self.providers
                .entry(alias.clone())
                .or_default()
                .push(canonical.clone());
        }
        self.mods.insert(canonical, info);
    }

    /// Computes the transitive dependency closure of `seed_filenames` (canonical `.jar` names),
    /// restricted to mods present in `allowed_pool` (if `Some`).
    pub fn transitive_closure(
        &self,
        seed_filenames: &[String],
        allowed_pool: Option<&BTreeSet<String>>,
    ) -> BTreeSet<String> {
        let mut closure = BTreeSet::new();
        let mut queue = VecDeque::new();

        for name in seed_filenames {
            let canonical = strip_disabled_suffix(name).to_string();
            if allowed_pool.is_none_or(|p| p.contains(&canonical)) && closure.insert(canonical.clone()) {
                queue.push_back(canonical);
            }
        }

        while let Some(current) = queue.pop_front() {
            let Some(info) = self.mods.get(&current) else {
                continue;
            };
            for dep_id in &info.depends {
                let Some(provider_files) = self.providers.get(dep_id) else {
                    continue;
                };
                for provider in provider_files {
                    if allowed_pool.is_none_or(|p| p.contains(provider))
                        && closure.insert(provider.clone())
                    {
                        queue.push_back(provider.clone());
                    }
                }
            }
        }

        closure
    }

    /// Classifies which canonical mod filenames are library-only mods:
    /// - Declares `"custom": { "modmenu": { "badges": ["library"] } }`, OR
    /// - Its `mod_id` / `provides` is referenced in `depends` by at least one *other*
    ///   installed mod (and is not in [`USER_FACING_ROOT_MOD_IDS`]).
    pub fn classify_library_mods(&self) -> BTreeSet<String> {
        let mut depended_by_other: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (file, info) in &self.mods {
            for dep_id in &info.depends {
                if let Some(providers) = self.providers.get(dep_id) {
                    for prov in providers {
                        if prov != file {
                            depended_by_other
                                .entry(prov.clone())
                                .or_default()
                                .insert(file.clone());
                        }
                    }
                }
            }
        }

        let mut libraries = BTreeSet::new();
        for (file, info) in &self.mods {
            if info.has_library_badge {
                libraries.insert(file.clone());
                continue;
            }
            let is_depended_on = depended_by_other
                .get(file)
                .is_some_and(|dependents| !dependents.is_empty());
            if is_depended_on {
                let is_user_facing_root = info
                    .mod_id
                    .as_deref()
                    .is_some_and(|id| USER_FACING_ROOT_MOD_IDS.contains(&id));
                if !is_user_facing_root {
                    libraries.insert(file.clone());
                }
            }
        }
        libraries
    }

    /// Returns the parsed `mod_id` for a given filename (accepts `.jar` or `.jar.disabled`).
    pub fn mod_id_for_filename(&self, filename: &str) -> Option<&str> {
        let canonical = strip_disabled_suffix(filename);
        self.mods
            .get(canonical)
            .and_then(|info| info.mod_id.as_deref())
    }
}

pub fn strip_disabled_suffix(filename: &str) -> &str {
    filename.strip_suffix(".disabled").unwrap_or(filename)
}

/// Returns the canonical `.jar` filename if `filename` ends with `.jar` or `.jar.disabled`.
pub fn canonical_jar_filename(filename: &str) -> Option<String> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".jar.disabled") {
        Some(filename[..filename.len() - ".disabled".len()].to_string())
    } else if lower.ends_with(".jar") {
        Some(filename.to_string())
    } else {
        None
    }
}

/// Parses `fabric.mod.json` from a `.jar` or `.jar.disabled` file.
/// Falls back to minimal [`FabricModInfo`] if the JAR is not a Fabric/Ornithe mod.
pub fn parse_fabric_mod_jar(path: &Path, canonical_filename: &str) -> FabricModInfo {
    let info = FabricModInfo {
        canonical_filename: canonical_filename.to_string(),
        ..Default::default()
    };

    let Ok(file) = File::open(path) else {
        return info;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return info;
    };
    let Ok(mut fmj) = archive.by_name("fabric.mod.json") else {
        return info;
    };
    let mut raw = String::new();
    if fmj.read_to_string(&mut raw).is_err() {
        return info;
    }
    parse_fabric_mod_json_str(&raw, canonical_filename)
}

/// Parses a `fabric.mod.json` JSON string into [`FabricModInfo`].
pub fn parse_fabric_mod_json_str(raw: &str, canonical_filename: &str) -> FabricModInfo {
    let mut info = FabricModInfo {
        canonical_filename: canonical_filename.to_string(),
        ..Default::default()
    };

    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return info;
    };

    if let Some(id) = val.get("id").and_then(|v| v.as_str()).map(str::trim) {
        if !id.is_empty() {
            info.mod_id = Some(id.to_ascii_lowercase());
        }
    }

    if let Some(provides) = val.get("provides").and_then(|v| v.as_array()) {
        for item in provides {
            if let Some(alias) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                info.provides.push(alias.to_ascii_lowercase());
            }
        }
    }

    if let Some(depends) = val.get("depends").and_then(|v| v.as_object()) {
        for key in depends.keys() {
            let lower = key.trim().to_ascii_lowercase();
            if lower.is_empty() || BUILTIN_MOD_IDS.contains(&lower.as_str()) {
                continue;
            }
            if info.mod_id.as_deref() == Some(lower.as_str()) {
                continue;
            }
            info.depends.push(lower);
        }
        info.depends.sort();
        info.depends.dedup();
    }

    if let Some(badges) = val
        .get("custom")
        .and_then(|c| c.get("modmenu"))
        .and_then(|m| m.get("badges"))
        .and_then(|b| b.as_array())
    {
        info.has_library_badge = badges.iter().any(|b| {
            b.as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("library"))
        });
    }

    if let Some(ep) = val.get("entrypoints").and_then(|v| v.as_object()) {
        info.has_entrypoints = !ep.is_empty();
    }

    info
}

/// Phase of an active mod bisect session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BisectPhase {
    /// Binary search is in progress (`suspects.len() > 1`).
    Testing,
    /// A single culprit mod has been isolated.
    Isolated { culprit: String },
    /// No culprit could be isolated among the candidate suspects.
    NoCulpritFound,
}

/// User feedback after testing a bisect round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BisectOutcome {
    /// The bug/crash reproduced in this round -> culprit is in `active_half`.
    BugReproduced,
    /// The game worked cleanly -> culprit is in `suspects \ active_half`.
    WorkedCleanly,
    /// Keep the exact same candidate set and relaunch.
    RelaunchSameSet,
}

/// Persisted state of a non-destructive binary-search mod bisect session
/// stored in `<instance>/.deostone/bisect.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectState {
    pub instance_id: String,
    pub round: u32,
    #[serde(default = "default_pass")]
    pub pass: u32,
    /// Snapshot of every mod's initial enabled (`true`) / disabled (`false`) state.
    /// Keys are canonical `.jar` filenames.
    pub initial_states: BTreeMap<String, bool>,
    /// Canonical `.jar` filenames that are always kept enabled during every round.
    pub locked_mods: Vec<String>,
    /// Remaining suspect canonical `.jar` filenames.
    pub suspects: Vec<String>,
    /// The active candidate half `S` currently being tested.
    pub active_half: Vec<String>,
    /// The full set of mods enabled on disk for this round:
    /// `locked_mods ∪ active_half ∪ transitive_deps(locked_mods ∪ active_half)`.
    pub closure_enabled: Vec<String>,
    pub phase: BisectPhase,
    /// Culprits isolated in previous passes (used for two-mod conflict searches).
    #[serde(default)]
    pub found_culprits: Vec<String>,
    #[serde(default)]
    pub pre_bisect_backup_created: bool,
}

fn default_pass() -> u32 {
    1
}

impl BisectState {
    pub fn suspects_remaining(&self) -> usize {
        self.suspects.len()
    }

    pub fn isolated_culprit(&self) -> Option<&str> {
        match &self.phase {
            BisectPhase::Isolated { culprit } => Some(culprit.as_str()),
            _ => None,
        }
    }
}

pub fn bisect_state_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(BISECT_STATE_REL_PATH)
}

pub fn load_bisect_state(instance_dir: &Path) -> Option<BisectState> {
    let path = bisect_state_path(instance_dir);
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_bisect_state(instance_dir: &Path, state: &BisectState) -> Result<()> {
    let path = bisect_state_path(instance_dir);
    let json = serde_json::to_vec_pretty(state)
        .map_err(|e| LaunchError::json("failed to serialize bisect state", e))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| LaunchError::io(format!("failed to create {}", parent.display()), e))?;
    }
    let tmp = path.with_extension("json.part");
    fs::write(&tmp, &json)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)
        .map_err(|e| LaunchError::io(format!("failed to finalize {}", path.display()), e))?;
    Ok(())
}

pub fn has_active_bisect(instance_dir: &Path) -> bool {
    bisect_state_path(instance_dir).is_file()
}

/// Scans `<instance>/mods/` and snapshots every mod's canonical `.jar` name -> enabled bool.
fn snapshot_mod_states(mods_dir: &Path) -> Result<BTreeMap<String, bool>> {
    let mut states = BTreeMap::new();
    if !mods_dir.exists() {
        return Ok(states);
    }
    let entries = fs::read_dir(mods_dir)
        .map_err(|e| LaunchError::io(format!("failed to read {}", mods_dir.display()), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".jar.disabled") {
            let canonical = name[..name.len() - ".disabled".len()].to_string();
            states.entry(canonical).or_insert(false);
        } else if lower.ends_with(".jar") {
            states.insert(name.to_string(), true);
        }
    }
    Ok(states)
}

/// Applies the desired enabled set to `<instance>/mods/` strictly via `.jar` <-> `.jar.disabled` renames.
fn apply_mod_states_on_disk(
    mods_dir: &Path,
    initial_states: &BTreeMap<String, bool>,
    desired_enabled: &BTreeSet<String>,
) -> Result<()> {
    for canonical in initial_states.keys() {
        let should_enable = desired_enabled.contains(canonical);
        let enabled_path = mods_dir.join(canonical);
        let disabled_path = mods_dir.join(format!("{canonical}.disabled"));
        if should_enable {
            if !enabled_path.exists() && disabled_path.exists() {
                fs::rename(&disabled_path, &enabled_path).map_err(|e| {
                    LaunchError::io(
                        format!(
                            "failed to enable mod {} during bisect",
                            disabled_path.display()
                        ),
                        e,
                    )
                })?;
            }
        } else if enabled_path.exists() {
            fs::rename(&enabled_path, &disabled_path).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to disable mod {} during bisect",
                        enabled_path.display()
                    ),
                    e,
                )
            })?;
        }
    }
    Ok(())
}

fn prepare_round_closure(
    graph: &FabricModGraph,
    initial_states: &BTreeMap<String, bool>,
    locked_mods: &[String],
    active_half: &[String],
) -> Vec<String> {
    let initially_enabled_pool: BTreeSet<String> = initial_states
        .iter()
        .filter_map(|(k, &en)| if en { Some(k.clone()) } else { None })
        .collect();
    let mut seeds = Vec::with_capacity(locked_mods.len() + active_half.len());
    seeds.extend(locked_mods.iter().cloned());
    seeds.extend(active_half.iter().cloned());
    graph
        .transitive_closure(&seeds, Some(&initially_enabled_pool))
        .into_iter()
        .collect()
}

/// Starts a new dependency-aware mod bisect session for `instance_dir`.
///
/// - Optionally creates a pre-bisect world backup snapshot (`create_world_snapshot = true`).
/// - Snapshots every mod's initial `.jar` / `.jar.disabled` state.
/// - Marks `locked_mods` (canonical `.jar` names) as always enabled.
/// - Splits remaining enabled suspects in half, computes transitive `depends` closure,
///   applies `.jar` <-> `.jar.disabled` renames, and persists `.deostone/bisect.json`.
pub fn start_bisect(
    instance_dir: &Path,
    instance_id: &str,
    locked_mods: &[String],
    create_world_snapshot: bool,
) -> Result<BisectState> {
    if has_active_bisect(instance_dir) {
        return Err(LaunchError::Other(
            "A bisect session is already active for this instance.".to_string(),
        ));
    }

    let mut pre_bisect_backup_created = false;
    if create_world_snapshot {
        if let Ok(summary) = backup_instance_worlds(
            instance_dir,
            crate::instances::DEFAULT_MAX_BACKUPS_PER_WORLD,
            crate::instances::DEFAULT_MAX_BACKUP_BYTES,
        ) {
            pre_bisect_backup_created = !summary.backed_up_worlds.is_empty();
        }
    }

    let mods_dir = instance_dir.join("mods");
    let initial_states = snapshot_mod_states(&mods_dir)?;
    let graph = FabricModGraph::from_mods_dir(&mods_dir);

    let locked_set: BTreeSet<String> = locked_mods
        .iter()
        .map(|s| strip_disabled_suffix(s).to_string())
        .filter(|s| initial_states.get(s).copied().unwrap_or(false))
        .collect();
    let normalized_locked: Vec<String> = locked_set.iter().cloned().collect();

    let suspects: Vec<String> = initial_states
        .iter()
        .filter_map(|(name, &enabled)| {
            if enabled && !locked_set.contains(name) {
                Some(name.clone())
            } else {
                None
            }
        })
        .collect();

    let (phase, active_half, closure_enabled) = if suspects.is_empty() {
        let closure = prepare_round_closure(&graph, &initial_states, &normalized_locked, &[]);
        (BisectPhase::NoCulpritFound, Vec::new(), closure)
    } else if suspects.len() == 1 {
        let culprit = suspects[0].clone();
        let closure = prepare_round_closure(
            &graph,
            &initial_states,
            &normalized_locked,
            std::slice::from_ref(&culprit),
        );
        (BisectPhase::Isolated { culprit }, suspects.clone(), closure)
    } else {
        let mid = suspects.len() / 2;
        let half = suspects[..mid].to_vec();
        let closure = prepare_round_closure(&graph, &initial_states, &normalized_locked, &half);
        (BisectPhase::Testing, half, closure)
    };

    let desired_set: BTreeSet<String> = closure_enabled.iter().cloned().collect();
    apply_mod_states_on_disk(&mods_dir, &initial_states, &desired_set)?;

    let state = BisectState {
        instance_id: instance_id.to_string(),
        round: 1,
        pass: 1,
        initial_states,
        locked_mods: normalized_locked,
        suspects,
        active_half,
        closure_enabled,
        phase,
        found_culprits: Vec::new(),
        pre_bisect_backup_created,
    };
    save_bisect_state(instance_dir, &state)?;
    Ok(state)
}

/// Advances the active bisect session based on the user's test result (`BugReproduced`,
/// `WorkedCleanly`, or `RelaunchSameSet`).
pub fn record_bisect_result(
    instance_dir: &Path,
    outcome: BisectOutcome,
) -> Result<BisectState> {
    let mut state = load_bisect_state(instance_dir).ok_or_else(|| {
        LaunchError::Other("No active bisect session found for this instance.".to_string())
    })?;
    let mods_dir = instance_dir.join("mods");
    let graph = FabricModGraph::from_mods_dir(&mods_dir);

    if outcome == BisectOutcome::RelaunchSameSet {
        let desired_set: BTreeSet<String> = state.closure_enabled.iter().cloned().collect();
        apply_mod_states_on_disk(&mods_dir, &state.initial_states, &desired_set)?;
        return Ok(state);
    }

    if state.phase != BisectPhase::Testing {
        return Ok(state);
    }

    let next_suspects: Vec<String> = match outcome {
        BisectOutcome::BugReproduced => state.active_half.clone(),
        BisectOutcome::WorkedCleanly => {
            let active_set: BTreeSet<&str> =
                state.active_half.iter().map(String::as_str).collect();
            state
                .suspects
                .iter()
                .filter(|s| !active_set.contains(s.as_str()))
                .cloned()
                .collect()
        }
        BisectOutcome::RelaunchSameSet => unreachable!(),
    };

    state.suspects = next_suspects;

    if state.suspects.is_empty() {
        state.active_half.clear();
        state.closure_enabled =
            prepare_round_closure(&graph, &state.initial_states, &state.locked_mods, &[]);
        state.phase = BisectPhase::NoCulpritFound;
    } else if state.suspects.len() == 1 {
        let culprit = state.suspects[0].clone();
        state.active_half = vec![culprit.clone()];
        state.closure_enabled = prepare_round_closure(
            &graph,
            &state.initial_states,
            &state.locked_mods,
            &state.active_half,
        );
        state.phase = BisectPhase::Isolated { culprit };
    } else {
        state.round += 1;
        let mid = state.suspects.len() / 2;
        state.active_half = state.suspects[..mid].to_vec();
        state.closure_enabled = prepare_round_closure(
            &graph,
            &state.initial_states,
            &state.locked_mods,
            &state.active_half,
        );
        state.phase = BisectPhase::Testing;
    }

    let desired_set: BTreeSet<String> = state.closure_enabled.iter().cloned().collect();
    apply_mod_states_on_disk(&mods_dir, &state.initial_states, &desired_set)?;
    save_bisect_state(instance_dir, &state)?;
    Ok(state)
}

/// Cancels the active bisect session, restores every mod to its initial enabled/disabled state,
/// and deletes `.deostone/bisect.json`.
pub fn cancel_and_restore_bisect(instance_dir: &Path) -> Result<()> {
    let state = load_bisect_state(instance_dir).ok_or_else(|| {
        LaunchError::Other("No active bisect session found for this instance.".to_string())
    })?;
    let mods_dir = instance_dir.join("mods");
    let initial_enabled: BTreeSet<String> = state
        .initial_states
        .iter()
        .filter_map(|(k, &en)| if en { Some(k.clone()) } else { None })
        .collect();
    apply_mod_states_on_disk(&mods_dir, &state.initial_states, &initial_enabled)?;
    let path = bisect_state_path(instance_dir);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

/// Finishes the bisect session by restoring all initially-enabled mods EXCEPT the isolated
/// culprit(s), which remain `.jar.disabled`, and deletes `.deostone/bisect.json`.
pub fn finish_bisect_keep_culprit_disabled(instance_dir: &Path) -> Result<Vec<String>> {
    let state = load_bisect_state(instance_dir).ok_or_else(|| {
        LaunchError::Other("No active bisect session found for this instance.".to_string())
    })?;
    let mut culprits: BTreeSet<String> = state.found_culprits.iter().cloned().collect();
    if let Some(c) = state.isolated_culprit() {
        culprits.insert(c.to_string());
    }

    let mods_dir = instance_dir.join("mods");
    let desired_enabled: BTreeSet<String> = state
        .initial_states
        .iter()
        .filter_map(|(k, &en)| {
            if en && !culprits.contains(k) {
                Some(k.clone())
            } else {
                None
            }
        })
        .collect();
    apply_mod_states_on_disk(&mods_dir, &state.initial_states, &desired_enabled)?;
    let path = bisect_state_path(instance_dir);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    Ok(culprits.into_iter().collect())
}

/// Starts a second-pass bisect search to find a two-mod conflict: locks the isolated culprit #1
/// so it stays enabled in every round and binary-searches the remaining initially-enabled mods.
pub fn start_second_pass_bisect(instance_dir: &Path) -> Result<BisectState> {
    let mut state = load_bisect_state(instance_dir).ok_or_else(|| {
        LaunchError::Other("No active bisect session found for this instance.".to_string())
    })?;
    let culprit = state
        .isolated_culprit()
        .map(str::to_string)
        .ok_or_else(|| {
            LaunchError::Other(
                "Second-pass bisect requires an isolated culprit first.".to_string(),
            )
        })?;

    if !state.found_culprits.contains(&culprit) {
        state.found_culprits.push(culprit.clone());
    }
    if !state.locked_mods.contains(&culprit) {
        state.locked_mods.push(culprit);
        state.locked_mods.sort();
        state.locked_mods.dedup();
    }

    let locked_set: BTreeSet<&str> = state.locked_mods.iter().map(String::as_str).collect();
    let suspects: Vec<String> = state
        .initial_states
        .iter()
        .filter_map(|(name, &enabled)| {
            if enabled && !locked_set.contains(name.as_str()) {
                Some(name.clone())
            } else {
                None
            }
        })
        .collect();

    let mods_dir = instance_dir.join("mods");
    let graph = FabricModGraph::from_mods_dir(&mods_dir);

    state.pass += 1;
    state.round = 1;
    state.suspects = suspects;

    if state.suspects.is_empty() {
        state.active_half.clear();
        state.closure_enabled =
            prepare_round_closure(&graph, &state.initial_states, &state.locked_mods, &[]);
        state.phase = BisectPhase::NoCulpritFound;
    } else if state.suspects.len() == 1 {
        let second = state.suspects[0].clone();
        state.active_half = vec![second.clone()];
        state.closure_enabled = prepare_round_closure(
            &graph,
            &state.initial_states,
            &state.locked_mods,
            &state.active_half,
        );
        state.phase = BisectPhase::Isolated { culprit: second };
    } else {
        let mid = state.suspects.len() / 2;
        state.active_half = state.suspects[..mid].to_vec();
        state.closure_enabled = prepare_round_closure(
            &graph,
            &state.initial_states,
            &state.locked_mods,
            &state.active_half,
        );
        state.phase = BisectPhase::Testing;
    }

    let desired_set: BTreeSet<String> = state.closure_enabled.iter().cloned().collect();
    apply_mod_states_on_disk(&mods_dir, &state.initial_states, &desired_set)?;
    save_bisect_state(instance_dir, &state)?;
    Ok(state)
}
