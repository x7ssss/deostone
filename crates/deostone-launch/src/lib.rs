pub mod auth;
pub mod backups;
pub mod bisect;
pub mod config;
pub mod crash_analyzer;
pub mod curseforge;
pub mod downloader;
pub mod error;
pub mod fabric;
pub mod forge;
pub mod instances;
pub mod java;
pub mod launcher;
pub mod linux_preflight;
pub mod manifest;
pub mod migrator;
pub mod mod_manager;
pub mod mods;
pub mod mods_lock;
pub mod mrpack;
pub mod natives;
pub mod options;
pub mod ornithe;
pub mod pools;
pub mod probe_cache;
pub mod progress;
pub mod quick_play;
pub mod remote_pack;
pub mod runtime;
pub mod sandbox;
pub mod screenshots;
pub mod security;
pub mod servers_nbt;
pub mod settings_sync;
pub mod skins;
pub mod updater;
pub mod world_backups;
pub mod worlds;

pub use auth::{
    AccountKind, AccountsStore, AuthRefreshOutcome, DeviceCodeResponse, MSA_CLIENT_ID_ENV,
    MinecraftAuthSession, MsaTokenResponse, SavedAccount, accounts_path, complete_msa_to_minecraft,
    ensure_valid_minecraft_session, ensure_valid_minecraft_session_blocking,
    ensure_valid_minecraft_session_with_offline_fallback,
    ensure_valid_minecraft_session_with_offline_fallback_blocking, format_dashed_uuid,
    is_network_offline_error, load_accounts, map_xsts_error, msa_http_client, offline_player_uuid,
    poll_device_code_token, redact_game_args, refresh_msa_token, request_device_code,
    resolve_msa_client_id, save_accounts,
};
pub use bisect::{
    BISECT_STATE_REL_PATH, BisectOutcome, BisectPhase, BisectState, FabricModGraph, FabricModInfo,
    bisect_state_path, cancel_and_restore_bisect, canonical_jar_filename,
    finish_bisect_keep_culprit_disabled, has_active_bisect, load_bisect_state,
    parse_fabric_mod_jar, parse_fabric_mod_json_str, record_bisect_result, save_bisect_state,
    start_bisect, start_second_pass_bisect,
};
pub use backups::{
    BackupInfo, DEFAULT_BACKUP_RETENTION, create_backup, create_backup_in_dir,
    create_backup_in_layout, instance_backups_dir, list_backups, list_backups_in_dir,
    restore_backup, restore_backup_in_dir, validate_backup_entry_path,
};
pub use config::{
    DEFAULT_UI_SCALE, DeostoneConfig, SettingsSyncConfig, SharedPoolsConfig, UI_SCALE_PRESETS,
    config_path, load_config, normalize_ui_scale, save_config,
};
pub use crash_analyzer::{
    CrashDiagnosis, CrashFix, CrashKind, CrashTier, HS_ERR_MAX_BYTES, LOG_HEAD_BYTES,
    LOG_TAIL_BYTES, ModIndex, analyze_crash_inputs, analyze_crash_logs, analyze_crash_session,
    analyze_crash_text, apply_crash_fix, has_fresh_hs_err_log, is_abnormal_exit, is_file_fresh,
    options_started_cleanly_is_false, read_bounded_head, read_bounded_head_tail,
    redact_log_for_sharing, upload_to_mclogs,
};
pub use curseforge::{
    BlockedCurseForgeDownload, CF_API_KEY_ENV, CF_RELATION_INCOMPATIBLE, CF_RELATION_REQUIRED,
    CURSEFORGE_API_BASE, CURSEFORGE_CONSOLE_URL, CURSEFORGE_MINECRAFT_GAME_ID,
    CURSEFORGE_MODS_CLASS_ID, CurseForgeDependency, CurseForgeFile, CurseForgeHash,
    CurseForgeInstallOutcome, CurseForgeSearchMod, check_curseforge_mod_updates,
    curseforge_loader_type, curseforge_manual_download_url, curseforge_release_type_str,
    fetch_curseforge_mod, fetch_curseforge_mod_files, find_incompatible_curseforge_mod,
    install_curseforge_mod, parse_curseforge_files_response, parse_curseforge_search_response,
    poll_and_import_curseforge_download, resolve_curseforge_api_key, save_curseforge_api_key,
    search_curseforge_mods, select_best_curseforge_file, try_import_downloaded_curseforge_file,
    user_downloads_dir,
};
pub use downloader::{
    DataLayout, LoaderOverlay, OverlayLibrary, PORTABLE_DATA_DIR, PORTABLE_MARKER_FILE,
    PreparedVersion, build_maven_candidate_urls, canonicalize_clean_path,
    fetch_quick_pick_versions, load_cached_quick_pick_versions, maven_coord_identity,
    merge_overlay_into_version, prepare_version, resolve_data_root_with_exe,
    resolve_vanilla_version_json,
};
pub use error::{LaunchError, Result};
pub use fabric::{
    FabricLoaderListing, FabricLoaderVersion, MODERN_FABRIC_PERF_MODS, MODERN_NEOFORGE_PERF_MODS,
    MODERN_QUILT_PERF_MODS, ensure_modern_fabric_performance_mods,
    ensure_modern_neoforge_performance_mods, ensure_modern_quilt_performance_mods,
    fabric_v2_loader_list_url, fabric_v2_profile_json_url, quilt_v3_loader_list_url,
    quilt_v3_profile_json_url, resolve_fabric_overlay, resolve_quilt_overlay,
    select_fabric_loader_version, select_quilt_loader_version,
};
pub use forge::{
    InstallProfileJson, LegacyInstallBlock, forge_installer_url, forge_metadata_url,
    maven_coord_with_ext_to_path, neoforge_installer_url, neoforge_metadata_url,
    parse_legacy_forge_overlay_from_profile, parse_maven_metadata_versions,
    parse_neoforge_mc_version, resolve_neoforge_or_forge_overlay, rewrite_legacy_forge_maven_url,
    select_latest_forge_version, select_latest_neoforge_version,
};
pub use instances::{
    CLIENT_ONLY_SERVER_EXPORT_MODS, DEFAULT_INSTANCE_ID, DEFAULT_MAX_BACKUP_BYTES,
    DEFAULT_MAX_BACKUPS_PER_WORLD, GraphicsApiOverride, InstanceMetadata,
    MinecraftImportSummary, ModLoader, ServerExportSummary, SmpServerExportSummary, UpdateChannel,
    add_instance_playtime, available_loaders_for_version, clear_server_resource_pack_cache,
    clear_server_resource_pack_cache_in_dir, clone_instance, create_instance,
    create_instance_with_loader_version, default_minecraft_dir, delete_instance,
    ensure_default_and_migrate, export_local_server, export_local_server_in_dir,
    export_smp_server, export_smp_server_for_instance,
    find_optifine_mod_jar, format_playtime, import_from_default_minecraft,
    import_from_minecraft_dir, install_local_optifine_jar, instance_meta_path,
    is_client_only_mod_filename, is_legacy_optifine_eligible, is_legacy_optifine_mc_version,
    is_legacy_pre_1_14_mc_version, is_mod_locked, list_instances, load_instance,
    normalize_mod_lock_key,
    recommended_loader_for_version, sanitize_instance_id, save_instance_metadata,
    seed_instance_from_template, set_instance_bundle_deostone_client,
    set_instance_bundle_deostone_client_in_layout, set_instance_remote_pack_url,
    set_instance_remote_pack_url_in_layout, set_instance_update_channel,
    set_instance_update_channel_in_layout,
};
pub use java::{
    JavaRuntime, JvmFlagCache, extract_probed_gc_header_flags, filter_supported_jvm_flags_cached,
    flag_cache_path, is_jvm_flag_output_supported, load_jvm_flag_cache, parse_java_major_version,
    resolve_java, save_jvm_flag_cache, strip_compact_object_headers_if_unsupported,
};
pub use launcher::{
    LaunchOutcome, LaunchProfileKind, LaunchRequest, LaunchSpec, LaunchTimings, RamSafetyCheck,
    SuperviseResult, apply_linux_launch_env, build_quick_play_args, build_vanilla_optifine_overlay,
    check_host_free_ram, check_instance_ram_safety, evaluate_game_args_for_os,
    evaluate_vulkan_watchdog, find_gamemoderun_binary,
    is_vulkan_crash_log_line, is_vulkan_watchdog_eligible, java4shell_mitigation_flags,
    launch_minecraft, launch_minecraft_blocking, launch_minecraft_with_progress,
    prepare_launch_spec, prepare_launch_spec_blocking, supervise_launch_spec,
    wrap_command_with_gamemode,
};
pub use linux_preflight::{
    AlsoftDriver, DetectedLinuxGpu, LinuxRuntimeState, SYSTEM_OPENAL_PATHS, ThpSysfsConfig,
    apply_linux_display_env, apply_linux_gpu_preference_env, apply_linux_malloc_arena_cap,
    apply_linux_openal_args_and_env, apply_linux_thp_flags, apply_mangohud_plan,
    apply_unix_sigpipe_default, apply_version_gated_zgc_flags, check_legacy_wayland_xrandr,
    detect_ananicy_cpp_active, detect_linux_runtime_state, detect_system_openal_lib,
    enumerate_linux_gpus, enumerate_linux_gpus_from_drm_dir, find_binary_on_path, is_bwrap_usable,
    is_legacy_pre_1_13_mc_version, is_running_in_flatpak, is_vulkan_instance,
    is_wayland_session_env, parse_sched_ext_info, parse_sysfs_bracketed_value,
    probe_bwrap_capability, read_linux_thp_config, resolve_gamemode_plan, should_enable_thp,
    user_alsoftrc_exists,
};
pub use mod_manager::{
    ContentKind, FABRIC_API_MODRINTH_ID, InstallModOutcome, InstalledMod, MOD_MANIFEST_FILE,
    MODRINTH_SEARCH_FACETS, MODRINTH_USER_AGENT, ModManifest, ModManifestEntry, ModOrigin,
    ModSide, ModUpdateInfo,
    ModrinthDependency, ModrinthDetailedVersion, ModrinthSearchHit, RecommendedMod,
    ShaderInstallOutcome, build_modrinth_content_search_facets, build_modrinth_content_search_url,
    build_modrinth_search_facets, build_modrinth_search_url, check_mod_updates,
    check_mod_updates_with_policy, check_unified_mod_updates,
    classify_fabric_mod_json_environment, classify_mod_jar_fabric_environment,
    classify_mod_jar_side, classify_modrinth_sides, delete_content_file, delete_mod,
    ensure_fabric_api_for_bundled_client, find_incompatible_installed_mod, get_recommended_mods,
    has_iris_installed, import_local_mod_jars, install_content, install_content_with_channel,
    install_mod,
    install_mod_with_channel, install_shader_with_iris_setup, is_core_mod_filename,
    is_fabric_api_present, is_iris_1_12_or_newer, is_iris_filename,
    is_managed_deostone_client_filename, is_modern_iris_eligible,
    is_opengl_only_iris_for_26_3, load_mod_manifest, mod_manifest_key,
    parse_batch_update_response, parse_batch_update_response_with_policy, save_mod_manifest,
    scan_installed_content, scan_installed_mods, search_modrinth_content, search_mods,
    select_latest_modrinth_content_version, set_mod_origin, toggle_content_file, toggle_mod,
    toggle_mod_lock, toggle_mod_lock_in_layout, toggle_mod_origin, update_all_mods, update_mod,
    update_mod_from_info, filter_unpinned_mod_updates,
};
pub use mods::{
    DeostoneClientFlavor, ModSelection, ModrinthFile, ModrinthVersion, OPTIONAL_MOD_SLUGS,
    PERFORMANCE_MOD_SLUGS, REQUIRED_PERFORMANCE_MODS, build_mod_plan, build_mod_plan_with_rescue,
    build_modrinth_project_versions_url, default_deostone_client_modern_search_dirs,
    default_deostone_client_search_dirs, deostone_client_flavor_for, disable_mod_jars,
    ensure_performance_mods, ensure_performance_mods_for_profile,
    ensure_performance_mods_with_selection, find_newest_deostone_client_jar,
    find_newest_deostone_client_modern_jar, is_mc_26_3_or_newer, is_mc_26_4_or_newer,
    remove_managed_deostone_client_mod, select_latest_modrinth_version,
    select_latest_modrinth_version_with_channel, sha256_hex, sha512_hex,
    supports_bundled_deostone_client, sweep_stale_bundled_client_jars,
    sync_bundled_deostone_client, sync_bundled_deostone_client_with_search_dirs,
    sync_local_deostone_client_mod, sync_local_deostone_client_modern_mod,
};
pub use mods_lock::{
    MODS_LOCK_REL_PATH, ModLockEntry, ModsLockFile, classify_instance_library_mods,
    effective_pinned_mod_keys, load_mods_lock, mods_lock_path, parse_mods_lock_toml,
    save_mods_lock, serialize_mods_lock_toml, toggle_mod_pin,
};
pub use mrpack::{
    ExportCandidateFile, MrpackEnv, MrpackExportSummary, MrpackFile, MrpackImportSummary,
    MrpackIndex, PACK_BASELINE_FILENAME, PackBaseline, UpdateSummary, build_mrpack_export_plan,
    export_mrpack, import_mrpack, load_pack_baseline, parse_mrpack_index,
    resolve_mrpack_loader_and_mc, save_pack_baseline, should_include_mrpack_file,
    update_instance_from_mrpack, update_instance_from_mrpack_in_layout, validate_mrpack_rel_path,
};
pub use manifest::{FALLBACK_QUICK_PICK_VERSIONS, build_quick_pick_versions};
pub use migrator::{
    MigrationMode, MigrationPlan, MigrationResult, ModMigrationBucket, ModMigrationEntry,
    ScannedMigrationMod, disable_unmigrated_mod, disabled_jar_filename, execute_instance_migration,
    is_deostone_managed_client_jar, parse_migration_batch_response, plan_instance_migration,
    scan_mods_for_migration,
};
pub use natives::{SPLIT_NATIVE_SUBDIRS, ensure_split_native_subdirs};
pub use options::{
    ModConfigTuneReport, apply_vram_guard_clamp, apply_vram_guard_clamps, c2me_worker_threads,
    detect_iris_shaders_pinned_opengl, detect_iris_vulkan_capable, detect_vulkan_shaders_active,
    ensure_immediatelyfast_intel_fix, has_shaderpacks_present, is_c2me_installed,
    is_sodium_installed, merge_c2me_toml_content, merge_colon_kv_content, merge_instance_options,
    merge_instance_options_full, merge_instance_options_with_override,
    merge_instance_options_with_override_and_probe, merge_minecraft_options, merge_options_file,
    merge_sodium_options_json, read_graphics_api_preference, read_options_kv,
    resolve_vram_guard_clamp, should_apply_vram_guard, sodium_chunk_builder_threads,
    sodium_cpu_render_ahead_limit, sync_graphics_api_from_options, tune_instance_mod_configs,
};
pub use ornithe::{
    BRIGADIER_COORD, FASTUTIL_COORD, OrnitheLoaderListing, OrnitheLoaderVersion,
    ensure_brigadier_in_overlay, ensure_ornithe_required_libraries, ornithe_v3_libraries_url,
    ornithe_v3_loader_list_url, ornithe_v3_profile_json_url, resolve_ornithe_overlay,
    select_ornithe_loader_version,
};
pub use pools::{
    CowCopyLatch, LinkStrategy, PoolIndex, PoolIngestCacheEntry, PoolKind, PoolMaterializeReport,
    PoolSessionGuard, PoolSyncReport, SAFE_DELETE_MAX_ATTEMPTS, SAFE_DELETE_RETRY_DELAY,
    copy_dir_cow, copy_dir_cow_with_probe, gc_unreferenced_blobs, has_active_child_processes,
    has_active_session_for_account, ingest_zip_into_pool, instance_shader_overlay_upper,
    instance_shader_overlay_work, is_poolable_zip_filename, is_reflink_unsupported_error,
    load_pool_index, migrate_local_files_into_pool_no_overwrite, pool_active_sessions_dir,
    pool_blob_path, pool_blobs_dir, pool_index_path, pool_kind_dir, pool_root_dir,
    pool_screenshots_dir, prepare_instance_pools, safe_remove_instance_dir, save_pool_index,
    sync_all_instances_to_pool, validate_bwrap_pool_mount_paths, validate_no_symlink_components,
    verified_copy_blob,
};
#[cfg(windows)]
pub use pools::{
    link_dir_junction_windows, link_screenshots_dir_windows, link_zip_blob_windows,
};
pub use probe_cache::{
    GL_PROBE_TIMEOUT, ProbeCache, gpu_cache_key, load_probe_cache, probe_cache_path,
    probe_graphics_cached, run_gl_probe_isolated, save_probe_cache,
};
pub use progress::{LaunchProgress, ProgressCallback};
pub use quick_play::{
    QUICK_PLAY_LOG_REL_PATH, QuickPlayResumeEntry, QuickPlayServer, QuickPlayTarget,
    QuickPlayTargets, QuickPlayWorld, build_quick_play_target_args, enumerate_quick_play_targets,
    is_quick_play_modern_version, read_level_dat_metadata, read_multiplayer_servers,
    read_quick_play_resume_last, read_singleplayer_worlds, split_legacy_server_host_port,
    supports_singleplayer_quick_play,
};
pub use runtime::{
    TEMURIN_LTS_MAJOR, adoptium_temurin_url, ensure_java_runtime, ensure_java_runtime_for_major,
    find_runtime_java_bin, map_adoptium_target, select_required_java_major,
};
pub use sandbox::{
    PreparedSandboxCommand, SandboxContext, build_bwrap_args, build_bwrap_args_checked,
    build_seatbelt_profile, build_windows_sandbox_env, find_bwrap_binary,
    prepare_linux_sandbox_command, prepare_sandbox_command,
};
pub use remote_pack::{
    ConfigOverwritePolicy, ExportPackReport, REMOTE_PACK_FILENAME, RemotePackConfig,
    RemotePackManifest, RemotePackMod, RemotePackSyncReport, apply_remote_pack_manifest,
    export_smp_pack_manifest, parse_remote_pack_manifest, sync_remote_pack,
    sync_remote_pack_with_timeout, validate_pack_config_relative_path, validate_pack_mod_filename,
};
pub use screenshots::{
    ScreenshotEntry, copy_png_to_clipboard, copy_screenshot_to_clipboard, delete_screenshot,
    list_screenshots, list_screenshots_in_dir, rename_screenshot,
};
pub use security::{
    MalwareAdvisoryEntry, MalwareAdvisoryList, ModScanReport, compute_file_sha256,
    embedded_malware_advisories, load_malware_advisories, malware_hashes_path,
    scan_instance_mods_integrity, scan_mods_dir_with_advisories,
};
pub use servers_nbt::{
    NbtValue, ServerNbtEntry, decode_java_mutf8, encode_java_mutf8, encode_nbt_root,
    encode_servers_dat_bytes, merge_server_lists, normalize_server_ip, parse_nbt_root,
    parse_servers_dat_bytes, read_servers_dat, write_servers_dat_atomic,
};
pub use settings_sync::{
    GlobalSyncProfile, InputEra, InstanceSyncBaseline, SeedSyncSummary, SyncCategory,
    SyncLockGuard, SyncPullReport, SyncPushOutcome, SyncTier, canonicalize_option,
    category_enabled, classify_options_key, detect_mass_vanilla_reset, format_canonical_fov,
    format_fov_for_version, format_keybind_for_version, format_lang_for_version,
    format_menu_blur_for_version, format_option_for_version, global_lock_path,
    global_profile_path, global_servers_path, instance_baseline_path,
    is_legacy_lang_casing_version, is_legacy_lwjgl2_version, is_mc_26_3_or_newer_sync,
    is_raw_numeric_key_token, load_global_profile, load_instance_baseline, lwjgl2_to_modern_key,
    modern_key_to_lwjgl2, normalize_lang_canonical, parse_fov_to_canonical_degrees,
    parse_keybind_to_canonical, parse_menu_blur_to_canonical, post_exit_push_sync,
    pre_launch_pull_sync, save_global_profile, save_instance_baseline, seed_sync_from_instance,
    sync_profiles_dir, write_text_atomic_with_bak,
};
pub use skins::{
    AccountSkinProfileCache, CAPE_HIDDEN_SENTINEL, CapeSyncAction, DesiredCapeState,
    MAX_SKIN_FILE_BYTES, MojangCape, PREVIEW_LOGICAL_HEIGHT, PREVIEW_LOGICAL_WIDTH, SkinCapeDelta,
    SkinEntry, SkinLibraryIndex, SkinPreviewRgba, SkinProfileCacheStore, SkinSyncOutcome,
    SkinVariant, ValidatedSkinPng, build_skin_upload_multipart_body, compose_skin_preview_2d_rgba,
    compute_skin_cape_delta, delete_skin, fetch_and_cache_mojang_profile, import_skin_png,
    import_skin_png_bytes, load_skin_index, load_skin_profile_cache, normalize_account_uuid,
    parse_desired_cape, render_default_skin_placeholder_rgba, render_saved_skin_preview_2d_rgba,
    render_skin_preview_2d_rgba, save_skin_index, save_skin_profile_cache, set_skin_variant,
    skin_png_path, skin_profile_cache_path, skins_dir, skins_index_path,
    sync_instance_skin_and_cape_pre_launch, validate_skin_png,
};
pub use updater::{
    DEFAULT_GITHUB_REPO_SLUG, ReleaseUpdateInfo, UPDATE_CHECK_TIMEOUT,
    check_github_release_update, github_latest_release_url, is_newer_version, parse_semver,
};
pub use world_backups::{
    WORLD_BACKUP_MANIFEST_FILE, WORLD_BACKUP_ZSTD_LEVEL, WorldBackupManifest,
    WorldBackupManifestEntry, WorldBackupReport, WorldBackupStats, WorldFingerprint,
    backup_instance_worlds, backup_single_world, backup_world_to_tar_zst, compute_world_fingerprint,
    format_backup_bytes, instance_world_backups_dir, is_world_session_locked,
    load_world_backup_manifest, prune_world_backups, save_world_backup_manifest,
    world_backup_manifest_path, world_backup_stats,
};
pub use worlds::{
    InspectedWorld, LevelDatMetadata, ScannedWorld, WorldImportResult, WorldVersionAssessment,
    WorldVersionRelation, assess_world_import_version, compare_mc_versions, format_game_type,
    format_world_modified_age, format_world_size, import_world, import_world_in_layout,
    import_world_with_confirmation, inspect_level_dat, parse_level_dat_bytes,
    resolve_collision_safe_world_name, scan_importable_worlds, scan_importable_worlds_in_layout,
    scan_instance_worlds,
};
