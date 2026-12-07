use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use deostone_probe::{
    GraphicsBackend, HardwareProfile, MinecraftOptions, is_intel_gen6_to_11_igpu,
    parse_mc_26_minor, select_graphics_backend_with_probe,
};

use crate::error::{LaunchError, Result};
use crate::instances::GraphicsApiOverride;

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
    let mut options_txt = options.options_txt.clone();
    let backend = if parse_mc_26_minor(mc_version).is_some_and(|m| m >= 2) {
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

    merge_options_file(&instance_dir.join("options.txt"), &options_txt)?;
    merge_options_file(&instance_dir.join("optionsof.txt"), &options.optionsof_txt)?;

    let running_opengl = backend != Some(GraphicsBackend::Vulkan);
    if running_opengl && mc_version.trim() != "1.8.9" && is_intel_gen6_to_11_igpu(hw) {
        ensure_immediatelyfast_intel_fix(&instance_dir.join("config").join("immediatelyfast.json"))?;
    }

    Ok(backend)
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
