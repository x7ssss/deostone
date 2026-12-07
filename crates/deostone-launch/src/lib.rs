pub mod auth;
pub mod backups;
pub mod config;
pub mod crash_analyzer;
pub mod downloader;
pub mod error;
pub mod fabric;
pub mod forge;
pub mod instances;
pub mod java;
pub mod launcher;
pub mod manifest;
pub mod mod_manager;
pub mod mods;
pub mod mrpack;
pub mod natives;
pub mod options;
pub mod ornithe;
pub mod probe_cache;
pub mod progress;
pub mod runtime;
pub mod sandbox;
pub mod screenshots;
pub mod security;
pub mod updater;

pub use auth::{
    AccountKind, AccountsStore, DeviceCodeResponse, MSA_CLIENT_ID_ENV, MinecraftAuthSession,
    MsaTokenResponse, SavedAccount, accounts_path, complete_msa_to_minecraft,
    ensure_valid_minecraft_session, ensure_valid_minecraft_session_blocking, format_dashed_uuid,
    load_accounts, map_xsts_error, msa_http_client, offline_player_uuid, poll_device_code_token,
    redact_game_args, refresh_msa_token, request_device_code, resolve_msa_client_id,
    save_accounts,
};
pub use backups::{
    BackupInfo, DEFAULT_BACKUP_RETENTION, create_backup, create_backup_in_dir,
    create_backup_in_layout, instance_backups_dir, list_backups, list_backups_in_dir,
    restore_backup, restore_backup_in_dir, validate_backup_entry_path,
};
pub use config::{DeostoneConfig, config_path, load_config, save_config};
pub use crash_analyzer::{
    CrashDiagnosis, CrashKind, analyze_crash_logs, analyze_crash_text, redact_log_for_sharing,
    upload_to_mclogs,
};
pub use downloader::{
    DataLayout, LoaderOverlay, OverlayLibrary, PORTABLE_DATA_DIR, PORTABLE_MARKER_FILE,
    PreparedVersion, build_maven_candidate_urls, canonicalize_clean_path, maven_coord_identity,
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
    CLIENT_ONLY_SERVER_EXPORT_MODS, DEFAULT_INSTANCE_ID, GraphicsApiOverride, InstanceMetadata,
    MinecraftImportSummary, ModLoader, ServerExportSummary, UpdateChannel, add_instance_playtime,
    available_loaders_for_version, clear_server_resource_pack_cache,
    clear_server_resource_pack_cache_in_dir, clone_instance, create_instance,
    create_instance_with_loader_version, default_minecraft_dir, delete_instance,
    ensure_default_and_migrate, export_local_server, export_local_server_in_dir,
    find_optifine_mod_jar, format_playtime, import_from_default_minecraft,
    import_from_minecraft_dir, install_local_optifine_jar, instance_meta_path,
    is_client_only_mod_filename, is_legacy_optifine_eligible, is_legacy_optifine_mc_version,
    is_mod_locked, list_instances, load_instance, normalize_mod_lock_key,
    recommended_loader_for_version, sanitize_instance_id, save_instance_metadata,
    set_instance_update_channel, set_instance_update_channel_in_layout,
};
pub use java::{
    JavaRuntime, JvmFlagCache, extract_probed_gc_header_flags, filter_supported_jvm_flags_cached,
    flag_cache_path, is_jvm_flag_output_supported, load_jvm_flag_cache, parse_java_major_version,
    resolve_java, save_jvm_flag_cache, strip_compact_object_headers_if_unsupported,
};
pub use launcher::{
    LaunchOutcome, LaunchProfileKind, LaunchRequest, LaunchSpec, LaunchTimings, SuperviseResult,
    build_quick_play_args, build_vanilla_optifine_overlay, evaluate_game_args_for_os,
    evaluate_vulkan_watchdog, is_vulkan_crash_log_line, java4shell_mitigation_flags,
    launch_minecraft, launch_minecraft_blocking, launch_minecraft_with_progress,
    prepare_launch_spec, prepare_launch_spec_blocking, supervise_launch_spec,
};
pub use mod_manager::{
    ContentKind, InstallModOutcome, InstalledMod, MODRINTH_SEARCH_FACETS, MODRINTH_USER_AGENT,
    ModUpdateInfo, ModrinthDependency, ModrinthDetailedVersion, ModrinthSearchHit,
    RecommendedMod, ShaderInstallOutcome, build_modrinth_content_search_facets,
    build_modrinth_content_search_url, build_modrinth_search_facets, build_modrinth_search_url,
    check_mod_updates, check_mod_updates_with_policy, delete_content_file, delete_mod,
    get_recommended_mods, has_iris_installed, install_content, install_mod,
    install_shader_with_iris_setup, is_core_mod_filename, is_iris_filename, is_modern_iris_eligible,
    is_opengl_only_iris_for_26_3, parse_batch_update_response,
    parse_batch_update_response_with_policy, scan_installed_content, scan_installed_mods,
    search_modrinth_content, search_mods, select_latest_modrinth_content_version,
    toggle_content_file, toggle_mod, toggle_mod_lock, toggle_mod_lock_in_layout, update_all_mods,
    update_mod,
};
pub use mods::{
    ModSelection, ModrinthFile, ModrinthVersion, OPTIONAL_MOD_SLUGS, PERFORMANCE_MOD_SLUGS,
    REQUIRED_PERFORMANCE_MODS, build_mod_plan, build_mod_plan_with_rescue,
    default_deostone_client_modern_search_dirs, default_deostone_client_search_dirs,
    disable_mod_jars, ensure_performance_mods, ensure_performance_mods_for_profile,
    ensure_performance_mods_with_selection, find_newest_deostone_client_jar,
    find_newest_deostone_client_modern_jar, select_latest_modrinth_version,
    sync_local_deostone_client_mod, sync_local_deostone_client_modern_mod,
};
pub use mrpack::{
    ExportCandidateFile, MrpackEnv, MrpackExportSummary, MrpackFile, MrpackImportSummary,
    MrpackIndex, PACK_BASELINE_FILENAME, PackBaseline, UpdateSummary, build_mrpack_export_plan,
    export_mrpack, import_mrpack, load_pack_baseline, parse_mrpack_index,
    resolve_mrpack_loader_and_mc, save_pack_baseline, should_include_mrpack_file,
    update_instance_from_mrpack, update_instance_from_mrpack_in_layout, validate_mrpack_rel_path,
};
pub use natives::{SPLIT_NATIVE_SUBDIRS, ensure_split_native_subdirs};
pub use options::{
    detect_iris_shaders_pinned_opengl, ensure_immediatelyfast_intel_fix, merge_colon_kv_content,
    merge_instance_options, merge_instance_options_with_override,
    merge_instance_options_with_override_and_probe, merge_minecraft_options, merge_options_file,
};
pub use ornithe::{
    BRIGADIER_COORD, FASTUTIL_COORD, OrnitheLoaderListing, OrnitheLoaderVersion,
    ensure_brigadier_in_overlay, ensure_ornithe_required_libraries, ornithe_v3_libraries_url,
    ornithe_v3_loader_list_url, ornithe_v3_profile_json_url, resolve_ornithe_overlay,
    select_ornithe_loader_version,
};
pub use probe_cache::{
    GL_PROBE_TIMEOUT, ProbeCache, gpu_cache_key, load_probe_cache, probe_cache_path,
    probe_graphics_cached, run_gl_probe_isolated, save_probe_cache,
};
pub use progress::{LaunchProgress, ProgressCallback};
pub use runtime::{
    TEMURIN_LTS_MAJOR, adoptium_temurin_url, ensure_java_runtime, ensure_java_runtime_for_major,
    find_runtime_java_bin, map_adoptium_target, select_required_java_major,
};
pub use sandbox::{
    PreparedSandboxCommand, SandboxContext, build_bwrap_args, build_seatbelt_profile,
    build_windows_sandbox_env, find_bwrap_binary, prepare_sandbox_command,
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
pub use updater::{
    DEFAULT_GITHUB_REPO_SLUG, ReleaseUpdateInfo, UPDATE_CHECK_TIMEOUT,
    check_github_release_update, github_latest_release_url, is_newer_version, parse_semver,
};
