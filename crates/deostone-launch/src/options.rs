use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use deostone_probe::{
    GraphicsBackend, HardwareProfile, HardwareTier, MinecraftOptions, VramGuardClamp, VramTier,
    classify_hardware_tier, detect_vram_tier, is_intel_gen6_to_11_igpu, parse_mc_26_minor,
    select_graphics_backend_with_probe,
};

use crate::error::{LaunchError, Result};
use crate::instances::{
    GraphicsApiOverride, InstanceMetadata, instance_meta_path, save_instance_metadata,
};
use crate::mod_manager::is_iris_1_12_or_newer;

/// Merges `managed` `key:value` pairs into existing `options.txt`-style file content
/// without deleting or overwriting unrelated user keys, preserving line order.
pub fn merge_colon_kv_content(existing: &str, managed: &BTreeMap<String, String>) -> String {
    let mut seen_keys = BTreeSet::new();
    let mut output_lines = Vec::new();

    for raw_line in existing.lines() {
        if let Some((key, _value)) = raw_line.split_once(':') {
            let trimmed_key = key.trim();
            if let Some(new_val) = managed.get(trimmed_key) {
                if seen_keys.insert(trimmed_key.to_string()) {
                    output_lines.push(format!("{trimmed_key}:{new_val}"));
                }
                continue;
            }
        }
        output_lines.push(raw_line.to_string());
    }

    for (key, val) in managed {
        if !seen_keys.contains(key) {
            output_lines.push(format!("{key}:{val}"));
        }
    }

    if output_lines.is_empty() {
        String::new()
    } else {
        let mut joined = output_lines.join("\n");
        joined.push('\n');
        joined
    }
}

/// Reads an existing options file if present, merges managed entries, and writes it back.
pub fn merge_options_file(path: &Path, managed: &BTreeMap<String, String>) -> Result<()> {
    let existing = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            return Err(LaunchError::io(
                format!("failed to read {}", path.display()),
                err,
            ));
        }
    };

    let merged = merge_colon_kv_content(&existing, managed);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create directory {}", parent.display()), e)
        })?;
    }
    fs::write(path, merged)
        .map_err(|e| LaunchError::io(format!("failed to write {}", path.display()), e))?;
    Ok(())
}

/// Non-destructively merges `options.txt` and `optionsof.txt` into `instance_dir`.
pub fn merge_minecraft_options(instance_dir: &Path, options: &MinecraftOptions) -> Result<()> {
    merge_options_file(&instance_dir.join("options.txt"), &options.options_txt)?;
    merge_options_file(&instance_dir.join("optionsof.txt"), &options.optionsof_txt)?;
    Ok(())
}

/// Applies version- and hardware-aware options merging:
/// - Writes `preferredGraphicsBackend` (`vulkan` or `opengl`) for 26.2-26.4+.
/// - On Intel Gen6-11 iGPUs running OpenGL, pre-writes `config/immediatelyfast.json` with
///   `"fast_buffer_upload": false` to prevent skybox flickering.
pub fn merge_instance_options(
    instance_dir: &Path,
    options: &MinecraftOptions,
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
) -> Result<Option<GraphicsBackend>> {
    merge_instance_options_with_override(
        instance_dir,
        options,
        hw,
        mc_version,
        shaders_pinned_opengl,
        GraphicsApiOverride::Auto,
    )
}

/// Applies version-, hardware-, and per-instance override-aware options merging:
/// - Writes `preferredGraphicsBackend` (`vulkan` or `opengl`) for 26.2-26.4+.
/// - On Intel Gen6-11 iGPUs running OpenGL, pre-writes `config/immediatelyfast.json` with
///   `"fast_buffer_upload": false` to prevent skybox flickering.
pub fn merge_instance_options_with_override(
    instance_dir: &Path,
    options: &MinecraftOptions,
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
    api_override: GraphicsApiOverride,
) -> Result<Option<GraphicsBackend>> {
    merge_instance_options_with_override_and_probe(
        instance_dir,
        options,
        hw,
        mc_version,
        shaders_pinned_opengl,
        api_override,
        None,
    )
}

/// Same as [`merge_instance_options_with_override`], but also gates `"vulkan"` on
/// `vulkan_1_2_supported` from the crash-isolated `--gl-probe` when known.
pub fn merge_instance_options_with_override_and_probe(
    instance_dir: &Path,
    options: &MinecraftOptions,
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
    api_override: GraphicsApiOverride,
    vulkan_1_2_supported: Option<bool>,
) -> Result<Option<GraphicsBackend>> {
    merge_instance_options_full(
        instance_dir,
        options,
        hw,
        mc_version,
        shaders_pinned_opengl,
        api_override,
        vulkan_1_2_supported,
        true,
    )
}

/// Full options merger with per-instance Graphics API override, `--gl-probe` Vulkan gating,
/// `graphicsApiPreference` (`default`/`prefer_vulkan`/`prefer_opengl`) sync for `>=26.2`,
/// and the opt-out 6 GB VRAM guard clamp for `>=26.3` Vulkan + shaders.
#[allow(clippy::too_many_arguments)]
pub fn merge_instance_options_full(
    instance_dir: &Path,
    options: &MinecraftOptions,
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
    api_override: GraphicsApiOverride,
    vulkan_1_2_supported: Option<bool>,
    vram_guard_enabled: bool,
) -> Result<Option<GraphicsBackend>> {
    let mut options_txt = options.options_txt.clone();
    let is_26_2_plus = parse_mc_26_minor(mc_version).is_some_and(|m| m >= 2);
    let backend = if is_26_2_plus {
        match api_override {
            GraphicsApiOverride::Vulkan => Some(GraphicsBackend::Vulkan),
            GraphicsApiOverride::OpenGL => Some(GraphicsBackend::Opengl),
            GraphicsApiOverride::Auto => select_graphics_backend_with_probe(
                hw,
                mc_version,
                shaders_pinned_opengl,
                vulkan_1_2_supported,
            ),
        }
    } else {
        select_graphics_backend_with_probe(
            hw,
            mc_version,
            shaders_pinned_opengl,
            vulkan_1_2_supported,
        )
    };
    if let Some(b) = backend {
        options_txt.insert(
            "preferredGraphicsBackend".to_string(),
            b.as_option_str().to_string(),
        );
    }
    if is_26_2_plus {
        let pref = if api_override == GraphicsApiOverride::OpenGL || shaders_pinned_opengl {
            GraphicsApiOverride::OpenGL.to_options_preference()
        } else {
            api_override.to_options_preference()
        };
        options_txt.insert("graphicsApiPreference".to_string(), pref.to_string());
    }

    if let Some(clamp) =
        resolve_vram_guard_clamp(hw, mc_version, backend, instance_dir, vram_guard_enabled)
    {
        let existing_kv = read_options_kv(instance_dir);
        apply_vram_guard_clamp(&existing_kv, &mut options_txt, clamp);
    }

    merge_options_file(&instance_dir.join("options.txt"), &options_txt)?;
    merge_options_file(&instance_dir.join("optionsof.txt"), &options.optionsof_txt)?;

    let running_opengl = backend != Some(GraphicsBackend::Vulkan);
    if running_opengl && mc_version.trim() != "1.8.9" && is_intel_gen6_to_11_igpu(hw) {
        ensure_immediatelyfast_intel_fix(&instance_dir.join("config").join("immediatelyfast.json"))?;
    }

    Ok(backend)
}

/// Parses `<instance_dir>/options.txt` into a `key -> value` map (empty if missing).
pub fn read_options_kv(instance_dir: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(content) = fs::read_to_string(instance_dir.join("options.txt")) else {
        return map;
    };
    for raw_line in content.lines() {
        if let Some((key, value)) = raw_line.split_once(':') {
            let trimmed_key = key.trim();
            if !trimmed_key.is_empty() {
                map.insert(trimmed_key.to_string(), value.trim().to_string());
            }
        }
    }
    map
}

/// Reads `graphicsApiPreference` from `<instance_dir>/options.txt` and maps it to
/// [`GraphicsApiOverride`].
pub fn read_graphics_api_preference(instance_dir: &Path) -> Option<GraphicsApiOverride> {
    let kv = read_options_kv(instance_dir);
    let raw = kv.get("graphicsApiPreference")?;
    GraphicsApiOverride::from_options_preference(raw)
}

/// Post-exit bi-directional sync: reads `graphicsApiPreference` from `<instance_dir>/options.txt`
/// for Minecraft `>=26.2` and updates `<instance_dir>/instance.json` so in-game changes are not
/// overwritten on the next launch.
pub fn sync_graphics_api_from_options(instance_dir: &Path) -> Result<Option<GraphicsApiOverride>> {
    let meta_path = instance_meta_path(instance_dir);
    let Ok(bytes) = fs::read(&meta_path) else {
        return Ok(None);
    };
    let Ok(mut meta) = serde_json::from_slice::<InstanceMetadata>(&bytes) else {
        return Ok(None);
    };
    if !parse_mc_26_minor(&meta.mc_version).is_some_and(|m| m >= 2) {
        return Ok(None);
    }
    let Some(synced) = read_graphics_api_preference(instance_dir) else {
        return Ok(None);
    };
    let should_force_opengl = synced == GraphicsApiOverride::OpenGL;
    if meta.graphics_api_override != synced || meta.force_opengl != should_force_opengl {
        meta.graphics_api_override = synced;
        meta.force_opengl = should_force_opengl;
        save_instance_metadata(instance_dir, &meta)?;
    }
    Ok(Some(synced))
}

/// Returns `true` if `<instance_dir>/mods/` contains an enabled Iris `1.12+` (or explicit Vulkan)
/// JAR that supports Vulkan shaders natively.
pub fn detect_iris_vulkan_capable(instance_dir: &Path) -> bool {
    let mods_dir = instance_dir.join("mods");
    let Ok(entries) = fs::read_dir(mods_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".disabled") || !lower.ends_with(".jar") {
            continue;
        }
        if is_iris_1_12_or_newer(name) {
            return true;
        }
    }
    false
}

/// Returns `true` if `<instance_dir>/shaderpacks/` contains at least one shader pack (`.zip` or
/// non-hidden directory).
pub fn has_shaderpacks_present(instance_dir: &Path) -> bool {
    let dir = instance_dir.join("shaderpacks");
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() || name.to_ascii_lowercase().ends_with(".zip") {
            return true;
        }
    }
    false
}

/// Returns `true` when Iris `1.12+` is installed in `mods/` or shaderpacks are present.
pub fn detect_vulkan_shaders_active(instance_dir: &Path) -> bool {
    detect_iris_vulkan_capable(instance_dir) || has_shaderpacks_present(instance_dir)
}

/// Resolves the active tiered VRAM guard clamp for the probed hardware and launch context:
/// - `<= 2048 MB` (1-2 GB): always clamps `renderDistance <= 8`, `simulationDistance <= 6`, `mipmapLevels <= 1`.
/// - `<= 4096 MB` (3-4 GB): always clamps `renderDistance <= 10`, `simulationDistance <= 6`, `mipmapLevels <= 2`.
/// - `<= 6144 MB` (6 GB): clamps `renderDistance <= 12`, `simulationDistance <= 8`, `mipmapLevels <= 2`
///   only when MC `>=26.3`, Vulkan backend is active, and Iris/shaders are detected.
/// - `> 6144 MB` (8 GB+): returns `None`.
pub fn resolve_vram_guard_clamp(
    hw: &HardwareProfile,
    mc_version: &str,
    backend: Option<GraphicsBackend>,
    instance_dir: &Path,
    vram_guard_enabled: bool,
) -> Option<VramGuardClamp> {
    if !vram_guard_enabled {
        return None;
    }
    match detect_vram_tier(hw) {
        VramTier::UltraLow2Gb => VramTier::UltraLow2Gb.clamp(),
        VramTier::Low4Gb => VramTier::Low4Gb.clamp(),
        VramTier::Mid6Gb => {
            if parse_mc_26_minor(mc_version).is_some_and(|m| m >= 3)
                && backend == Some(GraphicsBackend::Vulkan)
                && detect_vulkan_shaders_active(instance_dir)
            {
                VramTier::Mid6Gb.clamp()
            } else {
                None
            }
        }
        VramTier::High8GbPlus => None,
    }
}

/// Returns `true` when any tiered VRAM guard clamp should apply for the current launch context.
pub fn should_apply_vram_guard(
    hw: &HardwareProfile,
    mc_version: &str,
    backend: Option<GraphicsBackend>,
    instance_dir: &Path,
    vram_guard_enabled: bool,
) -> bool {
    resolve_vram_guard_clamp(hw, mc_version, backend, instance_dir, vram_guard_enabled).is_some()
}

/// Caps overly aggressive `options.txt` values according to `clamp` without raising lower
/// user-configured values.
pub fn apply_vram_guard_clamp(
    existing: &BTreeMap<String, String>,
    managed: &mut BTreeMap<String, String>,
    clamp: VramGuardClamp,
) {
    clamp_option_upper(existing, managed, "renderDistance", clamp.max_render_distance);
    clamp_option_upper(
        existing,
        managed,
        "simulationDistance",
        clamp.max_simulation_distance,
    );
    clamp_option_upper(existing, managed, "mipmapLevels", clamp.max_mipmap_levels);
}

/// Caps overly aggressive `options.txt` values using the 6 GB tier bounds
/// (`renderDistance <= 12`, `simulationDistance <= 8`, `mipmapLevels <= 2`).
pub fn apply_vram_guard_clamps(
    existing: &BTreeMap<String, String>,
    managed: &mut BTreeMap<String, String>,
) {
    if let Some(clamp) = VramTier::Mid6Gb.clamp() {
        apply_vram_guard_clamp(existing, managed, clamp);
    }
}

fn clamp_option_upper(
    existing: &BTreeMap<String, String>,
    managed: &mut BTreeMap<String, String>,
    key: &str,
    max_val: u32,
) {
    let existing_val = existing.get(key).and_then(|v| v.trim().parse::<u32>().ok());
    let managed_val = managed.get(key).and_then(|v| v.trim().parse::<u32>().ok());

    match (existing_val, managed_val) {
        (Some(ev), _) if ev > max_val => {
            managed.insert(key.to_string(), max_val.to_string());
        }
        (Some(ev), Some(mv)) if mv > ev => {
            managed.insert(key.to_string(), ev.min(max_val).to_string());
        }
        (Some(_), None) => {
            // Existing value is already within safe bounds; leave untouched.
        }
        (Some(_), Some(mv)) if mv > max_val => {
            managed.insert(key.to_string(), max_val.to_string());
        }
        (None, Some(mv)) if mv > max_val => {
            managed.insert(key.to_string(), max_val.to_string());
        }
        (None, None) => {
            // Vanilla defaults (e.g. simulationDistance=12, mipmapLevels=4) exceed safe VRAM bounds.
            managed.insert(key.to_string(), max_val.to_string());
        }
        _ => {}
    }
}

/// Ensures `config/immediatelyfast.json` has `"fast_buffer_upload": false` without discarding
/// other user keys if the file already exists.
pub fn ensure_immediatelyfast_intel_fix(config_path: &Path) -> Result<()> {
    let mut obj = match fs::read(config_path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes)
            .unwrap_or_default(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(err) => {
            return Err(LaunchError::io(
                format!("failed to read {}", config_path.display()),
                err,
            ));
        }
    };

    obj.insert("fast_buffer_upload".to_string(), serde_json::Value::Bool(false));

    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create {}", parent.display()), e)
        })?;
    }
    let json = serde_json::to_vec_pretty(&obj)
        .map_err(|e| LaunchError::json("failed to serialize immediatelyfast.json", e))?;
    fs::write(config_path, json).map_err(|e| {
        LaunchError::io(format!("failed to write {}", config_path.display()), e)
    })?;
    Ok(())
}

/// Computes the C2ME `globalExecutorParallelism` thread budget: `clamp(floor(0.40 * L), 2, 12)`.
pub fn c2me_worker_threads(logical_cores: usize) -> usize {
    let raw = ((logical_cores as f64) * 0.40).floor() as usize;
    raw.clamp(2, 12)
}

/// Computes the Sodium `performance.chunk_builder_threads` budget: `clamp(floor(0.25 * L), 1, 6)`.
pub fn sodium_chunk_builder_threads(logical_cores: usize) -> usize {
    let raw = ((logical_cores as f64) * 0.25).floor() as usize;
    raw.clamp(1, 6)
}

/// Computes Sodium `advanced.cpu_render_ahead_limit`: `3` on Low-End or iGPU, `2` on Mid/High dGPU.
pub fn sodium_cpu_render_ahead_limit(hw: &HardwareProfile) -> u32 {
    let tier = classify_hardware_tier(hw.usable_ram_mb, hw.logical_threads);
    if tier == HardwareTier::LowEnd || hw.uses_igpu_uma() {
        3
    } else {
        2
    }
}

/// Returns `true` if `<instance_dir>/mods/` contains an active (non-disabled) C2ME JAR.
pub fn is_c2me_installed(instance_dir: &Path) -> bool {
    has_active_mod_matching(instance_dir, |lower| lower.contains("c2me"))
}

/// Returns `true` if `<instance_dir>/mods/` contains an active (non-disabled) Sodium JAR.
pub fn is_sodium_installed(instance_dir: &Path) -> bool {
    has_active_mod_matching(instance_dir, |lower| {
        (lower.starts_with("sodium-") || lower.starts_with("sodium_") || lower == "sodium.jar")
            && !lower.starts_with("sodium-extra")
            && !lower.starts_with("sodium-options")
    })
}

fn has_active_mod_matching(instance_dir: &Path, predicate: impl Fn(&str) -> bool) -> bool {
    let mods_dir = instance_dir.join("mods");
    let Ok(entries) = fs::read_dir(mods_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".disabled") || !lower.ends_with(".jar") {
            continue;
        }
        if predicate(&lower) {
            return true;
        }
    }
    false
}

/// Non-destructively merges C2ME thread-budgeting keys into `c2me.toml` content, preserving
/// comments, formatting, and all unrelated keys/sections. Never emits legacy `[asyncIO]` keys.
pub fn merge_c2me_toml_content(existing: &str, workers: usize) -> String {
    let enable_threaded_wg = workers >= 3;

    let mut out_lines: Vec<String> = Vec::new();
    let mut current_section = String::new();

    let mut wrote_global_parallelism = false;
    let mut saw_threaded_wg_section = false;
    let mut wrote_threaded_wg_enabled = false;
    let mut saw_io_system_section = false;
    let mut wrote_io_async = false;
    let mut wrote_io_replace = false;
    let mut wrote_io_gc_free = false;

    let flush_section_missing = |section: &str,
                                 lines: &mut Vec<String>,
                                 wrote_global: &mut bool,
                                 wrote_twg: &mut bool,
                                 wrote_async: &mut bool,
                                 wrote_replace: &mut bool,
                                 wrote_gc: &mut bool| {
        match section {
            "" => {
                if !*wrote_global {
                    lines.push(format!("globalExecutorParallelism = {workers}"));
                    *wrote_global = true;
                }
            }
            "threadedWorldGen" => {
                if enable_threaded_wg && !*wrote_twg {
                    lines.push("enabled = true".to_string());
                    *wrote_twg = true;
                }
            }
            "ioSystem" => {
                if !*wrote_async {
                    lines.push("async = true".to_string());
                    *wrote_async = true;
                }
                if !*wrote_replace {
                    lines.push("replaceImpl = true".to_string());
                    *wrote_replace = true;
                }
                if !*wrote_gc {
                    lines.push("gcFreeChunkSerializer = true".to_string());
                    *wrote_gc = true;
                }
            }
            _ => {}
        }
    };

    for raw_line in existing.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            let header_body = trimmed.split('#').next().unwrap_or("").trim();
            if header_body.starts_with('[') && header_body.ends_with(']') {
                flush_section_missing(
                    &current_section,
                    &mut out_lines,
                    &mut wrote_global_parallelism,
                    &mut wrote_threaded_wg_enabled,
                    &mut wrote_io_async,
                    &mut wrote_io_replace,
                    &mut wrote_io_gc_free,
                );
                let sec_name = header_body[1..header_body.len() - 1].trim();
                current_section = sec_name.to_string();
                if current_section == "threadedWorldGen" {
                    saw_threaded_wg_section = true;
                } else if current_section == "ioSystem" {
                    saw_io_system_section = true;
                }
                out_lines.push(raw_line.to_string());
                continue;
            }
        }

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((key_part, _)) = raw_line.split_once('=') {
                let key = key_part.trim();
                match (current_section.as_str(), key) {
                    ("", "globalExecutorParallelism") => {
                        if !wrote_global_parallelism {
                            out_lines.push(format!("globalExecutorParallelism = {workers}"));
                            wrote_global_parallelism = true;
                        }
                        continue;
                    }
                    ("threadedWorldGen", "enabled") if enable_threaded_wg => {
                        if !wrote_threaded_wg_enabled {
                            out_lines.push("enabled = true".to_string());
                            wrote_threaded_wg_enabled = true;
                        }
                        continue;
                    }
                    ("ioSystem", "async") => {
                        if !wrote_io_async {
                            out_lines.push("async = true".to_string());
                            wrote_io_async = true;
                        }
                        continue;
                    }
                    ("ioSystem", "replaceImpl") => {
                        if !wrote_io_replace {
                            out_lines.push("replaceImpl = true".to_string());
                            wrote_io_replace = true;
                        }
                        continue;
                    }
                    ("ioSystem", "gcFreeChunkSerializer") => {
                        if !wrote_io_gc_free {
                            out_lines.push("gcFreeChunkSerializer = true".to_string());
                            wrote_io_gc_free = true;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
        }

        out_lines.push(raw_line.to_string());
    }

    flush_section_missing(
        &current_section,
        &mut out_lines,
        &mut wrote_global_parallelism,
        &mut wrote_threaded_wg_enabled,
        &mut wrote_io_async,
        &mut wrote_io_replace,
        &mut wrote_io_gc_free,
    );

    if enable_threaded_wg && !saw_threaded_wg_section {
        if !out_lines.is_empty() && !out_lines.last().is_some_and(|l| l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        out_lines.push("[threadedWorldGen]".to_string());
        out_lines.push("enabled = true".to_string());
    }

    if !saw_io_system_section {
        if !out_lines.is_empty() && !out_lines.last().is_some_and(|l| l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        out_lines.push("[ioSystem]".to_string());
        out_lines.push("async = true".to_string());
        out_lines.push("replaceImpl = true".to_string());
        out_lines.push("gcFreeChunkSerializer = true".to_string());
    }

    let mut joined = out_lines.join("\n");
    joined.push('\n');
    joined
}

/// Non-destructively merges Sodium thread-budgeting and culling defaults into
/// `sodium-options.json` content, preserving all unrelated keys.
pub fn merge_sodium_options_json(existing: &str, hw: &HardwareProfile) -> Result<String> {
    let mut root: serde_json::Map<String, serde_json::Value> = if existing.trim().is_empty() {
        serde_json::Map::new()
    } else {
        serde_json::from_str(existing).unwrap_or_default()
    };

    let threads = sodium_chunk_builder_threads(hw.logical_threads);
    let render_ahead = sodium_cpu_render_ahead_limit(hw);

    let perf_val = root
        .entry("performance".to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if !perf_val.is_object() {
        *perf_val = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(perf) = perf_val.as_object_mut() {
        perf.insert(
            "chunk_builder_threads".to_string(),
            serde_json::Value::Number((threads as u64).into()),
        );
        perf.insert(
            "always_defer_chunk_updates".to_string(),
            serde_json::Value::Bool(true),
        );
        perf.insert(
            "use_block_face_culling".to_string(),
            serde_json::Value::Bool(true),
        );
        perf.insert(
            "use_fog_occlusion".to_string(),
            serde_json::Value::Bool(true),
        );
        perf.insert(
            "use_entity_culling".to_string(),
            serde_json::Value::Bool(true),
        );
        perf.insert(
            "animate_only_visible_textures".to_string(),
            serde_json::Value::Bool(true),
        );
    }

    let adv_val = root
        .entry("advanced".to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if !adv_val.is_object() {
        *adv_val = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(adv) = adv_val.as_object_mut() {
        adv.insert(
            "cpu_render_ahead_limit".to_string(),
            serde_json::Value::Number((render_ahead as u64).into()),
        );
    }

    let mut formatted = serde_json::to_string_pretty(&serde_json::Value::Object(root))
        .map_err(|e| LaunchError::json("failed to serialize sodium-options.json", e))?;
    formatted.push('\n');
    Ok(formatted)
}

/// Summary returned by [`tune_instance_mod_configs`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModConfigTuneReport {
    pub c2me_tuned: bool,
    pub c2me_workers: Option<usize>,
    pub c2me_warning: Option<String>,
    pub sodium_tuned: bool,
    pub sodium_threads: Option<usize>,
    pub sodium_render_ahead: Option<u32>,
}

/// Idempotently tunes `config/c2me.toml` (only if C2ME is installed and `L >= 8`; skips with a
/// warning on `L <= 4`) and `config/sodium-options.json` (only if Sodium is installed).
pub fn tune_instance_mod_configs(
    instance_dir: &Path,
    hw: &HardwareProfile,
) -> Result<ModConfigTuneReport> {
    let mut report = ModConfigTuneReport::default();
    let config_dir = instance_dir.join("config");

    if is_c2me_installed(instance_dir) {
        if hw.logical_threads <= 4 {
            report.c2me_warning = Some(format!(
                "C2ME detected on {} logical threads (<= 4); skipping C2ME thread tuning to avoid CPU starvation.",
                hw.logical_threads
            ));
        } else if hw.logical_threads >= 8 {
            let workers = c2me_worker_threads(hw.logical_threads);
            let c2me_path = config_dir.join("c2me.toml");
            let existing = match fs::read_to_string(&c2me_path) {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => {
                    return Err(LaunchError::io(
                        format!("failed to read {}", c2me_path.display()),
                        e,
                    ));
                }
            };
            let merged = merge_c2me_toml_content(&existing, workers);
            fs::create_dir_all(&config_dir).map_err(|e| {
                LaunchError::io(format!("failed to create {}", config_dir.display()), e)
            })?;
            fs::write(&c2me_path, merged).map_err(|e| {
                LaunchError::io(format!("failed to write {}", c2me_path.display()), e)
            })?;
            report.c2me_tuned = true;
            report.c2me_workers = Some(workers);
        }
    }

    if is_sodium_installed(instance_dir) {
        let sodium_path = config_dir.join("sodium-options.json");
        let existing = match fs::read_to_string(&sodium_path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Err(LaunchError::io(
                    format!("failed to read {}", sodium_path.display()),
                    e,
                ));
            }
        };
        let merged = merge_sodium_options_json(&existing, hw)?;
        fs::create_dir_all(&config_dir).map_err(|e| {
            LaunchError::io(format!("failed to create {}", config_dir.display()), e)
        })?;
        fs::write(&sodium_path, merged).map_err(|e| {
            LaunchError::io(format!("failed to write {}", sodium_path.display()), e)
        })?;
        report.sodium_tuned = true;
        report.sodium_threads = Some(sodium_chunk_builder_threads(hw.logical_threads));
        report.sodium_render_ahead = Some(sodium_cpu_render_ahead_limit(hw));
    }

    Ok(report)
}

/// Returns `true` when Iris shaders are explicitly enabled in `config/iris.properties`.
pub fn detect_iris_shaders_pinned_opengl(instance_dir: &Path) -> bool {
    let iris_cfg = instance_dir.join("config").join("iris.properties");
    let Ok(content) = fs::read_to_string(iris_cfg) else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.starts_with('#')
            && trimmed
                .split_once('=')
                .is_some_and(|(k, v)| k.trim() == "enableShaders" && v.trim().eq_ignore_ascii_case("true"))
    })
}
