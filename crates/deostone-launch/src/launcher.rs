use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use deostone_probe::{
    GcKind, GraphicsBackend, ProfileConfig, generate_modern_java25_jvm_profile,
    is_mc_26_1_or_newer, parse_mc_26_minor, probe_and_generate_with_rescue, probe_system,
    remediation_message_for_gl_probe, sanitize_jvm_flags,
};
use serde::{Deserialize, Serialize};

use crate::auth::{offline_player_uuid, redact_game_args};
use crate::config::{SharedPoolsConfig, load_config};
use crate::crash_analyzer::{CrashDiagnosis, analyze_crash_session, is_abnormal_exit};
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
    GraphicsApiOverride, ModLoader, UpdateChannel, add_instance_playtime, find_optifine_mod_jar,
    is_legacy_optifine_mc_version, load_instance, recommended_loader_for_version,
    save_instance_metadata,
};
use crate::java::filter_supported_jvm_flags_cached;
use crate::manifest::{
    GameArgContext, JvmArgContext, current_mojang_arch, current_mojang_os,
    evaluate_modern_arguments, substitute_game_placeholders, substitute_jvm_placeholders,
};
use crate::mod_manager::ensure_fabric_api_for_bundled_client;
use crate::mods::{
    DeostoneClientFlavor, ModSelection, deostone_client_flavor_for,
    ensure_performance_mods_for_profile, supports_bundled_deostone_client,
    sync_bundled_deostone_client,
};
use crate::natives::{NativeJarSpec, allocate_ephemeral_natives_dir, prepare_ephemeral_natives};
use crate::options::{
    detect_iris_shaders_pinned_opengl, detect_iris_vulkan_capable, merge_instance_options_full,
    sync_graphics_api_from_options, tune_instance_mod_configs,
};
use crate::ornithe::resolve_ornithe_overlay;
use crate::probe_cache::probe_graphics_cached;
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};
use crate::quick_play::{
    QUICK_PLAY_LOG_REL_PATH, QuickPlayTarget, build_quick_play_target_args,
    is_quick_play_modern_version,
};
use crate::runtime::{ensure_java_runtime_for_major, select_required_java_major};
use crate::pools::{PoolSessionGuard, gc_unreferenced_blobs, prepare_instance_pools};
use crate::sandbox::{SandboxContext, prepare_sandbox_command};
use crate::security::scan_instance_mods_integrity;
use crate::settings_sync::{SyncPushOutcome, post_exit_push_sync, pre_launch_pull_sync};
use crate::world_backups::backup_instance_worlds;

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
    pub quick_play_world: Option<String>,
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
            .field("quick_play_world", &self.quick_play_world)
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
    #[serde(default)]
    pub env_removals: Vec<String>,
    #[serde(default)]
    pub preflight_notes: Vec<String>,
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
    #[serde(default = "default_true_bool")]
    pub enable_gamemode: bool,
    #[serde(default)]
    pub enable_mangohud: bool,
    #[serde(default)]
    pub force_x11: bool,
    #[serde(default)]
    pub mc_version: String,
    #[serde(default)]
    pub sync_opt_out: bool,
    #[serde(default)]
    pub shared_pools: SharedPoolsConfig,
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

        let error_file_flag = format!(
            "-XX:ErrorFile={}",
            self.instance_dir
                .join("logs")
                .join("hs_err_pid%p.log")
                .display()
        );

        if has_modern_jvm {
            for token in &self.modern_jvm_args {
                push_substituted(&mut args, token);
            }
            for token in &self.extra_jvm_args {
                push_substituted(&mut args, token);
            }
            args.extend(self.jvm_flags.iter().cloned());
            args.extend(java4shell_mitigation_flags(self.jdk_major, &args));
            if !args.iter().any(|a| a.starts_with("-XX:ErrorFile=")) {
                args.push(error_file_flag);
            }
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
            if !args.iter().any(|a| a.starts_with("-XX:ErrorFile=")) {
                args.push(error_file_flag);
            }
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
    pub abnormal_exit: bool,
    pub vulkan_crash_detected: bool,
    pub crash_diagnosis: Option<CrashDiagnosis>,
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
    let compact_object_headers = instance_meta
        .as_ref()
        .map(|m| m.compact_object_headers)
        .unwrap_or(true);
    let effective_force_x11 = instance_meta.as_ref().is_some_and(|m| m.force_x11);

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
    let (mut mods_downloaded_count, mods_cached_count) = match (is_perf, effective_loader) {
        (true, ModLoader::Ornithe) => {
            ensure_performance_mods_for_profile(
                &instance_dir,
                &req.version,
                req.mods,
                effective_rescue,
                progress.as_ref(),
            )
            .await?
        }
        (true, ModLoader::Fabric) => {
            ensure_modern_fabric_performance_mods(&instance_dir, &req.version, progress.as_ref())
                .await?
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

    // Built-in Deostone Client sync / opt-out cleanup & >=26.4 Fabric API guard
    if let Some(flavor) = deostone_client_flavor_for(&req.version, effective_loader) {
        let effective_bundle_deostone_client = instance_meta
            .as_ref()
            .map(|m| m.bundle_deostone_client)
            .unwrap_or_else(|| supports_bundled_deostone_client(&req.version, effective_loader));
        let _ = sync_bundled_deostone_client(
            &instance_dir,
            &req.version,
            effective_loader,
            effective_bundle_deostone_client,
        )?;
        if effective_bundle_deostone_client && flavor == DeostoneClientFlavor::Modern264 {
            let effective_update_channel = instance_meta
                .as_ref()
                .map(|m| m.update_channel)
                .unwrap_or(UpdateChannel::Release);
            match ensure_fabric_api_for_bundled_client(
                &instance_dir,
                &req.version,
                effective_update_channel,
            )
            .await
            {
                Ok(true) => {
                    mods_downloaded_count += 1;
                }
                Ok(false) => {}
                Err(err) => {
                    eprintln!(
                        "[deostone] warning: failed to auto-install fabric-api for {} (fabric): {err}",
                        req.version
                    );
                }
            }
        }
    }

    // Pre-launch remote SMP pack delta-sync (non-blocking if offline or unreachable).
    if let Some(pack_url) = instance_meta
        .as_ref()
        .and_then(|m| m.remote_pack_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        emit_progress(
            progress.as_ref(),
            LaunchProgress::ResolvingManifest {
                stage: "Syncing remote SMP pack...".to_string(),
            },
        );
        match crate::remote_pack::sync_remote_pack(&instance_dir, pack_url).await {
            Ok(report) => {
                mods_downloaded_count += report.added_or_updated_mods.len();
                for warn in &report.warnings {
                    eprintln!("[deostone] pack-sync warning: {warn}");
                }
            }
            Err(err) => {
                eprintln!(
                    "[deostone] warning: remote SMP pack sync failed ({err}); launching with existing local mods"
                );
            }
        }
    }
    let mods_ms = mods_start.elapsed().as_millis() as u64;

    let heavy_modded = count_active_mod_jars(&instance_dir) >= 40;
    let raw_jvm_flags = if effective_rescue {
        probe_profile.jvm.flags.clone()
    } else if is_mc_26_1_or_newer(&req.version) && java.major_version >= 25 {
        generate_modern_java25_jvm_profile(
            &probe_profile.hardware,
            java.major_version,
            &req.version,
            heavy_modded,
            compact_object_headers,
        )
        .flags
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
    let mut sanitized_jvm_flags = sanitize_jvm_flags(
        raw_jvm_flags,
        java.major_version,
        &req.version,
        compact_object_headers,
    );
    crate::linux_preflight::apply_version_gated_zgc_flags(
        &mut sanitized_jvm_flags,
        java.major_version,
    );
    if let Some(override_mb) = instance_meta.as_ref().and_then(|m| m.heap_override_mb) {
        apply_heap_override_mb(&mut sanitized_jvm_flags, override_mb);
    }
    #[allow(unused_mut)]
    let mut jvm_flags =
        filter_supported_jvm_flags_cached(&layout, &java.executable, sanitized_jvm_flags);

    // Pre-launch mod integrity scan before options merge / launch handoff
    scan_instance_mods_integrity(&instance_dir, &layout.root)?;

    emit_progress(progress.as_ref(), LaunchProgress::MergingOptions);
    let options_start = Instant::now();
    let cfg = load_config(&layout);
    let iris_vulkan_capable = detect_iris_vulkan_capable(&instance_dir);
    let mc_26_minor = parse_mc_26_minor(&req.version);
    // Do NOT force-pin OpenGL when Iris 1.12+ (Vulkan-capable) is installed or on MC >= 26.4.
    let shaders_pinned = effective_force_opengl
        || (!iris_vulkan_capable
            && mc_26_minor.is_none_or(|m| m < 4)
            && detect_iris_shaders_pinned_opengl(&instance_dir));
    let graphics_backend = merge_instance_options_full(
        &instance_dir,
        &probe_profile.options,
        &probe_profile.hardware,
        &req.version,
        shaders_pinned,
        effective_api_override,
        gl_probe.as_ref().map(|g| g.vulkan_1_2_supported),
        cfg.enable_vram_guard,
    )?;
    let sync_opt_out = instance_meta.as_ref().is_some_and(|m| m.sync_opt_out);
    let use_shared_pools = instance_meta.as_ref().map_or(true, |m| m.use_shared_pools);
    let effective_shared_pools = cfg.shared_pools.effective_for_instance(use_shared_pools);
    if !req.dry_run {
        if let Err(err) = pre_launch_pull_sync(
            &layout.root,
            &instance_dir,
            &req.version,
            &cfg.settings_sync,
            sync_opt_out,
        ) {
            eprintln!("[deostone] warning: pre-launch settings sync pull failed: {err}");
        }
        if effective_shared_pools.any_enabled() {
            let pool_report =
                prepare_instance_pools(&layout.root, &instance_dir, effective_shared_pools)?;
            if let Some(note) = pool_report.status_note() {
                eprintln!("[deostone] shared pools: {note}");
            }
        }
    }
    if is_perf && !instance_meta.as_ref().is_some_and(|m| m.hardware_tuned) {
        match tune_instance_mod_configs(&instance_dir, &probe_profile.hardware) {
            Ok(report) => {
                if let Some(warn) = report.c2me_warning {
                    eprintln!("[deostone] warning: {warn}");
                }
                if let Some(mut meta) = instance_meta.clone() {
                    meta.hardware_tuned = true;
                    let _ = save_instance_metadata(&instance_dir, &meta);
                }
            }
            Err(err) => {
                eprintln!("[deostone] warning: failed to auto-tune mod configs: {err}");
            }
        }
    }
    let vulkan_watchdog_eligible = is_vulkan_watchdog_eligible(
        &req.version,
        graphics_backend,
        effective_api_override,
        shaders_pinned,
    );
    let options_ms = options_start.elapsed().as_millis() as u64;

    if !req.dry_run {
        if let Some(meta) = instance_meta.as_ref() {
            if meta.auto_backup_worlds {
                match backup_instance_worlds(
                    &instance_dir,
                    meta.max_backups_per_world,
                    meta.max_backup_bytes,
                ) {
                    Ok(report) => {
                        if !report.backed_up_worlds.is_empty() || !report.skipped_locked.is_empty() {
                            eprintln!(
                                "[deostone] pre-launch world backup: {} backed up, {} unchanged, {} locked, {} pruned",
                                report.backed_up_worlds.len(),
                                report.skipped_unchanged.len(),
                                report.skipped_locked.len(),
                                report.pruned_files
                            );
                        }
                    }
                    Err(err) => {
                        eprintln!("[deostone] warning: pre-launch world backup failed: {err}");
                    }
                }
            }
        }
    }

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

    // Pre-launch delta-only skin & cape sync (Microsoft accounts only; non-blocking on failure).
    if !req.dry_run && user_type.eq_ignore_ascii_case("msa") {
        let skin_id = instance_meta
            .as_ref()
            .and_then(|m| m.skin_id.as_deref());
        let cape_id = instance_meta
            .as_ref()
            .and_then(|m| m.cape_id.as_deref());
        if skin_id.is_some() || cape_id.is_some() {
            match crate::skins::sync_instance_skin_and_cape_pre_launch(
                &layout.root,
                true,
                &uuid,
                access_token,
                skin_id,
                cape_id,
            )
            .await
            {
                crate::skins::SkinSyncOutcome::SkippedConcurrentSession(msg)
                | crate::skins::SkinSyncOutcome::Warning(msg) => {
                    eprintln!("[deostone-skins] {msg}");
                }
                _ => {}
            }
        }
    }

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
    let quick_play_target = if let Some(folder) = req
        .quick_play_world
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(QuickPlayTarget::Singleplayer {
            folder: folder.to_string(),
        })
    } else if let Some(addr) = req
        .quick_play_server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(QuickPlayTarget::Multiplayer {
            address: addr.to_string(),
        })
    } else {
        None
    };
    let qp_args = build_quick_play_target_args(&req.version, quick_play_target.as_ref());
    let has_qp_path = qp_args.iter().any(|a| a == "--quickPlayPath");
    game_args.extend(qp_args);
    if is_quick_play_modern_version(&req.version) && !has_qp_path {
        game_args.push("--quickPlayPath".to_string());
        game_args.push(QUICK_PLAY_LOG_REL_PATH.to_string());
    }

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

    #[allow(unused_mut)]
    let mut env_vars = probe_profile.env_vars;
    #[allow(unused_mut)]
    let mut env_removals: Vec<String> = Vec::new();
    #[allow(unused_mut)]
    let mut preflight_notes: Vec<String> = Vec::new();
    #[cfg(target_os = "linux")]
    {
        let wayland_session = crate::linux_preflight::is_wayland_session_env();
        let has_xrandr = crate::linux_preflight::find_binary_on_path("xrandr").is_some();
        crate::linux_preflight::check_legacy_wayland_xrandr(
            &req.version,
            wayland_session,
            has_xrandr,
        )?;
        let force_opengl_effective = graphics_backend == Some(GraphicsBackend::Opengl)
            || instance_meta.as_ref().is_some_and(|m| {
                m.force_opengl || m.graphics_api_override == GraphicsApiOverride::OpenGL
            });
        crate::linux_preflight::apply_linux_display_env(
            &mut env_vars,
            &mut env_removals,
            effective_force_x11,
            force_opengl_effective,
            wayland_session,
        );
        let system_openal = crate::linux_preflight::detect_system_openal_lib();
        let alsoft_driver = instance_meta
            .as_ref()
            .map(|m| m.alsoft_driver)
            .unwrap_or_default();
        let alsoftrc_exists = crate::linux_preflight::user_alsoftrc_exists();
        if let Some(note) = crate::linux_preflight::apply_linux_openal_args_and_env(
            &mut jvm_flags,
            &mut env_vars,
            system_openal.as_deref(),
            alsoft_driver,
            alsoftrc_exists,
        ) {
            preflight_notes.push(note);
        }
        let thp_cfg = crate::linux_preflight::read_linux_thp_config();
        if crate::linux_preflight::apply_linux_thp_flags(&mut jvm_flags, &thp_cfg) {
            preflight_notes.push(
                "[deostone] Transparent Huge Pages verified safe (-XX:+UseLargePages -XX:+UseTransparentHugePages)."
                    .to_string(),
            );
        }
        let host_malloc_arena_set = std::env::var_os("MALLOC_ARENA_MAX").is_some();
        crate::linux_preflight::apply_linux_malloc_arena_cap(&mut env_vars, host_malloc_arena_set);
        let gpu_pref = instance_meta
            .as_ref()
            .and_then(|m| m.gpu_preference.as_deref());
        if gpu_pref.is_some() {
            let detected_gpus = crate::linux_preflight::enumerate_linux_gpus();
            let is_vulkan = crate::linux_preflight::is_vulkan_instance(
                graphics_backend,
                &instance_dir.join("mods"),
            );
            let in_flatpak = crate::linux_preflight::is_running_in_flatpak();
            if let Some(note) = crate::linux_preflight::apply_linux_gpu_preference_env(
                gpu_pref,
                &detected_gpus,
                is_vulkan,
                in_flatpak,
                &mut env_vars,
                &mut env_removals,
            ) {
                preflight_notes.push(note);
            }
        }
    }

    let version_name = prepared.version_json.id.clone();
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
        env_vars,
        env_removals,
        preflight_notes,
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
        enable_gamemode: cfg.enable_gamemode,
        enable_mangohud: cfg.enable_mangohud,
        force_x11: effective_force_x11,
        mc_version: req.version.clone(),
        sync_opt_out,
        shared_pools: effective_shared_pools,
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

    let pool_session_guard =
        PoolSessionGuard::acquire_for_account(&data_root_buf, Some(&spec.uuid)).ok();

    let launch_instant = SystemTime::now();
    let session_start = Instant::now();
    let (exit_code, saw_vulkan_error) = spawn_and_supervise(
        &spec.java_bin,
        &args,
        &spec.instance_dir,
        &data_root_buf,
        spec.enable_sandbox,
        spec.enable_gamemode,
        spec.enable_mangohud,
        spec.graphics_backend,
        spec.shared_pools,
        &spec.env_vars,
        &spec.env_removals,
        &spec.preflight_notes,
        &spec.log_file,
    )?;
    let game_session_ms = session_start.elapsed().as_millis() as u64;
    drop(pool_session_guard);
    let _ = gc_unreferenced_blobs(&data_root_buf);

    stop_watcher.store(true, Ordering::Relaxed);
    if let Some(handle) = watcher_handle {
        let _ = handle.join();
    }

    let _ = add_instance_playtime(&spec.instance_dir, game_session_ms / 1000);
    let _ = sync_graphics_api_from_options(&spec.instance_dir);

    let sync_layout = DataLayout {
        root: data_root_buf.clone(),
    };
    let sync_cfg = load_config(&sync_layout).settings_sync;
    let effective_mc_ver = if spec.mc_version.is_empty() {
        spec.version_name.as_str()
    } else {
        spec.mc_version.as_str()
    };
    match post_exit_push_sync(
        &data_root_buf,
        &spec.instance_dir,
        effective_mc_ver,
        exit_code,
        &sync_cfg,
        spec.sync_opt_out,
    ) {
        Ok(SyncPushOutcome::AbortedResetDetected { reverted_keys }) => {
            eprintln!(
                "[deostone] warning: settings sync push aborted (reset protection triggered; {} core keys reverted to vanilla defaults: {})",
                reverted_keys.len(),
                reverted_keys.join(", ")
            );
        }
        Ok(SyncPushOutcome::AbortedUncleanStart) => {
            eprintln!(
                "[deostone] warning: settings sync push skipped (options.txt reported startedCleanly:false)"
            );
        }
        Err(err) => {
            eprintln!("[deostone] warning: post-exit settings sync push failed: {err}");
        }
        Ok(_) => {}
    }

    let vulkan_crash_detected = evaluate_vulkan_watchdog(
        spec.vulkan_watchdog_eligible,
        exit_code,
        game_session_ms,
        saw_vulkan_error,
    );

    let abnormal_exit = is_abnormal_exit(exit_code, &spec.instance_dir, launch_instant);
    let crash_diagnosis = if abnormal_exit {
        let host_ram_mb = probe_system().usable_ram_mb;
        let current_xmx_mb = extract_xmx_mb_from_flags(&spec.jvm_flags).unwrap_or(4096);
        analyze_crash_session(
            &spec.instance_dir,
            Some(&spec.log_file),
            exit_code,
            launch_instant,
            host_ram_mb,
            current_xmx_mb,
        )
    } else {
        None
    };

    natives_guard.cleanup();

    Ok(SuperviseResult {
        natives_dir,
        natives_ms,
        game_session_ms,
        exit_code,
        abnormal_exit,
        vulkan_crash_detected,
        crash_diagnosis,
    })
}

/// Result of checking host available physical RAM against an instance's `-Xmx` allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RamSafetyCheck {
    pub allocated_xmx_mb: u32,
    pub available_ram_mb: u64,
    pub is_low_ram: bool,
    pub safe_clamp_mb: u32,
    pub warning_message: Option<String>,
}

/// Pure pre-launch RAM safety evaluation: warns when host available physical RAM is below
/// `allocated_xmx_mb` and computes a safe `-Xmx` clamp value (preserving ~512 MB for OS headroom,
/// floored at 1024 MB and aligned to 256 MB increments when possible).
pub fn check_host_free_ram(allocated_xmx_mb: u32, available_ram_mb: u64) -> RamSafetyCheck {
    let is_low_ram = allocated_xmx_mb > 0 && available_ram_mb < allocated_xmx_mb as u64;
    let safe_clamp_mb = if is_low_ram {
        let headroom = available_ram_mb.saturating_sub(512);
        let aligned = (headroom / 256) * 256;
        aligned.clamp(1024, allocated_xmx_mb as u64) as u32
    } else {
        allocated_xmx_mb
    };
    let warning_message = if is_low_ram {
        Some(format!(
            "Low host RAM: {available_ram_mb} MB free, but this instance requests {allocated_xmx_mb} MB (-Xmx). Clamp to {safe_clamp_mb} MB to prevent swap thrashing or OOM."
        ))
    } else {
        None
    };
    RamSafetyCheck {
        allocated_xmx_mb,
        available_ram_mb,
        is_low_ram,
        safe_clamp_mb,
        warning_message,
    }
}

/// Checks live available physical RAM against the effective `-Xmx` that `instance_id`
/// would allocate on launch.
pub fn check_instance_ram_safety(
    layout: &DataLayout,
    instance_id: &str,
    profile_kind: LaunchProfileKind,
    use_zgc: bool,
) -> RamSafetyCheck {
    let available_ram_mb = deostone_probe::probe_available_ram_mb();
    let meta = crate::instances::load_instance(layout, instance_id).ok();
    let allocated_xmx_mb = if let Some(override_mb) = meta.as_ref().and_then(|m| m.heap_override_mb)
    {
        override_mb.clamp(512, 32768)
    } else {
        let mc_version = meta
            .as_ref()
            .map(|m| m.mc_version.as_str())
            .unwrap_or("1.8.9");
        let loader = meta
            .as_ref()
            .map(|m| m.loader)
            .unwrap_or(crate::instances::ModLoader::Ornithe);
        let jdk_major = crate::runtime::select_required_java_major(None, mc_version, loader);
        let hw = deostone_probe::probe_system();
        let prof = deostone_probe::generate_profile(
            hw.clone(),
            deostone_probe::ProfileConfig { jdk_major },
        );
        let flags = if deostone_probe::is_mc_26_1_or_newer(mc_version) && jdk_major >= 25 {
            deostone_probe::generate_modern_java25_jvm_profile(
                &hw, jdk_major, mc_version, false, true,
            )
            .flags
        } else if use_zgc && profile_kind == LaunchProfileKind::Performance {
            prof.optional_zgc
                .as_ref()
                .map(|z| z.flags.clone())
                .unwrap_or(prof.jvm.flags)
        } else {
            prof.jvm.flags
        };
        extract_xmx_mb_from_flags(&flags).unwrap_or(2048)
    };
    check_host_free_ram(allocated_xmx_mb, available_ram_mb)
}

fn apply_heap_override_mb(flags: &mut Vec<String>, target_mb: u32) {
    let clamped_mb = target_mb.clamp(512, 32768);
    let mut saw_xmx = false;
    for flag in flags.iter_mut() {
        if flag.starts_with("-Xmx") {
            *flag = format!("-Xmx{clamped_mb}M");
            saw_xmx = true;
        } else if let Some(xms_mb) = parse_jvm_mem_flag(flag, "-Xms") {
            if xms_mb > clamped_mb {
                *flag = format!("-Xms{clamped_mb}M");
            }
        }
    }
    if !saw_xmx {
        flags.push(format!("-Xmx{clamped_mb}M"));
    }
}

fn extract_xmx_mb_from_flags(flags: &[String]) -> Option<u32> {
    flags
        .iter()
        .rev()
        .find_map(|f| parse_jvm_mem_flag(f, "-Xmx"))
}

fn parse_jvm_mem_flag(flag: &str, prefix: &str) -> Option<u32> {
    let rest = flag.strip_prefix(prefix)?;
    if rest.is_empty() {
        return None;
    }
    let last = rest.chars().last()?;
    if last == 'G' || last == 'g' {
        let val: u32 = rest[..rest.len() - 1].parse().ok()?;
        Some(val.saturating_mul(1024))
    } else if last == 'M' || last == 'm' {
        rest[..rest.len() - 1].parse().ok()
    } else {
        None
    }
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

/// Returns `true` when the launch should arm the Vulkan crash watchdog.
/// - On MC `>=26.4` (where Mojang removed automatic Vulkan-to-OpenGL crash fallback), any launch
///   using `default` (`Auto`) or `prefer_vulkan` (`Vulkan`) without an OpenGL pin is eligible.
/// - On MC `26.3`, launches routed to `Vulkan` are eligible.
pub fn is_vulkan_watchdog_eligible(
    mc_version: &str,
    graphics_backend: Option<GraphicsBackend>,
    api_override: GraphicsApiOverride,
    shaders_pinned: bool,
) -> bool {
    let Some(minor) = parse_mc_26_minor(mc_version) else {
        return false;
    };
    if minor >= 4 {
        api_override != GraphicsApiOverride::OpenGL && !shaders_pinned
    } else if minor >= 3 {
        graphics_backend == Some(GraphicsBackend::Vulkan)
    } else {
        false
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

/// Formats direct-connect / quick-play CLI arguments for modern (`1.20+`/`26.x`) or legacy (`< 1.20`) Minecraft.
pub fn build_quick_play_args(mc_version: &str, server: Option<&str>) -> Vec<String> {
    let target = server
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| QuickPlayTarget::Multiplayer {
            address: s.to_string(),
        });
    build_quick_play_target_args(mc_version, target.as_ref())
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

fn count_active_mod_jars(instance_dir: &Path) -> usize {
    let mods_dir = instance_dir.join("mods");
    let Ok(entries) = fs::read_dir(mods_dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| {
                        let lower = n.to_ascii_lowercase();
                        lower.ends_with(".jar") && !lower.ends_with(".disabled")
                    })
        })
        .count()
}

/// Applies Linux-specific display driver environment overrides.
/// Leaves `SDL_VIDEO_DRIVER` unset by default; sets `SDL_VIDEO_DRIVER=x11` only when `force_x11` is `true`.
pub fn apply_linux_launch_env(env_vars: &mut BTreeMap<String, String>, force_x11: bool) {
    if force_x11 {
        env_vars.insert("SDL_VIDEO_DRIVER".to_string(), "x11".to_string());
    }
}

/// Searches `$PATH` for the `gamemoderun` binary on Linux.
pub fn find_gamemoderun_binary() -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("gamemoderun");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Wraps a command invocation with `gamemoderun <program> <args...>`.
pub fn wrap_command_with_gamemode(
    gamemoderun: &Path,
    program: &Path,
    args: &[String],
) -> (PathBuf, Vec<String>) {
    let mut wrapped_args = Vec::with_capacity(args.len() + 1);
    wrapped_args.push(program.to_string_lossy().into_owned());
    wrapped_args.extend(args.iter().cloned());
    (gamemoderun.to_path_buf(), wrapped_args)
}

#[cfg(windows)]
fn apply_windows_process_tuning(child: &std::process::Child) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    const PROCESS_POWER_THROTTLING: u32 = 4;
    const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
    const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;
    const PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION: u32 = 0x4;

    #[repr(C)]
    struct ProcessPowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }

    unsafe extern "system" {
        fn SetPriorityClass(h_process: *mut std::ffi::c_void, dw_priority_class: u32) -> i32;
        fn SetProcessInformation(
            h_process: *mut std::ffi::c_void,
            process_information_class: u32,
            process_information: *const std::ffi::c_void,
            process_information_size: u32,
        ) -> i32;
    }

    let handle = child.as_raw_handle().cast::<std::ffi::c_void>();

    // Explicitly apply ABOVE_NORMAL_PRIORITY_CLASS (never HIGH or REALTIME).
    let prio_ok = unsafe { SetPriorityClass(handle, ABOVE_NORMAL_PRIORITY_CLASS) };
    if prio_ok == 0 {
        return Err(std::io::Error::last_os_error());
    }

    // Disable EcoQoS and timer resolution throttling (StateMask MUST be 0).
    let full_state = ProcessPowerThrottlingState {
        version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        state_mask: 0,
    };
    let ok = unsafe {
        SetProcessInformation(
            handle,
            PROCESS_POWER_THROTTLING,
            (&raw const full_state).cast(),
            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
        )
    };
    if ok == 0 {
        // Fallback for older Windows 10 builds that predate IGNORE_TIMER_RESOLUTION (0x4).
        let fallback_state = ProcessPowerThrottlingState {
            version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            state_mask: 0,
        };
        let fallback_ok = unsafe {
            SetProcessInformation(
                handle,
                PROCESS_POWER_THROTTLING,
                (&raw const fallback_state).cast(),
                std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
            )
        };
        if fallback_ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spawn_and_supervise(
    java_bin: &Path,
    args: &[String],
    game_dir: &Path,
    data_root: &Path,
    enable_sandbox: bool,
    enable_gamemode: bool,
    enable_mangohud: bool,
    graphics_backend: Option<GraphicsBackend>,
    shared_pools: SharedPoolsConfig,
    env_vars: &BTreeMap<String, String>,
    env_removals: &[String],
    preflight_notes: &[String],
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

    if !preflight_notes.is_empty() {
        if let Ok(mut writer) = shared_log.lock() {
            for note in preflight_notes {
                let _ = writeln!(writer, "{note}");
            }
        }
    }

    let effective_java_bin = prefer_javaw_on_windows(java_bin);
    let sandbox_ctx = SandboxContext::from_env_with_pools(game_dir, data_root, shared_pools);
    let prepared_cmd = prepare_sandbox_command(
        &sandbox_ctx,
        enable_sandbox,
        &effective_java_bin,
        args,
        env_vars,
    )?;
    if let Some(ref note) = prepared_cmd.log_note {
        if let Ok(mut writer) = shared_log.lock() {
            let _ = writeln!(writer, "{note}");
        }
    }

    #[allow(unused_mut)]
    let (mut launch_program, mut launch_args, mut launch_env) = (
        prepared_cmd.program.clone(),
        prepared_cmd.args.clone(),
        prepared_cmd.env_overrides.clone(),
    );

    #[cfg(target_os = "linux")]
    {
        if enable_mangohud {
            let vulkan_active = crate::linux_preflight::is_vulkan_instance(
                graphics_backend,
                &game_dir.join("mods"),
            );
            let mangohud_bin = crate::linux_preflight::find_binary_on_path("mangohud");
            let (prog, mh_args, mh_note) = crate::linux_preflight::apply_mangohud_plan(
                true,
                vulkan_active,
                mangohud_bin.as_deref(),
                launch_program,
                launch_args,
                &mut launch_env,
            );
            launch_program = prog;
            launch_args = mh_args;
            if let Some(note) = mh_note {
                if let Ok(mut writer) = shared_log.lock() {
                    let _ = writeln!(writer, "{note}");
                }
            }
        }

        let ananicy_active = crate::linux_preflight::detect_ananicy_cpp_active();
        let gm_bin = find_gamemoderun_binary();
        let (gm_selected, gm_note) = crate::linux_preflight::resolve_gamemode_plan(
            enable_gamemode,
            ananicy_active,
            gm_bin.as_deref(),
        );
        if let Some(gamemoderun) = gm_selected {
            let (prog, wrapped) =
                wrap_command_with_gamemode(&gamemoderun, &launch_program, &launch_args);
            launch_program = prog;
            launch_args = wrapped;
        }
        if let Some(note) = gm_note {
            if let Ok(mut writer) = shared_log.lock() {
                let _ = writeln!(writer, "{note}");
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (enable_gamemode, enable_mangohud, graphics_backend);

    let mut cmd = Command::new(&launch_program);
    cmd.args(&launch_args)
        .current_dir(game_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in env_removals {
        cmd.env_remove(key);
    }
    cmd.envs(&launch_env);
    crate::linux_preflight::apply_unix_sigpipe_default(&mut cmd);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        prepared_cmd.cleanup();
        LaunchError::io(format!("failed to spawn {}", launch_program.display()), e)
    })?;

    #[cfg(windows)]
    if let Err(err) = apply_windows_process_tuning(&child) {
        if let Ok(mut writer) = shared_log.lock() {
            let _ = writeln!(
                writer,
                "[deostone] Warning: failed to apply Windows priority/power throttling tuning: {err}"
            );
        }
    }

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
