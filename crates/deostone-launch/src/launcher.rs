use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use deostone_probe::{
    GcKind, GraphicsBackend, ProfileConfig, parse_mc_26_minor, probe_and_generate_with_rescue,
    remediation_message_for_gl_probe,
};
use serde::{Deserialize, Serialize};

use crate::auth::{offline_player_uuid, redact_game_args};
use crate::config::load_config;
use crate::downloader::{
    DataLayout, LoaderOverlay, OverlayLibrary, PreparedVersion, canonicalize_clean_path,
    prepare_version, resolve_vanilla_version_json,
};
use crate::error::{LaunchError, Result};
use crate::fabric::{
    ensure_modern_fabric_performance_mods, ensure_modern_neoforge_performance_mods,
    ensure_modern_quilt_performance_mods, resolve_fabric_overlay, resolve_quilt_overlay,
};
use crate::forge::resolve_neoforge_or_forge_overlay;
use crate::instances::{
    GraphicsApiOverride, ModLoader, add_instance_playtime, find_optifine_mod_jar,
    is_legacy_optifine_mc_version, load_instance, recommended_loader_for_version,
};
use crate::java::filter_supported_jvm_flags_cached;
use crate::manifest::{
    GameArgContext, JvmArgContext, current_mojang_arch, current_mojang_os,
    evaluate_modern_arguments, substitute_game_placeholders, substitute_jvm_placeholders,
};
use crate::mods::{
    ModSelection, default_deostone_client_modern_search_dirs, default_deostone_client_search_dirs,
    ensure_performance_mods_for_profile, sync_local_deostone_client_mod,
    sync_local_deostone_client_modern_mod,
};
use crate::natives::{NativeJarSpec, allocate_ephemeral_natives_dir, prepare_ephemeral_natives};
use crate::options::{
    detect_iris_shaders_pinned_opengl, merge_instance_options_with_override_and_probe,
};
use crate::ornithe::resolve_ornithe_overlay;
use crate::probe_cache::probe_graphics_cached;
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};
use crate::runtime::{ensure_java_runtime_for_major, select_required_java_major};
use crate::sandbox::{SandboxContext, prepare_sandbox_command};
use crate::security::scan_instance_mods_integrity;

#[cfg(windows)]
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Launch profile selection (`performance` = Temurin 25 + Ornithe + Modrinth pack; `vanilla` = stock).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchProfileKind {
    #[default]
    Performance,
    Vanilla,
}

/// Millisecond timing breakdown for each preparation and launch stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchTimings {
    pub manifest_ms: u64,
    pub runtime_ms: u64,
    pub libraries_ms: u64,
    pub assets_ms: u64,
    pub mods_ms: u64,
    pub options_ms: u64,
    pub natives_ms: u64,
    pub total_prepare_ms: u64,
    pub game_session_ms: u64,
}

/// Options for preparing and launching a Minecraft instance.
#[derive(Clone)]
pub struct LaunchRequest {
    pub version: String,
    pub username: String,
    pub uuid: Option<String>,
    pub access_token: Option<String>,
    pub user_type: Option<String>,
    pub profile: LaunchProfileKind,
    pub loader: Option<ModLoader>,
    pub loader_version: Option<String>,
    pub gc: Option<GcKind>,
    pub mods: ModSelection,
    pub rescue: bool,
    pub force_opengl: bool,
    pub quick_play_server: Option<String>,
    pub instance: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub java_path: Option<PathBuf>,
    pub dry_run: bool,
}

impl std::fmt::Debug for LaunchRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchRequest")
            .field("version", &self.version)
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("user_type", &self.user_type)
            .field("profile", &self.profile)
            .field("loader", &self.loader)
            .field("loader_version", &self.loader_version)
            .field("gc", &self.gc)
            .field("mods", &self.mods)
            .field("rescue", &self.rescue)
            .field("force_opengl", &self.force_opengl)
            .field("quick_play_server", &self.quick_play_server)
            .field("instance", &self.instance)
            .field("data_dir", &self.data_dir)
            .field("java_path", &self.java_path)
            .field("dry_run", &self.dry_run)
            .finish()
    }
}

fn default_true_bool() -> bool {
    true
}

/// Serializable launch specification produced by preparation and consumed by the
/// split-process supervisor (`--supervise`).
#[derive(Clone, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub profile: LaunchProfileKind,
    pub java_bin: PathBuf,
    pub jdk_major: u32,
    pub main_class: String,
    pub username: String,
    pub uuid: String,
    pub instance_dir: PathBuf,
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub data_root: PathBuf,
    #[serde(default)]
    pub library_dir: PathBuf,
    #[serde(default)]
    pub version_name: String,
    #[serde(default)]
    pub graphics_backend: Option<GraphicsBackend>,
    #[serde(default)]
    pub vulkan_watchdog_eligible: bool,
    pub log_file: PathBuf,
    pub env_vars: BTreeMap<String, String>,
    pub jvm_flags: Vec<String>,
    #[serde(default)]
    pub modern_jvm_args: Vec<String>,
    pub extra_jvm_args: Vec<String>,
    pub classpath_jars: Vec<PathBuf>,
    pub native_jars: Vec<NativeJarSpec>,
    pub game_args: Vec<String>,
    pub downloaded_count: usize,
    pub verified_cached_count: usize,
    pub mods_downloaded_count: usize,
    pub mods_cached_count: usize,
    #[serde(default)]
    pub rescue_mode: bool,
    #[serde(default)]
    pub rescue_reason: Option<String>,
    #[serde(default = "default_true_bool")]
    pub auto_copy_screenshots: bool,
    #[serde(default = "default_true_bool")]
    pub enable_sandbox: bool,
    pub timings: LaunchTimings,
}

impl std::fmt::Debug for LaunchSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_args = redact_game_args(&self.game_args);
        f.debug_struct("LaunchSpec")
            .field("profile", &self.profile)
            .field("java_bin", &self.java_bin)
            .field("jdk_major", &self.jdk_major)
            .field("main_class", &self.main_class)
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field("instance_dir", &self.instance_dir)
            .field("instance_id", &self.instance_id)
            .field("version_name", &self.version_name)
            .field("game_args", &redacted_args)
            .field("timings", &self.timings)
            .finish()
    }
}

impl LaunchSpec {
    /// Builds the full argument vector for `java` given a resolved ephemeral `natives_dir`.
    pub fn build_java_args(&self, natives_dir: &Path) -> Result<Vec<String>> {
        let canonical_classpath: Vec<PathBuf> = self
            .classpath_jars
            .iter()
            .map(|p| canonicalize_clean_path(p))
            .collect();
        let classpath_path = env::join_paths(&canonical_classpath)
            .map_err(|e| LaunchError::Other(format!("failed to join classpath: {e}")))?;
        let classpath = classpath_path.to_string_lossy().into_owned();
        let classpath_sep = if cfg!(windows) { ";" } else { ":" };
        let raw_lib_dir = if self.library_dir.as_os_str().is_empty() {
            self.instance_dir.join("libraries")
        } else {
            self.library_dir.clone()
        };
        let lib_dir = canonicalize_clean_path(&raw_lib_dir);
        let ver_name = if self.version_name.is_empty() {
            "1.8.9"
        } else {
            self.version_name.as_str()
        };
        let jvm_ctx = JvmArgContext {
            natives_directory: natives_dir,
            launcher_name: "deostone",
            launcher_version: env!("CARGO_PKG_VERSION"),
            classpath: &classpath,
            classpath_separator: classpath_sep,
            library_directory: &lib_dir,
            version_name: ver_name,
        };

        let mut args = Vec::new();
        let has_modern_jvm = !self.modern_jvm_args.is_empty();
        let mut saw_library_path = false;
        let mut saw_classpath = false;

        let mut push_substituted = |out: &mut Vec<String>, raw: &str| {
            let expanded = substitute_jvm_placeholders(raw, &jvm_ctx);
            if expanded.starts_with("-Djava.library.path=") {
                saw_library_path = true;
            }
            if expanded == "-cp" || expanded == "-classpath" {
                saw_classpath = true;
            }
            out.push(expanded);
        };

        if has_modern_jvm {
            for token in &self.modern_jvm_args {
                push_substituted(&mut args, token);
            }
            for token in &self.extra_jvm_args {
                push_substituted(&mut args, token);
            }
            args.extend(self.jvm_flags.iter().cloned());
            args.extend(java4shell_mitigation_flags(self.jdk_major, &args));
            if !saw_library_path {
                args.insert(0, format!("-Djava.library.path={}", natives_dir.display()));
            }
            if !saw_classpath {
                args.push("-cp".to_string());
                args.push(classpath);
            }
        } else {
            args.push(format!("-Djava.library.path={}", natives_dir.display()));
            for token in &self.extra_jvm_args {
                push_substituted(&mut args, token);
            }
            args.extend(self.jvm_flags.iter().cloned());
            args.extend(java4shell_mitigation_flags(self.jdk_major, &args));
            args.push("-cp".to_string());
            args.push(classpath);
        }

        args.push(self.main_class.clone());
        args.extend(self.game_args.iter().cloned());
        Ok(args)
    }
}

/// Resolved launch invocation details and process exit code (unless `--dry-run`).
#[derive(Debug, Clone)]
pub struct LaunchOutcome {
    pub profile: LaunchProfileKind,
    pub java_bin: PathBuf,
    pub jdk_major: u32,
    pub main_class: String,
    pub username: String,
    pub uuid: String,
    pub instance_dir: PathBuf,
    pub natives_dir: PathBuf,
    pub log_file: PathBuf,
    pub env_vars: BTreeMap<String, String>,
    pub args: Vec<String>,
    pub downloaded_count: usize,
    pub verified_cached_count: usize,
    pub mods_downloaded_count: usize,
    pub mods_cached_count: usize,
    pub rescue_mode: bool,
    pub rescue_reason: Option<String>,
    pub timings: LaunchTimings,
    pub exit_code: Option<i32>,
}

/// Result of supervising a prepared [`LaunchSpec`].
#[derive(Debug, Clone)]
pub struct SuperviseResult {
    pub natives_dir: PathBuf,
    pub natives_ms: u64,
    pub game_session_ms: u64,
    pub exit_code: i32,
    pub vulkan_crash_detected: bool,
}

/// Synchronous convenience wrapper around [`launch_minecraft_with_progress`] using a Tokio runtime.
pub fn launch_minecraft_blocking(
    req: LaunchRequest,
    progress: Option<ProgressCallback>,
) -> Result<LaunchOutcome> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| LaunchError::io("failed to initialize async runtime", e))?;
    rt.block_on(launch_minecraft_with_progress(req, progress))
}

/// Synchronous wrapper around [`prepare_launch_spec`] for GUI split-process preparation.
pub fn prepare_launch_spec_blocking(
    req: LaunchRequest,
    progress: Option<ProgressCallback>,
) -> Result<LaunchSpec> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| LaunchError::io("failed to initialize async runtime", e))?;
    rt.block_on(prepare_launch_spec(req, progress))
}

/// Prepares assets/libraries (and Ornithe + mods for `--profile performance`),
/// merges options, extracts ephemeral natives, and either runs the game supervisor
/// or returns the resolved `--dry-run` plan without spawning Java.
pub async fn launch_minecraft(req: LaunchRequest) -> Result<LaunchOutcome> {
    launch_minecraft_with_progress(req, None).await
}

/// Same as [`launch_minecraft`] with an optional structured progress callback.
pub async fn launch_minecraft_with_progress(
    req: LaunchRequest,
    progress: Option<ProgressCallback>,
) -> Result<LaunchOutcome> {
    let dry_run = req.dry_run;
    let mut spec = prepare_launch_spec(req, progress.clone()).await?;

    if dry_run {
        let natives_dir = allocate_ephemeral_natives_dir(&spec.instance_dir);
        let args = spec.build_java_args(&natives_dir)?;
        return Ok(LaunchOutcome {
            profile: spec.profile,
            java_bin: spec.java_bin,
            jdk_major: spec.jdk_major,
            main_class: spec.main_class,
            username: spec.username,
            uuid: spec.uuid,
            instance_dir: spec.instance_dir,
            natives_dir,
            log_file: spec.log_file,
            env_vars: spec.env_vars,
            args,
            downloaded_count: spec.downloaded_count,
            verified_cached_count: spec.verified_cached_count,
            mods_downloaded_count: spec.mods_downloaded_count,
            mods_cached_count: spec.mods_cached_count,
            rescue_mode: spec.rescue_mode,
            rescue_reason: spec.rescue_reason,
            timings: spec.timings,
            exit_code: None,
        });
    }

    let sup = supervise_launch_spec(&spec, progress.as_ref())?;
    let args = spec.build_java_args(&sup.natives_dir)?;
    spec.timings.natives_ms = sup.natives_ms;
    spec.timings.game_session_ms = sup.game_session_ms;

    Ok(LaunchOutcome {
        profile: spec.profile,
        java_bin: spec.java_bin,
        jdk_major: spec.jdk_major,
        main_class: spec.main_class,
        username: spec.username,
        uuid: spec.uuid,
        instance_dir: spec.instance_dir,
        natives_dir: sup.natives_dir,
        log_file: spec.log_file,
        env_vars: spec.env_vars,
        args,
        downloaded_count: spec.downloaded_count,
        verified_cached_count: spec.verified_cached_count,
        mods_downloaded_count: spec.mods_downloaded_count,
        mods_cached_count: spec.mods_cached_count,
        rescue_mode: spec.rescue_mode,
        rescue_reason: spec.rescue_reason,
        timings: spec.timings,
        exit_code: Some(sup.exit_code),
    })
}

/// Executes all preparation stages (runtime, manifests, downloads, mods, options merge)
/// and returns a serializable [`LaunchSpec`] with [`LaunchTimings`].
pub async fn prepare_launch_spec(
    req: LaunchRequest,
    progress: Option<ProgressCallback>,
) -> Result<LaunchSpec> {
    if req.username.trim().is_empty() {
        return Err(LaunchError::Other("username must not be empty".to_string()));
    }

    let prep_start = Instant::now();
    let layout = DataLayout::resolve(req.data_dir.clone())?;
    let instance_name = req.instance.as_deref().unwrap_or(&req.version);
    let instance_dir = layout.instance_dir(instance_name);
    fs::create_dir_all(&instance_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to create instance directory {}", instance_dir.display()),
            e,
        )
    })?;

    let instance_meta = load_instance(&layout, instance_name).ok();
    let effective_api_override = instance_meta
        .as_ref()
        .map(|m| m.graphics_api_override)
        .unwrap_or(GraphicsApiOverride::Auto);
    let effective_force_opengl = req.force_opengl
        || instance_meta.as_ref().is_some_and(|m| m.force_opengl);

    let is_perf = req.profile == LaunchProfileKind::Performance;
    let effective_loader = if !is_perf {
        ModLoader::Vanilla
    } else {
        req.loader
            .unwrap_or_else(|| recommended_loader_for_version(&req.version))
    };

    let manifest_probe_start = Instant::now();
    emit_progress(
        progress.as_ref(),
        LaunchProgress::ResolvingManifest {
            stage: format!("vanilla-{}", req.version),
        },
    );
    let vanilla_json = resolve_vanilla_version_json(&layout, &req.version).await?;
    let pre_manifest_ms = manifest_probe_start.elapsed().as_millis() as u64;

    let target_java_major = select_required_java_major(
        vanilla_json.java_version.as_ref().map(|j| j.major_version),
        &req.version,
        effective_loader,
    );

    let runtime_start = Instant::now();
    let java = ensure_java_runtime_for_major(
        &layout,
        req.java_path.as_deref(),
        target_java_major,
        progress.as_ref(),
    )
    .await?;
    let runtime_ms = runtime_start.elapsed().as_millis() as u64;

    let probe_profile = probe_and_generate_with_rescue(
        ProfileConfig {
            jdk_major: java.major_version,
        },
        req.rescue,
    );
    let gl_probe = probe_graphics_cached(&layout, &probe_profile.hardware, None);
    if let Some(ref gl) = gl_probe {
        if !gl.accelerated {
            return Err(LaunchError::Other(remediation_message_for_gl_probe(gl)));
        }
    }
    let effective_rescue = probe_profile.rescue_mode;
    let raw_jvm_flags = if effective_rescue {
        probe_profile.jvm.flags.clone()
    } else {
        match req.gc {
            Some(GcKind::GenZGC) => probe_profile
                .optional_zgc
                .as_ref()
                .map(|z| z.flags.clone())
                .unwrap_or_else(|| probe_profile.jvm.flags.clone()),
            _ => probe_profile.jvm.flags.clone(),
        }
    };
    let jvm_flags = filter_supported_jvm_flags_cached(&layout, &java.executable, raw_jvm_flags);

    let loader_start = Instant::now();
    let vanilla_optifine_jar = if effective_loader == ModLoader::Vanilla
        && is_legacy_optifine_mc_version(&req.version)
    {
        find_optifine_mod_jar(&instance_dir)
    } else {
        None
    };

    let overlay = match effective_loader {
        ModLoader::Ornithe => {
            Some(resolve_ornithe_overlay(&layout, &req.version, progress.as_ref()).await?)
        }
        ModLoader::Fabric => {
            Some(resolve_fabric_overlay(&layout, &req.version, progress.as_ref()).await?)
        }
        ModLoader::Quilt => {
            Some(resolve_quilt_overlay(&layout, &req.version, progress.as_ref()).await?)
        }
        ModLoader::NeoForge => Some(
            resolve_neoforge_or_forge_overlay(
                &layout,
                &req.version,
                req.loader_version.as_deref(),
                true,
                &java.executable,
                progress.as_ref(),
            )
            .await?,
        ),
        ModLoader::Forge => Some(
            resolve_neoforge_or_forge_overlay(
                &layout,
                &req.version,
                req.loader_version.as_deref(),
                false,
                &java.executable,
                progress.as_ref(),
            )
            .await?,
        ),
        ModLoader::Vanilla => vanilla_optifine_jar.as_ref().map(|_| {
            build_vanilla_optifine_overlay(&req.version, vanilla_json.minecraft_arguments.as_deref())
        }),
    };
    let loader_ms = loader_start.elapsed().as_millis() as u64;

    let mut prepared =
        prepare_version(&layout, &req.version, overlay.as_ref(), progress.as_ref()).await?;
    if let Some(optifine_jar) = vanilla_optifine_jar {
        prepared.classpath_jars.push(optifine_jar);
    }

    let mods_start = Instant::now();
    let (mods_downloaded_count, mods_cached_count) = match (is_perf, effective_loader) {
        (true, ModLoader::Ornithe) => {
            let counts = ensure_performance_mods_for_profile(
                &instance_dir,
                &req.version,
                req.mods,
                effective_rescue,
                progress.as_ref(),
            )
            .await?;
            let search_dirs = default_deostone_client_search_dirs();
            let _ = sync_local_deostone_client_mod(&instance_dir, &search_dirs)?;
            counts
        }
        (true, ModLoader::Fabric) => {
            let counts =
                ensure_modern_fabric_performance_mods(&instance_dir, &req.version, progress.as_ref())
                    .await?;
            if req.version.trim() == "26.3" || req.version.trim().starts_with("26.3.") {
                let search_dirs = default_deostone_client_modern_search_dirs();
                let _ = sync_local_deostone_client_modern_mod(&instance_dir, &search_dirs)?;
            }
            counts
        }
        (true, ModLoader::Quilt) => {
            ensure_modern_quilt_performance_mods(&instance_dir, &req.version, progress.as_ref())
                .await?
        }
        (true, ModLoader::NeoForge) => {
            ensure_modern_neoforge_performance_mods(
                &instance_dir,
                &req.version,
                progress.as_ref(),
            )
            .await?
        }
        _ => (0, 0),
    };
    let mods_ms = mods_start.elapsed().as_millis() as u64;

    // Pre-launch mod integrity scan before options merge / launch handoff
    scan_instance_mods_integrity(&instance_dir, &layout.root)?;

    emit_progress(progress.as_ref(), LaunchProgress::MergingOptions);
    let options_start = Instant::now();
    let shaders_pinned =
        effective_force_opengl || detect_iris_shaders_pinned_opengl(&instance_dir);
    let graphics_backend = merge_instance_options_with_override_and_probe(
        &instance_dir,
        &probe_profile.options,
        &probe_profile.hardware,
        &req.version,
        shaders_pinned,
        effective_api_override,
        gl_probe.as_ref().map(|g| g.vulkan_1_2_supported),
    )?;
    let vulkan_watchdog_eligible = parse_mc_26_minor(&req.version).is_some_and(|m| m >= 3)
        && graphics_backend == Some(GraphicsBackend::Vulkan);
    let options_ms = options_start.elapsed().as_millis() as u64;

    let uuid = req
        .uuid
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| offline_player_uuid(&req.username));
    let access_token = req
        .access_token
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("0");
    let user_type = req
        .user_type
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("legacy");
    let log_dir = instance_dir.join("logs");
    fs::create_dir_all(&log_dir).map_err(|e| {
        LaunchError::io(format!("failed to create log directory {}", log_dir.display()), e)
    })?;
    let log_file = log_dir.join("deostone-latest.log");

    let mut game_args = build_game_args(
        &prepared,
        &layout,
        &instance_dir,
        &req.username,
        &uuid,
        access_token,
        user_type,
    )?;
    game_args.extend(build_quick_play_args(
        &req.version,
        req.quick_play_server.as_deref(),
    ));

    let timings = LaunchTimings {
        manifest_ms: pre_manifest_ms + loader_ms + prepared.manifest_ms,
        runtime_ms,
        libraries_ms: prepared.libraries_ms,
        assets_ms: prepared.assets_ms,
        mods_ms,
        options_ms,
        natives_ms: 0,
        total_prepare_ms: prep_start.elapsed().as_millis() as u64,
        game_session_ms: 0,
    };

    let version_name = prepared.version_json.id.clone();
    let cfg = load_config(&layout);
    Ok(LaunchSpec {
        profile: req.profile,
        java_bin: java.executable,
        jdk_major: java.major_version,
        main_class: prepared.version_json.main_class,
        username: req.username,
        uuid,
        instance_dir,
        instance_id: instance_name.to_string(),
        data_root: layout.root.clone(),
        library_dir: layout.libraries_dir(),
        version_name,
        graphics_backend,
        vulkan_watchdog_eligible,
        log_file,
        env_vars: probe_profile.env_vars,
        jvm_flags,
        modern_jvm_args: prepared.modern_jvm_args,
        extra_jvm_args: prepared.extra_jvm_args,
        classpath_jars: prepared.classpath_jars,
        native_jars: prepared.native_jars,
        game_args,
        downloaded_count: prepared.downloaded_count,
        verified_cached_count: prepared.verified_cached_count,
        mods_downloaded_count,
        mods_cached_count,
        rescue_mode: probe_profile.rescue_mode,
        rescue_reason: probe_profile.rescue_reason,
        auto_copy_screenshots: cfg.auto_copy_screenshots,
        enable_sandbox: cfg.enable_sandbox,
        timings,
    })
}

/// Headless process supervisor: extracts ephemeral natives, spawns Java with
/// `ABOVE_NORMAL_PRIORITY_CLASS`, streams stdout/stderr to `spec.log_file`, waits
/// for exit, and cleans up ephemeral natives.
pub fn supervise_launch_spec(
    spec: &LaunchSpec,
    progress: Option<&ProgressCallback>,
) -> Result<SuperviseResult> {
    let data_root_buf = if spec.data_root.as_os_str().is_empty() {
        DataLayout::resolve(None)
            .map(|l| l.root)
            .unwrap_or_else(|_| spec.instance_dir.clone())
    } else {
        spec.data_root.clone()
    };
    if let Err(err) = scan_instance_mods_integrity(&spec.instance_dir, &data_root_buf) {
        if let Some(parent) = spec.log_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&spec.log_file, format!("[SECURITY] {err}\n"));
        return Err(err);
    }

    emit_progress(progress, LaunchProgress::ExtractingNatives);
    let natives_start = Instant::now();
    let natives_guard = prepare_ephemeral_natives(&spec.instance_dir, &spec.native_jars)?;
    let natives_dir = natives_guard.path().to_path_buf();
    let natives_ms = natives_start.elapsed().as_millis() as u64;

    let args = spec.build_java_args(&natives_dir)?;

    emit_progress(progress, LaunchProgress::Launching);
    let stop_watcher = Arc::new(AtomicBool::new(false));
    let watcher_handle = if spec.auto_copy_screenshots {
        Some(spawn_screenshot_watcher(
            spec.instance_dir.join("screenshots"),
            Arc::clone(&stop_watcher),
        ))
    } else {
        None
    };

    let session_start = Instant::now();
    let (exit_code, saw_vulkan_error) = spawn_and_supervise(
        &spec.java_bin,
        &args,
        &spec.instance_dir,
        &data_root_buf,
        spec.enable_sandbox,
        &spec.env_vars,
        &spec.log_file,
    )?;
    let game_session_ms = session_start.elapsed().as_millis() as u64;

    stop_watcher.store(true, Ordering::Relaxed);
    if let Some(handle) = watcher_handle {
        let _ = handle.join();
    }

    let _ = add_instance_playtime(&spec.instance_dir, game_session_ms / 1000);

    let vulkan_crash_detected = evaluate_vulkan_watchdog(
        spec.vulkan_watchdog_eligible,
        exit_code,
        game_session_ms,
        saw_vulkan_error,
    );

    natives_guard.cleanup();

    Ok(SuperviseResult {
        natives_dir,
        natives_ms,
        game_session_ms,
        exit_code,
        vulkan_crash_detected,
    })
}

/// Synthesizes a lightweight LaunchWrapper overlay (`net.minecraft:launchwrapper:1.12`,
/// `--tweakClass optifine.OptiFineTweaker`) for Vanilla `<= 1.12.2` instances with a local
/// OptiFine JAR in `mods/`.
pub fn build_vanilla_optifine_overlay(
    mc_version: &str,
    vanilla_mc_args: Option<&str>,
) -> LoaderOverlay {
    let base_args = vanilla_mc_args
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("--username ${auth_player_name} --version ${version_name} --gameDir ${game_directory} --assetsDir ${assets_root} --assetIndex ${assets_index_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userProperties ${user_properties} --userType ${user_type}");
    let minecraft_arguments = if base_args.contains("optifine.OptiFineTweaker") {
        base_args.to_string()
    } else {
        format!("{base_args} --tweakClass optifine.OptiFineTweaker")
    };

    LoaderOverlay {
        id: format!("optifine-launchwrapper-{mc_version}"),
        main_class: "net.minecraft.launchwrapper.Launch".to_string(),
        minecraft_arguments: Some(minecraft_arguments),
        arguments: None,
        libraries: vec![OverlayLibrary {
            name: "net.minecraft:launchwrapper:1.12".to_string(),
            url: Some("https://libraries.minecraft.net/".to_string()),
            sha1: None,
            sha512: None,
            size: None,
        }],
    }
}

/// Evaluates whether the 26.3+/26.4+ Vulkan crash-loop watchdog should offer OpenGL recovery.
pub fn evaluate_vulkan_watchdog(
    watchdog_eligible: bool,
    exit_code: i32,
    game_session_ms: u64,
    saw_vulkan_error: bool,
) -> bool {
    watchdog_eligible && exit_code != 0 && (game_session_ms < 15_000 || saw_vulkan_error)
}

/// Returns `true` if a Minecraft log line indicates a Vulkan initialization or device-lost failure.
pub fn is_vulkan_crash_log_line(line: &str) -> bool {
    line.contains("VK_ERROR_DEVICE_LOST") || line.contains("BackendCreationException")
}

/// Returns `true` for Minecraft 1.20+ and 26.x+ versions that use `--quickPlayMultiplayer`.
fn is_quick_play_modern_version(mc_version: &str) -> bool {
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

/// Formats direct-connect / quick-play CLI arguments for modern (`1.20+`/`26.x`) or legacy (`< 1.20`) Minecraft.
pub fn build_quick_play_args(mc_version: &str, server: Option<&str>) -> Vec<String> {
    let Some(trimmed) = server.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if is_quick_play_modern_version(mc_version) {
        return vec![
            "--quickPlayMultiplayer".to_string(),
            trimmed.to_string(),
        ];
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
        return Vec::new();
    }

    vec![
        "--server".to_string(),
        host.to_string(),
        "--port".to_string(),
        port.to_string(),
    ]
}

fn build_game_args(
    prepared: &PreparedVersion,
    layout: &DataLayout,
    instance_dir: &Path,
    username: &str,
    uuid: &str,
    access_token: &str,
    user_type: &str,
) -> Result<Vec<String>> {
    let assets_dir = layout.assets_dir();
    let asset_index_name = prepared
        .version_json
        .assets
        .as_deref()
        .unwrap_or(&prepared.version_json.asset_index.id);
    let ctx = GameArgContext {
        username,
        version_name: &prepared.version_json.id,
        game_directory: instance_dir,
        assets_root: &assets_dir,
        assets_index_name: asset_index_name,
        auth_uuid: uuid,
        auth_access_token: access_token,
        user_type,
        version_type: "release",
    };

    evaluate_game_args_for_os(
        &prepared.version_json,
        &prepared.extra_game_args,
        &ctx,
        current_mojang_os(),
        current_mojang_arch(),
    )
}

/// Evaluates `minecraftArguments` or `arguments.game` against `(os_name, arch_name)` and
/// substitutes all Mojang placeholders.
pub fn evaluate_game_args_for_os(
    version_json: &crate::manifest::VersionJson,
    extra_game_args: &[String],
    ctx: &GameArgContext<'_>,
    os_name: &str,
    arch_name: &str,
) -> Result<Vec<String>> {
    let mut args = Vec::new();
    if let Some(legacy_args) = &version_json.minecraft_arguments {
        for token in legacy_args.split_whitespace() {
            args.push(substitute_game_placeholders(token, ctx));
        }
    } else if let Some(modern) = &version_json.arguments {
        for token in evaluate_modern_arguments(&modern.game, os_name, arch_name) {
            args.push(substitute_game_placeholders(&token, ctx));
        }
    } else {
        return Err(LaunchError::MissingField(
            "minecraftArguments or arguments.game".to_string(),
        ));
    }

    for extra in extra_game_args {
        args.push(substitute_game_placeholders(extra, ctx));
    }

    Ok(args)
}

fn prefer_javaw_on_windows(java_bin: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if java_bin
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("java.exe"))
        {
            let javaw = java_bin.with_file_name("javaw.exe");
            if javaw.is_file() {
                return javaw;
            }
        }
    }
    java_bin.to_path_buf()
}

fn spawn_and_supervise(
    java_bin: &Path,
    args: &[String],
    game_dir: &Path,
    data_root: &Path,
    enable_sandbox: bool,
    env_vars: &BTreeMap<String, String>,
    log_file: &Path,
) -> Result<(i32, bool)> {
    if let Some(parent) = log_file.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create log directory {}", parent.display()), e)
        })?;
    }
    let file = File::create(log_file)
        .map_err(|e| LaunchError::io(format!("failed to create {}", log_file.display()), e))?;
    let shared_log = Arc::new(Mutex::new(BufWriter::new(file)));
    let vulkan_error = Arc::new(AtomicBool::new(false));

    let effective_java_bin = prefer_javaw_on_windows(java_bin);
    let sandbox_ctx = SandboxContext::from_env(game_dir, data_root);
    let prepared_cmd = prepare_sandbox_command(
        &sandbox_ctx,
        enable_sandbox,
        &effective_java_bin,
        args,
        env_vars,
    );
    if let Some(ref note) = prepared_cmd.log_note {
        if let Ok(mut writer) = shared_log.lock() {
            let _ = writeln!(writer, "{note}");
        }
    }

    let mut cmd = Command::new(&prepared_cmd.program);
    cmd.args(&prepared_cmd.args)
        .current_dir(game_dir)
        .envs(&prepared_cmd.env_overrides)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        prepared_cmd.cleanup();
        LaunchError::io(
            format!("failed to spawn {}", prepared_cmd.program.display()),
            e,
        )
    })?;

    #[cfg(windows)]
    let _job_guard = if enable_sandbox {
        match crate::sandbox::WindowsJobGuard::create_kill_on_close() {
            Ok(guard) => {
                if let Err(err) = guard.assign_child(&child) {
                    if let Ok(mut writer) = shared_log.lock() {
                        let _ = writeln!(
                            writer,
                            "[deostone] Warning: failed to assign process to Windows Job Object: {err}"
                        );
                    }
                }
                Some(guard)
            }
            Err(err) => {
                if let Ok(mut writer) = shared_log.lock() {
                    let _ = writeln!(
                        writer,
                        "[deostone] Warning: failed to create Windows Job Object: {err}"
                    );
                }
                None
            }
        }
    } else {
        None
    };

    let stdout_handle = child.stdout.take().map(|out| {
        let log = Arc::clone(&shared_log);
        let vk_flag = Arc::clone(&vulkan_error);
        thread::spawn(move || pump_stream(out, "STDOUT", log, vk_flag))
    });

    let stderr_handle = child.stderr.take().map(|err| {
        let log = Arc::clone(&shared_log);
        let vk_flag = Arc::clone(&vulkan_error);
        thread::spawn(move || pump_stream(err, "STDERR", log, vk_flag))
    });

    let status = child
        .wait()
        .map_err(|e| LaunchError::io("failed while waiting for Minecraft process", e))?;

    prepared_cmd.cleanup();

    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }

    if let Ok(mut guard) = shared_log.lock() {
        let _ = guard.flush();
    }

    Ok((
        status.code().unwrap_or(1),
        vulkan_error.load(Ordering::Relaxed),
    ))
}

fn pump_stream<R: std::io::Read>(
    reader: R,
    label: &str,
    log: Arc<Mutex<BufWriter<File>>>,
    vulkan_error: Arc<AtomicBool>,
) {
    let buf = BufReader::new(reader);
    for line in buf.lines().map_while(|r| r.ok()) {
        if is_vulkan_crash_log_line(&line) {
            vulkan_error.store(true, Ordering::Relaxed);
        }
        if let Ok(mut writer) = log.lock() {
            let _ = writeln!(writer, "[{label}] {line}");
        }
    }
}

/// Returns Java4Shell mitigation JVM flags (`-XX:+UnlockDiagnosticVMOptions`,
/// `-XX:-UseBASE64Intrinsics`) for Java 17+ launches unless already present in
/// `existing_jvm_args` (such as Mojang's `arguments.jvm`). Strictly returns an
/// empty vector on Java < 17 (e.g. Java 8) where these flags cause startup crashes.
pub fn java4shell_mitigation_flags(jdk_major: u32, existing_jvm_args: &[String]) -> Vec<String> {
    if jdk_major < 17 {
        return Vec::new();
    }
    let mut flags = Vec::new();
    let has_unlock = existing_jvm_args
        .iter()
        .any(|a| a == "-XX:+UnlockDiagnosticVMOptions");
    let has_base64 = existing_jvm_args
        .iter()
        .any(|a| a == "-XX:-UseBASE64Intrinsics" || a == "-XX:+UseBASE64Intrinsics");
    if !has_unlock {
        flags.push("-XX:+UnlockDiagnosticVMOptions".to_string());
    }
    if !has_base64 {
        flags.push("-XX:-UseBASE64Intrinsics".to_string());
    }
    flags
}

fn spawn_screenshot_watcher(
    screenshots_dir: PathBuf,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut seen = collect_png_paths(&screenshots_dir);
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(750));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let current = collect_png_paths(&screenshots_dir);
            for path in current {
                if seen.contains(&path) {
                    continue;
                }
                if wait_for_file_stable(&path, &stop)
                    && crate::screenshots::copy_png_to_clipboard(&path).is_ok()
                {
                    seen.insert(path);
                } else if !path.exists() {
                    seen.insert(path);
                }
            }
        }
    })
}

fn collect_png_paths(dir: &Path) -> HashSet<PathBuf> {
    let mut out = HashSet::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            out.insert(path);
        }
    }
    out
}

fn wait_for_file_stable(path: &Path, stop: &AtomicBool) -> bool {
    let mut prev_len = match fs::metadata(path) {
        Ok(m) => m.len(),
        Err(_) => return false,
    };
    for _ in 0..10 {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_millis(120));
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        let len = meta.len();
        if len > 0 && len == prev_len {
            return true;
        }
        prev_len = len;
    }
    prev_len > 0
}

#[cfg(all(test, windows))]
mod tests {
    use super::prefer_javaw_on_windows;
    use std::fs;

    #[test]
    fn prefers_javaw_when_present_and_falls_back_to_java() {
        let dir = std::env::temp_dir().join(format!("deostone-javaw-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let java_exe = dir.join("java.exe");
        let javaw_exe = dir.join("javaw.exe");
        fs::write(&java_exe, b"").unwrap();

        assert_eq!(prefer_javaw_on_windows(&java_exe), java_exe);

        fs::write(&javaw_exe, b"").unwrap();
        assert_eq!(prefer_javaw_on_windows(&java_exe), javaw_exe);

        let _ = fs::remove_dir_all(&dir);
    }
}
