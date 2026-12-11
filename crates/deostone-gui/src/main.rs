#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use deostone_launch::{
    AccountKind, AccountsStore, AlsoftDriver, AuthRefreshOutcome, BisectOutcome, BisectPhase,
    CAPE_HIDDEN_SENTINEL, CURSEFORGE_CONSOLE_URL, ContentKind, CrashDiagnosis, CrashFix,
    CrashKind, CrashTier, CurseForgeSearchMod, DEFAULT_GITHUB_REPO_SLUG,
    DEFAULT_MAX_BACKUP_BYTES, DEFAULT_MAX_BACKUPS_PER_WORLD, DataLayout, DeostoneConfig,
    DetectedLinuxGpu, FALLBACK_QUICK_PICK_VERSIONS, FabricModGraph, GraphicsApiOverride,
    InstalledMod,
    InstanceMetadata, LaunchError,
    LaunchProfileKind, LaunchProgress, LaunchRequest, LaunchSpec, LaunchTimings, MigrationMode,
    MigrationPlan, ModLoader, ModMigrationBucket, ModOrigin, ModSelection, ModUpdateInfo,
    ModrinthSearchHit, PORTABLE_DATA_DIR, PORTABLE_MARKER_FILE, ProgressCallback, QuickPlayTarget,
    REMOTE_PACK_FILENAME, SavedAccount,
    SettingsSyncConfig, SharedPoolsConfig,
    SkinPreviewRgba, SkinVariant, UpdateChannel, WorldVersionRelation, analyze_crash_logs, apply_crash_fix,
    apply_unix_sigpipe_default, available_loaders_for_version, backup_instance_worlds,
    backup_single_world,
    cancel_and_restore_bisect,
    check_github_release_update, check_instance_ram_safety,
    check_unified_mod_updates, clear_server_resource_pack_cache, clone_instance,
    complete_msa_to_minecraft, copy_screenshot_to_clipboard, create_backup, create_instance,
    curseforge_loader_type, delete_content_file, delete_instance, delete_screenshot, delete_skin,
    detect_linux_runtime_state, detect_vulkan_shaders_active, effective_pinned_mod_keys,
    ensure_valid_minecraft_session_with_offline_fallback_blocking,
    enumerate_linux_gpus, enumerate_quick_play_targets, execute_instance_migration, export_mrpack,
    export_smp_pack_manifest, export_smp_server_for_instance,
    fetch_and_cache_mojang_profile, fetch_quick_pick_versions, finish_bisect_keep_culprit_disabled,
    format_backup_bytes,
    format_playtime, format_world_modified_age,
    format_world_size, get_recommended_mods, import_from_default_minecraft, import_local_mod_jars,
    import_mrpack, import_skin_png, import_world_with_confirmation, install_content_with_channel,
    install_curseforge_mod, install_local_optifine_jar, install_shader_with_iris_setup,
    is_legacy_optifine_eligible, is_mod_locked, list_backups, list_instances,
    list_screenshots_in_dir, load_accounts, load_bisect_state, load_cached_quick_pick_versions,
    load_config, load_mods_lock, load_skin_index, load_skin_profile_cache,
    merge_options_file, msa_http_client, normalize_account_uuid, normalize_ui_scale,
    plan_instance_migration,
    poll_and_import_curseforge_download, poll_device_code_token, prepare_launch_spec_blocking,
    probe_graphics_cached, recommended_loader_for_version, record_bisect_result,
    redact_log_for_sharing, render_default_skin_placeholder_rgba,
    render_saved_skin_preview_2d_rgba,
    request_device_code, resolve_curseforge_api_key, resolve_msa_client_id, restore_backup,
    save_accounts, save_config, save_curseforge_api_key, save_instance_metadata,
    scan_importable_worlds, scan_installed_content, scan_installed_mods, scan_instance_worlds,
    search_curseforge_mods,
    search_modrinth_content, seed_sync_from_instance, select_best_curseforge_file,
    set_instance_bundle_deostone_client, set_instance_remote_pack_url,
    set_instance_update_channel, set_skin_variant, start_bisect,
    start_second_pass_bisect,
    supports_bundled_deostone_client, supports_singleplayer_quick_play, supervise_launch_spec,
    sync_all_instances_to_pool, sync_remote_pack, toggle_content_file, toggle_mod_origin,
    toggle_mod_pin,
    tune_instance_mod_configs,
    update_all_mods, update_instance_from_mrpack, update_mod_from_info, upload_to_mclogs,
    user_downloads_dir, world_backup_stats,
};
use deostone_probe::{
    GcKind, HardwareProfile, ProfileConfig, VramTier, detect_vram_tier, parse_mc_26_minor,
    probe_and_generate, probe_system, remediation_message_for_gl_probe, run_gl_vulkan_probe,
};
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use uuid::Uuid;

slint::slint! {
    #[edition = "1.19"]
    import { ScrollView } from "std-widgets.slint";

    export global Theme {
        in-out property <float> ui-scale: 1.15;
    }

    export struct GuiGpuOption {
        id: string,
        label: string,
    }

    export struct GuiInstalledMod {
        filename: string,
        display-name: string,
        size-text: string,
        sha1: string,
        enabled: bool,
        is-core: bool,
        locked: bool,
        is-library: bool,
        version-type: string,
        has-update: bool,
        update-version: string,
        update-version-type: string,
        origin: string,
        side: string,
    }

    export struct GuiSearchMod {
        project-id: string,
        slug: string,
        title: string,
        description: string,
        downloads-text: string,
        version-type: string,
        installed: bool,
        installing: bool,
    }

    export struct GuiRecommendedMod {
        slug: string,
        title: string,
        description: string,
        installed: bool,
        installing: bool,
    }

    export struct GuiScreenshot {
        filename: string,
        path: string,
        size-text: string,
        timestamp: string,
    }

    export struct GuiInstance {
        id: string,
        name: string,
        mc-version: string,
        loader: string,
        is-performance: bool,
    }

    export struct GuiAccount {
        id: string,
        label: string,
        kind: string,
        active: bool,
    }

    export struct GuiMigrationMod {
        filename: string,
        bucket: string,
        note: string,
        bucket-kind: int, // 0 = ReadyRelease, 1 = ReadyBetaAlpha, 2 = NotUpdatedYet, 3 = Managed
    }

    export struct GuiInspectedWorld {
        folder-name: string,
        level-name: string,
        version-badge: string,
        game-mode: string,
        size-text: string,
        seed-text: string,
        has-seed: bool,
    }

    export struct GuiImportableWorld {
        world-dir: string,
        source-instance-id: string,
        source-instance-name: string,
        source-mc-version: string,
        size-text: string,
        modified-text: string,
        relation-kind: int, // 0 = Same, 1 = Upgrade, 2 = Downgrade (high-risk), 3 = Unknown
        relation-badge: string,
        safety-notice: string,
        requires-confirm: bool,
        confirmed: bool,
    }

    export struct GuiQuickPlayItem {
        label: string,
        target-id: string,
        is-world: bool,
        sublabel: string,
    }

    export struct GuiSkinOption {
        id: string,
        name: string,
        variant: string,
        selected: bool,
    }

    export struct GuiCapeOption {
        id: string,
        label: string,
        selected: bool,
    }

    export component DeostoneWindow inherits Window {
        title: "Deostone";
        icon: root.window-icon;
        preferred-width: 860px;
        preferred-height: 540px;
        min-width: 860px;
        min-height: 540px;
        background: #18181B;
        default-font-size: 13px * Theme.ui-scale;

        in property <image> window-icon;
        in-out property <int> active-tab: 0; // 0 = Play, 1 = Mods, 2 = Tuning, 3 = Settings
        in-out property <string> active-account-label: "Player (Offline)";
        in-out property <bool> active-account-is-msa: false;
        in property <[GuiAccount]> accounts-list: [];
        in-out property <bool> show-account-modal: false;
        in-out property <string> offline-add-username: "";
        in-out property <string> msa-user-code: "";
        in-out property <string> msa-verification-uri: "";
        in-out property <string> msa-status-text: "";
        in-out property <bool> msa-is-polling: false;
        in-out property <bool> msa-is-error: false;
        in-out property <bool> use-performance-profile: true;
        in-out property <bool> use-zgc: false;
        in-out property <bool> enable-sarcio: true;
        in-out property <bool> enable-dynamic-fps: true;
        in-out property <bool> enable-spark: false;
        in property <bool> zgc-eligible: false;
        in property <bool> rescue-mode: false;
        in property <string> rescue-badge-text: "";
        in property <string> hardware-summary: "Probing hardware...";
        in property <string> jvm-summary: "";
        in property <string> status-text: "Ready";
        in property <float> progress-value: 0.0;
        in property <bool> is-launching: false;
        in property <bool> is-error: false;
        in-out property <bool> has-crash-banner: false;
        in-out property <bool> has-vulkan-crash: false;
        in-out property <string> crash-banner-text: "";
        in-out property <bool> bisect-active: false;
        in-out property <bool> bisect-isolated: false;
        in-out property <string> bisect-header-text: "";
        in-out property <string> bisect-detail-text: "";
        in-out property <bool> has-ram-warning: false;
        in-out property <string> ram-warning-text: "";
        in-out property <int> ram-safe-clamp-mb: 2048;
        in-out property <bool> has-offline-fallback: false;
        in-out property <string> offline-fallback-text: "";
        in-out property <bool> collapse-libraries: true;
        in-out property <int> library-mod-count: 0;
        in-out property <string> crash-evidence-text: "";
        in-out property <bool> crash-evidence-expanded: false;
        in-out property <bool> crash-has-primary-fix: false;
        in-out property <string> crash-primary-fix-label: "";
        in-out property <bool> crash-fix-applied: false;
        in-out property <string> crash-fix-status: "";
        in-out property <string> upload-log-label: "Upload to mclo.gs";
        in-out property <bool> is-uploading-log: false;
        in property <bool> has-update-available: false;
        in property <string> update-badge-text: "";
        in property <string> update-release-url: "";
        in-out property <bool> is-importing-mrpack: false;

        in property <[GuiInstance]> instances-list: [];
        in-out property <bool> has-instances: false;
        in-out property <string> selected-instance-id: "";
        in-out property <string> selected-instance-name: "";
        in-out property <string> selected-instance-version: "";
        in-out property <string> selected-instance-loader: "";
        in-out property <bool> show-new-instance-modal: false;
        in-out property <string> new-instance-name: "";
        in-out property <[string]> new-instance-quick-versions: ["26.4", "26.3", "1.21.11", "1.8.9"];
        in-out property <string> new-instance-version: "26.4";
        in-out property <string> new-instance-loader: "Fabric";
        in-out property <[string]> new-instance-loaders: ["Fabric", "NeoForge", "Quilt", "Vanilla"];
        in-out property <bool> new-instance-perf: true;
        in-out property <string> new-instance-error: "";
        in-out property <bool> show-manage-instance-modal: false;
        in-out property <string> manage-clone-name: "";
        in-out property <string> manage-quick-play-server: "";
        in-out property <string> manage-playtime-text: "0m";
        in-out property <string> manage-graphics-api: "Auto";
        in-out property <bool> manage-show-graphics-api: false;
        in-out property <bool> manage-show-optifine-slot: false;
        in-out property <bool> manage-confirm-delete: false;
        in-out property <bool> is-exporting-mrpack: false;
        in-out property <bool> is-exporting-server: false;
        in-out property <bool> is-updating-mrpack: false;
        in-out property <bool> manage-keep-edited-configs: true;
        in-out property <string> manage-mrpack-update-status: "";
        in-out property <string> manage-server-export-status: "";
        in-out property <bool> is-backing-up: false;
        in-out property <string> manage-backup-status: "No backups yet";
        in-out property <bool> quick-play-sp-supported: false;
        in-out property <bool> quick-play-has-resume: false;
        in-out property <string> quick-play-resume-label: "";
        in-out property <string> quick-play-resume-target-id: "";
        in-out property <bool> quick-play-resume-is-world: false;
        in-out property <[GuiQuickPlayItem]> quick-play-worlds: [];
        in-out property <[GuiQuickPlayItem]> quick-play-servers: [];
        in-out property <bool> auto-backup-worlds: false;
        in-out property <bool> is-backing-up-worlds: false;
        in-out property <string> world-backup-status: "No world backups yet";
        in-out property <string> manage-instance-error: "";
        in-out property <string> manage-import-status: "";
        in-out property <bool> enable-sandbox: true;
        in-out property <bool> enable-vram-guard: true;
        in-out property <bool> compact-object-headers: true;
        in-out property <bool> enable-gamemode: true;
        in-out property <bool> enable-mangohud: false;
        in-out property <string> alsoft-driver: "Auto";
        in-out property <bool> has-multi-gpu: false;
        in-out property <[GuiGpuOption]> gpu-options: [];
        in-out property <string> gpu-preference: "Auto";
        in-out property <string> gpu-preference-label: "Auto (System Default)";
        in-out property <bool> gpu-dropdown-open: false;
        in-out property <bool> force-x11: false;
        in-out property <bool> is-linux: false;
        in-out property <string> retune-status: "";
        in-out property <bool> show-low-vram-warning: false;
        in-out property <string> low-vram-warning-text: "";

        // Global UI Scale & Cross-Instance Settings Sync
        in-out property <float> ui-scale-value: 1.15;
        in-out property <bool> sync-controls: true;
        in-out property <bool> sync-video: true;
        in-out property <bool> sync-audio: true;
        in-out property <bool> sync-accessibility: true;
        in-out property <bool> sync-servers: false;
        in-out property <string> sync-seed-instance-id: "";
        in-out property <string> sync-seed-status: "";
        in-out property <bool> sync-seed-is-error: false;
        in-out property <bool> instance-sync-enabled: true;

        // Shared Resource Pack, Shader Pack & Screenshot Pools
        in-out property <bool> share-resource-packs: false;
        in-out property <bool> share-shader-packs: false;
        in-out property <bool> share-screenshots: false;
        in-out property <bool> instance-use-shared-pools: true;

        // Mods tab properties
        in-out property <int> active-content-kind: 0; // 0 = Mods, 1 = Packs, 2 = Shaders, 3 = Shots
        in-out property <string> mod-search-query: "";
        in-out property <bool> showing-search-results: false;
        in property <[GuiInstalledMod]> installed-mods: [];
        in property <[GuiSearchMod]> search-mods: [];
        in property <[GuiRecommendedMod]> recommended-mods: [];
        in property <[GuiScreenshot]> screenshots-list: [];
        in property <string> updates-btn-text: "Check Updates";
        in property <string> mod-update-channel: "Release";
        in-out property <bool> show-bundle-deostone-client: false;
        in-out property <bool> bundle-deostone-client: false;
        in property <bool> has-mod-updates: false;
        in property <bool> is-mods-busy: false;
        in property <string> mods-status-text: "Scanning mods folder...";
        in property <bool> mods-is-error: false;

        // Mod provider (0 = Modrinth, 1 = CurseForge) + CF API key + blocked-download auto-importer
        in-out property <int> active-mod-provider: 0;
        in-out property <bool> cf-has-api-key: false;
        in-out property <string> cf-api-key-input: "";
        in-out property <bool> cf-waiting-download: false;
        in-out property <string> cf-waiting-filename: "";

        // Single-Link Private SMP Delta-Sync (`deostone-pack.json`) + Pack-vs-Personal separation
        in-out property <string> remote-pack-url: "";
        in property <string> remote-pack-last-version: "";
        in property <string> remote-pack-status: "";
        in property <bool> is-pack-syncing: false;
        in property <int> pack-mod-count: 0;
        in property <int> personal-mod-count: 0;
        in-out property <int> mod-origin-filter: 0; // 0 = All, 1 = Server Pack, 2 = Personal

        // Upgrade Version / Mod Migrator modal
        in-out property <bool> show-upgrade-modal: false;
        in-out property <string> upgrade-target-version: "26.4";
        in-out property <bool> is-checking-upgrade: false;
        in-out property <bool> is-executing-upgrade: false;
        in-out property <bool> upgrade-plan-ready: false;
        in-out property <int> upgrade-ready-count: 0;
        in-out property <int> upgrade-beta-count: 0;
        in-out property <int> upgrade-disabled-count: 0;
        in-out property <int> upgrade-managed-count: 0;
        in-out property <string> upgrade-status-text: "";
        in-out property <string> upgrade-error-text: "";
        in property <[GuiMigrationMod]> upgrade-mods-list: [];

        // Import World modal
        in-out property <bool> show-import-world-modal: false;
        in-out property <bool> is-scanning-worlds: false;
        in-out property <bool> is-copying-world: false;
        in-out property <string> import-world-status: "";
        in-out property <string> import-world-error: "";
        in property <[GuiImportableWorld]> importable-worlds: [];

        // Instance Worlds Inspector modal (level.dat NBT + Seed + zstd Backup)
        in-out property <bool> show-worlds-inspector-modal: false;
        in-out property <bool> is-loading-worlds-inspector: false;
        in-out property <bool> is-backing-up-single-world: false;
        in-out property <string> worlds-inspector-status: "";
        in-out property <string> worlds-inspector-error: "";
        in property <[GuiInspectedWorld]> inspected-worlds: [];

        // Per-instance Skin & Cape switcher (zero-bloat 2D pixel-art preview)
        in-out property <image> skin-preview-image;
        in-out property <string> selected-skin-id: "";
        in-out property <string> selected-skin-name: "Account Default";
        in-out property <string> import-skin-variant: "classic";
        in property <[GuiSkinOption]> skin-options: [];
        in-out property <string> selected-cape-id: "";
        in property <[GuiCapeOption]> cape-options: [];
        in-out property <bool> is-refreshing-capes: false;
        in-out property <string> skin-status-text: "";
        in-out property <bool> skin-status-is-error: false;

        callback launch-clicked();
        callback open-instance-clicked();
        callback open-log-clicked();
        callback upload-log-clicked();
        callback config-changed();
        callback tab-changed(int);
        callback instance-selected(string);
        callback create-instance-clicked(string, string, string, bool);
        callback new-instance-version-changed(string);
        callback new-instance-preset-changed(bool);
        callback import-mrpack-clicked();
        callback manage-graphics-api-changed(string);
        callback manage-quick-play-saved(string);
        callback manage-sandbox-toggled(bool);
        callback manage-vram-guard-toggled(bool);
        callback manage-compact-headers-toggled(bool);
        callback manage-gamemode-toggled(bool);
        callback manage-mangohud-toggled(bool);
        callback manage-force-x11-toggled(bool);
        callback manage-alsoft-driver-changed(string);
        callback manage-gpu-preference-changed(string);
        callback manage-instance-sync-toggled(bool);
        callback manage-use-shared-pools-toggled(bool);
        callback quick-play-launch-clicked(bool, string);
        callback manage-auto-backup-worlds-toggled(bool);
        callback world-backup-now-clicked();
        callback skin-selected(string);
        callback skin-variant-toggled(string);
        callback skin-import-clicked();
        callback skin-delete-clicked(string);
        callback cape-selected(string);
        callback refresh-capes-clicked();
        callback ui-scale-changed(float);
        callback sync-config-changed();
        callback shared-pools-config-changed();
        callback sync-seed-from-instance-clicked(string);
        callback retune-hardware-clicked();
        callback open-update-url-clicked();
        callback add-local-optifine-clicked();
        callback clone-instance-clicked(string);
        callback import-minecraft-clicked();
        callback clear-pack-cache-clicked();
        callback backup-now-clicked();
        callback restore-latest-backup-clicked();
        callback export-mrpack-clicked();
        callback export-server-clicked();
        callback update-mrpack-clicked(bool);
        callback delete-instance-clicked();
        callback switch-opengl-relaunch-clicked();
        callback apply-crash-fix-clicked();
        callback crash-relaunch-clicked();
        callback mods-content-kind-changed(int);
        callback screenshot-copy-clicked(string);
        callback screenshot-open-folder-clicked();
        callback screenshot-delete-clicked(string);
        callback mods-search-clicked(string);
        callback mods-clear-search-clicked();
        callback mods-check-updates-clicked();
        callback mods-update-all-clicked();
        callback mods-cycle-channel-clicked();
        callback mods-bundle-deostone-client-toggled(bool);
        callback mods-lock-toggle-clicked(string);
        callback mods-toggle-origin-clicked(string);
        callback mods-origin-filter-changed(int);
        callback mods-pack-sync-clicked(string);
        callback mods-pack-url-cleared();
        callback mods-pack-export-clicked();
        callback mods-toggle-collapse-libraries-clicked();
        callback bisect-start-clicked(bool);
        callback bisect-bug-reproduced-clicked();
        callback bisect-worked-cleanly-clicked();
        callback bisect-relaunch-same-clicked();
        callback bisect-cancel-restore-clicked();
        callback bisect-finish-keep-disabled-clicked();
        callback bisect-second-pass-clicked();
        callback ram-clamp-clicked();
        callback launch-offline-fallback-clicked();
        callback mods-toggle-clicked(string);
        callback mods-delete-clicked(string);
        callback mods-update-clicked(string);
        callback mods-install-clicked(string);
        callback mods-provider-changed(int);
        callback mods-cf-save-key-clicked(string);
        callback mods-cf-open-console-clicked();
        callback mods-cf-cancel-download-clicked();
        callback mods-add-local-jar-clicked();
        callback account-selected(string);
        callback account-delete-clicked(string);
        callback account-add-offline-clicked(string);
        callback account-msa-start-clicked();
        callback account-msa-copy-open-clicked();
        callback account-modal-closed();
        callback upgrade-modal-opened();
        callback upgrade-check-clicked(string);
        callback upgrade-execute-clicked(bool);
        callback import-world-modal-opened();
        callback import-world-toggle-confirm(int);
        callback import-world-copy-clicked(int);
        callback worlds-inspector-opened();
        callback world-copy-seed-clicked(string);
        callback world-backup-single-clicked(string);

        FocusScope {
            width: 100%;
            height: 100%;

            key-pressed(event) => {
                if (event.text == Key.Escape) {
                    if (root.show-new-instance-modal) {
                        root.show-new-instance-modal = false;
                        return accept;
                    }
                    if (root.show-manage-instance-modal && !root.is-exporting-mrpack && !root.is-updating-mrpack) {
                        root.show-manage-instance-modal = false;
                        return accept;
                    }
                    if (root.show-upgrade-modal && !root.is-checking-upgrade && !root.is-executing-upgrade) {
                        root.show-upgrade-modal = false;
                        return accept;
                    }
                    if (root.show-import-world-modal && !root.is-copying-world) {
                        root.show-import-world-modal = false;
                        return accept;
                    }
                    if (root.show-worlds-inspector-modal && !root.is-backing-up-single-world) {
                        root.show-worlds-inspector-modal = false;
                        return accept;
                    }
                    if (root.show-account-modal) {
                        root.show-account-modal = false;
                        root.account-modal-closed();
                        return accept;
                    }
                }
                reject
            }

            HorizontalLayout {
                width: 100%;
                height: 100%;
                spacing: 0px;

                // Left Instance Rail (210px fixed width, #121214)
                Rectangle {
                    width: 210px;
                    height: 100%;
                    background: #121214;

                    VerticalLayout {
                        width: 100%;
                        height: 100%;
                        spacing: 0px;

                        // Rail Header (48px)
                        Rectangle {
                            height: 48px * Theme.ui-scale;

                            HorizontalLayout {
                                padding-left: 16px;
                                padding-right: 12px;
                                alignment: space-between;

                                Text {
                                    text: "Instances";
                                    color: #F4F4F5;
                                    font-size: 13px * Theme.ui-scale;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }

                                Rectangle {
                                    width: 28px;
                                    height: 28px * Theme.ui-scale;
                                    y: (parent.height - self.height) / 2;
                                    background: add-inst-area.pressed ? #26262C : (add-inst-area.has-hover ? #1F1F24 : transparent);
                                    border-radius: 5px;

                                    Path {
                                        width: 14px;
                                        height: 14px;
                                        x: (parent.width - self.width) / 2;
                                        y: (parent.height - self.height) / 2;
                                        viewbox-width: 16;
                                        viewbox-height: 16;
                                        stroke: add-inst-area.has-hover ? #F4F4F5 : #A1A1AA;
                                        stroke-width: 1.8px;
                                        fill: transparent;
                                        commands: "M 8 3 L 8 13 M 3 8 L 13 8";
                                    }

                                    add-inst-area := TouchArea {
                                        enabled: !root.is-launching;
                                        clicked => {
                                            root.new-instance-error = "";
                                            root.show-new-instance-modal = true;
                                        }
                                    }
                                }
                            }

                            // 1px bottom hairline
                            Rectangle {
                                y: parent.height - 1px;
                                width: 100%;
                                height: 1px;
                                background: #242429;
                            }
                        }

                        // Scrollable Instance List
                        ScrollView {
                            vertical-stretch: 1;
                            content-width: self.visible-width;
                            horizontal-scrollbar-policy: always-off;

                            VerticalLayout {
                                padding-top: 6px;
                                padding-bottom: 6px;
                                spacing: 2px;
                                alignment: start;

                                if !root.has-instances : Rectangle {
                                    height: 44px * Theme.ui-scale;

                                    Text {
                                        x: 16px;
                                        text: "No instances";
                                        color: #63636A;
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                    }
                                }

                                for inst in root.instances-list : Rectangle {
                                    height: 48px * Theme.ui-scale;
                                    background: inst.id == root.selected-instance-id
                                        ? #1E1E24
                                        : (inst-row-area.has-hover ? #18181D : transparent);

                                    VerticalLayout {
                                        padding-left: 16px;
                                        padding-right: 12px;
                                        alignment: center;
                                        spacing: 2px;

                                        Text {
                                            text: inst.name;
                                            color: inst.id == root.selected-instance-id ? #F4F4F5 : #D4D4D8;
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: 500;
                                            overflow: elide;
                                        }

                                        Text {
                                            text: inst.mc-version + " · " + inst.loader;
                                            color: #8E8E93;
                                            font-size: 11px * Theme.ui-scale;
                                            overflow: elide;
                                        }
                                    }

                                    inst-row-area := TouchArea {
                                        enabled: !root.is-launching;
                                        clicked => {
                                            root.instance-selected(inst.id);
                                        }
                                    }
                                }
                            }
                        }

                        // Pinned Bottom Account Button (1px top hairline)
                        Rectangle {
                            height: 60px * Theme.ui-scale;
                            background: acct-btn-area.pressed ? #1D1D22 : (acct-btn-area.has-hover ? #18181D : transparent);

                            Rectangle {
                                y: 0px;
                                width: 100%;
                                height: 1px;
                                background: #242429;
                            }

                            HorizontalLayout {
                                padding-left: 16px;
                                padding-right: 12px;
                                spacing: 8px;

                                VerticalLayout {
                                    horizontal-stretch: 1;
                                    alignment: center;
                                    spacing: 2px;

                                    Text {
                                        text: root.active-account-label;
                                        color: #F4F4F5;
                                        font-size: 12px * Theme.ui-scale;
                                        font-weight: 500;
                                        overflow: elide;
                                    }

                                    Text {
                                        text: root.active-account-is-msa ? "Microsoft account" : "Account";
                                        color: #8E8E93;
                                        font-size: 11px * Theme.ui-scale;
                                        overflow: elide;
                                    }
                                }

                                Path {
                                    width: 14px;
                                    height: 14px;
                                    y: (parent.height - self.height) / 2;
                                    viewbox-width: 16;
                                    viewbox-height: 16;
                                    stroke: #8E8E93;
                                    stroke-width: 1.6px;
                                    fill: transparent;
                                    commands: "M 6 4 L 10 8 L 6 12";
                                }
                            }

                            acct-btn-area := TouchArea {
                                enabled: !root.is-launching;
                                clicked => {
                                    root.show-account-modal = true;
                                }
                            }
                        }
                    }

                    // 1px right divider
                    Rectangle {
                        x: parent.width - 1px;
                        y: 0px;
                        width: 1px;
                        height: 100%;
                        background: #242429;
                    }
                }

                // Main Canvas (remaining width, #18181B)
                Rectangle {
                    horizontal-stretch: 1;
                    height: 100%;
                    background: #18181B;

                    VerticalLayout {
                        width: 100%;
                        height: 100%;
                        spacing: 0px;

                        // Top View Bar (48px height, 1px bottom divider)
                        Rectangle {
                            height: 48px * Theme.ui-scale;

                            HorizontalLayout {
                                padding-left: 24px;
                                padding-right: 24px;
                                alignment: space-between;

                                // Left: Active instance name + subtle version/loader tag
                                HorizontalLayout {
                                    spacing: 10px;
                                    alignment: start;

                                    Text {
                                        text: root.has-instances ? root.selected-instance-name : "Deostone";
                                        color: #F4F4F5;
                                        font-size: 16px * Theme.ui-scale;
                                        font-weight: 600;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }

                                    if root.has-instances : Text {
                                        text: root.selected-instance-version + " · " + root.selected-instance-loader;
                                        color: #8E8E93;
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                    }
                                }

                                // Right: Underline tabs (Play | Mods | Tuning) + optional Update link
                                HorizontalLayout {
                                    spacing: 20px;
                                    alignment: end;

                                    if root.has-update-available : Rectangle {
                                        height: 48px * Theme.ui-scale;
                                        width: update-link-text.preferred-width + 8px;

                                        update-link-text := Text {
                                            text: root.update-badge-text;
                                            color: upd-link-area.has-hover ? #F4F4F5 : #C93B3B;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                            horizontal-alignment: center;
                                        }

                                        upd-link-area := TouchArea {
                                            clicked => { root.open-update-url-clicked(); }
                                        }
                                    }

                                    // Play Tab
                                    Rectangle {
                                        width: 48px * Theme.ui-scale;
                                        height: 48px * Theme.ui-scale;

                                        Text {
                                            text: "Play";
                                            color: root.active-tab == 0 ? #F4F4F5 : (play-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: root.active-tab == 0 ? 600 : 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        if root.active-tab == 0 : Rectangle {
                                            y: parent.height - 2px;
                                            width: parent.width;
                                            height: 2px;
                                            background: #C93B3B;
                                        }

                                        play-tab-area := TouchArea {
                                            clicked => {
                                                root.active-tab = 0;
                                                root.tab-changed(0);
                                            }
                                        }
                                    }

                                    // Mods Tab
                                    if root.has-instances : Rectangle {
                                        width: 52px * Theme.ui-scale;
                                        height: 48px * Theme.ui-scale;

                                        Text {
                                            text: "Mods";
                                            color: root.active-tab == 1 ? #F4F4F5 : (mods-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: root.active-tab == 1 ? 600 : 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        if root.active-tab == 1 : Rectangle {
                                            y: parent.height - 2px;
                                            width: parent.width;
                                            height: 2px;
                                            background: #C93B3B;
                                        }

                                        mods-tab-area := TouchArea {
                                            clicked => {
                                                root.active-tab = 1;
                                                root.tab-changed(1);
                                            }
                                        }
                                    }

                                    // Tuning Tab
                                    if root.has-instances : Rectangle {
                                        width: 58px * Theme.ui-scale;
                                        height: 48px * Theme.ui-scale;

                                        Text {
                                            text: "Tuning";
                                            color: root.active-tab == 2 ? #F4F4F5 : (tuning-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: root.active-tab == 2 ? 600 : 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        if root.active-tab == 2 : Rectangle {
                                            y: parent.height - 2px;
                                            width: parent.width;
                                            height: 2px;
                                            background: #C93B3B;
                                        }

                                        tuning-tab-area := TouchArea {
                                            clicked => {
                                                root.active-tab = 2;
                                                root.tab-changed(2);
                                            }
                                        }
                                    }

                                    // Settings Tab
                                    Rectangle {
                                        width: 66px * Theme.ui-scale;
                                        height: 48px * Theme.ui-scale;

                                        Text {
                                            text: "Settings";
                                            color: root.active-tab == 3 ? #F4F4F5 : (settings-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: root.active-tab == 3 ? 600 : 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        if root.active-tab == 3 : Rectangle {
                                            y: parent.height - 2px;
                                            width: parent.width;
                                            height: 2px;
                                            background: #C93B3B;
                                        }

                                        settings-tab-area := TouchArea {
                                            clicked => {
                                                root.active-tab = 3;
                                                root.tab-changed(3);
                                            }
                                        }
                                    }
                                }
                            }

                            Rectangle {
                                y: parent.height - 1px;
                                width: 100%;
                                height: 1px;
                                background: #242429;
                            }
                        }

                        // =====================================================
                        // Play View (active-tab == 0)
                        // =====================================================
                        if root.active-tab == 0 && !root.has-instances : VerticalLayout {
                            vertical-stretch: 1;
                            alignment: center;
                            spacing: 14px;
                            padding: 32px;

                            Text {
                                text: "No instances yet";
                                color: #F4F4F5;
                                font-size: 18px * Theme.ui-scale;
                                font-weight: 600;
                                horizontal-alignment: center;
                            }

                            Text {
                                text: "Create a Minecraft instance to get started.";
                                color: #8E8E93;
                                font-size: 13px * Theme.ui-scale;
                                horizontal-alignment: center;
                            }

                            HorizontalLayout {
                                alignment: center;
                                padding-top: 6px;

                                Rectangle {
                                    width: 176px * Theme.ui-scale;
                                    height: 38px * Theme.ui-scale;
                                    background: empty-create-area.pressed
                                        ? #A82E2E
                                        : (empty-create-area.has-hover ? #D94646 : #C93B3B);
                                    border-radius: 6px;

                                    HorizontalLayout {
                                        alignment: center;
                                        spacing: 8px;

                                        Path {
                                            width: 12px;
                                            height: 12px;
                                            y: (parent.height - self.height) / 2;
                                            viewbox-width: 16;
                                            viewbox-height: 16;
                                            stroke: #F4F4F5;
                                            stroke-width: 2px;
                                            fill: transparent;
                                            commands: "M 8 3 L 8 13 M 3 8 L 13 8";
                                        }

                                        Text {
                                            text: "Create Instance";
                                            color: #F4F4F5;
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: 600;
                                            vertical-alignment: center;
                                        }
                                    }

                                    empty-create-area := TouchArea {
                                        clicked => {
                                            root.new-instance-error = "";
                                            root.show-new-instance-modal = true;
                                        }
                                    }
                                }
                            }
                        }

                        if root.active-tab == 0 && root.has-instances : VerticalLayout {
                            vertical-stretch: 1;
                            spacing: 0px;

                            ScrollView {
                                vertical-stretch: 1;
                                content-width: self.visible-width;
                                horizontal-scrollbar-policy: always-off;

                                VerticalLayout {
                                    width: parent.visible-width;
                                    padding: 24px;
                                    spacing: 18px;
                                    alignment: start;

                                // Compact Inline Mod Bisect Bar (active binary-search session)
                                if root.bisect-active : Rectangle {
                                    background: #17171C;
                                    border-width: 1px;
                                    border-color: #C93B3B;
                                    border-radius: 6px;

                                    VerticalLayout {
                                        padding: 12px;
                                        spacing: 8px;

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: space-between;

                                            Text {
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                text: root.bisect-header-text;
                                                color: #F4F4F5;
                                                font-size: 12px * Theme.ui-scale;
                                                font-weight: 600;
                                                wrap: word-wrap;
                                            }

                                            if root.bisect-detail-text != "" : Text {
                                                text: root.bisect-detail-text;
                                                color: #A1A1AA;
                                                font-size: 11px * Theme.ui-scale;
                                                vertical-alignment: center;
                                            }
                                        }

                                        if !root.bisect-isolated : HorizontalLayout {
                                            spacing: 6px;
                                            alignment: start;

                                            Rectangle {
                                                width: 112px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-repro-area.pressed ? #A82E2E : (bs-repro-area.has-hover ? #D94646 : #C93B3B);
                                                border-radius: 5px;

                                                Text {
                                                    text: "Bug Reproduced";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-repro-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-bug-reproduced-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 104px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-clean-area.pressed ? #14532D : (bs-clean-area.has-hover ? #15803D : #166534);
                                                border-width: 1px;
                                                border-color: #22C55E;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Worked Cleanly";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-clean-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-worked-cleanly-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 116px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-same-area.has-hover ? #242429 : #141417;
                                                border-width: 1px;
                                                border-color: #2E2E35;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Relaunch Same Set";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-same-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-relaunch-same-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 104px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-cancel-area.has-hover ? #2A1A1C : #141417;
                                                border-width: 1px;
                                                border-color: #3F3F46;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Cancel & Restore";
                                                    color: #D4D4D8;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-cancel-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-cancel-restore-clicked(); }
                                                }
                                            }
                                        }

                                        if root.bisect-isolated : HorizontalLayout {
                                            spacing: 6px;
                                            alignment: start;

                                            Rectangle {
                                                width: 168px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-keep-area.pressed ? #14532D : (bs-keep-area.has-hover ? #15803D : #166534);
                                                border-width: 1px;
                                                border-color: #22C55E;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Keep Culprit Disabled & Finish";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-keep-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-finish-keep-disabled-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 82px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-restore-area.has-hover ? #242429 : #141417;
                                                border-width: 1px;
                                                border-color: #2E2E35;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Restore All";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-restore-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-cancel-restore-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 120px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: bs-pass2-area.has-hover ? #2A1A1C : #141417;
                                                border-width: 1px;
                                                border-color: #C93B3B;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Find 2nd Conflict";
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                bs-pass2-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.bisect-second-pass-clicked(); }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Non-blocking Host Free-RAM Warning Banner
                                if root.has-ram-warning : Rectangle {
                                    background: #231C12;
                                    border-width: 1px;
                                    border-color: #B45309;
                                    border-radius: 6px;

                                    HorizontalLayout {
                                        padding: 10px;
                                        spacing: 10px;
                                        alignment: space-between;

                                        Text {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            text: root.ram-warning-text;
                                            color: #FDE68A;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;

                                            Rectangle {
                                                width: 118px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: ram-clamp-area.has-hover ? #D97706 : #B45309;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Clamp to " + root.ram-safe-clamp-mb + " MB";
                                                    color: #FFFFFF;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                ram-clamp-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.ram-clamp-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 24px;
                                                height: 26px * Theme.ui-scale;
                                                border-radius: 4px;
                                                background: ram-dismiss-area.has-hover ? #362A18 : transparent;

                                                Text {
                                                    text: "×";
                                                    color: #FDE68A;
                                                    font-size: 14px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                ram-dismiss-area := TouchArea {
                                                    clicked => { root.has-ram-warning = false; }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Non-blocking Offline Auth Fallback Banner
                                if root.has-offline-fallback : Rectangle {
                                    background: #141B26;
                                    border-width: 1px;
                                    border-color: #2563DC;
                                    border-radius: 6px;

                                    HorizontalLayout {
                                        padding: 10px;
                                        spacing: 10px;
                                        alignment: space-between;

                                        Text {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            text: root.offline-fallback-text;
                                            color: #DBEAFE;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;

                                            Rectangle {
                                                width: 106px * Theme.ui-scale;
                                                height: 26px * Theme.ui-scale;
                                                background: offline-fb-area.has-hover ? #3B82F6 : #2563DC;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Launch Offline";
                                                    color: #FFFFFF;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                offline-fb-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => { root.launch-offline-fallback-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 24px;
                                                height: 26px * Theme.ui-scale;
                                                border-radius: 4px;
                                                background: offline-dismiss-area.has-hover ? #1E293B : transparent;

                                                Text {
                                                    text: "×";
                                                    color: #DBEAFE;
                                                    font-size: 14px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                offline-dismiss-area := TouchArea {
                                                    clicked => { root.has-offline-fallback = false; }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Inline Crash Banner (ONLY when a crash actually occurred)
                                if root.has-crash-banner : Rectangle {
                                    background: #231416;
                                    border-width: 1px;
                                    border-color: #7F2326;
                                    border-radius: 6px;

                                    VerticalLayout {
                                        padding: 14px;
                                        spacing: 10px;

                                        HorizontalLayout {
                                            spacing: 10px;
                                            alignment: space-between;

                                            Text {
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                text: root.crash-banner-text;
                                                color: #F4F4F5;
                                                font-size: 12px * Theme.ui-scale;
                                                font-weight: 500;
                                                wrap: word-wrap;
                                            }

                                            Rectangle {
                                                width: 24px;
                                                height: 24px * Theme.ui-scale;
                                                border-radius: 4px;
                                                background: crash-close-area.has-hover ? #361E21 : transparent;

                                                Path {
                                                    width: 12px;
                                                    height: 12px;
                                                    x: (parent.width - self.width) / 2;
                                                    y: (parent.height - self.height) / 2;
                                                    viewbox-width: 16;
                                                    viewbox-height: 16;
                                                    stroke: #D4D4D8;
                                                    stroke-width: 1.6px;
                                                    fill: transparent;
                                                    commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                                                }

                                                crash-close-area := TouchArea {
                                                    clicked => { root.has-crash-banner = false; }
                                                }
                                            }
                                        }

                                        if root.crash-fix-status != "" : Text {
                                            text: root.crash-fix-status;
                                            color: #4ADE80;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: start;

                                            if root.crash-has-primary-fix && !root.crash-fix-applied : Rectangle {
                                                width: primary-fix-lbl.preferred-width + 22px;
                                                height: 28px * Theme.ui-scale;
                                                background: primary-fix-area.pressed ? #A82E2E : (primary-fix-area.has-hover ? #D94646 : #C93B3B);
                                                border-radius: 5px;

                                                primary-fix-lbl := Text {
                                                    text: root.crash-primary-fix-label;
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                primary-fix-area := TouchArea {
                                                    clicked => { root.apply-crash-fix-clicked(); }
                                                }
                                            }

                                            if root.crash-fix-applied : Rectangle {
                                                width: 92px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: crash-relaunch-area.pressed ? #14532D : (crash-relaunch-area.has-hover ? #15803D : #166534);
                                                border-width: 1px;
                                                border-color: #22C55E;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Relaunch";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                crash-relaunch-area := TouchArea {
                                                    clicked => { root.crash-relaunch-clicked(); }
                                                }
                                            }

                                            if root.has-vulkan-crash && !root.crash-has-primary-fix && !root.crash-fix-applied : Rectangle {
                                                width: vk-fallback-lbl.preferred-width + 20px;
                                                height: 28px * Theme.ui-scale;
                                                background: vk-fallback-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #C93B3B;
                                                border-radius: 5px;

                                                vk-fallback-lbl := Text {
                                                    text: "Switch to OpenGL & Retry";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                vk-fallback-area := TouchArea {
                                                    clicked => { root.switch-opengl-relaunch-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: upload-log-lbl.preferred-width + 20px;
                                                height: 28px * Theme.ui-scale;
                                                background: upload-log-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #34343B;
                                                border-radius: 5px;
                                                opacity: root.is-uploading-log ? 0.65 : 1.0;

                                                upload-log-lbl := Text {
                                                    text: root.upload-log-label;
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                upload-log-area := TouchArea {
                                                    enabled: !root.is-uploading-log;
                                                    clicked => { root.upload-log-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: open-log-lbl.preferred-width + 20px;
                                                height: 28px * Theme.ui-scale;
                                                background: open-log-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #34343B;
                                                border-radius: 5px;

                                                open-log-lbl := Text {
                                                    text: "Open Log";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                open-log-area := TouchArea {
                                                    clicked => { root.open-log-clicked(); }
                                                }
                                            }

                                            if root.crash-evidence-text != "" : Rectangle {
                                                width: evidence-btn-lbl.preferred-width + 18px;
                                                height: 28px * Theme.ui-scale;
                                                background: evidence-toggle-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #34343B;
                                                border-radius: 5px;

                                                evidence-btn-lbl := Text {
                                                    text: root.crash-evidence-expanded ? "Hide Evidence" : "Evidence";
                                                    color: #A1A1AA;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                evidence-toggle-area := TouchArea {
                                                    clicked => { root.crash-evidence-expanded = !root.crash-evidence-expanded; }
                                                }
                                            }
                                        }

                                        if root.crash-evidence-expanded && root.crash-evidence-text != "" : Rectangle {
                                            background: #141417;
                                            border-width: 1px;
                                            border-color: #2A2A31;
                                            border-radius: 4px;

                                            VerticalLayout {
                                                padding: 8px;

                                                Text {
                                                    text: root.crash-evidence-text;
                                                    color: #D4D4D8;
                                                    font-size: 11px * Theme.ui-scale;
                                                    wrap: word-wrap;
                                                }
                                            }
                                        }
                                    }
                                }

                                // Compact Mode Selector: Performance vs Vanilla
                                VerticalLayout {
                                    spacing: 8px;

                                    Text {
                                        text: "Launch profile";
                                        color: #A1A1AA;
                                        font-size: 12px * Theme.ui-scale;
                                        font-weight: 500;
                                    }

                                    HorizontalLayout {
                                        spacing: 10px;
                                        height: 54px * Theme.ui-scale;

                                        Rectangle {
                                            horizontal-stretch: 1;
                                            background: root.use-performance-profile ? #231618 : (perf-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: root.use-performance-profile ? #C93B3B : #242429;
                                            border-radius: 6px;

                                            VerticalLayout {
                                                padding-left: 14px;
                                                padding-right: 14px;
                                                alignment: center;
                                                spacing: 2px;

                                                Text {
                                                    text: "Performance";
                                                    color: #F4F4F5;
                                                    font-size: 13px * Theme.ui-scale;
                                                    font-weight: 600;
                                                }

                                                Text {
                                                    text: "Auto-tuned loader and FPS stack";
                                                    color: #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    overflow: elide;
                                                }
                                            }

                                            perf-area := TouchArea {
                                                enabled: !root.is-launching;
                                                clicked => {
                                                    root.use-performance-profile = true;
                                                    root.config-changed();
                                                }
                                            }
                                        }

                                        Rectangle {
                                            horizontal-stretch: 1;
                                            background: !root.use-performance-profile ? #231618 : (van-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: !root.use-performance-profile ? #C93B3B : #242429;
                                            border-radius: 6px;

                                            VerticalLayout {
                                                padding-left: 14px;
                                                padding-right: 14px;
                                                alignment: center;
                                                spacing: 2px;

                                                Text {
                                                    text: "Vanilla";
                                                    color: #F4F4F5;
                                                    font-size: 13px * Theme.ui-scale;
                                                    font-weight: 600;
                                                }

                                                Text {
                                                    text: "Stock client without mod loader";
                                                    color: #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    overflow: elide;
                                                }
                                            }

                                            van-area := TouchArea {
                                                enabled: !root.is-launching;
                                                clicked => {
                                                    root.use-performance-profile = false;
                                                    root.config-changed();
                                                }
                                            }
                                        }
                                    }
                                }

                                // 1px hairline separator
                                Rectangle {
                                    height: 1px;
                                    background: #242429;
                                }

                                // Clean row of quick actions for the active instance
                                VerticalLayout {
                                    spacing: 8px;

                                    Text {
                                        text: "Instance actions";
                                        color: #A1A1AA;
                                        font-size: 12px * Theme.ui-scale;
                                        font-weight: 500;
                                    }

                                    HorizontalLayout {
                                        spacing: 10px;
                                        height: 36px * Theme.ui-scale;

                                        // Open Folder
                                        Rectangle {
                                            horizontal-stretch: 1;
                                            background: open-inst-area.pressed ? #26262C : (open-inst-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: open-inst-area.has-hover ? #34343B : #242429;
                                            border-radius: 6px;

                                            HorizontalLayout {
                                                alignment: center;
                                                spacing: 8px;

                                                Path {
                                                    width: 14px;
                                                    height: 14px;
                                                    y: (parent.height - self.height) / 2;
                                                    viewbox-width: 16;
                                                    viewbox-height: 16;
                                                    stroke: #A1A1AA;
                                                    stroke-width: 1.5px;
                                                    fill: transparent;
                                                    commands: "M 2 4 L 6 4 L 8 6 L 14 6 L 14 13 L 2 13 Z";
                                                }

                                                Text {
                                                    text: "Open Folder";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    vertical-alignment: center;
                                                }
                                            }

                                            open-inst-area := TouchArea {
                                                clicked => { root.open-instance-clicked(); }
                                            }
                                        }

                                        // Screenshots
                                        Rectangle {
                                            horizontal-stretch: 1;
                                            background: shots-quick-area.pressed ? #26262C : (shots-quick-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: shots-quick-area.has-hover ? #34343B : #242429;
                                            border-radius: 6px;

                                            HorizontalLayout {
                                                alignment: center;
                                                spacing: 8px;

                                                Path {
                                                    width: 14px;
                                                    height: 14px;
                                                    y: (parent.height - self.height) / 2;
                                                    viewbox-width: 16;
                                                    viewbox-height: 16;
                                                    stroke: #A1A1AA;
                                                    stroke-width: 1.5px;
                                                    fill: transparent;
                                                    commands: "M 2 5 L 5 5 L 6 3 L 10 3 L 11 5 L 14 5 L 14 13 L 2 13 Z M 8 7 A 2.2 2.2 0 1 0 8 11.4 A 2.2 2.2 0 1 0 8 7";
                                                }

                                                Text {
                                                    text: "Screenshots";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    vertical-alignment: center;
                                                }
                                            }

                                            shots-quick-area := TouchArea {
                                                clicked => {
                                                    root.active-tab = 1;
                                                    root.active-content-kind = 3;
                                                    root.mods-content-kind-changed(3);
                                                    root.tab-changed(1);
                                                }
                                            }
                                        }

                                        // Manage
                                        Rectangle {
                                            horizontal-stretch: 1;
                                            background: manage-quick-area.pressed ? #26262C : (manage-quick-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: manage-quick-area.has-hover ? #34343B : #242429;
                                            border-radius: 6px;

                                            HorizontalLayout {
                                                alignment: center;
                                                spacing: 8px;

                                                Path {
                                                    width: 14px;
                                                    height: 14px;
                                                    y: (parent.height - self.height) / 2;
                                                    viewbox-width: 16;
                                                    viewbox-height: 16;
                                                    stroke: #A1A1AA;
                                                    stroke-width: 1.5px;
                                                    fill: transparent;
                                                    commands: "M 3 5 L 13 5 M 3 11 L 13 11 M 6 3 L 6 7 M 10 9 L 10 13";
                                                }

                                                Text {
                                                    text: "Manage";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    vertical-alignment: center;
                                                }
                                            }

                                            manage-quick-area := TouchArea {
                                                enabled: !root.is-launching;
                                                clicked => {
                                                    root.manage-confirm-delete = false;
                                                    root.manage-instance-error = "";
                                                    root.manage-import-status = "";
                                                    root.manage-mrpack-update-status = "";
                                                    root.manage-server-export-status = "";
                                                    root.show-manage-instance-modal = true;
                                                }
                                            }
                                        }
                                    }
                                }

                                // Compact Quick Play section (Resume Last + recent worlds & servers)
                                if root.quick-play-has-resume || root.quick-play-worlds.length > 0 || root.quick-play-servers.length > 0 : VerticalLayout {
                                    spacing: 10px;

                                    Rectangle {
                                        height: 1px;
                                        background: #242429;
                                    }

                                    HorizontalLayout {
                                        alignment: space-between;
                                        spacing: 10px;

                                        Text {
                                            text: "Quick Play";
                                            color: #A1A1AA;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        if root.quick-play-has-resume && (!root.quick-play-resume-is-world || root.quick-play-sp-supported) : Rectangle {
                                            height: 28px * Theme.ui-scale;
                                            background: resume-qp-area.pressed ? #7F2326 : (resume-qp-area.has-hover ? #3A1A1E : #231618);
                                            border-width: 1px;
                                            border-color: #C93B3B;
                                            border-radius: 5px;

                                            HorizontalLayout {
                                                padding-left: 10px;
                                                padding-right: 10px;
                                                spacing: 6px;
                                                alignment: center;

                                                Path {
                                                    width: 10px;
                                                    height: 10px;
                                                    y: (parent.height - self.height) / 2;
                                                    viewbox-width: 16;
                                                    viewbox-height: 16;
                                                    fill: #F4F4F5;
                                                    commands: "M 4 3 L 13 8 L 4 13 Z";
                                                }

                                                Text {
                                                    text: "Resume: " + root.quick-play-resume-label;
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                            }

                                            resume-qp-area := TouchArea {
                                                enabled: !root.is-launching;
                                                clicked => {
                                                    root.quick-play-launch-clicked(
                                                        root.quick-play-resume-is-world,
                                                        root.quick-play-resume-target-id
                                                    );
                                                }
                                            }
                                        }
                                    }

                                    if !root.quick-play-sp-supported && root.quick-play-worlds.length > 0 : Text {
                                        text: "Singleplayer Quick Play requires Minecraft 1.20+ (world chips are disabled on this version).";
                                        color: #71717A;
                                        font-size: 11px * Theme.ui-scale;
                                        wrap: word-wrap;
                                    }

                                    // Recent Singleplayer Worlds
                                    if root.quick-play-worlds.length > 0 : VerticalLayout {
                                        spacing: 6px;

                                        Text {
                                            text: "Worlds";
                                            color: #71717A;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;

                                            for w in root.quick-play-worlds : Rectangle {
                                                horizontal-stretch: 1;
                                                height: 32px * Theme.ui-scale;
                                                opacity: root.quick-play-sp-supported ? 1.0 : 0.45;
                                                background: (root.quick-play-sp-supported && world-chip-area.pressed)
                                                    ? #26262C
                                                    : ((root.quick-play-sp-supported && world-chip-area.has-hover) ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: (root.quick-play-sp-supported && world-chip-area.has-hover) ? #34343B : #242429;
                                                border-radius: 6px;

                                                HorizontalLayout {
                                                    padding-left: 10px;
                                                    padding-right: 10px;
                                                    spacing: 6px;
                                                    alignment: space-between;

                                                    Text {
                                                        horizontal-stretch: 1;
                                                        min-width: 0px;
                                                        text: w.label;
                                                        color: root.quick-play-sp-supported ? #F4F4F5 : #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        vertical-alignment: center;
                                                        overflow: elide;
                                                    }

                                                    if !root.quick-play-sp-supported : Text {
                                                        text: "1.20+";
                                                        color: #71717A;
                                                        font-size: 10px * Theme.ui-scale;
                                                        vertical-alignment: center;
                                                    }
                                                }

                                                world-chip-area := TouchArea {
                                                    enabled: root.quick-play-sp-supported && !root.is-launching;
                                                    clicked => {
                                                        root.quick-play-launch-clicked(true, w.target-id);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Multiplayer Servers
                                    if root.quick-play-servers.length > 0 : VerticalLayout {
                                        spacing: 6px;

                                        Text {
                                            text: "Servers";
                                            color: #71717A;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;

                                            for s in root.quick-play-servers : Rectangle {
                                                horizontal-stretch: 1;
                                                height: 32px * Theme.ui-scale;
                                                background: srv-chip-area.pressed
                                                    ? #26262C
                                                    : (srv-chip-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: srv-chip-area.has-hover ? #34343B : #242429;
                                                border-radius: 6px;

                                                HorizontalLayout {
                                                    padding-left: 10px;
                                                    padding-right: 10px;
                                                    spacing: 6px;
                                                    alignment: space-between;

                                                    Text {
                                                        horizontal-stretch: 1;
                                                        min-width: 0px;
                                                        text: s.label;
                                                        color: #F4F4F5;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        vertical-alignment: center;
                                                        overflow: elide;
                                                    }
                                                }

                                                srv-chip-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.quick-play-launch-clicked(false, s.target-id);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                }
                            }

                            // Pinned Bottom Launch Bar (60px height, 1px top divider)
                            Rectangle {
                                height: 60px * Theme.ui-scale;
                                background: #141417;

                                // 1px top hairline
                                Rectangle {
                                    y: 0px;
                                    width: 100%;
                                    height: 1px;
                                    background: #242429;
                                }

                                // Integrated thin 3px progress bar along the top edge (visible only when active)
                                if root.is-launching || root.progress-value > 0.0 : Rectangle {
                                    y: 0px;
                                    x: 0px;
                                    width: parent.width * Math.clamp(root.progress-value, 0.0, 1.0);
                                    height: 3px;
                                    background: root.is-error ? #EF4444 : #C93B3B;
                                    animate width { duration: 150ms; easing: ease-out; }
                                }

                                HorizontalLayout {
                                    padding-left: 24px;
                                    padding-right: 24px;
                                    alignment: space-between;

                                    Text {
                                        horizontal-stretch: 1;
                                        text: (root.is-launching || root.is-error)
                                            ? root.status-text
                                            : (root.manage-playtime-text != "0m" ? ("Playtime: " + root.manage-playtime-text) : "Ready to launch");
                                        color: root.is-error ? #EF4444 : (root.is-launching ? #F4F4F5 : #8E8E93);
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }

                                    Rectangle {
                                        width: 136px;
                                        height: 38px * Theme.ui-scale;
                                        y: (parent.height - self.height) / 2;
                                        background: root.is-launching
                                            ? #7F2326
                                            : (launch-area.pressed ? #A82E2E : (launch-area.has-hover ? #D94646 : #C93B3B));
                                        border-radius: 6px;

                                        HorizontalLayout {
                                            alignment: center;
                                            spacing: 8px;

                                            if !root.is-launching : Path {
                                                width: 12px;
                                                height: 12px;
                                                y: (parent.height - self.height) / 2;
                                                viewbox-width: 16;
                                                viewbox-height: 16;
                                                fill: #F4F4F5;
                                                commands: "M 4 3 L 13 8 L 4 13 Z";
                                            }

                                            Text {
                                                text: root.is-launching ? "Preparing..." : "Launch";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 600;
                                                vertical-alignment: center;
                                            }
                                        }

                                        launch-area := TouchArea {
                                            enabled: !root.is-launching;
                                            clicked => { root.launch-clicked(); }
                                        }
                                    }
                                }
                            }
                        }

                        // =====================================================
                        // Mods View (active-tab == 1)
                        // =====================================================
                        if root.active-tab == 1 : VerticalLayout {
                            vertical-stretch: 1;
                            padding-left: 24px;
                            padding-right: 24px;
                            padding-top: 16px;
                            padding-bottom: 14px;
                            spacing: 12px;

                            // Sub-filter row + channel + updates
                            HorizontalLayout {
                                height: 32px * Theme.ui-scale;
                                alignment: space-between;

                                HorizontalLayout {
                                    spacing: 4px;

                                    for kind-item in [
                                        { id: 0, label: "Mods" },
                                        { id: 1, label: "Packs" },
                                        { id: 2, label: "Shaders" },
                                        { id: 3, label: "Shots" },
                                    ] : Rectangle {
                                        width: 64px;
                                        height: 30px * Theme.ui-scale;
                                        background: root.active-content-kind == kind-item.id
                                            ? #231618
                                            : (kind-area.has-hover ? #1F1F24 : transparent);
                                        border-width: 1px;
                                        border-color: root.active-content-kind == kind-item.id ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: kind-item.label;
                                            color: root.active-content-kind == kind-item.id ? #F4F4F5 : #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        kind-area := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => {
                                                root.active-content-kind = kind-item.id;
                                                root.mods-content-kind-changed(kind-item.id);
                                            }
                                        }
                                    }
                                }

                                if root.active-content-kind == 0 : HorizontalLayout {
                                    spacing: 8px;

                                    Rectangle {
                                        width: 82px;
                                        height: 30px * Theme.ui-scale;
                                        background: ch-btn.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.mod-update-channel;
                                            color: #D4D4D8;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        ch-btn := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-cycle-channel-clicked(); }
                                        }
                                    }

                                    Rectangle {
                                        width: 112px;
                                        height: 30px * Theme.ui-scale;
                                        background: chk-upd-btn.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.updates-btn-text;
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        chk-upd-btn := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-check-updates-clicked(); }
                                        }
                                    }

                                    Rectangle {
                                        width: 116px;
                                        height: 30px * Theme.ui-scale;
                                        background: upg-ver-tab-btn.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: upg-ver-tab-btn.has-hover ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: "Upgrade Version...";
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        upg-ver-tab-btn := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => {
                                                root.show-upgrade-modal = true;
                                                root.upgrade-modal-opened();
                                            }
                                        }
                                    }

                                    if root.has-mod-updates : Rectangle {
                                        width: 88px;
                                        height: 30px * Theme.ui-scale;
                                        background: upd-all-btn.pressed ? #A82E2E : (upd-all-btn.has-hover ? #D94646 : #C93B3B);
                                        border-radius: 5px;

                                        Text {
                                            text: "Update All";
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 600;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        upd-all-btn := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-update-all-clicked(); }
                                        }
                                    }
                                }
                            }

                            // Built-in Deostone Client opt-out toggle (only for 1.8.9 Ornithe or >=26.4 Fabric)
                            if root.active-content-kind == 0 && root.show-bundle-deostone-client : Rectangle {
                                height: 42px * Theme.ui-scale;
                                background: #141417;
                                border-width: 1px;
                                border-color: #242429;
                                border-radius: 6px;

                                HorizontalLayout {
                                    padding-left: 12px;
                                    padding-right: 10px;
                                    alignment: space-between;

                                    VerticalLayout {
                                        alignment: center;
                                        spacing: 1px;

                                        Text {
                                            text: "Bundle Deostone Client";
                                            color: #F4F4F5;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: 500;
                                        }

                                        Text {
                                            text: "Auto-sync built-in Deostone Client JAR before launch";
                                            color: #8E8E93;
                                            font-size: 11px * Theme.ui-scale;
                                        }
                                    }

                                    Rectangle {
                                        width: 58px;
                                        height: 28px * Theme.ui-scale;
                                        y: (parent.height - self.height) / 2;
                                        background: root.bundle-deostone-client ? #231618 : (bundle-client-area.has-hover ? #1F1F24 : #101013);
                                        border-width: 1px;
                                        border-color: root.bundle-deostone-client ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.bundle-deostone-client ? "ON" : "OFF";
                                            color: root.bundle-deostone-client ? #F4F4F5 : #8E8E93;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 600;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        bundle-client-area := TouchArea {
                                            enabled: !root.is-mods-busy && !root.is-launching;
                                            clicked => {
                                                root.mods-bundle-deostone-client-toggled(!root.bundle-deostone-client);
                                            }
                                        }
                                    }
                                }
                            }

                            // Provider toggle (Modrinth | CurseForge) + Add Local .jar (Mods sub-tab only)
                            if root.active-content-kind == 0 : HorizontalLayout {
                                height: 28px * Theme.ui-scale;
                                alignment: space-between;

                                HorizontalLayout {
                                    spacing: 4px;

                                    for prov in [
                                        { id: 0, label: "Modrinth" },
                                        { id: 1, label: "CurseForge" },
                                    ] : Rectangle {
                                        width: 84px;
                                        height: 26px * Theme.ui-scale;
                                        background: root.active-mod-provider == prov.id
                                            ? #231618
                                            : (prov-area.has-hover ? #1F1F24 : #141417);
                                        border-width: 1px;
                                        border-color: root.active-mod-provider == prov.id ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: prov.label;
                                            color: root.active-mod-provider == prov.id ? #F4F4F5 : #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        prov-area := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => {
                                                root.active-mod-provider = prov.id;
                                                root.mods-provider-changed(prov.id);
                                            }
                                        }
                                    }
                                }

                                HorizontalLayout {
                                    spacing: 6px;

                                    if root.library-mod-count > 0 : Rectangle {
                                        width: 124px;
                                        height: 26px * Theme.ui-scale;
                                        background: root.collapse-libraries ? #231618 : (lib-toggle-area.has-hover ? #1F1F24 : #141417);
                                        border-width: 1px;
                                        border-color: root.collapse-libraries ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.collapse-libraries
                                                ? "Libraries (" + root.library-mod-count + ") ▸"
                                                : "Hide Libs (" + root.library-mod-count + ")";
                                            color: root.collapse-libraries ? #F4F4F5 : #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        lib-toggle-area := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-toggle-collapse-libraries-clicked(); }
                                        }
                                    }

                                    Rectangle {
                                        width: 72px;
                                        height: 26px * Theme.ui-scale;
                                        background: root.bisect-active ? #231618 : (bisect-start-area.has-hover ? #1F1F24 : #141417);
                                        border-width: 1px;
                                        border-color: root.bisect-active ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.bisect-active ? "Bisecting" : "Bisect";
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        bisect-start-area := TouchArea {
                                            enabled: !root.is-mods-busy && !root.is-launching;
                                            clicked => {
                                                if root.bisect-active {
                                                    root.active-tab = 0;
                                                } else {
                                                    root.bisect-start-clicked(true);
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        width: 108px;
                                        height: 26px * Theme.ui-scale;
                                        background: add-local-jar-area.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: add-local-jar-area.has-hover ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: "Add Local .jar";
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        add-local-jar-area := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-add-local-jar-clicked(); }
                                        }
                                    }
                                }
                            }

                            // Compact SMP Pack Sync bar (Mods sub-tab only)
                            if root.active-content-kind == 0 : Rectangle {
                                background: #141417;
                                border-width: 1px;
                                border-color: #242429;
                                border-radius: 6px;

                                VerticalLayout {
                                    padding: 8px;
                                    spacing: 6px;

                                    HorizontalLayout {
                                        spacing: 8px;
                                        alignment: space-between;

                                        HorizontalLayout {
                                            spacing: 6px;
                                            alignment: start;

                                            Text {
                                                text: "SMP Pack Sync";
                                                color: #F4F4F5;
                                                font-size: 11px * Theme.ui-scale;
                                                font-weight: 600;
                                                vertical-alignment: center;
                                            }

                                            if root.remote-pack-last-version != "" : Rectangle {
                                                width: 68px;
                                                height: 16px * Theme.ui-scale;
                                                y: (parent.height - self.height) / 2;
                                                background: #162436;
                                                border-width: 1px;
                                                border-color: #2563DA;
                                                border-radius: 3px;

                                                Text {
                                                    text: "v" + root.remote-pack-last-version;
                                                    color: #7DD3FC;
                                                    font-size: 9px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                            }
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;

                                            if root.remote-pack-url != "" : Rectangle {
                                                width: 48px;
                                                height: 22px * Theme.ui-scale;
                                                background: pack-clr-btn.has-hover ? #231618 : #101013;
                                                border-width: 1px;
                                                border-color: pack-clr-btn.has-hover ? #C93B3B : #242429;
                                                border-radius: 4px;

                                                Text {
                                                    text: "Clear";
                                                    color: #A1A1AA;
                                                    font-size: 10px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pack-clr-btn := TouchArea {
                                                    enabled: !root.is-pack-syncing && !root.is-mods-busy;
                                                    clicked => { root.mods-pack-url-cleared(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 108px;
                                                height: 22px * Theme.ui-scale;
                                                background: pack-exp-btn.has-hover ? #1F1F24 : #101013;
                                                border-width: 1px;
                                                border-color: pack-exp-btn.has-hover ? #38BDF8 : #242429;
                                                border-radius: 4px;

                                                Text {
                                                    text: "Export Pack JSON";
                                                    color: #E4E4E7;
                                                    font-size: 10px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pack-exp-btn := TouchArea {
                                                    enabled: !root.is-pack-syncing && !root.is-mods-busy;
                                                    clicked => { root.mods-pack-export-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 120px;
                                                height: 22px * Theme.ui-scale;
                                                background: pack-srv-exp-btn.has-hover ? #1F1F24 : #101013;
                                                border-width: 1px;
                                                border-color: pack-srv-exp-btn.has-hover ? #C93B3B : #242429;
                                                border-radius: 4px;
                                                opacity: root.is-exporting-server ? 0.65 : 1.0;

                                                Text {
                                                    text: root.is-exporting-server ? "Exporting..." : "Export SMP Server...";
                                                    color: #E4E4E7;
                                                    font-size: 10px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pack-srv-exp-btn := TouchArea {
                                                    enabled: !root.is-pack-syncing && !root.is-mods-busy && !root.is-exporting-server;
                                                    clicked => { root.export-server-clicked(); }
                                                }
                                            }
                                        }
                                    }

                                    Text {
                                        text: root.remote-pack-status != ""
                                            ? root.remote-pack-status
                                            : "Link a deostone-pack.json URL to delta-sync Server Pack mods while keeping Personal mods untouched.";
                                        color: #8E8E93;
                                        font-size: 10px * Theme.ui-scale;
                                        wrap: word-wrap;
                                    }

                                    HorizontalLayout {
                                        spacing: 6px;

                                        Rectangle {
                                            horizontal-stretch: 1;
                                            height: 26px * Theme.ui-scale;
                                            background: #101013;
                                            border-width: 1px;
                                            border-color: pack-url-input.has-focus ? #38BDF8 : #242429;
                                            border-radius: 4px;

                                            HorizontalLayout {
                                                padding-left: 8px;
                                                padding-right: 8px;

                                                pack-url-input := TextInput {
                                                    text <=> root.remote-pack-url;
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    vertical-alignment: center;
                                                    accepted => {
                                                        root.mods-pack-sync-clicked(root.remote-pack-url);
                                                    }
                                                }
                                            }
                                        }

                                        Rectangle {
                                            width: 82px;
                                            height: 26px * Theme.ui-scale;
                                            background: root.is-pack-syncing
                                                ? #1F2937
                                                : (pack-sync-btn.has-hover ? #2563DA : #1D4ED8);
                                            border-radius: 4px;

                                            Text {
                                                text: root.is-pack-syncing ? "Syncing..." : "Sync Now";
                                                color: #F4F4F5;
                                                font-size: 11px * Theme.ui-scale;
                                                font-weight: 600;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }

                                            pack-sync-btn := TouchArea {
                                                enabled: !root.is-pack-syncing && !root.is-mods-busy;
                                                clicked => {
                                                    root.mods-pack-sync-clicked(root.remote-pack-url);
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Inline CurseForge API key prompt when switching to CurseForge without a key
                            if root.active-content-kind == 0 && root.active-mod-provider == 1 && !root.cf-has-api-key : Rectangle {
                                height: 64px * Theme.ui-scale;
                                background: #141417;
                                border-width: 1px;
                                border-color: #2E2426;
                                border-radius: 6px;

                                VerticalLayout {
                                    padding: 8px;
                                    spacing: 6px;

                                    HorizontalLayout {
                                        spacing: 4px;
                                        alignment: start;

                                        Text {
                                            text: "CurseForge API key required — get a free key at";
                                            color: #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            vertical-alignment: center;
                                        }

                                        Rectangle {
                                            width: 140px;
                                            height: 16px;

                                            Text {
                                                text: "console.curseforge.com";
                                                color: cf-link-area.has-hover ? #F87171 : #C93B3B;
                                                font-size: 11px * Theme.ui-scale;
                                                font-weight: 600;
                                                vertical-alignment: center;
                                            }

                                            cf-link-area := TouchArea {
                                                clicked => { root.mods-cf-open-console-clicked(); }
                                            }
                                        }
                                    }

                                    HorizontalLayout {
                                        spacing: 6px;

                                        Rectangle {
                                            horizontal-stretch: 1;
                                            height: 26px * Theme.ui-scale;
                                            background: #101013;
                                            border-width: 1px;
                                            border-color: cf-key-input.has-focus ? #C93B3B : #242429;
                                            border-radius: 4px;

                                            HorizontalLayout {
                                                padding-left: 8px;
                                                padding-right: 8px;

                                                cf-key-input := TextInput {
                                                    text <=> root.cf-api-key-input;
                                                    input-type: password;
                                                    color: #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    vertical-alignment: center;
                                                    accepted => {
                                                        root.mods-cf-save-key-clicked(root.cf-api-key-input);
                                                    }
                                                }
                                            }
                                        }

                                        Rectangle {
                                            width: 78px;
                                            height: 26px * Theme.ui-scale;
                                            background: cf-save-btn.has-hover ? #D94646 : #C93B3B;
                                            border-radius: 4px;

                                            Text {
                                                text: "Save Key";
                                                color: #F4F4F5;
                                                font-size: 11px * Theme.ui-scale;
                                                font-weight: 600;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }

                                            cf-save-btn := TouchArea {
                                                clicked => {
                                                    root.mods-cf-save-key-clicked(root.cf-api-key-input);
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Blocked CurseForge download auto-importer status banner
                            if root.cf-waiting-download : Rectangle {
                                height: 34px * Theme.ui-scale;
                                background: #271E11;
                                border-width: 1px;
                                border-color: #4A3718;
                                border-radius: 6px;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 8px;
                                    spacing: 8px;

                                    Text {
                                        horizontal-stretch: 1;
                                        text: "Waiting for " + root.cf-waiting-filename + " in Downloads...";
                                        color: #FBBF24;
                                        font-size: 11px * Theme.ui-scale;
                                        font-weight: 500;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }

                                    Rectangle {
                                        width: 60px;
                                        height: 22px;
                                        y: (parent.height - self.height) / 2;
                                        background: cf-cancel-dl.has-hover ? #3F2D15 : #1C160D;
                                        border-width: 1px;
                                        border-color: #6B4E23;
                                        border-radius: 4px;

                                        Text {
                                            text: "Cancel";
                                            color: #F4F4F5;
                                            font-size: 10px * Theme.ui-scale;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        cf-cancel-dl := TouchArea {
                                            clicked => { root.mods-cf-cancel-download-clicked(); }
                                        }
                                    }
                                }
                            }

                            // Search bar (hidden in Shots tab)
                            if root.active-content-kind != 3 : HorizontalLayout {
                                height: 34px * Theme.ui-scale;
                                spacing: 8px;

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 34px * Theme.ui-scale;
                                    background: #121214;
                                    border-width: 1px;
                                    border-color: mod-search-input.has-focus ? #C93B3B : #242429;
                                    border-radius: 6px;

                                    HorizontalLayout {
                                        padding-left: 10px;
                                        padding-right: 8px;
                                        spacing: 8px;

                                        Path {
                                            width: 13px;
                                            height: 13px;
                                            y: (parent.height - self.height) / 2;
                                            viewbox-width: 16;
                                            viewbox-height: 16;
                                            stroke: mod-search-input.has-focus ? #F4F4F5 : #8E8E93;
                                            stroke-width: 1.6px;
                                            fill: transparent;
                                            commands: "M 7 2.5 A 4.5 4.5 0 1 0 7 11.5 A 4.5 4.5 0 1 0 7 2.5 M 10.5 10.5 L 14 14";
                                        }

                                        mod-search-input := TextInput {
                                            horizontal-stretch: 1;
                                            text <=> root.mod-search-query;
                                            color: #F4F4F5;
                                            font-size: 12px * Theme.ui-scale;
                                            vertical-alignment: center;
                                            accepted => {
                                                root.mods-search-clicked(root.mod-search-query);
                                            }
                                        }

                                        if root.mod-search-query != "" || root.showing-search-results : Rectangle {
                                            width: 22px;
                                            height: 22px;
                                            y: (parent.height - self.height) / 2;
                                            border-radius: 4px;
                                            background: clr-search-area.has-hover ? #1F1F24 : transparent;

                                            Path {
                                                width: 10px;
                                                height: 10px;
                                                x: (parent.width - self.width) / 2;
                                                y: (parent.height - self.height) / 2;
                                                viewbox-width: 16;
                                                viewbox-height: 16;
                                                stroke: #A1A1AA;
                                                stroke-width: 1.6px;
                                                fill: transparent;
                                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                                            }

                                            clr-search-area := TouchArea {
                                                clicked => {
                                                    root.mod-search-query = "";
                                                    root.mods-clear-search-clicked();
                                                }
                                            }
                                        }
                                    }
                                }

                                Rectangle {
                                    width: 78px;
                                    height: 34px * Theme.ui-scale;
                                    background: search-go-area.pressed ? #A82E2E : (search-go-area.has-hover ? #D94646 : #C93B3B);
                                    border-radius: 6px;

                                    Text {
                                        text: "Search";
                                        color: #F4F4F5;
                                        font-size: 12px * Theme.ui-scale;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    search-go-area := TouchArea {
                                        enabled: !root.is-mods-busy;
                                        clicked => { root.mods-search-clicked(root.mod-search-query); }
                                    }
                                }
                            }

                            // Flat ScrollView (hairline-separated rows, no card-in-card boxing)
                            ScrollView {
                                vertical-stretch: 1;
                                content-width: self.visible-width;
                                horizontal-scrollbar-policy: always-off;

                                VerticalLayout {
                                    spacing: 0px;
                                    alignment: start;

                                    if root.active-content-kind == 3 && root.screenshots-list.length == 0 : Rectangle {
                                        height: 80px;
                                        Text {
                                            text: "No .png screenshots in instances/" + root.selected-instance-id + "/screenshots/";
                                            color: #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.active-content-kind == 3 && root.screenshots-list.length > 0 : VerticalLayout {
                                        spacing: 0px;

                                        for shot in root.screenshots-list : Rectangle {
                                            height: 48px * Theme.ui-scale;

                                            HorizontalLayout {
                                                spacing: 8px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    Text {
                                                        text: shot.filename;
                                                        color: #F4F4F5;
                                                        font-size: 12px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        overflow: elide;
                                                    }

                                                    Text {
                                                        text: shot.size-text + " · " + shot.timestamp;
                                                        color: #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 54px;
                                                    height: 26px * Theme.ui-scale;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-copy-btn.has-hover ? #1F1F24 : #141417;
                                                    border-width: 1px;
                                                    border-color: #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Copy";
                                                        color: #F4F4F5;
                                                        font-size: 11px * Theme.ui-scale;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    shot-copy-btn := TouchArea {
                                                        clicked => { root.screenshot-copy-clicked(shot.path); }
                                                    }
                                                }

                                                Rectangle {
                                                    width: 82px;
                                                    height: 26px * Theme.ui-scale;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-open-btn.has-hover ? #1F1F24 : #141417;
                                                    border-width: 1px;
                                                    border-color: #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Open Folder";
                                                        color: #F4F4F5;
                                                        font-size: 11px * Theme.ui-scale;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    shot-open-btn := TouchArea {
                                                        clicked => { root.screenshot-open-folder-clicked(); }
                                                    }
                                                }

                                                Rectangle {
                                                    width: 58px;
                                                    height: 26px * Theme.ui-scale;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-del-btn.has-hover ? #231618 : #141417;
                                                    border-width: 1px;
                                                    border-color: shot-del-btn.has-hover ? #C93B3B : #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Delete";
                                                        color: #EF4444;
                                                        font-size: 11px * Theme.ui-scale;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    shot-del-btn := TouchArea {
                                                        clicked => { root.screenshot-delete-clicked(shot.path); }
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                y: parent.height - 1px;
                                                width: 100%;
                                                height: 1px;
                                                background: #242429;
                                            }
                                        }
                                    }

                                    if root.active-content-kind != 3 && !root.showing-search-results && root.installed-mods.length == 0 : Rectangle {
                                        height: 80px;
                                        Text {
                                            text: root.active-content-kind == 0
                                                ? ("No .jar mods installed in instances/" + root.selected-instance-id + "/mods/")
                                                : (root.active-content-kind == 1
                                                    ? ("No .zip resource packs in instances/" + root.selected-instance-id + "/resourcepacks/")
                                                    : ("No .zip shader packs in instances/" + root.selected-instance-id + "/shaderpacks/"));
                                            color: #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.active-content-kind != 3 && !root.showing-search-results : VerticalLayout {
                                        spacing: 0px;

                                        // Server Pack vs Personal filter pills (Mods sub-tab)
                                        if root.active-content-kind == 0 : HorizontalLayout {
                                            padding-bottom: 6px;
                                            spacing: 6px;
                                            alignment: start;

                                            for f in [
                                                { id: 0, label: "All Mods" },
                                                { id: 1, label: "Server Pack (" + root.pack-mod-count + ")" },
                                                { id: 2, label: "Personal (" + root.personal-mod-count + ")" },
                                            ] : Rectangle {
                                                height: 22px * Theme.ui-scale;
                                                background: root.mod-origin-filter == f.id
                                                    ? (f.id == 1 ? #162436 : (f.id == 2 ? #12261D : #231618))
                                                    : (orig-f-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.mod-origin-filter == f.id
                                                    ? (f.id == 1 ? #38BDF8 : (f.id == 2 ? #34D399 : #C93B3B))
                                                    : #242429;
                                                border-radius: 4px;

                                                HorizontalLayout {
                                                    padding-left: 8px;
                                                    padding-right: 8px;

                                                    Text {
                                                        text: f.label;
                                                        color: root.mod-origin-filter == f.id ? #F4F4F5 : #A1A1AA;
                                                        font-size: 10px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        vertical-alignment: center;
                                                    }
                                                }

                                                orig-f-area := TouchArea {
                                                    clicked => {
                                                        root.mod-origin-filter = f.id;
                                                        root.mods-origin-filter-changed(f.id);
                                                    }
                                                }
                                            }
                                        }

                                        for item in root.installed-mods : Rectangle {
                                            height: 50px * Theme.ui-scale;
                                            opacity: item.enabled ? 1.0 : 0.65;

                                            HorizontalLayout {
                                                spacing: 10px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    HorizontalLayout {
                                                        spacing: 8px;
                                                        alignment: start;

                                                        Text {
                                                            text: item.display-name;
                                                            color: #F4F4F5;
                                                            font-size: 13px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            vertical-alignment: center;
                                                        }

                                                        if item.is-core : Text {
                                                            text: "Core";
                                                            color: #8E8E93;
                                                            font-size: 11px * Theme.ui-scale;
                                                            vertical-alignment: center;
                                                        }

                                                        if root.active-content-kind == 0 : Rectangle {
                                                            width: item.origin == "pack" ? 40px : (item.origin == "managed" ? 56px : 58px);
                                                            height: 16px;
                                                            y: (parent.height - self.height) / 2;
                                                            background: item.origin == "pack"
                                                                ? #162436
                                                                : (item.origin == "managed" ? #271E11 : #12261D);
                                                            border-width: 1px;
                                                            border-color: item.origin == "pack"
                                                                ? #2563DA
                                                                : (item.origin == "managed" ? #B45309 : #059669);
                                                            border-radius: 3px;

                                                            Text {
                                                                text: item.origin == "pack"
                                                                    ? "PACK"
                                                                    : (item.origin == "managed" ? "MANAGED" : "PERSONAL");
                                                                color: item.origin == "pack"
                                                                    ? #7DD3FC
                                                                    : (item.origin == "managed" ? #FBBF24 : #6CE7B7);
                                                                font-size: 9px * Theme.ui-scale;
                                                                font-weight: 600;
                                                                horizontal-alignment: center;
                                                                vertical-alignment: center;
                                                            }
                                                        }

                                                        if root.active-content-kind == 0 && item.side != "" : Rectangle {
                                                            width: item.side == "server" ? 44px : (item.side == "client" ? 40px : 36px);
                                                            height: 16px;
                                                            y: (parent.height - self.height) / 2;
                                                            background: item.side == "client"
                                                                ? #1E1B3A
                                                                : (item.side == "server" ? #112824 : #1E1E24);
                                                            border-width: 1px;
                                                            border-color: item.side == "client"
                                                                ? #6366F1
                                                                : (item.side == "server" ? #14B8A6 : #3F3F46);
                                                            border-radius: 3px;

                                                            Text {
                                                                text: item.side == "client"
                                                                    ? "Client"
                                                                    : (item.side == "server" ? "Server" : "Both");
                                                                color: item.side == "client"
                                                                    ? #A5B4FC
                                                                    : (item.side == "server" ? #4FEAD4 : #D4D4D8);
                                                                font-size: 9px * Theme.ui-scale;
                                                                font-weight: 600;
                                                                horizontal-alignment: center;
                                                                vertical-alignment: center;
                                                            }
                                                        }

                                                        if item.version-type != "" : Rectangle {
                                                            width: item.version-type == "ALPHA" ? 44px : 38px;
                                                            height: 16px;
                                                            y: (parent.height - self.height) / 2;
                                                            background: item.version-type == "ALPHA" ? #26162B : #2B1F0E;
                                                            border-width: 1px;
                                                            border-color: item.version-type == "ALPHA" ? #7E3AF2 : #B45309;
                                                            border-radius: 3px;

                                                            Text {
                                                                text: item.version-type;
                                                                color: item.version-type == "ALPHA" ? #D8B4FE : #FBBF24;
                                                                font-size: 9px * Theme.ui-scale;
                                                                font-weight: 600;
                                                                horizontal-alignment: center;
                                                                vertical-alignment: center;
                                                            }
                                                        }

                                                        if item.has-update : Text {
                                                            text: item.update-version-type != ""
                                                                ? ("Update: " + item.update-version + " (" + item.update-version-type + ")")
                                                                : ("Update: " + item.update-version);
                                                            color: #C93B3B;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            vertical-alignment: center;
                                                        }
                                                    }

                                                    Text {
                                                        text: item.filename + " · " + item.size-text;
                                                        color: #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        overflow: elide;
                                                    }
                                                }

                                                HorizontalLayout {
                                                    spacing: 6px;

                                                    if item.has-update : Rectangle {
                                                        width: 68px;
                                                        height: 26px * Theme.ui-scale;
                                                        y: (parent.height - self.height) / 2;
                                                        background: upd-row-area.pressed ? #A82E2E : (upd-row-area.has-hover ? #D94646 : #C93B3B);
                                                        border-radius: 4px;

                                                        Text {
                                                            text: "Update";
                                                            color: #F4F4F5;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        upd-row-area := TouchArea {
                                                            enabled: !root.is-mods-busy;
                                                            clicked => { root.mods-update-clicked(item.sha1); }
                                                        }
                                                    }

                                                    if root.active-content-kind == 0 && item.origin != "managed" : Rectangle {
                                                        width: 72px;
                                                        height: 26px * Theme.ui-scale;
                                                        y: (parent.height - self.height) / 2;
                                                        background: orig-swap-area.has-hover ? #1F1F24 : #141417;
                                                        border-width: 1px;
                                                        border-color: orig-swap-area.has-hover
                                                            ? (item.origin == "pack" ? #34D399 : #38BDF8)
                                                            : #242429;
                                                        border-radius: 4px;

                                                        Text {
                                                            text: item.origin == "pack" ? "-> Personal" : "-> Pack";
                                                            color: item.origin == "pack" ? #6CE7B7 : #7DD3FC;
                                                            font-size: 10px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        orig-swap-area := TouchArea {
                                                            enabled: !root.is-mods-busy && !root.is-pack-syncing;
                                                            clicked => { root.mods-toggle-origin-clicked(item.filename); }
                                                        }
                                                    }

                                                    if root.active-content-kind == 0 : Rectangle {
                                                        width: 58px;
                                                        height: 26px * Theme.ui-scale;
                                                        y: (parent.height - self.height) / 2;
                                                        background: item.locked ? #231618 : (lock-row-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: item.locked ? #C93B3B : #242429;
                                                        border-radius: 4px;

                                                        Text {
                                                            text: item.locked ? "Pinned" : "Pin";
                                                            color: item.locked ? #F4F4F5 : #A1A1AA;
                                                            font-size: 11px * Theme.ui-scale;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        lock-row-area := TouchArea {
                                                            enabled: !root.is-mods-busy;
                                                            clicked => { root.mods-lock-toggle-clicked(item.filename); }
                                                        }
                                                    }

                                                    Rectangle {
                                                        width: 46px;
                                                        height: 26px * Theme.ui-scale;
                                                        y: (parent.height - self.height) / 2;
                                                        background: item.enabled ? #231618 : (toggle-row-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: item.enabled ? #C93B3B : #242429;
                                                        border-radius: 4px;

                                                        Text {
                                                            text: item.enabled ? "ON" : "OFF";
                                                            color: item.enabled ? #F4F4F5 : #8E8E93;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 600;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        toggle-row-area := TouchArea {
                                                            enabled: !root.is-mods-busy;
                                                            clicked => { root.mods-toggle-clicked(item.sha1); }
                                                        }
                                                    }

                                                    if !item.is-core : Rectangle {
                                                        width: 28px;
                                                        height: 26px * Theme.ui-scale;
                                                        y: (parent.height - self.height) / 2;
                                                        background: del-row-area.has-hover ? #231618 : #141417;
                                                        border-width: 1px;
                                                        border-color: del-row-area.has-hover ? #C93B3B : #242429;
                                                        border-radius: 4px;

                                                        Path {
                                                            width: 12px;
                                                            height: 12px;
                                                            x: (parent.width - self.width) / 2;
                                                            y: (parent.height - self.height) / 2;
                                                            viewbox-width: 16;
                                                            viewbox-height: 16;
                                                            stroke: del-row-area.has-hover ? #EF4444 : #8E8E93;
                                                            stroke-width: 1.5px;
                                                            fill: transparent;
                                                            commands: "M 3 4.5 L 13 4.5 M 6 4.5 L 6 2.5 L 10 2.5 L 10 4.5 M 4.5 4.5 L 5 13.5 L 11 13.5 L 11.5 4.5";
                                                        }

                                                        del-row-area := TouchArea {
                                                            enabled: !root.is-mods-busy;
                                                            clicked => { root.mods-delete-clicked(item.sha1); }
                                                        }
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                y: parent.height - 1px;
                                                width: 100%;
                                                height: 1px;
                                                background: #242429;
                                            }
                                        }
                                    }

                                    // Recommended mods (1-click install)
                                    if !root.showing-search-results && root.active-content-kind == 0 && root.mod-search-query == "" && root.recommended-mods.length > 0 : VerticalLayout {
                                        padding-top: 14px;
                                        spacing: 0px;

                                        Text {
                                            text: "Recommended for " + root.selected-instance-version;
                                            color: #A1A1AA;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: 500;
                                        }

                                        Rectangle { height: 6px; }

                                        for rec in root.recommended-mods : Rectangle {
                                            height: 50px * Theme.ui-scale;

                                            HorizontalLayout {
                                                spacing: 10px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    Text {
                                                        text: rec.title;
                                                        color: #F4F4F5;
                                                        font-size: 13px * Theme.ui-scale;
                                                        font-weight: 500;
                                                    }

                                                    Text {
                                                        text: rec.description;
                                                        color: #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 78px;
                                                    height: 28px * Theme.ui-scale;
                                                    y: (parent.height - self.height) / 2;
                                                    background: rec.installed ? #141417 : (rec.installing ? #231618 : (rec-inst-area.pressed ? #A82E2E : (rec-inst-area.has-hover ? #D94646 : #C93B3B)));
                                                    border-width: (rec.installed || rec.installing) ? 1px : 0px;
                                                    border-color: rec.installing ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: rec.installed ? "Installed" : (rec.installing ? "Installing" : "Install");
                                                        color: rec.installed ? #8E8E93 : #F4F4F5;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    rec-inst-area := TouchArea {
                                                        enabled: !rec.installed && !rec.installing && !root.is-mods-busy;
                                                        clicked => { root.mods-install-clicked(rec.slug); }
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                y: parent.height - 1px;
                                                width: 100%;
                                                height: 1px;
                                                background: #242429;
                                            }
                                        }
                                    }

                                    // Search results
                                    if root.showing-search-results && root.search-mods.length == 0 : Rectangle {
                                        height: 80px;
                                        Text {
                                            text: root.is-mods-busy
                                                ? "Searching Modrinth..."
                                                : (root.active-content-kind == 0
                                                    ? ("No " + root.selected-instance-version + " " + root.selected-instance-loader + " mods matched your search.")
                                                    : (root.active-content-kind == 1
                                                        ? ("No " + root.selected-instance-version + " resource packs matched your search.")
                                                        : ("No " + root.selected-instance-version + " shader packs matched your search.")));
                                            color: #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.showing-search-results : VerticalLayout {
                                        spacing: 0px;

                                        for hit in root.search-mods : Rectangle {
                                            height: 52px * Theme.ui-scale;

                                            HorizontalLayout {
                                                spacing: 10px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    HorizontalLayout {
                                                        spacing: 8px;
                                                        alignment: start;

                                                        Text {
                                                            text: hit.title;
                                                            color: #F4F4F5;
                                                            font-size: 13px * Theme.ui-scale;
                                                            font-weight: 500;
                                                        }

                                                        if hit.version-type != "" : Rectangle {
                                                            width: 44px;
                                                            height: 16px;
                                                            y: (parent.height - self.height) / 2;
                                                            background: hit.version-type == "ALPHA" ? #2B1618 : #271E11;
                                                            border-width: 1px;
                                                            border-color: hit.version-type == "ALPHA" ? #5A2428 : #4A3718;
                                                            border-radius: 3px;

                                                            Text {
                                                                text: hit.version-type;
                                                                color: hit.version-type == "ALPHA" ? #F87171 : #FBBF24;
                                                                font-size: 9px * Theme.ui-scale;
                                                                font-weight: 600;
                                                                horizontal-alignment: center;
                                                                vertical-alignment: center;
                                                            }
                                                        }

                                                        Text {
                                                            text: hit.downloads-text;
                                                            color: #8E8E93;
                                                            font-size: 11px * Theme.ui-scale;
                                                            vertical-alignment: center;
                                                        }
                                                    }

                                                    Text {
                                                        text: hit.description;
                                                        color: #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 78px;
                                                    height: 28px * Theme.ui-scale;
                                                    y: (parent.height - self.height) / 2;
                                                    background: hit.installed ? #141417 : (hit.installing ? #231618 : (hit-inst-area.pressed ? #A82E2E : (hit-inst-area.has-hover ? #D94646 : #C93B3B)));
                                                    border-width: (hit.installed || hit.installing) ? 1px : 0px;
                                                    border-color: hit.installing ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: hit.installed ? "Installed" : (hit.installing ? "Installing" : "Install");
                                                        color: hit.installed ? #8E8E93 : #F4F4F5;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    hit-inst-area := TouchArea {
                                                        enabled: !hit.installed && !hit.installing && !root.is-mods-busy;
                                                        clicked => { root.mods-install-clicked(hit.project-id); }
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                y: parent.height - 1px;
                                                width: 100%;
                                                height: 1px;
                                                background: #242429;
                                            }
                                        }
                                    }
                                }
                            }

                            // Bottom mods status bar
                            Text {
                                text: root.mods-status-text;
                                color: root.mods-is-error ? #EF4444 : #8E8E93;
                                font-size: 11px * Theme.ui-scale;
                                overflow: elide;
                            }
                        }

                        // =====================================================
                        // Tuning View (active-tab == 2)
                        // =====================================================
                        if root.active-tab == 2 : ScrollView {
                            vertical-stretch: 1;
                            content-width: self.visible-width;
                            horizontal-scrollbar-policy: always-off;

                            VerticalLayout {
                                width: parent.visible-width;
                                padding: 24px;
                                spacing: 0px;
                                alignment: start;

                                // Hardware & Linux runtime summary line
                                Rectangle {
                                    min-height: 36px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-bottom: 10px;
                                        alignment: start;

                                        Text {
                                            text: root.rescue-mode
                                                ? (root.hardware-summary + " · " + root.rescue-badge-text)
                                                : root.hardware-summary;
                                            color: #8E8E93;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 1: Garbage Collector
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Garbage collector";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: root.zgc-eligible
                                                    ? "Choose between low-pause G1GC and Generational ZGC"
                                                    : "Auto G1GC (GenZGC requires 6+ cores and 16 GB+ RAM)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            HorizontalLayout {
                                                spacing: 6px;
                                                height: 30px * Theme.ui-scale;

                                            Rectangle {
                                                width: 90px;
                                                height: 30px * Theme.ui-scale;
                                                background: !root.use-zgc ? #231618 : (g1-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: !root.use-zgc ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Auto G1GC";
                                                    color: !root.use-zgc ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                g1-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.use-zgc = false;
                                                        root.config-changed();
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: 78px;
                                                height: 30px * Theme.ui-scale;
                                                opacity: root.zgc-eligible ? 1.0 : 0.4;
                                                background: root.use-zgc ? #231618 : (zgc-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.use-zgc ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "GenZGC";
                                                    color: root.use-zgc ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                zgc-area := TouchArea {
                                                    enabled: root.zgc-eligible && !root.is-launching;
                                                    clicked => {
                                                        root.use-zgc = true;
                                                        root.config-changed();
                                                    }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 2: Graphics API (26.2+)
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;
                                    opacity: root.manage-show-graphics-api ? 1.0 : 0.45;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Graphics API";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: root.manage-show-graphics-api
                                                    ? "Select rendering backend for Minecraft 26.2+"
                                                    : "Available on Minecraft 26.2 and newer";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            HorizontalLayout {
                                                spacing: 6px;
                                                height: 30px * Theme.ui-scale;

                                            for api in ["Auto", "Vulkan", "OpenGL"] : Rectangle {
                                                width: 68px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.manage-graphics-api == api ? #231618 : (api-btn.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.manage-graphics-api == api ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: api;
                                                    color: root.manage-graphics-api == api ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                api-btn := TouchArea {
                                                    enabled: root.manage-show-graphics-api && !root.is-launching;
                                                    clicked => {
                                                        root.manage-graphics-api = api;
                                                        root.manage-graphics-api-changed(api);
                                                    }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 3: Allocated Heap
                                Rectangle {
                                    height: 52px * Theme.ui-scale;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        Text {
                                            text: "Allocated heap";
                                            color: #F4F4F5;
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        Text {
                                            text: root.jvm-summary != "" ? root.jvm-summary : "Auto-tuned";
                                            color: #D4D4D8;
                                            font-size: 12px * Theme.ui-scale;
                                            vertical-alignment: center;
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 4: Quick-Play Server
                                Rectangle {
                                    height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        alignment: space-between;
                                        spacing: 16px;

                                        Text {
                                            text: "Quick-play server";
                                            color: #F4F4F5;
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            y: (parent.height - 30px * Theme.ui-scale) / 2;
                                            height: 30px * Theme.ui-scale;

                                            Rectangle {
                                                width: 220px;
                                                height: 30px * Theme.ui-scale;
                                                background: #121214;
                                                border-width: 1px;
                                                border-color: qp-tuning-input.has-focus ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                HorizontalLayout {
                                                    padding-left: 10px;
                                                    padding-right: 10px;

                                                    qp-tuning-input := TextInput {
                                                        text <=> root.manage-quick-play-server;
                                                        color: #F4F4F5;
                                                        font-size: 12px * Theme.ui-scale;
                                                        vertical-alignment: center;
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: 64px;
                                                height: 30px * Theme.ui-scale;
                                                background: qp-tuning-save.pressed ? #26262C : (qp-tuning-save.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: qp-tuning-save.has-hover ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Save";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                qp-tuning-save := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.manage-quick-play-saved(root.manage-quick-play-server);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 5: Process Sandbox
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Process sandbox";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Isolate game process environment and natives";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.enable-sandbox ? #231618 : (sandbox-tuning-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.enable-sandbox ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.enable-sandbox ? "ON" : "OFF";
                                                    color: root.enable-sandbox ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                sandbox-tuning-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.enable-sandbox = !root.enable-sandbox;
                                                        root.manage-sandbox-toggled(root.enable-sandbox);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 6: Tiered VRAM Guard
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "VRAM guard";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Clamp render/simulation distance and mipmaps based on detected GPU VRAM";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.enable-vram-guard ? #231618 : (vram-guard-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.enable-vram-guard ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.enable-vram-guard ? "ON" : "OFF";
                                                    color: root.enable-vram-guard ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                vram-guard-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.enable-vram-guard = !root.enable-vram-guard;
                                                        root.manage-vram-guard-toggled(root.enable-vram-guard);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                if root.show-low-vram-warning : Rectangle {
                                    height: 32px * Theme.ui-scale;
                                    background: #261C12;
                                    border-width: 1px;
                                    border-color: #7C4D1E;
                                    border-radius: 5px;

                                    HorizontalLayout {
                                        padding-left: 10px;
                                        padding-right: 10px;

                                        Text {
                                            text: root.low-vram-warning-text;
                                            color: #FDBA74;
                                            font-size: 11px * Theme.ui-scale;
                                            vertical-alignment: center;
                                            overflow: elide;
                                        }
                                    }
                                }

                                // Row 7: Compact Object Headers (Java 25+, per-instance)
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Compact object headers";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Inject -XX:+UseCompactObjectHeaders on Java 25+ for lower heap overhead";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.compact-object-headers ? #231618 : (coh-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.compact-object-headers ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.compact-object-headers ? "ON" : "OFF";
                                                    color: root.compact-object-headers ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                coh-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.compact-object-headers = !root.compact-object-headers;
                                                        root.manage-compact-headers-toggled(root.compact-object-headers);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 7b: Per-Instance Settings Sync Opt-Out
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Sync global settings";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "3-way sync controls, FOV, audio, and keybinds for this instance";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px * Theme.ui-scale;
                                                height: 30px * Theme.ui-scale;
                                                background: root.instance-sync-enabled ? #231618 : (inst-sync-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.instance-sync-enabled ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.instance-sync-enabled ? "ON" : "OFF";
                                                    color: root.instance-sync-enabled ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                inst-sync-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.instance-sync-enabled = !root.instance-sync-enabled;
                                                        root.manage-instance-sync-toggled(root.instance-sync-enabled);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 7c: Per-Instance Shared Pools Opt-Out
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Use Shared Pools";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Use global shared resource packs, shader packs, and screenshots when enabled in Settings";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px * Theme.ui-scale;
                                                height: 30px * Theme.ui-scale;
                                                background: root.instance-use-shared-pools ? #231618 : (inst-pools-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.instance-use-shared-pools ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.instance-use-shared-pools ? "ON" : "OFF";
                                                    color: root.instance-use-shared-pools ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                inst-pools-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.instance-use-shared-pools = !root.instance-use-shared-pools;
                                                        root.manage-use-shared-pools-toggled(root.instance-use-shared-pools);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 8: Hardware Mod Thread Budgeting (C2ME & Sodium)
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Hardware mod config tuning";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: root.retune-status != ""
                                                    ? root.retune-status
                                                    : "Re-apply thread budgets for C2ME and Sodium based on current CPU/GPU";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 152px * Theme.ui-scale;
                                                height: 30px * Theme.ui-scale;
                                                background: retune-area.pressed ? #26262C : (retune-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: retune-area.has-hover ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Re-tune for Hardware";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                retune-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.retune-hardware-clicked();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Linux-only OS launch rows: GameMode & Force X11
                                if root.is-linux : Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Linux GameMode";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Wrap launch with gamemoderun when available in PATH";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.enable-gamemode ? #231618 : (gm-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.enable-gamemode ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.enable-gamemode ? "ON" : "OFF";
                                                    color: root.enable-gamemode ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                gm-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.enable-gamemode = !root.enable-gamemode;
                                                        root.manage-gamemode-toggled(root.enable-gamemode);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                if root.is-linux : Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Force X11 (SDL_VIDEO_DRIVER=x11)";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Fallback for Wayland presentation issues (unset by default)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.force-x11 ? #231618 : (x11-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.force-x11 ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.force-x11 ? "ON" : "OFF";
                                                    color: root.force-x11 ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                x11-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.force-x11 = !root.force-x11;
                                                        root.manage-force-x11-toggled(root.force-x11);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                if root.is-linux : Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Linux MangoHud";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "API-aware overlay (Vulkan: MANGOHUD=1, OpenGL: mangohud --dlsym)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 58px;
                                                height: 30px * Theme.ui-scale;
                                                background: root.enable-mangohud ? #231618 : (mh-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.enable-mangohud ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.enable-mangohud ? "ON" : "OFF";
                                                    color: root.enable-mangohud ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                mh-area := TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.enable-mangohud = !root.enable-mangohud;
                                                        root.manage-mangohud-toggled(root.enable-mangohud);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                if root.is-linux : Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "OpenAL Audio Driver (ALSOFT_DRIVERS)";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Per-instance PipeWire/Pulse/ALSA backend override (Auto uses system default)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            HorizontalLayout {
                                                spacing: 6px;

                                                for drv in ["Auto", "pipewire", "pulse", "alsa"] : Rectangle {
                                                    width: drv == "pipewire" ? 68px : 52px;
                                                    height: 28px * Theme.ui-scale;
                                                    background: root.alsoft-driver == drv ? #231618 : (alsoft-area.has-hover ? #1F1F24 : #141417);
                                                    border-width: 1px;
                                                    border-color: root.alsoft-driver == drv ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: drv;
                                                        color: root.alsoft-driver == drv ? #F4F4F5 : #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: root.alsoft-driver == drv ? 600 : 500;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    alsoft-area := TouchArea {
                                                        enabled: !root.is-launching;
                                                        clicked => {
                                                            root.alsoft-driver = drv;
                                                            root.manage-alsoft-driver-changed(drv);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Explicit PCI-Targeted Hybrid GPU Selector (Linux multi-GPU only)
                                if root.is-linux && root.has-multi-gpu : Rectangle {
                                    VerticalLayout {
                                        spacing: 6px;
                                        padding-top: 8px;
                                        padding-bottom: 10px;

                                        HorizontalLayout {
                                            spacing: 12px;

                                            VerticalLayout {
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                alignment: center;
                                                spacing: 2px;

                                                Text {
                                                    text: "Preferred GPU (Hybrid Graphics)";
                                                    color: #F4F4F5;
                                                    font-size: 13px * Theme.ui-scale;
                                                    font-weight: 500;
                                                }

                                                Text {
                                                    text: "Explicit PCI-targeted OpenGL/Vulkan GPU override for this instance";
                                                    color: #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    wrap: word-wrap;
                                                }
                                            }

                                            VerticalLayout {
                                                alignment: center;

                                                Rectangle {
                                                    min-width: 220px;
                                                    height: 30px * Theme.ui-scale;
                                                    background: gpu-dd-area.has-hover ? #1F1F24 : #141417;
                                                    border-width: 1px;
                                                    border-color: root.gpu-dropdown-open ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    HorizontalLayout {
                                                        padding-left: 10px;
                                                        padding-right: 10px;
                                                        spacing: 8px;

                                                        Text {
                                                            horizontal-stretch: 1;
                                                            text: root.gpu-preference-label;
                                                            color: #F4F4F5;
                                                            font-size: 11px * Theme.ui-scale;
                                                            vertical-alignment: center;
                                                            overflow: elide;
                                                        }

                                                        Text {
                                                            text: root.gpu-dropdown-open ? "▴" : "▾";
                                                            color: #8E8E93;
                                                            font-size: 11px * Theme.ui-scale;
                                                            vertical-alignment: center;
                                                        }
                                                    }

                                                    gpu-dd-area := TouchArea {
                                                        enabled: !root.is-launching;
                                                        clicked => {
                                                            root.gpu-dropdown-open = !root.gpu-dropdown-open;
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if root.gpu-dropdown-open : Rectangle {
                                            background: #141417;
                                            border-width: 1px;
                                            border-color: #242429;
                                            border-radius: 6px;

                                            VerticalLayout {
                                                padding: 4px;
                                                spacing: 2px;

                                                for opt in root.gpu-options : Rectangle {
                                                    height: 28px * Theme.ui-scale;
                                                    background: root.gpu-preference == opt.id ? #231618 : (gpu-opt-area.has-hover ? #1F1F24 : transparent);
                                                    border-radius: 4px;

                                                    Text {
                                                        x: 10px;
                                                        width: parent.width - 20px;
                                                        height: 100%;
                                                        text: opt.label;
                                                        color: root.gpu-preference == opt.id ? #F4F4F5 : #A1A1AA;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: root.gpu-preference == opt.id ? 600 : 500;
                                                        vertical-alignment: center;
                                                        overflow: elide;
                                                    }

                                                    gpu-opt-area := TouchArea {
                                                        enabled: !root.is-launching;
                                                        clicked => {
                                                            root.gpu-preference = opt.id;
                                                            root.gpu-preference-label = opt.label;
                                                            root.gpu-dropdown-open = false;
                                                            root.manage-gpu-preference-changed(opt.id);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Optional Ornithe modules row (when Ornithe instance is active)
                                if root.selected-instance-loader == "Ornithe" : Rectangle {
                                    height: 56px * Theme.ui-scale;
                                    opacity: root.use-performance-profile ? 1.0 : 0.45;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        Text {
                                            text: "Ornithe modules";
                                            color: #F4F4F5;
                                            font-size: 13px * Theme.ui-scale;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;
                                            y: (parent.height - 30px * Theme.ui-scale) / 2;
                                            height: 30px * Theme.ui-scale;

                                            Rectangle {
                                                width: 74px;
                                                height: 30px * Theme.ui-scale;
                                                background: (root.use-performance-profile && root.enable-sarcio) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-sarcio) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Sarcio";
                                                    color: (root.use-performance-profile && root.enable-sarcio) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                TouchArea {
                                                    enabled: root.use-performance-profile && !root.is-launching;
                                                    clicked => {
                                                        root.enable-sarcio = !root.enable-sarcio;
                                                        root.config-changed();
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: 96px;
                                                height: 30px * Theme.ui-scale;
                                                background: (root.use-performance-profile && root.enable-dynamic-fps) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-dynamic-fps) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Dynamic FPS";
                                                    color: (root.use-performance-profile && root.enable-dynamic-fps) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                TouchArea {
                                                    enabled: root.use-performance-profile && !root.is-launching;
                                                    clicked => {
                                                        root.enable-dynamic-fps = !root.enable-dynamic-fps;
                                                        root.config-changed();
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: 68px;
                                                height: 30px * Theme.ui-scale;
                                                background: (root.use-performance-profile && root.enable-spark) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-spark) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Spark";
                                                    color: (root.use-performance-profile && root.enable-spark) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                TouchArea {
                                                    enabled: root.use-performance-profile && !root.is-launching;
                                                    clicked => {
                                                        root.enable-spark = !root.enable-spark;
                                                        root.config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 5b: Pre-Launch World Backups (zstd + dirty check + retention pruning)
                                Rectangle {
                                    min-height: 68px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 10px;
                                        padding-bottom: 10px;
                                        alignment: space-between;
                                        spacing: 16px;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            alignment: center;
                                            spacing: 3px;

                                            Text {
                                                text: "Pre-Launch World Backups";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Auto-archive changed worlds (.tar.zst) before launch · " + root.world-backup-status;
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: end;

                                            Rectangle {
                                                width: 100px * Theme.ui-scale;
                                                height: 30px * Theme.ui-scale;
                                                y: (parent.height - self.height) / 2;
                                                background: wb-now-area.pressed ? #26262C : (wb-now-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: wb-now-area.has-hover ? #34343B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.is-backing-up-worlds ? "Backing up..." : "Backup Now";
                                                    color: root.is-backing-up-worlds ? #8E8E93 : #F4F4F5;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                wb-now-area := TouchArea {
                                                    enabled: !root.is-launching && !root.is-backing-up-worlds;
                                                    clicked => { root.world-backup-now-clicked(); }
                                                }
                                            }

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 30px * Theme.ui-scale;
                                                y: (parent.height - self.height) / 2;
                                                background: root.auto-backup-worlds ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: root.auto-backup-worlds ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.auto-backup-worlds ? "ON" : "OFF";
                                                    color: root.auto-backup-worlds ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                TouchArea {
                                                    enabled: !root.is-launching;
                                                    clicked => {
                                                        root.manage-auto-backup-worlds-toggled(!root.auto-backup-worlds);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 5c: Per-Instance Skin & Cape Switcher (Zero-Bloat 2D Preview)
                                Rectangle {
                                    VerticalLayout {
                                        padding-top: 12px;
                                        padding-bottom: 12px;
                                        spacing: 10px;

                                        HorizontalLayout {
                                            spacing: 16px;
                                            alignment: start;

                                            // Crisp nearest-neighbor 2D pixel-art front preview
                                            Rectangle {
                                                width: 72px * Theme.ui-scale;
                                                height: 136px * Theme.ui-scale;
                                                background: #141417;
                                                border-width: 1px;
                                                border-color: #242429;
                                                border-radius: 6px;

                                                Image {
                                                    x: 4px;
                                                    y: 4px;
                                                    width: parent.width - 8px;
                                                    height: parent.height - 8px;
                                                    source: root.skin-preview-image;
                                                    image-fit: contain;
                                                    image-rendering: pixelated;
                                                }
                                            }

                                            // Controls column
                                            VerticalLayout {
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                spacing: 8px;
                                                alignment: start;

                                                VerticalLayout {
                                                    spacing: 2px;

                                                    Text {
                                                        text: "Skin & Cape";
                                                        color: #F4F4F5;
                                                        font-size: 13px * Theme.ui-scale;
                                                        font-weight: 500;
                                                    }

                                                    Text {
                                                        text: "Per-instance pre-launch switcher (Microsoft accounts only; delta-only Mojang sync)";
                                                        color: #8E8E93;
                                                        font-size: 11px * Theme.ui-scale;
                                                        wrap: word-wrap;
                                                    }
                                                }

                                                // Action buttons: Import PNG + Classic/Slim toggle + Delete
                                                HorizontalLayout {
                                                    spacing: 6px;
                                                    alignment: start;

                                                    Rectangle {
                                                        width: 108px * Theme.ui-scale;
                                                        height: 28px * Theme.ui-scale;
                                                        background: import-skin-area.pressed ? #26262C : (import-skin-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: import-skin-area.has-hover ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        Text {
                                                            text: "Import PNG...";
                                                            color: #F4F4F5;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        import-skin-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.skin-import-clicked(); }
                                                        }
                                                    }

                                                    Rectangle {
                                                        width: 66px * Theme.ui-scale;
                                                        height: 28px * Theme.ui-scale;
                                                        background: root.import-skin-variant == "classic" ? #231618 : (classic-skin-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: root.import-skin-variant == "classic" ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        Text {
                                                            text: "Classic";
                                                            color: root.import-skin-variant == "classic" ? #F4F4F5 : #A1A1AA;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        classic-skin-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.skin-variant-toggled("classic"); }
                                                        }
                                                    }

                                                    Rectangle {
                                                        width: 58px * Theme.ui-scale;
                                                        height: 28px * Theme.ui-scale;
                                                        background: root.import-skin-variant == "slim" ? #231618 : (slim-skin-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: root.import-skin-variant == "slim" ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        Text {
                                                            text: "Slim";
                                                            color: root.import-skin-variant == "slim" ? #F4F4F5 : #A1A1AA;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        slim-skin-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.skin-variant-toggled("slim"); }
                                                        }
                                                    }

                                                    if root.selected-skin-id != "" : Rectangle {
                                                        width: 62px * Theme.ui-scale;
                                                        height: 28px * Theme.ui-scale;
                                                        background: del-skin-area.pressed ? #2B181A : (del-skin-area.has-hover ? #231618 : #141417);
                                                        border-width: 1px;
                                                        border-color: del-skin-area.has-hover ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        Text {
                                                            text: "Remove";
                                                            color: #D4D4D8;
                                                            font-size: 11px * Theme.ui-scale;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        del-skin-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.skin-delete-clicked(root.selected-skin-id); }
                                                        }
                                                    }
                                                }

                                                // Saved Skin selector (vertical list so nothing overflows at 125%-140% scale)
                                                VerticalLayout {
                                                    spacing: 4px;

                                                    Text {
                                                        text: "Saved skins";
                                                        color: #A1A1AA;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                    }

                                                    for skin in root.skin-options : Rectangle {
                                                        height: 28px * Theme.ui-scale;
                                                        background: skin.selected ? #231618 : (skin-chip-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: skin.selected ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        HorizontalLayout {
                                                            padding-left: 10px;
                                                            padding-right: 10px;
                                                            spacing: 8px;
                                                            alignment: space-between;

                                                            Text {
                                                                horizontal-stretch: 1;
                                                                text: skin.name;
                                                                color: skin.selected ? #F4F4F5 : #D4D4D8;
                                                                font-size: 11px * Theme.ui-scale;
                                                                font-weight: skin.selected ? 600 : 400;
                                                                vertical-alignment: center;
                                                                overflow: elide;
                                                            }

                                                            if skin.variant != "" : Text {
                                                                text: skin.variant;
                                                                color: #8E8E93;
                                                                font-size: 10px * Theme.ui-scale;
                                                                vertical-alignment: center;
                                                            }
                                                        }

                                                        skin-chip-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.skin-selected(skin.id); }
                                                        }
                                                    }
                                                }

                                                // Cape selector
                                                VerticalLayout {
                                                    spacing: 4px;

                                                    HorizontalLayout {
                                                        alignment: space-between;
                                                        spacing: 8px;

                                                        Text {
                                                            text: "Cape";
                                                            color: #A1A1AA;
                                                            font-size: 11px * Theme.ui-scale;
                                                            font-weight: 500;
                                                            vertical-alignment: center;
                                                        }

                                                        Rectangle {
                                                            width: 96px * Theme.ui-scale;
                                                            height: 24px * Theme.ui-scale;
                                                            background: refresh-cape-area.pressed ? #26262C : (refresh-cape-area.has-hover ? #1F1F24 : #141417);
                                                            border-width: 1px;
                                                            border-color: refresh-cape-area.has-hover ? #34343B : #242429;
                                                            border-radius: 4px;

                                                            Text {
                                                                text: root.is-refreshing-capes ? "Refreshing..." : "Refresh Capes";
                                                                color: root.is-refreshing-capes ? #8E8E93 : #D4D4D8;
                                                                font-size: 10px * Theme.ui-scale;
                                                                horizontal-alignment: center;
                                                                vertical-alignment: center;
                                                            }

                                                            refresh-cape-area := TouchArea {
                                                                enabled: !root.is-launching && !root.is-refreshing-capes;
                                                                clicked => { root.refresh-capes-clicked(); }
                                                            }
                                                        }
                                                    }

                                                    for cape in root.cape-options : Rectangle {
                                                        height: 26px * Theme.ui-scale;
                                                        background: cape.selected ? #231618 : (cape-chip-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: cape.selected ? #C93B3B : #242429;
                                                        border-radius: 5px;

                                                        HorizontalLayout {
                                                            padding-left: 10px;
                                                            padding-right: 10px;

                                                            Text {
                                                                horizontal-stretch: 1;
                                                                text: cape.label;
                                                                color: cape.selected ? #F4F4F5 : #D4D4D8;
                                                                font-size: 11px * Theme.ui-scale;
                                                                font-weight: cape.selected ? 600 : 400;
                                                                vertical-alignment: center;
                                                                overflow: elide;
                                                            }
                                                        }

                                                        cape-chip-area := TouchArea {
                                                            enabled: !root.is-launching;
                                                            clicked => { root.cape-selected(cape.id); }
                                                        }
                                                    }
                                                }

                                                if root.skin-status-text != "" : Text {
                                                    text: root.skin-status-text;
                                                    color: root.skin-status-is-error ? #F87171 : #8E8E93;
                                                    font-size: 11px * Theme.ui-scale;
                                                    wrap: word-wrap;
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 6: Detected Hardware (single clean muted row at the bottom)
                                Rectangle {
                                    height: 52px * Theme.ui-scale;

                                    HorizontalLayout {
                                        alignment: space-between;
                                        spacing: 12px;

                                        Text {
                                            text: "Detected hardware";
                                            color: #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            vertical-alignment: center;
                                        }

                                        Text {
                                            horizontal-stretch: 1;
                                            text: root.rescue-mode && root.rescue-badge-text != ""
                                                ? (root.hardware-summary + " · " + root.rescue-badge-text)
                                                : root.hardware-summary;
                                            color: #8E8E93;
                                            font-size: 12px * Theme.ui-scale;
                                            horizontal-alignment: right;
                                            vertical-alignment: center;
                                            overflow: elide;
                                        }
                                    }
                                }
                            }
                        }

                        // =====================================================
                        // Global Settings View (active-tab == 3)
                        // =====================================================
                        if root.active-tab == 3 : ScrollView {
                            vertical-stretch: 1;
                            content-width: self.visible-width;
                            horizontal-scrollbar-policy: always-off;

                            VerticalLayout {
                                width: parent.visible-width;
                                padding: 24px;
                                spacing: 0px;
                                alignment: start;

                                // Section: Appearance / UI Scale
                                Rectangle {
                                    min-height: 60px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        alignment: space-between;
                                        spacing: 12px;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "UI Scale";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Scale launcher fonts, buttons, and rows live without restarting";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            HorizontalLayout {
                                                spacing: 4px;
                                                height: 28px * Theme.ui-scale;

                                                for preset in [
                                                    { label: "100%", val: 1.0 },
                                                    { label: "115%", val: 1.15 },
                                                    { label: "125%", val: 1.25 },
                                                    { label: "140%", val: 1.40 },
                                                ] : Rectangle {
                                                    width: 44px * Theme.ui-scale;
                                                    height: 28px * Theme.ui-scale;
                                                    background: Math.abs(root.ui-scale-value - preset.val) < 0.02 ? #231618 : (scale-btn.has-hover ? #1F1F24 : #141417);
                                                    border-width: 1px;
                                                    border-color: Math.abs(root.ui-scale-value - preset.val) < 0.02 ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: preset.label;
                                                        color: Math.abs(root.ui-scale-value - preset.val) < 0.02 ? #F4F4F5 : #A1A1AA;
                                                        font-size: 11px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    scale-btn := TouchArea {
                                                        clicked => {
                                                            root.ui-scale-value = preset.val;
                                                            Theme.ui-scale = preset.val;
                                                            root.ui-scale-changed(preset.val);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Section Header: Settings Sync
                                Rectangle {
                                    height: 44px * Theme.ui-scale;

                                    VerticalLayout {
                                        alignment: end;
                                        padding-bottom: 6px;
                                        spacing: 2px;

                                        Text {
                                            text: "SETTINGS SYNC";
                                            color: #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 600;
                                            letter-spacing: 0.8px;
                                        }
                                    }
                                }

                                // Sync Row 1: Controls & Keybinds
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Controls & keybinds";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Mouse sensitivity, toggles, and cross-version keybinds (1.8.9 LWJGL2 <-> modern)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.sync-controls ? #231618 : (sc-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.sync-controls ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.sync-controls ? "ON" : "OFF";
                                                    color: root.sync-controls ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                sc-area := TouchArea {
                                                    clicked => {
                                                        root.sync-controls = !root.sync-controls;
                                                        root.sync-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Sync Row 2: Video (Safe)
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Video (safe preferences)";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "FOV, gamma, GUI scale, menu blur, and skin layers (never render distance or GPU backend)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.sync-video ? #231618 : (sv-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.sync-video ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.sync-video ? "ON" : "OFF";
                                                    color: root.sync-video ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                sv-area := TouchArea {
                                                    clicked => {
                                                        root.sync-video = !root.sync-video;
                                                        root.sync-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Sync Row 3: Audio
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Audio";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Sound category sliders, subtitles, and directional audio";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.sync-audio ? #231618 : (sa-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.sync-audio ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.sync-audio ? "ON" : "OFF";
                                                    color: root.sync-audio ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                sa-area := TouchArea {
                                                    clicked => {
                                                        root.sync-audio = !root.sync-audio;
                                                        root.sync-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Sync Row 4: Accessibility & Chat
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Accessibility & chat";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Language, chat layout, narrator, and contrast settings";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.sync-accessibility ? #231618 : (sacc-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.sync-accessibility ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.sync-accessibility ? "ON" : "OFF";
                                                    color: root.sync-accessibility ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                sacc-area := TouchArea {
                                                    clicked => {
                                                        root.sync-accessibility = !root.sync-accessibility;
                                                        root.sync-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Sync Row 5: Server List (Opt-in)
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Server list (opt-in)";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Merge uncompressed servers.dat across instances (deduplicated by host, never wipes)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.sync-servers ? #231618 : (ssrv-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.sync-servers ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.sync-servers ? "ON" : "OFF";
                                                    color: root.sync-servers ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                ssrv-area := TouchArea {
                                                    clicked => {
                                                        root.sync-servers = !root.sync-servers;
                                                        root.sync-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Sync Row 6: Seed from Instance...
                                VerticalLayout {
                                    padding-top: 14px;
                                    padding-bottom: 14px;
                                    spacing: 10px;

                                    HorizontalLayout {
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            spacing: 2px;

                                            Text {
                                                text: "Seed from Instance...";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Populate the global sync profile from an existing instance's options.txt & servers.dat";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 104px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: seed-now-area.pressed ? #26262C : (seed-now-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: seed-now-area.has-hover ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Seed Profile";
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                seed-now-area := TouchArea {
                                                    enabled: !root.is-launching && root.sync-seed-instance-id != "";
                                                    clicked => {
                                                        root.sync-seed-from-instance-clicked(root.sync-seed-instance-id);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    HorizontalLayout {
                                        spacing: 6px;
                                        alignment: start;

                                        for inst in root.instances-list : Rectangle {
                                            height: 28px * Theme.ui-scale;
                                            width: seed-chip-lbl.preferred-width + 20px;
                                            background: root.sync-seed-instance-id == inst.id ? #231618 : (seed-chip.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: root.sync-seed-instance-id == inst.id ? #C93B3B : #242429;
                                            border-radius: 5px;

                                            seed-chip-lbl := Text {
                                                text: inst.name + " (" + inst.mc-version + ")";
                                                color: root.sync-seed-instance-id == inst.id ? #F4F4F5 : #A1A1AA;
                                                font-size: 11px * Theme.ui-scale;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }

                                            seed-chip := TouchArea {
                                                clicked => {
                                                    root.sync-seed-instance-id = inst.id;
                                                }
                                            }
                                        }
                                    }

                                    if root.sync-seed-status != "" : Text {
                                        text: root.sync-seed-status;
                                        color: root.sync-seed-is-error ? #F87171 : #4ADE80;
                                        font-size: 11px * Theme.ui-scale;
                                    }
                                }

                                // Section Header: Shared Pools
                                Rectangle {
                                    height: 44px * Theme.ui-scale;

                                    VerticalLayout {
                                        alignment: end;
                                        padding-bottom: 6px;
                                        spacing: 2px;

                                        Text {
                                            text: "SHARED POOLS";
                                            color: #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            font-weight: 600;
                                            letter-spacing: 0.8px;
                                        }
                                    }
                                }

                                // Pool Row 1: Share Resource Packs
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Share Resource Packs";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Deduplicate .zip and folder resource packs across instances with zero extra disk usage";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.share-resource-packs ? #231618 : (pool-rp-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.share-resource-packs ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.share-resource-packs ? "ON" : "OFF";
                                                    color: root.share-resource-packs ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pool-rp-area := TouchArea {
                                                    clicked => {
                                                        root.share-resource-packs = !root.share-resource-packs;
                                                        root.shared-pools-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Pool Row 2: Share Shader Packs
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Share Shader Packs";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Per-instance .zip.txt shader configs stay isolated";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.share-shader-packs ? #231618 : (pool-sp-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.share-shader-packs ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.share-shader-packs ? "ON" : "OFF";
                                                    color: root.share-shader-packs ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pool-sp-area := TouchArea {
                                                    clicked => {
                                                        root.share-shader-packs = !root.share-shader-packs;
                                                        root.shared-pools-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Pool Row 3: Share Screenshots
                                Rectangle {
                                    min-height: 56px * Theme.ui-scale;

                                    HorizontalLayout {
                                        padding-top: 8px;
                                        padding-bottom: 8px;
                                        spacing: 12px;
                                        alignment: space-between;

                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Share Screenshots";
                                                color: #F4F4F5;
                                                font-size: 13px * Theme.ui-scale;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Store all instance screenshots in one shared pool folder (safe on instance delete)";
                                                color: #8E8E93;
                                                font-size: 11px * Theme.ui-scale;
                                                wrap: word-wrap;
                                            }
                                        }

                                        VerticalLayout {
                                            alignment: center;

                                            Rectangle {
                                                width: 56px * Theme.ui-scale;
                                                height: 28px * Theme.ui-scale;
                                                background: root.share-screenshots ? #231618 : (pool-ss-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.share-screenshots ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.share-screenshots ? "ON" : "OFF";
                                                    color: root.share-screenshots ? #F4F4F5 : #8E8E93;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                pool-ss-area := TouchArea {
                                                    clicked => {
                                                        root.share-screenshots = !root.share-screenshots;
                                                        root.shared-pools-config-changed();
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // =====================================================================
        // + New Instance Modal Overlay
        // =====================================================================
        if root.show-new-instance-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => { root.show-new-instance-modal = false; }
            }

            Rectangle {
                width: 440px;
                height: 410px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 14px;

                    HorizontalLayout {
                        alignment: space-between;

                        Text {
                            text: "New Instance";
                            color: #F4F4F5;
                            font-size: 15px * Theme.ui-scale;
                            font-weight: 600;
                            vertical-alignment: center;
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: modal-close-area.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            modal-close-area := TouchArea {
                                clicked => { root.show-new-instance-modal = false; }
                            }
                        }
                    }

                    // Instance Name
                    VerticalLayout {
                        spacing: 6px;

                        Text {
                            text: "Instance name";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        Rectangle {
                            height: 34px * Theme.ui-scale;
                            background: #121214;
                            border-width: 1px;
                            border-color: new-name-input.has-focus ? #C93B3B : #242429;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 10px;
                                padding-right: 10px;

                                new-name-input := TextInput {
                                    text <=> root.new-instance-name;
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    vertical-alignment: center;
                                }
                            }
                        }
                    }

                    // Minecraft Version
                    VerticalLayout {
                        spacing: 6px;

                        Text {
                            text: "Minecraft version";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 6px;

                            for ver in root.new-instance-quick-versions : Rectangle {
                                horizontal-stretch: 1;
                                height: 28px * Theme.ui-scale;
                                background: root.new-instance-version == ver ? #231618 : #121214;
                                border-width: 1px;
                                border-color: root.new-instance-version == ver ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: ver;
                                    color: root.new-instance-version == ver ? #F4F4F5 : #A1A1AA;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                TouchArea {
                                    clicked => {
                                        root.new-instance-version = ver;
                                        root.new-instance-version-changed(ver);
                                    }
                                }
                            }
                        }

                        Rectangle {
                            height: 32px * Theme.ui-scale;
                            background: #121214;
                            border-width: 1px;
                            border-color: new-ver-input.has-focus ? #C93B3B : #242429;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 10px;
                                padding-right: 10px;

                                new-ver-input := TextInput {
                                    text <=> root.new-instance-version;
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    vertical-alignment: center;
                                    edited => {
                                        root.new-instance-version-changed(root.new-instance-version);
                                    }
                                }
                            }
                        }
                    }

                    // Loader + Preset
                    HorizontalLayout {
                        spacing: 12px;

                        VerticalLayout {
                            horizontal-stretch: 1;
                            spacing: 6px;

                            Text {
                                text: "Loader";
                                color: #A1A1AA;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                            }

                            HorizontalLayout {
                                spacing: 4px;

                                for ldr in root.new-instance-loaders : Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px * Theme.ui-scale;
                                    background: root.new-instance-loader == ldr ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: root.new-instance-loader == ldr ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: ldr;
                                        color: root.new-instance-loader == ldr ? #F4F4F5 : #A1A1AA;
                                        font-size: 10px * Theme.ui-scale;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    TouchArea {
                                        clicked => { root.new-instance-loader = ldr; }
                                    }
                                }
                            }
                        }

                        VerticalLayout {
                            width: 130px;
                            spacing: 6px;

                            Text {
                                text: "Preset";
                                color: #A1A1AA;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                            }

                            HorizontalLayout {
                                spacing: 4px;

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px * Theme.ui-scale;
                                    background: root.new-instance-perf ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: root.new-instance-perf ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: "Perf";
                                        color: root.new-instance-perf ? #F4F4F5 : #A1A1AA;
                                        font-size: 11px * Theme.ui-scale;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    TouchArea {
                                        clicked => {
                                            root.new-instance-perf = true;
                                            root.new-instance-preset-changed(true);
                                        }
                                    }
                                }

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px * Theme.ui-scale;
                                    background: !root.new-instance-perf ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: !root.new-instance-perf ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: "Stock";
                                        color: !root.new-instance-perf ? #F4F4F5 : #A1A1AA;
                                        font-size: 11px * Theme.ui-scale;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    TouchArea {
                                        clicked => {
                                            root.new-instance-perf = false;
                                            root.new-instance-preset-changed(false);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if root.new-instance-error != "" : Text {
                        text: root.new-instance-error;
                        color: #EF4444;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    HorizontalLayout {
                        spacing: 8px;
                        alignment: space-between;

                        Rectangle {
                            width: 126px;
                            height: 34px * Theme.ui-scale;
                            background: import-mrpack-area.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: #242429;
                            border-radius: 5px;
                            opacity: root.is-importing-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-importing-mrpack ? "Importing..." : "Import .mrpack";
                                color: #D4D4D8;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            import-mrpack-area := TouchArea {
                                enabled: !root.is-importing-mrpack;
                                clicked => { root.import-mrpack-clicked(); }
                            }
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                width: 82px;
                                height: 34px * Theme.ui-scale;
                                background: cancel-inst-area.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Cancel";
                                    color: #A1A1AA;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                cancel-inst-area := TouchArea {
                                    clicked => { root.show-new-instance-modal = false; }
                                }
                            }

                            Rectangle {
                                width: 96px;
                                height: 34px * Theme.ui-scale;
                                background: create-inst-area.pressed ? #A82E2E : (create-inst-area.has-hover ? #D94646 : #C93B3B);
                                border-radius: 5px;

                                Text {
                                    text: "Create";
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 600;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                create-inst-area := TouchArea {
                                    enabled: !root.is-importing-mrpack;
                                    clicked => {
                                        root.create-instance-clicked(
                                            root.new-instance-name,
                                            root.new-instance-version,
                                            root.new-instance-loader,
                                            root.new-instance-perf
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // =====================================================================
        // Manage Instance Modal Overlay
        // =====================================================================
        if root.show-manage-instance-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => {
                    if (!root.is-exporting-mrpack && !root.is-updating-mrpack) {
                        root.show-manage-instance-modal = false;
                    }
                }
            }

            Rectangle {
                width: 480px;
                height: 500px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 12px;

                    HorizontalLayout {
                        alignment: space-between;

                        VerticalLayout {
                            spacing: 2px;

                            Text {
                                text: "Manage " + root.selected-instance-name;
                                color: #F4F4F5;
                                font-size: 15px * Theme.ui-scale;
                                font-weight: 600;
                            }

                            Text {
                                text: root.selected-instance-version + " · " + root.selected-instance-loader + " · Playtime " + root.manage-playtime-text;
                                color: #8E8E93;
                                font-size: 11px * Theme.ui-scale;
                            }
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: manage-close.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            manage-close := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => { root.show-manage-instance-modal = false; }
                            }
                        }
                    }

                    if root.manage-show-optifine-slot : Rectangle {
                        height: 32px * Theme.ui-scale;
                        background: optifine-btn.has-hover ? #1F1F24 : #121214;
                        border-width: 1px;
                        border-color: optifine-btn.has-hover ? #C93B3B : #242429;
                        border-radius: 5px;

                        Text {
                            text: "Add Local OptiFine JAR";
                            color: #F4F4F5;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        optifine-btn := TouchArea {
                            enabled: !root.is-exporting-mrpack;
                            clicked => { root.add-local-optifine-clicked(); }
                        }
                    }

                    // Clone Instance
                    VerticalLayout {
                        spacing: 6px;

                        Text {
                            text: "Clone instance";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 32px * Theme.ui-scale;
                                background: #121214;
                                border-width: 1px;
                                border-color: clone-name-input.has-focus ? #C93B3B : #242429;
                                border-radius: 5px;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 10px;

                                    clone-name-input := TextInput {
                                        text <=> root.manage-clone-name;
                                        color: #F4F4F5;
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                    }
                                }
                            }

                            Rectangle {
                                width: 86px;
                                height: 32px * Theme.ui-scale;
                                background: clone-btn.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: clone-btn.has-hover ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Clone";
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                clone-btn := TouchArea {
                                    enabled: !root.is-exporting-mrpack;
                                    clicked => {
                                        root.clone-instance-clicked(root.manage-clone-name);
                                    }
                                }
                            }
                        }
                    }

                    // Upgrade Version / Import World
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: manage-upgrade-btn.has-hover ? #231618 : #121214;
                            border-width: 1px;
                            border-color: manage-upgrade-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Upgrade Version...";
                                color: #F4F4F5;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            manage-upgrade-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => {
                                    root.show-manage-instance-modal = false;
                                    root.show-upgrade-modal = true;
                                    root.upgrade-modal-opened();
                                }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: manage-import-world-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: manage-import-world-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Import World...";
                                color: #F4F4F5;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            manage-import-world-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => {
                                    root.show-manage-instance-modal = false;
                                    root.show-import-world-modal = true;
                                    root.import-world-modal-opened();
                                }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: manage-worlds-insp-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: manage-worlds-insp-btn.has-hover ? #38BDF8 : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Worlds...";
                                color: #F4F4F5;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            manage-worlds-insp-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => {
                                    root.show-manage-instance-modal = false;
                                    root.show-worlds-inspector-modal = true;
                                    root.worlds-inspector-opened();
                                }
                            }
                        }
                    }

                    // Import / Cache
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: import-mc-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: import-mc-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Import from .minecraft";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            import-mc-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack;
                                clicked => { root.import-minecraft-clicked(); }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: clear-cache-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: clear-cache-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Clear Server Pack Cache";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            clear-cache-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack;
                                clicked => { root.clear-pack-cache-clicked(); }
                            }
                        }
                    }

                    // Backup / Restore
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: backup-now-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: backup-now-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-backing-up ? 0.65 : 1.0;

                            Text {
                                text: root.is-backing-up ? "Working..." : "Backup Now";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            backup-now-btn := TouchArea {
                                enabled: !root.is-backing-up && !root.is-exporting-mrpack;
                                clicked => { root.backup-now-clicked(); }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: restore-latest-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: restore-latest-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-backing-up ? 0.65 : 1.0;

                            Text {
                                text: "Restore Latest";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            restore-latest-btn := TouchArea {
                                enabled: !root.is-backing-up && !root.is-exporting-mrpack;
                                clicked => { root.restore-latest-backup-clicked(); }
                            }
                        }
                    }

                    Text {
                        text: "Backups: " + root.manage-backup-status;
                        color: #8E8E93;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    // Modpack update / configs
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: keep-cfg-area.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: root.manage-keep-edited-configs ? #C93B3B : #242429;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 10px;
                                padding-right: 10px;
                                alignment: space-between;

                                Text {
                                    text: "Keep edited configs";
                                    color: #F4F4F5;
                                    font-size: 11px * Theme.ui-scale;
                                    vertical-alignment: center;
                                }

                                Text {
                                    text: root.manage-keep-edited-configs ? "ON" : "OFF";
                                    color: root.manage-keep-edited-configs ? #C93B3B : #8E8E93;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }
                            }

                            keep-cfg-area := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => {
                                    root.manage-keep-edited-configs = !root.manage-keep-edited-configs;
                                }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: upd-mrpack-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: upd-mrpack-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-updating-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-updating-mrpack ? "Updating..." : "Update from .mrpack";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            upd-mrpack-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack;
                                clicked => {
                                    root.update-mrpack-clicked(root.manage-keep-edited-configs);
                                }
                            }
                        }
                    }

                    // Export .mrpack / Export Server
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: export-mrpack-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: export-mrpack-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-exporting-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-exporting-mrpack ? "Exporting..." : "Export .mrpack";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            export-mrpack-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack && !root.is-exporting-server;
                                clicked => { root.export-mrpack-clicked(); }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px * Theme.ui-scale;
                            background: export-server-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: export-server-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-exporting-server ? 0.65 : 1.0;

                            Text {
                                text: root.is-exporting-server ? "Exporting..." : "Export SMP Server...";
                                color: #F4F4F5;
                                font-size: 11px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            export-server-btn := TouchArea {
                                enabled: !root.is-exporting-mrpack && !root.is-updating-mrpack && !root.is-exporting-server;
                                clicked => { root.export-server-clicked(); }
                            }
                        }
                    }

                    if root.manage-mrpack-update-status != "" : Text {
                        text: root.manage-mrpack-update-status;
                        color: #D4D4D8;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }

                    if root.manage-server-export-status != "" : Text {
                        text: root.manage-server-export-status;
                        color: #D4D4D8;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }

                    if root.manage-import-status != "" : Text {
                        text: root.manage-import-status;
                        color: #D4D4D8;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    if root.manage-instance-error != "" : Text {
                        text: root.manage-instance-error;
                        color: #EF4444;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    // Delete Instance
                    Rectangle {
                        height: 32px * Theme.ui-scale;
                        background: root.manage-confirm-delete ? #C93B3B : (del-inst-btn.has-hover ? #231618 : #121214);
                        border-width: 1px;
                        border-color: #C93B3B;
                        border-radius: 5px;

                        Text {
                            text: root.manage-confirm-delete ? "Click again to permanently delete" : "Delete Instance";
                            color: root.manage-confirm-delete ? #F4F4F5 : #EF4444;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        del-inst-btn := TouchArea {
                            enabled: !root.is-exporting-mrpack;
                            clicked => {
                                if (!root.manage-confirm-delete) {
                                    root.manage-confirm-delete = true;
                                } else {
                                    root.delete-instance-clicked();
                                }
                            }
                        }
                    }
                }
            }
        }

        // =====================================================================
        // Upgrade Version / Mod Migrator Modal Overlay
        // =====================================================================
        if root.show-upgrade-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => {
                    if (!root.is-checking-upgrade && !root.is-executing-upgrade) {
                        root.show-upgrade-modal = false;
                    }
                }
            }

            Rectangle {
                width: 520px;
                height: 480px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 12px;

                    HorizontalLayout {
                        alignment: space-between;

                        VerticalLayout {
                            spacing: 2px;

                            Text {
                                text: "Upgrade " + root.selected-instance-name;
                                color: #F4F4F5;
                                font-size: 15px * Theme.ui-scale;
                                font-weight: 600;
                            }

                            Text {
                                text: root.selected-instance-version + " · " + root.selected-instance-loader + " -> " + root.upgrade-target-version;
                                color: #8E8E93;
                                font-size: 11px * Theme.ui-scale;
                            }
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: upg-close.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            upg-close := TouchArea {
                                enabled: !root.is-checking-upgrade && !root.is-executing-upgrade;
                                clicked => { root.show-upgrade-modal = false; }
                            }
                        }
                    }

                    // Target Minecraft Version picker
                    VerticalLayout {
                        spacing: 6px;

                        Text {
                            text: "Target Minecraft version";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 6px;

                            for ver in root.new-instance-quick-versions : Rectangle {
                                horizontal-stretch: 1;
                                height: 26px * Theme.ui-scale;
                                background: root.upgrade-target-version == ver ? #231618 : #121214;
                                border-width: 1px;
                                border-color: root.upgrade-target-version == ver ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: ver;
                                    color: root.upgrade-target-version == ver ? #F4F4F5 : #A1A1AA;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                TouchArea {
                                    enabled: !root.is-checking-upgrade && !root.is-executing-upgrade;
                                    clicked => {
                                        root.upgrade-target-version = ver;
                                        root.upgrade-check-clicked(ver);
                                    }
                                }
                            }
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 32px * Theme.ui-scale;
                                background: #121214;
                                border-width: 1px;
                                border-color: upg-ver-input.has-focus ? #C93B3B : #242429;
                                border-radius: 5px;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 10px;

                                    upg-ver-input := TextInput {
                                        text <=> root.upgrade-target-version;
                                        color: #F4F4F5;
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                        accepted => {
                                            if (!root.is-checking-upgrade && !root.is-executing-upgrade) {
                                                root.upgrade-check-clicked(root.upgrade-target-version);
                                            }
                                        }
                                    }
                                }
                            }

                            Rectangle {
                                width: 122px;
                                height: 32px * Theme.ui-scale;
                                background: upg-check-btn.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: upg-check-btn.has-hover ? #C93B3B : #242429;
                                border-radius: 5px;
                                opacity: root.is-checking-upgrade ? 0.65 : 1.0;

                                Text {
                                    text: root.is-checking-upgrade ? "Checking..." : "Check Mods";
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                upg-check-btn := TouchArea {
                                    enabled: !root.is-checking-upgrade && !root.is-executing-upgrade;
                                    clicked => {
                                        root.upgrade-check-clicked(root.upgrade-target-version);
                                    }
                                }
                            }
                        }
                    }

                    // Summary counts bar
                    if root.upgrade-plan-ready : HorizontalLayout {
                        spacing: 6px;

                        Rectangle {
                            height: 26px * Theme.ui-scale;
                            background: #14261B;
                            border-width: 1px;
                            border-color: #1F4A2E;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 8px;
                                padding-right: 8px;
                                Text {
                                    text: root.upgrade-ready-count + " ready";
                                    color: #4ADE80;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }
                            }
                        }

                        Rectangle {
                            height: 26px * Theme.ui-scale;
                            background: #271E11;
                            border-width: 1px;
                            border-color: #4A3718;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 8px;
                                padding-right: 8px;
                                Text {
                                    text: root.upgrade-beta-count + " beta";
                                    color: #FBBF24;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }
                            }
                        }

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 26px * Theme.ui-scale;
                            background: #231618;
                            border-width: 1px;
                            border-color: #3F1F23;
                            border-radius: 5px;

                            HorizontalLayout {
                                padding-left: 8px;
                                padding-right: 8px;
                                Text {
                                    text: root.upgrade-disabled-count + " not updated yet (will be disabled)";
                                    color: #F87171;
                                    font-size: 11px * Theme.ui-scale;
                                    font-weight: 500;
                                    vertical-alignment: center;
                                    overflow: elide;
                                }
                            }
                        }
                    }

                    if root.upgrade-plan-ready && root.upgrade-managed-count > 0 : Text {
                        text: root.upgrade-managed-count + " Deostone managed mod(s) will be synced automatically on launch.";
                        color: #8E8E93;
                        font-size: 11px * Theme.ui-scale;
                    }

                    // Per-mod dry-run list
                    Rectangle {
                        vertical-stretch: 1;
                        background: #121214;
                        border-width: 1px;
                        border-color: #242429;
                        border-radius: 6px;
                        clip: true;

                        if root.is-checking-upgrade : Text {
                            text: "Scanning mods and checking Modrinth compatibility...";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        if !root.is-checking-upgrade && root.upgrade-plan-ready && root.upgrade-mods-list.length == 0 : Text {
                            text: "No active mods installed — ready to upgrade directly.";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        if !root.is-checking-upgrade && root.upgrade-mods-list.length > 0 : ScrollView {
                            width: 100%;
                            height: 100%;

                            VerticalLayout {
                                padding: 8px;
                                spacing: 4px;

                                for item in root.upgrade-mods-list : Rectangle {
                                    height: 30px * Theme.ui-scale;
                                    background: #18181B;
                                    border-radius: 4px;

                                    HorizontalLayout {
                                        padding-left: 8px;
                                        padding-right: 8px;
                                        spacing: 8px;

                                        Text {
                                            horizontal-stretch: 1;
                                            text: item.filename;
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            vertical-alignment: center;
                                            overflow: elide;
                                        }

                                        Text {
                                            text: item.bucket;
                                            color: item.bucket-kind == 0 ? #4ADE80
                                                : (item.bucket-kind == 1 ? #FBBF24
                                                : (item.bucket-kind == 3 ? #60A5FA : #F87171));
                                            font-size: 10px * Theme.ui-scale;
                                            font-weight: 600;
                                            vertical-alignment: center;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if root.upgrade-status-text != "" : Text {
                        text: root.upgrade-status-text;
                        color: #D4D4D8;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    if root.upgrade-error-text != "" : Text {
                        text: root.upgrade-error-text;
                        color: #EF4444;
                        font-size: 11px * Theme.ui-scale;
                        overflow: elide;
                    }

                    // Action buttons: Clone & Upgrade (primary) or Upgrade In-Place
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 34px * Theme.ui-scale;
                            background: (root.upgrade-plan-ready && !root.is-checking-upgrade && !root.is-executing-upgrade)
                                ? (upg-clone-btn.pressed ? #A82E2E : (upg-clone-btn.has-hover ? #D94646 : #C93B3B))
                                : #27272A;
                            border-radius: 5px;

                            Text {
                                text: root.is-executing-upgrade ? "Upgrading..." : "Clone & Upgrade";
                                color: (root.upgrade-plan-ready && !root.is-checking-upgrade && !root.is-executing-upgrade)
                                    ? #F4F4F5 : #71717A;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 600;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            upg-clone-btn := TouchArea {
                                enabled: root.upgrade-plan-ready && !root.is-checking-upgrade && !root.is-executing-upgrade;
                                clicked => { root.upgrade-execute-clicked(true); }
                            }
                        }

                        Rectangle {
                            width: 148px;
                            height: 34px * Theme.ui-scale;
                            background: upg-inplace-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: upg-inplace-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: (root.upgrade-plan-ready && !root.is-checking-upgrade && !root.is-executing-upgrade) ? 1.0 : 0.5;

                            Text {
                                text: "Upgrade In-Place";
                                color: #F4F4F5;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 500;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            upg-inplace-btn := TouchArea {
                                enabled: root.upgrade-plan-ready && !root.is-checking-upgrade && !root.is-executing-upgrade;
                                clicked => { root.upgrade-execute-clicked(false); }
                            }
                        }
                    }
                }
            }
        }

        // =====================================================================
        // Safe Cross-Instance World Importer Modal Overlay
        // =====================================================================
        if root.show-import-world-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => {
                    if (!root.is-copying-world) {
                        root.show-import-world-modal = false;
                    }
                }
            }

            Rectangle {
                width: 560px;
                height: 470px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 12px;

                    HorizontalLayout {
                        alignment: space-between;

                        VerticalLayout {
                            spacing: 2px;

                            Text {
                                text: "Import World into " + root.selected-instance-name;
                                color: #F4F4F5;
                                font-size: 15px * Theme.ui-scale;
                                font-weight: 600;
                            }

                            Text {
                                text: "MC " + root.selected-instance-version + " · Copies worlds safely; originals stay intact";
                                color: #8E8E93;
                                font-size: 11px * Theme.ui-scale;
                                wrap: word-wrap;
                            }
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: iw-close.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            iw-close := TouchArea {
                                enabled: !root.is-copying-world;
                                clicked => { root.show-import-world-modal = false; }
                            }
                        }
                    }

                    Rectangle {
                        vertical-stretch: 1;
                        background: #121214;
                        border-width: 1px;
                        border-color: #242429;
                        border-radius: 6px;
                        clip: true;

                        if root.is-scanning-worlds : Text {
                            text: "Scanning worlds across other instances...";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        if !root.is-scanning-worlds && root.importable-worlds.length == 0 : Text {
                            text: "No worlds found in other Deostone instances.";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        if !root.is-scanning-worlds && root.importable-worlds.length > 0 : ScrollView {
                            width: 100%;
                            height: 100%;
                            horizontal-scrollbar-policy: always-off;

                            VerticalLayout {
                                padding: 10px;
                                spacing: 8px;
                                alignment: start;

                                for world[idx] in root.importable-worlds : Rectangle {
                                    background: #18181B;
                                    border-width: 1px;
                                    border-color: world.relation-kind == 2 ? #5C2225 : #242429;
                                    border-radius: 6px;

                                    VerticalLayout {
                                        padding: 10px;
                                        spacing: 6px;

                                        HorizontalLayout {
                                            spacing: 6px;
                                            alignment: space-between;

                                            VerticalLayout {
                                                horizontal-stretch: 1;
                                                spacing: 2px;

                                                Text {
                                                    text: world.world-dir;
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    overflow: elide;
                                                }

                                                Text {
                                                    text: "from " + world.source-instance-name + " · " + world.size-text + " · " + world.modified-text;
                                                    color: #8E8E93;
                                                    font-size: 10px * Theme.ui-scale;
                                                    overflow: elide;
                                                }
                                            }

                                            HorizontalLayout {
                                                spacing: 6px;
                                                alignment: end;

                                                // Source MC version badge
                                                Rectangle {
                                                    height: 20px;
                                                    background: #1F1F24;
                                                    border-width: 1px;
                                                    border-color: #2E2E35;
                                                    border-radius: 4px;

                                                    HorizontalLayout {
                                                        padding-left: 7px;
                                                        padding-right: 7px;

                                                        Text {
                                                            text: "MC " + world.source-mc-version;
                                                            color: #D4D4D8;
                                                            font-size: 10px * Theme.ui-scale;
                                                            font-weight: 600;
                                                            vertical-alignment: center;
                                                        }
                                                    }
                                                }

                                                // Compatibility badge
                                                Rectangle {
                                                    height: 20px;
                                                    background: world.relation-kind == 0 ? #14261F
                                                        : (world.relation-kind == 1 ? #14222B
                                                        : (world.relation-kind == 2 ? #2B1416 : #1F1F24));
                                                    border-width: 1px;
                                                    border-color: world.relation-kind == 0 ? #1F4D37
                                                        : (world.relation-kind == 1 ? #1F445C
                                                        : (world.relation-kind == 2 ? #7F1D1D : #2E2E35));
                                                    border-radius: 4px;

                                                    HorizontalLayout {
                                                        padding-left: 7px;
                                                        padding-right: 7px;

                                                        Text {
                                                            text: world.relation-badge;
                                                            color: world.relation-kind == 0 ? #4ADE80
                                                                : (world.relation-kind == 1 ? #38BDF8
                                                                : (world.relation-kind == 2 ? #F87171 : #A1A1AA));
                                                            font-size: 10px * Theme.ui-scale;
                                                            font-weight: 600;
                                                            vertical-alignment: center;
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        Text {
                                            text: world.safety-notice;
                                            color: world.relation-kind == 2 ? #F87171 : #A1A1AA;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: space-between;

                                            if world.requires-confirm : Rectangle {
                                                horizontal-stretch: 1;
                                                height: 26px * Theme.ui-scale;
                                                background: iw-confirm.has-hover ? #261618 : #121214;
                                                border-width: 1px;
                                                border-color: world.confirmed ? #EF4444 : #5C2225;
                                                border-radius: 5px;

                                                HorizontalLayout {
                                                    padding-left: 8px;
                                                    padding-right: 8px;
                                                    alignment: space-between;

                                                    Text {
                                                        text: "Confirm downgrade risk";
                                                        color: #FCA5A5;
                                                        font-size: 10px * Theme.ui-scale;
                                                        font-weight: 500;
                                                        vertical-alignment: center;
                                                    }

                                                    Text {
                                                        text: world.confirmed ? "ON" : "OFF";
                                                        color: world.confirmed ? #EF4444 : #8E8E93;
                                                        font-size: 10px * Theme.ui-scale;
                                                        font-weight: 700;
                                                        vertical-alignment: center;
                                                    }
                                                }

                                                iw-confirm := TouchArea {
                                                    enabled: !root.is-copying-world;
                                                    clicked => { root.import-world-toggle-confirm(idx); }
                                                }
                                            }

                                            if !world.requires-confirm : Rectangle {
                                                horizontal-stretch: 1;
                                                background: transparent;
                                            }

                                            Rectangle {
                                                width: 104px;
                                                height: 26px * Theme.ui-scale;
                                                background: (!root.is-copying-world && (!world.requires-confirm || world.confirmed))
                                                    ? (iw-copy.pressed ? #A82E2E : (iw-copy.has-hover ? #D94646 : #C93B3B))
                                                    : #27272A;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.is-copying-world ? "Copying..." : "Copy World";
                                                    color: (!root.is-copying-world && (!world.requires-confirm || world.confirmed))
                                                        ? #F4F4F5 : #71717A;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                iw-copy := TouchArea {
                                                    enabled: !root.is-copying-world && (!world.requires-confirm || world.confirmed);
                                                    clicked => { root.import-world-copy-clicked(idx); }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if root.import-world-status != "" : Text {
                        text: root.import-world-status;
                        color: #4ADE80;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }

                    if root.import-world-error != "" : Text {
                        text: root.import-world-error;
                        color: #EF4444;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }
                }
            }
        }

        // =====================================================================
        // Instance Worlds Inspector Modal Overlay (level.dat NBT + Seed + zstd Backup)
        // =====================================================================
        if root.show-worlds-inspector-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => {
                    if (!root.is-backing-up-single-world) {
                        root.show-worlds-inspector-modal = false;
                    }
                }
            }

            Rectangle {
                width: 600px;
                height: 520px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 12px;

                    HorizontalLayout {
                        alignment: space-between;

                        VerticalLayout {
                            horizontal-stretch: 1;
                            spacing: 2px;

                            Text {
                                text: "Worlds in " + root.selected-instance-name;
                                color: #F4F4F5;
                                font-size: 15px * Theme.ui-scale;
                                font-weight: 600;
                            }

                            Text {
                                text: "Parsed from level.dat NBT · Copy world seeds or create on-demand .tar.zst backups";
                                color: #8E8E93;
                                font-size: 11px * Theme.ui-scale;
                                wrap: word-wrap;
                            }
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: wi-close.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            wi-close := TouchArea {
                                enabled: !root.is-backing-up-single-world;
                                clicked => { root.show-worlds-inspector-modal = false; }
                            }
                        }
                    }

                    Rectangle {
                        vertical-stretch: 1;
                        background: #121214;
                        border-width: 1px;
                        border-color: #242429;
                        border-radius: 6px;
                        clip: true;

                        if root.is-loading-worlds-inspector : Text {
                            text: "Inspecting level.dat files...";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }

                        if !root.is-loading-worlds-inspector && root.inspected-worlds.length == 0 : Text {
                            text: "No singleplayer worlds found in this instance's saves/ folder.";
                            color: #8E8E93;
                            font-size: 12px * Theme.ui-scale;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                            wrap: word-wrap;
                        }

                        if !root.is-loading-worlds-inspector && root.inspected-worlds.length > 0 : ScrollView {
                            width: 100%;
                            height: 100%;
                            horizontal-scrollbar-policy: always-off;

                            VerticalLayout {
                                padding: 10px;
                                spacing: 8px;
                                alignment: start;

                                for world in root.inspected-worlds : Rectangle {
                                    background: #18181B;
                                    border-width: 1px;
                                    border-color: #242429;
                                    border-radius: 6px;

                                    VerticalLayout {
                                        padding: 10px;
                                        spacing: 6px;

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: space-between;

                                            HorizontalLayout {
                                                horizontal-stretch: 1;
                                                spacing: 6px;
                                                alignment: start;

                                                Text {
                                                    text: world.level-name;
                                                    color: #F4F4F5;
                                                    font-size: 12px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }

                                                if world.version-badge != "" : Rectangle {
                                                    width: 64px;
                                                    height: 16px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: #162436;
                                                    border-width: 1px;
                                                    border-color: #2563DA;
                                                    border-radius: 3px;

                                                    Text {
                                                        text: world.version-badge;
                                                        color: #7DD3FC;
                                                        font-size: 9px * Theme.ui-scale;
                                                        font-weight: 600;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 64px;
                                                    height: 16px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: #12261D;
                                                    border-width: 1px;
                                                    border-color: #059669;
                                                    border-radius: 3px;

                                                    Text {
                                                        text: world.game-mode;
                                                        color: #6CE7B7;
                                                        font-size: 9px * Theme.ui-scale;
                                                        font-weight: 600;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }
                                                }
                                            }

                                            Text {
                                                text: world.size-text;
                                                color: #A1A1AA;
                                                font-size: 11px * Theme.ui-scale;
                                                font-weight: 500;
                                                vertical-alignment: center;
                                            }
                                        }

                                        Text {
                                            text: world.folder-name + " · Seed: " + (world.has-seed ? world.seed-text : "Unknown");
                                            color: #8E8E93;
                                            font-size: 11px * Theme.ui-scale;
                                            wrap: word-wrap;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: end;

                                            Rectangle {
                                                width: 92px;
                                                height: 26px * Theme.ui-scale;
                                                background: world.has-seed
                                                    ? (wi-copy-seed.has-hover ? #1F1F24 : #121214)
                                                    : #121214;
                                                border-width: 1px;
                                                border-color: world.has-seed && wi-copy-seed.has-hover ? #38BDF8 : #242429;
                                                border-radius: 5px;
                                                opacity: world.has-seed ? 1.0 : 0.45;

                                                Text {
                                                    text: "Copy Seed";
                                                    color: world.has-seed ? #E4E4E7 : #71717A;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                wi-copy-seed := TouchArea {
                                                    enabled: world.has-seed;
                                                    clicked => { root.world-copy-seed-clicked(world.seed-text); }
                                                }
                                            }

                                            Rectangle {
                                                width: 108px;
                                                height: 26px * Theme.ui-scale;
                                                background: !root.is-backing-up-single-world
                                                    ? (wi-backup.pressed ? #A82E2E : (wi-backup.has-hover ? #D94646 : #C93B3B))
                                                    : #27272A;
                                                border-radius: 5px;

                                                Text {
                                                    text: root.is-backing-up-single-world ? "Backing up..." : "Backup World";
                                                    color: !root.is-backing-up-single-world ? #F4F4F5 : #71717A;
                                                    font-size: 11px * Theme.ui-scale;
                                                    font-weight: 600;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                wi-backup := TouchArea {
                                                    enabled: !root.is-backing-up-single-world;
                                                    clicked => { root.world-backup-single-clicked(world.folder-name); }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if root.worlds-inspector-status != "" : Text {
                        text: root.worlds-inspector-status;
                        color: #4ADE80;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }

                    if root.worlds-inspector-error != "" : Text {
                        text: root.worlds-inspector-error;
                        color: #EF4444;
                        font-size: 11px * Theme.ui-scale;
                        wrap: word-wrap;
                    }
                }
            }
        }

        // =====================================================================
        // Account Switcher & Microsoft Device Code Modal Overlay
        // =====================================================================
        if root.show-account-modal : Rectangle {
            width: 100%;
            height: 100%;
            background: #00000099;

            TouchArea {
                clicked => {
                    root.show-account-modal = false;
                    root.account-modal-closed();
                }
            }

            Rectangle {
                width: 440px;
                height: 410px;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: #18181B;
                border-width: 1px;
                border-color: #242429;
                border-radius: 8px;

                TouchArea {}

                VerticalLayout {
                    padding: 20px;
                    spacing: 12px;

                    HorizontalLayout {
                        alignment: space-between;

                        Text {
                            text: "Accounts";
                            color: #F4F4F5;
                            font-size: 15px * Theme.ui-scale;
                            font-weight: 600;
                            vertical-alignment: center;
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px * Theme.ui-scale;
                            border-radius: 5px;
                            background: acct-close-area.has-hover ? #1F1F24 : transparent;

                            Path {
                                width: 12px;
                                height: 12px;
                                x: (parent.width - self.width) / 2;
                                y: (parent.height - self.height) / 2;
                                viewbox-width: 16;
                                viewbox-height: 16;
                                stroke: #A1A1AA;
                                stroke-width: 1.6px;
                                fill: transparent;
                                commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                            }

                            acct-close-area := TouchArea {
                                clicked => {
                                    root.show-account-modal = false;
                                    root.account-modal-closed();
                                }
                            }
                        }
                    }

                    // Saved accounts list
                    ScrollView {
                        height: 140px;

                        VerticalLayout {
                            spacing: 0px;
                            alignment: start;

                            for acct in root.accounts-list : Rectangle {
                                height: 42px * Theme.ui-scale;
                                background: acct.active ? #1F1F24 : transparent;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 8px;
                                    spacing: 8px;

                                    VerticalLayout {
                                        horizontal-stretch: 1;
                                        alignment: center;
                                        spacing: 1px;

                                        Text {
                                            text: acct.label;
                                            color: #F4F4F5;
                                            font-size: 12px * Theme.ui-scale;
                                            font-weight: acct.active ? 600 : 400;
                                            overflow: elide;
                                        }

                                        Text {
                                            text: acct.kind;
                                            color: #8E8E93;
                                            font-size: 10px * Theme.ui-scale;
                                        }
                                    }

                                    if acct.active : Text {
                                        text: "Active";
                                        color: #C93B3B;
                                        font-size: 11px * Theme.ui-scale;
                                        font-weight: 500;
                                        vertical-alignment: center;
                                    }

                                    if !acct.active : Rectangle {
                                        width: 56px;
                                        height: 24px * Theme.ui-scale;
                                        y: (parent.height - self.height) / 2;
                                        background: acct-use-area.has-hover ? #27272D : #121214;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 4px;

                                        Text {
                                            text: "Use";
                                            color: #F4F4F5;
                                            font-size: 11px * Theme.ui-scale;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        acct-use-area := TouchArea {
                                            clicked => { root.account-selected(acct.id); }
                                        }
                                    }

                                    if root.accounts-list.length > 1 : Rectangle {
                                        width: 24px;
                                        height: 24px * Theme.ui-scale;
                                        y: (parent.height - self.height) / 2;
                                        background: acct-del-area.has-hover ? #231618 : transparent;
                                        border-radius: 4px;

                                        Path {
                                            width: 10px;
                                            height: 10px;
                                            x: (parent.width - self.width) / 2;
                                            y: (parent.height - self.height) / 2;
                                            viewbox-width: 16;
                                            viewbox-height: 16;
                                            stroke: acct-del-area.has-hover ? #EF4444 : #8E8E93;
                                            stroke-width: 1.5px;
                                            fill: transparent;
                                            commands: "M 4 4 L 12 12 M 12 4 L 4 12";
                                        }

                                        acct-del-area := TouchArea {
                                            clicked => { root.account-delete-clicked(acct.id); }
                                        }
                                    }
                                }

                                Rectangle {
                                    y: parent.height - 1px;
                                    width: 100%;
                                    height: 1px;
                                    background: #242429;
                                }
                            }
                        }
                    }

                    // Add Offline Account
                    VerticalLayout {
                        spacing: 6px;

                        Text {
                            text: "Add offline account";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 32px * Theme.ui-scale;
                                background: #121214;
                                border-width: 1px;
                                border-color: offline-add-input.has-focus ? #C93B3B : #242429;
                                border-radius: 5px;

                                HorizontalLayout {
                                    padding-left: 10px;
                                    padding-right: 10px;

                                    offline-add-input := TextInput {
                                        text <=> root.offline-add-username;
                                        color: #F4F4F5;
                                        font-size: 12px * Theme.ui-scale;
                                        vertical-alignment: center;
                                        accepted => {
                                            root.account-add-offline-clicked(root.offline-add-username);
                                        }
                                    }
                                }
                            }

                            Rectangle {
                                width: 86px;
                                height: 32px * Theme.ui-scale;
                                background: add-off-btn.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: add-off-btn.has-hover ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Add";
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                add-off-btn := TouchArea {
                                    clicked => {
                                        root.account-add-offline-clicked(root.offline-add-username);
                                    }
                                }
                            }
                        }
                    }

                    // Microsoft Account OAuth (Device Code Flow)
                    VerticalLayout {
                        spacing: 8px;

                        Text {
                            text: "Microsoft account";
                            color: #A1A1AA;
                            font-size: 12px * Theme.ui-scale;
                            font-weight: 500;
                        }

                        if root.msa-user-code == "" : Rectangle {
                            height: 34px * Theme.ui-scale;
                            background: msa-start-btn.pressed ? #A82E2E : (msa-start-btn.has-hover ? #D94646 : #C93B3B);
                            border-radius: 5px;

                            Text {
                                text: root.msa-is-polling ? "Requesting login code..." : "Sign in with Microsoft";
                                color: #F4F4F5;
                                font-size: 12px * Theme.ui-scale;
                                font-weight: 600;
                                horizontal-alignment: center;
                                vertical-alignment: center;
                            }

                            msa-start-btn := TouchArea {
                                enabled: !root.msa-is-polling;
                                clicked => { root.account-msa-start-clicked(); }
                            }
                        }

                        if root.msa-user-code != "" : HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 36px * Theme.ui-scale;
                                background: #121214;
                                border-width: 1px;
                                border-color: #C93B3B;
                                border-radius: 5px;

                                Text {
                                    text: root.msa-user-code;
                                    color: #F4F4F5;
                                    font-size: 14px * Theme.ui-scale;
                                    font-weight: 600;
                                    letter-spacing: 2px;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }
                            }

                            Rectangle {
                                width: 146px;
                                height: 36px * Theme.ui-scale;
                                background: msa-open-btn.pressed ? #A82E2E : (msa-open-btn.has-hover ? #D94646 : #C93B3B);
                                border-radius: 5px;

                                Text {
                                    text: "Copy Code & Open";
                                    color: #F4F4F5;
                                    font-size: 12px * Theme.ui-scale;
                                    font-weight: 500;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }

                                msa-open-btn := TouchArea {
                                    clicked => { root.account-msa-copy-open-clicked(); }
                                }
                            }
                        }

                        if root.msa-status-text != "" : Text {
                            text: root.msa-status-text;
                            color: root.msa-is-error ? #EF4444 : #8E8E93;
                            font-size: 11px * Theme.ui-scale;
                            wrap: word-wrap;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppMode {
    Gui {
        crash_code: Option<i32>,
        crash_log: Option<PathBuf>,
        vulkan_crash: bool,
        crash_instance: Option<String>,
        reopen_instance: Option<String>,
        crash_diagnosis_file: Option<PathBuf>,
        portable: bool,
    },
    Supervise {
        spec_path: PathBuf,
    },
    GlProbe,
}

fn parse_app_mode(args: &[String]) -> AppMode {
    let mut crash_code: Option<i32> = None;
    let mut crash_log: Option<PathBuf> = None;
    let mut vulkan_crash = false;
    let mut crash_instance: Option<String> = None;
    let mut reopen_instance: Option<String> = None;
    let mut crash_diagnosis_file: Option<PathBuf> = None;
    let mut portable = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--gl-probe" => return AppMode::GlProbe,
            "--supervise" => {
                if let Some(path) = args.get(i + 1) {
                    return AppMode::Supervise {
                        spec_path: PathBuf::from(path),
                    };
                }
            }
            "--last-crash-code" => {
                if let Some(code_str) = args.get(i + 1) {
                    crash_code = code_str.parse::<i32>().ok().or(Some(1));
                    i += 1;
                }
            }
            "--last-log" => {
                if let Some(path) = args.get(i + 1) {
                    crash_log = Some(PathBuf::from(path));
                    i += 1;
                }
            }
            "--vulkan-crash" => {
                vulkan_crash = true;
            }
            "--portable" => {
                portable = true;
            }
            "--crash-instance" => {
                if let Some(inst) = args.get(i + 1) {
                    crash_instance = Some(inst.clone());
                    i += 1;
                }
            }
            "--reopen-instance" => {
                if let Some(inst) = args.get(i + 1) {
                    reopen_instance = Some(inst.clone());
                    i += 1;
                }
            }
            "--crash-diagnosis" => {
                if let Some(path) = args.get(i + 1) {
                    crash_diagnosis_file = Some(PathBuf::from(path));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    AppMode::Gui {
        crash_code,
        crash_log,
        vulkan_crash,
        crash_instance,
        reopen_instance,
        crash_diagnosis_file,
        portable,
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match parse_app_mode(&args) {
        AppMode::GlProbe => {
            // Crash-isolated graphics pre-flight probe: never initializes Slint or winit.
            let result = run_gl_vulkan_probe();
            match serde_json::to_string(&result) {
                Ok(json) => println!("{json}"),
                Err(err) => {
                    eprintln!("gl-probe error: {err}");
                    std::process::exit(1);
                }
            }
        }
        AppMode::Supervise { spec_path } => {
            // Headless split-process supervisor: never initializes Slint or winit.
            run_supervisor(&spec_path);
        }
        AppMode::Gui {
            crash_code,
            crash_log,
            vulkan_crash,
            crash_instance,
            reopen_instance,
            crash_diagnosis_file,
            portable,
        } => {
            if let Err(err) = run_gui(
                crash_code,
                crash_log,
                vulkan_crash,
                crash_instance,
                reopen_instance,
                crash_diagnosis_file,
                portable,
            ) {
                eprintln!("deostone-gui error: {err}");
                std::process::exit(1);
            }
        }
    }
}

fn run_supervisor(spec_path: &Path) {
    let bytes = match fs::read(spec_path) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("supervisor error: failed to read {}: {err}", spec_path.display());
            reopen_gui_after_session("");
            std::process::exit(1);
        }
    };
    let _ = fs::remove_file(spec_path);

    let spec: LaunchSpec = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("supervisor error: failed to parse launch spec: {err}");
            reopen_gui_after_session("");
            std::process::exit(1);
        }
    };

    match supervise_launch_spec(&spec, None) {
        Ok(result) => {
            if result.abnormal_exit {
                let diag_file = result.crash_diagnosis.as_ref().and_then(|diag| {
                    let path = spec
                        .instance_dir
                        .join("logs")
                        .join("deostone-last-diagnosis.json");
                    let bytes = serde_json::to_vec(diag).ok()?;
                    fs::write(&path, bytes).ok()?;
                    Some(path)
                });
                reopen_gui_with_crash(
                    &spec.log_file,
                    result.exit_code,
                    result.vulkan_crash_detected,
                    &spec.instance_id,
                    diag_file.as_deref(),
                );
                if result.exit_code != 0 {
                    std::process::exit(result.exit_code);
                }
            } else {
                reopen_gui_after_session(&spec.instance_id);
            }
        }
        Err(err) => {
            eprintln!("supervisor error: {err}");
            reopen_gui_with_crash(&spec.log_file, 1, false, &spec.instance_id, None);
            std::process::exit(1);
        }
    }
}

fn spawn_reopened_gui(args: &[String]) {
    if let Ok(exe) = env::current_exe() {
        let mut cmd = Command::new(&exe);
        if let Some(exe_dir) = exe.parent() {
            cmd.current_dir(exe_dir);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW prevents any stray console flash when reopening the GUI.
            cmd.creation_flags(0x0800_0000);
        }
        let _ = cmd.spawn();
    }
}

fn reopen_gui_after_session(instance_id: &str) {
    let mut args = Vec::new();
    if !instance_id.trim().is_empty() {
        args.push("--reopen-instance".to_string());
        args.push(instance_id.to_string());
    }
    spawn_reopened_gui(&args);
}

fn reopen_gui_with_crash(
    log_file: &Path,
    exit_code: i32,
    vulkan_crash: bool,
    instance_id: &str,
    diagnosis_file: Option<&Path>,
) {
    let mut args = vec![
        "--last-crash-code".to_string(),
        exit_code.to_string(),
        "--last-log".to_string(),
        log_file.to_string_lossy().to_string(),
    ];
    if vulkan_crash {
        args.push("--vulkan-crash".to_string());
    }
    if !instance_id.trim().is_empty() {
        args.push("--crash-instance".to_string());
        args.push(instance_id.to_string());
    }
    if let Some(diag_path) = diagnosis_file {
        args.push("--crash-diagnosis".to_string());
        args.push(diag_path.to_string_lossy().to_string());
    }
    spawn_reopened_gui(&args);
}

fn run_gui(
    crash_code: Option<i32>,
    crash_log: Option<PathBuf>,
    vulkan_crash: bool,
    crash_instance: Option<String>,
    reopen_instance: Option<String>,
    crash_diagnosis_file: Option<PathBuf>,
    portable: bool,
) -> Result<(), slint::PlatformError> {
    #[cfg(target_os = "linux")]
    {
        ensure_linux_desktop_integration(portable);
        let _ = slint::set_xdg_app_id(linux_xdg_app_id());
    }

    let portable_override = if portable {
        env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(PORTABLE_DATA_DIR)))
    } else {
        None
    };
    let layout = DataLayout::resolve(portable_override).ok();
    let saved_cfg = layout.as_ref().map(load_config).unwrap_or_default();

    let probe = probe_and_generate(ProfileConfig { jdk_major: 25 });
    let zgc_eligible = probe.optional_zgc.is_some();

    let window = DeostoneWindow::new()?;
    window.set_window_icon(build_geometric_window_icon());
    #[allow(unused_mut)]
    let mut hw_summary = format_hardware_summary(&probe.hardware);
    #[cfg(target_os = "linux")]
    {
        let rt_summary = detect_linux_runtime_state().summary_line();
        if !rt_summary.is_empty() {
            hw_summary = format!("{hw_summary} | {rt_summary}");
        }
    }
    window.set_hardware_summary(SharedString::from(hw_summary));
    window.set_jvm_summary(SharedString::from(format!(
        "heap: {}M-{}M",
        probe.jvm.xms_mb, probe.jvm.xmx_mb
    )));
    window.set_zgc_eligible(zgc_eligible);
    window.set_rescue_mode(probe.rescue_mode);
    if probe.rescue_mode {
        window.set_rescue_badge_text(SharedString::from("Rescue Mode: OpenGL 2.1 / Low-RAM"));
    }

    if let Some(ref l) = layout {
        if let Some(gl) = probe_graphics_cached(l, &probe.hardware, env::current_exe().ok().as_deref()) {
            if !gl.accelerated {
                let msg = remediation_message_for_gl_probe(&gl);
                window.set_has_crash_banner(true);
                window.set_has_vulkan_crash(false);
                window.set_crash_banner_text(SharedString::from(msg.clone()));
                window.set_status_text(SharedString::from(msg));
                window.set_is_error(true);
            }
        }
    }

    let mut accounts = layout
        .as_ref()
        .map(load_accounts)
        .unwrap_or_default();
    let had_accounts = !accounts.accounts.is_empty();
    accounts.ensure_default_offline(&saved_cfg.username);
    if !had_accounts {
        if let Some(ref l) = layout {
            let _ = save_accounts(l, &accounts);
        }
    }

    window.set_use_performance_profile(saved_cfg.profile == LaunchProfileKind::Performance);
    window.set_use_zgc(zgc_eligible && saved_cfg.gc == GcKind::GenZGC);
    window.set_enable_sarcio(saved_cfg.enable_sarcio);
    window.set_enable_dynamic_fps(saved_cfg.enable_dynamic_fps);
    window.set_enable_spark(saved_cfg.enable_spark);
    window.set_enable_sandbox(saved_cfg.enable_sandbox);
    window.set_enable_vram_guard(saved_cfg.enable_vram_guard);
    window.set_enable_gamemode(saved_cfg.enable_gamemode);
    window.set_enable_mangohud(saved_cfg.enable_mangohud);
    let initial_ui_scale = normalize_ui_scale(saved_cfg.ui_scale);
    window.global::<Theme>().set_ui_scale(initial_ui_scale);
    window.set_ui_scale_value(initial_ui_scale);
    window.set_sync_controls(saved_cfg.settings_sync.sync_controls);
    window.set_sync_video(saved_cfg.settings_sync.sync_video);
    window.set_sync_audio(saved_cfg.settings_sync.sync_audio);
    window.set_sync_accessibility(saved_cfg.settings_sync.sync_accessibility);
    window.set_sync_servers(saved_cfg.settings_sync.sync_servers);
    window.set_share_resource_packs(saved_cfg.shared_pools.share_resource_packs);
    window.set_share_shader_packs(saved_cfg.shared_pools.share_shader_packs);
    window.set_share_screenshots(saved_cfg.shared_pools.share_screenshots);
    window.set_cf_has_api_key(resolve_curseforge_api_key(&saved_cfg).is_some());
    window.set_is_linux(cfg!(target_os = "linux"));
    if reopen_instance.is_some() || crash_code.is_some() {
        window.window().set_minimized(false);
    }

    let instances = layout
        .as_ref()
        .and_then(|l| list_instances(l).ok())
        .unwrap_or_default();

    let active_instance = select_initial_active_instance(
        &instances,
        crash_instance.as_deref(),
        reopen_instance.as_deref(),
        saved_cfg.selected_instance_id.as_deref(),
    )
    .unwrap_or_else(empty_placeholder_instance);

    let has_initial_instance = !instances.is_empty() && !active_instance.id.is_empty();

    let default_log = if has_initial_instance {
        layout
            .as_ref()
            .map(|l| {
                active_instance
                    .instance_dir(l)
                    .join("logs")
                    .join("deostone-latest.log")
            })
            .unwrap_or_else(|| PathBuf::from("deostone-latest.log"))
    } else {
        PathBuf::from("deostone-latest.log")
    };
    let active_log_path = crash_log.unwrap_or(default_log);

    let mods_dir = if has_initial_instance {
        layout
            .as_ref()
            .map(|l| active_instance.mods_dir(l))
            .unwrap_or_else(|| PathBuf::from(format!("instances/{}/mods", active_instance.id)))
    } else {
        PathBuf::new()
    };

    let active_inst_dir = if has_initial_instance {
        layout.as_ref().map(|l| active_instance.instance_dir(l))
    } else {
        None
    };

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for GUI"),
    );
    let vram_tier = detect_vram_tier(&probe.hardware);
    let mod_state = Arc::new(Mutex::new(ModManagerState::new(
        mods_dir,
        active_instance.clone(),
        instances,
        accounts,
        vram_tier,
    )));
    if let Ok(guard) = mod_state.lock() {
        let has_multi = guard.detected_gpus.len() > 1;
        window.set_has_multi_gpu(has_multi);
        if has_multi {
            let mut opts = Vec::with_capacity(guard.detected_gpus.len() + 1);
            opts.push(GuiGpuOption {
                id: SharedString::from("Auto"),
                label: SharedString::from("Auto (System Default)"),
            });
            for gpu in &guard.detected_gpus {
                opts.push(GuiGpuOption {
                    id: SharedString::from(gpu.pci_slot.as_str()),
                    label: SharedString::from(gpu.label.as_str()),
                });
            }
            window.set_gpu_options(ModelRc::new(VecModel::from(opts)));
        }
    }
    apply_instances_to_window(&window, &mod_state, &tokio_rt);
    apply_accounts_to_window(&window, &mod_state);
    if has_initial_instance {
        refresh_mods_ui_async(&window, &mod_state, &tokio_rt, true);
    }

    // Populate New Instance quick-pick versions immediately from cache (or offline fallback),
    // then asynchronously refresh from Mojang's version_manifest_v2.json on a background task.
    let initial_quick_versions: Vec<String> = layout
        .as_ref()
        .map(load_cached_quick_pick_versions)
        .unwrap_or_else(|| {
            FALLBACK_QUICK_PICK_VERSIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        });
    apply_quick_pick_versions_to_window(&window, &initial_quick_versions, true);
    if let Some(bg_layout) = layout.clone() {
        let weak_ver_bg = window.as_weak();
        tokio_rt.spawn(async move {
            let fresh = fetch_quick_pick_versions(&bg_layout).await;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak_ver_bg.upgrade() {
                    let update_default = !w.get_show_new_instance_modal();
                    apply_quick_pick_versions_to_window(&w, &fresh, update_default);
                }
            });
        });
    }

    let active_crash_diagnosis: Arc<Mutex<Option<CrashDiagnosis>>> = Arc::new(Mutex::new(None));
    if let Some(code) = crash_code {
        let loaded_diag = crash_diagnosis_file.as_deref().and_then(|p| {
            let bytes = fs::read(p).ok();
            let _ = fs::remove_file(p);
            bytes.and_then(|b| serde_json::from_slice::<CrashDiagnosis>(&b).ok())
        });
        let diag = loaded_diag
            .or_else(|| {
                analyze_crash_logs(Some(active_log_path.as_path()), active_inst_dir.as_deref())
            })
            .or_else(|| {
                if vulkan_crash {
                    Some(CrashDiagnosis {
                        tier: CrashTier::Tier2Graphics,
                        kind: CrashKind::GraphicsDriverCrash,
                        headline: format!(
                            "Vulkan crash detected (exit {code}). Switch this instance to OpenGL."
                        ),
                        evidence_line: format!("Vulkan watchdog triggered (exit {code})"),
                        primary_fix: Some(CrashFix::SwitchGraphicsBackend {
                            backend: "opengl".to_string(),
                        }),
                        secondary_fix: None,
                    })
                } else {
                    None
                }
            });

        window.set_has_crash_banner(true);
        window.set_has_vulkan_crash(vulkan_crash);
        window.set_crash_evidence_expanded(false);
        window.set_crash_fix_applied(false);
        window.set_crash_fix_status(SharedString::from(""));
        if let Some(d) = diag {
            window.set_crash_banner_text(SharedString::from(d.headline.clone()));
            window.set_crash_evidence_text(SharedString::from(d.evidence_line.clone()));
            if let Some(ref fix) = d.primary_fix {
                if fix.is_actionable() {
                    window.set_crash_has_primary_fix(true);
                    window.set_crash_primary_fix_label(SharedString::from(fix.button_label()));
                } else {
                    window.set_crash_has_primary_fix(false);
                    window.set_crash_primary_fix_label(SharedString::from(""));
                }
            } else {
                window.set_crash_has_primary_fix(false);
                window.set_crash_primary_fix_label(SharedString::from(""));
            }
            if let Ok(mut guard) = active_crash_diagnosis.lock() {
                *guard = Some(d);
            }
        } else {
            window.set_crash_banner_text(SharedString::from(format!(
                "Last launch crashed with exit code {code} — check deostone-latest.log for details."
            )));
            window.set_crash_evidence_text(SharedString::from(""));
            window.set_crash_has_primary_fix(false);
            window.set_crash_primary_fix_label(SharedString::from(""));
        }
        window.set_status_text(SharedString::from(format!(
            "Minecraft exited abnormally (code {code})"
        )));
        window.set_is_error(true);
    }

    {
        let weak_upd = window.as_weak();
        let repo_slug = saved_cfg
            .update_repo
            .clone()
            .unwrap_or_else(|| DEFAULT_GITHUB_REPO_SLUG.to_string());
        tokio_rt.spawn(async move {
            if let Some(info) =
                check_github_release_update(&repo_slug, env!("CARGO_PKG_VERSION")).await
            {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_upd.upgrade() {
                        w.set_update_badge_text(SharedString::from(format!(
                            "Update Available (v{})",
                            info.latest_version
                        )));
                        w.set_update_release_url(SharedString::from(info.html_url));
                        w.set_has_update_available(true);
                    }
                });
            }
        });
    }

    {
        let weak_upd_open = window.as_weak();
        window.on_open_update_url_clicked(move || {
            if let Some(w) = weak_upd_open.upgrade() {
                let url = w.get_update_release_url().to_string();
                if !url.is_empty() {
                    open_url_in_browser(&url);
                }
            }
        });
    }

    let weak_cfg = window.as_weak();
    let rt_cfg = Arc::clone(&tokio_rt);
    window.on_config_changed(move || {
        if let Some(w) = weak_cfg.upgrade() {
            persist_window_config_async(&w, &rt_cfg);
        }
    });

    let weak_open = window.as_weak();
    let state_open = Arc::clone(&mod_state);
    window.on_open_instance_clicked(move || {
        if let Ok(layout) = DataLayout::resolve(None) {
            let inst_id = state_open
                .lock()
                .ok()
                .filter(|g| g.has_active_instance())
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_default();
            if inst_id.is_empty() {
                return;
            }
            let instance_dir = layout.instance_dir(&inst_id);
            let _ = fs::create_dir_all(&instance_dir);
            if let Err(err) = open_path_native(&instance_dir) {
                if let Some(w) = weak_open.upgrade() {
                    w.set_status_text(SharedString::from(format!(
                        "Failed to open instance folder: {err}"
                    )));
                    w.set_is_error(true);
                }
            }
        }
    });

    let weak_log = window.as_weak();
    let log_for_open = active_log_path.clone();
    window.on_open_log_clicked(move || {
        if !log_for_open.exists() {
            if let Some(w) = weak_log.upgrade() {
                w.set_status_text(SharedString::from(format!(
                    "Log file not found: {}",
                    log_for_open.display()
                )));
                w.set_is_error(true);
            }
            return;
        }
        if let Err(err) = open_file_in_editor(&log_for_open) {
            if let Some(w) = weak_log.upgrade() {
                w.set_status_text(SharedString::from(format!("Failed to open log: {err}")));
                w.set_is_error(true);
            }
        }
    });

    {
        let weak_upload = window.as_weak();
        let log_for_upload = active_log_path.clone();
        let state_upload = Arc::clone(&mod_state);
        let rt_upload = Arc::clone(&tokio_rt);
        window.on_upload_log_clicked(move || {
            let Some(w) = weak_upload.upgrade() else {
                return;
            };
            if w.get_is_uploading_log() {
                return;
            }
            if !log_for_upload.exists() {
                w.set_status_text(SharedString::from(format!(
                    "Log file not found: {}",
                    log_for_upload.display()
                )));
                w.set_is_error(true);
                return;
            }
            w.set_is_uploading_log(true);
            w.set_upload_log_label(SharedString::from("Uploading..."));

            let (mc_version, loader_name) = state_upload
                .lock()
                .map(|g| {
                    (
                        g.active_instance.mc_version.clone(),
                        g.active_instance.loader.as_str().to_string(),
                    )
                })
                .unwrap_or_else(|_| ("unknown".to_string(), "unknown".to_string()));
            let log_path = log_for_upload.clone();
            let weak_bg = weak_upload.clone();

            rt_upload.spawn(async move {
                let raw_log = match fs::read_to_string(&log_path) {
                    Ok(s) => s,
                    Err(_) => match fs::read(&log_path) {
                        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                        Err(e) => {
                            let msg = format!("Failed to read log: {e}");
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(w) = weak_bg.upgrade() {
                                    w.set_is_uploading_log(false);
                                    w.set_upload_log_label(SharedString::from("Upload Log"));
                                    w.set_status_text(SharedString::from(msg));
                                    w.set_is_error(true);
                                }
                            });
                            return;
                        }
                    },
                };

                let hw = probe_system();
                let gpu_name = hw
                    .gpus
                    .first()
                    .map(|g| g.name.as_str())
                    .unwrap_or("Unknown GPU");
                let header = format!(
                    "Deostone v{} | OS: {} | GPU: {} | Java: Temurin | MC: {} ({})",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    gpu_name,
                    mc_version,
                    loader_name
                );
                let redacted = redact_log_for_sharing(&raw_log, &header);

                match upload_to_mclogs(&redacted).await {
                    Ok(url) => {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(url.clone());
                        }
                        let weak_done = weak_bg.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = weak_done.upgrade() {
                                w.set_is_uploading_log(false);
                                w.set_upload_log_label(SharedString::from("Copied URL"));
                                w.set_status_text(SharedString::from(format!(
                                    "Uploaded crash log: {url}"
                                )));
                                w.set_is_error(false);
                            }
                        });
                        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = weak_bg.upgrade() {
                                w.set_upload_log_label(SharedString::from("Upload Log"));
                            }
                        });
                    }
                    Err(err) => {
                        let msg = format!("Log upload failed: {err}");
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = weak_bg.upgrade() {
                                w.set_is_uploading_log(false);
                                w.set_upload_log_label(SharedString::from("Upload Log"));
                                w.set_status_text(SharedString::from(msg));
                                w.set_is_error(true);
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let weak_backup = window.as_weak();
        let state_backup = Arc::clone(&mod_state);
        let rt_backup = Arc::clone(&tokio_rt);
        window.on_backup_now_clicked(move || {
            let Some(w) = weak_backup.upgrade() else {
                return;
            };
            let inst_id = state_backup
                .lock()
                .ok()
                .filter(|g| g.has_active_instance())
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_default();
            if inst_id.is_empty() {
                return;
            }
            w.set_is_backing_up(true);
            w.set_manage_instance_error(SharedString::from(""));
            w.set_manage_import_status(SharedString::from("Creating backup (includes saves)..."));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state_backup);
            let rt_bg = Arc::clone(&rt_backup);
            rt_backup.spawn(async move {
                let id_clone = inst_id.clone();
                let res = tokio::task::spawn_blocking(move || create_backup(&id_clone, true)).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_backing_up(false);
                    match res {
                        Ok(Ok(path)) => {
                            let fname = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("backup.zip");
                            ui.set_manage_instance_error(SharedString::from(""));
                            ui.set_manage_import_status(SharedString::from(format!(
                                "Saved backup {fname}"
                            )));
                            refresh_backup_status_async(&ui, &state_bg, &rt_bg, &inst_id, true);
                        }
                        Ok(Err(err)) => {
                            ui.set_manage_import_status(SharedString::from(""));
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Backup failed: {err}"
                            )));
                        }
                        Err(err) => {
                            ui.set_manage_import_status(SharedString::from(""));
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Backup task failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_restore = window.as_weak();
        let state_restore = Arc::clone(&mod_state);
        let rt_restore = Arc::clone(&tokio_rt);
        window.on_restore_latest_backup_clicked(move || {
            let Some(w) = weak_restore.upgrade() else {
                return;
            };
            let inst_id = state_restore
                .lock()
                .ok()
                .filter(|g| g.has_active_instance())
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_default();
            if inst_id.is_empty() {
                return;
            }
            let backups = match list_backups(&inst_id) {
                Ok(list) => list,
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
            };
            let Some(latest) = backups.into_iter().next() else {
                w.set_manage_import_status(SharedString::from(""));
                w.set_manage_instance_error(SharedString::from("No backups available to restore."));
                return;
            };

            w.set_is_backing_up(true);
            w.set_manage_instance_error(SharedString::from(""));
            w.set_manage_import_status(SharedString::from(format!(
                "Restoring {}...",
                latest.filename
            )));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state_restore);
            let rt_bg = Arc::clone(&rt_restore);
            rt_restore.spawn(async move {
                let id_clone = inst_id.clone();
                let path_clone = latest.path.clone();
                let label = latest.filename.clone();
                let res =
                    tokio::task::spawn_blocking(move || restore_backup(&id_clone, &path_clone))
                        .await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_backing_up(false);
                    match res {
                        Ok(Ok(())) => {
                            if let Ok(layout) = DataLayout::resolve(None) {
                                if let Ok(reloaded) = list_instances(&layout) {
                                    if let Ok(mut guard) = state_bg.lock() {
                                        guard.invalidate_instance_cache(&inst_id);
                                        guard.instances = reloaded.clone();
                                        if let Some(active) =
                                            reloaded.into_iter().find(|i| i.id == inst_id)
                                        {
                                            guard.active_instance = active;
                                        }
                                        guard.updates.clear();
                                    }
                                }
                            }
                            apply_instances_to_window(&ui, &state_bg, &rt_bg);
                            refresh_mods_ui_async(&ui, &state_bg, &rt_bg, true);
                            ui.set_manage_instance_error(SharedString::from(""));
                            ui.set_manage_import_status(SharedString::from(format!(
                                "Restored {label}"
                            )));
                        }
                        Ok(Err(err)) => {
                            ui.set_manage_import_status(SharedString::from(""));
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Restore failed: {err}"
                            )));
                        }
                        Err(err) => {
                            ui.set_manage_import_status(SharedString::from(""));
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Restore task failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_cache = window.as_weak();
        let state_cache = Arc::clone(&mod_state);
        window.on_clear_pack_cache_clicked(move || {
            let Some(w) = weak_cache.upgrade() else {
                return;
            };
            let inst_id = state_cache
                .lock()
                .ok()
                .filter(|g| g.has_active_instance())
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_default();
            if inst_id.is_empty() {
                return;
            }
            match clear_server_resource_pack_cache(&inst_id) {
                Ok(freed_mb) => {
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_manage_import_status(SharedString::from(format!(
                        "Freed {freed_mb:.2} MB from server pack cache."
                    )));
                }
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_inst_sel = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_instance_selected(move |instance_id| {
            let Some(w) = weak_inst_sel.upgrade() else {
                return;
            };
            let mut active_id = None;
            if let Ok(mut guard) = state.lock() {
                if let Some(found) = guard
                    .instances
                    .iter()
                    .find(|i| i.id == instance_id.as_str())
                    .cloned()
                {
                    let mods_dir = DataLayout::resolve(None)
                        .map(|l| found.mods_dir(&l))
                        .unwrap_or_else(|_| PathBuf::from(format!("instances/{}/mods", found.id)));
                    guard.active_instance = found.clone();
                    guard.mods_dir = mods_dir;
                    guard.updates.clear();
                    guard.search_hits.clear();
                    guard.installed_project_ids.clear();
                    w.set_showing_search_results(false);
                    w.set_mod_search_query(SharedString::from(""));
                    w.set_updates_btn_text(SharedString::from("Check Updates"));
                    w.set_has_mod_updates(false);
                    w.set_use_performance_profile(
                        found.profile_preset == LaunchProfileKind::Performance,
                    );
                    apply_selected_instance_to_window(&w, &guard);
                    active_id = Some(found.id);
                }
            }
            if let Some(id) = active_id {
                refresh_backup_status_async(&w, &state, &rt, &id, false);
            }
            persist_window_config_async(&w, &rt);
            if w.get_active_tab() == 1 {
                refresh_mods_ui_async(&w, &state, &rt, false);
            }
        });
    }

    {
        let weak_ver = window.as_weak();
        window.on_new_instance_version_changed(move |mc_ver| {
            let Some(w) = weak_ver.upgrade() else {
                return;
            };
            sync_new_instance_loaders_for_window(&w, mc_ver.as_str(), false);
        });
    }

    {
        let weak_preset = window.as_weak();
        window.on_new_instance_preset_changed(move |is_perf| {
            let Some(w) = weak_preset.upgrade() else {
                return;
            };
            if is_perf {
                let ver = w.get_new_instance_version();
                sync_new_instance_loaders_for_window(&w, ver.as_str(), true);
            }
        });
    }

    {
        let weak_create = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_create_instance_clicked(move |name, mc_version, loader_str, is_perf| {
            let Some(w) = weak_create.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_new_instance_error(SharedString::from(
                    "Unable to resolve data directory.",
                ));
                return;
            };
            let loader = match loader_str.as_str() {
                "Ornithe" => ModLoader::Ornithe,
                "Fabric" => ModLoader::Fabric,
                "Quilt" => ModLoader::Quilt,
                "NeoForge" => ModLoader::NeoForge,
                "Forge" => ModLoader::Forge,
                _ => ModLoader::Vanilla,
            };
            let allowed_loaders = available_loaders_for_version(mc_version.as_str());
            if !allowed_loaders.contains(&loader) {
                w.set_new_instance_error(SharedString::from(format!(
                    "{} is not compatible with Minecraft {}.",
                    loader.as_str(),
                    mc_version.as_str()
                )));
                sync_new_instance_loaders_for_window(&w, mc_version.as_str(), is_perf);
                return;
            }
            let preset = if is_perf && loader != ModLoader::Vanilla {
                LaunchProfileKind::Performance
            } else {
                LaunchProfileKind::Vanilla
            };

            match create_instance(&layout, name.as_str(), mc_version.as_str(), loader, preset) {
                Ok(created) => {
                    let fresh_list = list_instances(&layout).unwrap_or_else(|_| vec![created.clone()]);
                    if let Ok(mut guard) = state.lock() {
                        guard.instances = fresh_list;
                        guard.mods_dir = created.mods_dir(&layout);
                        guard.active_instance = created.clone();
                        guard.updates.clear();
                        guard.search_hits.clear();
                        guard.installed_project_ids.clear();
                    }
                    w.set_show_new_instance_modal(false);
                    w.set_new_instance_error(SharedString::from(""));
                    w.set_showing_search_results(false);
                    w.set_mod_search_query(SharedString::from(""));
                    w.set_updates_btn_text(SharedString::from("Check Updates"));
                    w.set_has_mod_updates(false);
                    w.set_use_performance_profile(preset == LaunchProfileKind::Performance);
                    apply_instances_to_window(&w, &state, &rt);
                    persist_window_config_async(&w, &rt);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_new_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_mrpack = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_import_mrpack_clicked(move || {
            let Some(w) = weak_mrpack.upgrade() else {
                return;
            };
            w.set_new_instance_error(SharedString::from(""));
            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            let rt_bg = Arc::clone(&rt);
            let rt_ui = Arc::clone(&rt);

            thread::spawn(move || {
                let picked = rfd::FileDialog::new()
                    .add_filter("Modrinth Modpack", &["mrpack"])
                    .pick_file();
                let Some(mrpack_path) = picked else {
                    return;
                };

                let weak_start = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak_start.upgrade() {
                        ui.set_is_importing_mrpack(true);
                        ui.set_new_instance_error(SharedString::from("Importing .mrpack..."));
                    }
                });

                let Ok(layout) = DataLayout::resolve(None) else {
                    let weak_err = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_err.upgrade() {
                            ui.set_is_importing_mrpack(false);
                            ui.set_new_instance_error(SharedString::from(
                                "Unable to resolve data directory.",
                            ));
                        }
                    });
                    return;
                };

                let weak_prog = ui_weak.clone();
                let progress_cb: ProgressCallback = Arc::new(move |event| {
                    let (text, _) = format_progress_event(&event);
                    let weak_inner = weak_prog.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_inner.upgrade() {
                            ui.set_new_instance_error(SharedString::from(text));
                        }
                    });
                });

                rt_bg.spawn(async move {
                    let res = import_mrpack(&layout, &mrpack_path, None, Some(&progress_cb)).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        ui.set_is_importing_mrpack(false);
                        match res {
                            Ok(summary) => {
                                let fresh_list = list_instances(&layout)
                                    .unwrap_or_else(|_| vec![summary.instance.clone()]);
                                if let Ok(mut guard) = state_bg.lock() {
                                    guard.instances = fresh_list;
                                    guard.mods_dir = summary.instance.mods_dir(&layout);
                                    guard.active_instance = summary.instance.clone();
                                    guard.updates.clear();
                                    guard.search_hits.clear();
                                    guard.installed_project_ids.clear();
                                }
                                ui.set_show_new_instance_modal(false);
                                ui.set_new_instance_error(SharedString::from(""));
                                ui.set_use_performance_profile(
                                    summary.instance.profile_preset
                                        == LaunchProfileKind::Performance,
                                );
                                ui.set_status_text(SharedString::from(format!(
                                    "Imported '{}' ({} file(s), {} override(s))",
                                    summary.instance.name,
                                    summary.downloaded_files + summary.cached_blobs,
                                    summary.overrides_extracted
                                )));
                                ui.set_is_error(false);
                                apply_instances_to_window(&ui, &state_bg, &rt_ui);
                                persist_window_config_async(&ui, &rt_ui);
                                refresh_mods_ui_async(&ui, &state_bg, &rt_ui, true);
                            }
                            Err(err) => {
                                ui.set_new_instance_error(SharedString::from(format!(
                                    "Import failed: {err}"
                                )));
                            }
                        }
                    });
                });
            });
        });
    }

    {
        let weak_sb = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_manage_sandbox_toggled(move |_enabled| {
            if let Some(w) = weak_sb.upgrade() {
                persist_window_config_async(&w, &rt);
            }
        });
    }

    {
        let weak_vg = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_manage_vram_guard_toggled(move |_enabled| {
            if let Some(w) = weak_vg.upgrade() {
                persist_window_config_async(&w, &rt);
            }
        });
    }

    {
        let weak_gm = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_manage_gamemode_toggled(move |_enabled| {
            if let Some(w) = weak_gm.upgrade() {
                persist_window_config_async(&w, &rt);
            }
        });
    }

    {
        let weak_coh = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_compact_headers_toggled(move |enabled| {
            let Some(w) = weak_coh.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.compact_object_headers = enabled;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.compact_object_headers = enabled;
                    }
                }
            }
            w.set_compact_object_headers(enabled);
        });
    }

    {
        let weak_mh = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_manage_mangohud_toggled(move |_enabled| {
            if let Some(w) = weak_mh.upgrade() {
                persist_window_config_async(&w, &rt);
            }
        });
    }

    {
        let weak_alsoft = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_alsoft_driver_changed(move |drv| {
            let Some(w) = weak_alsoft.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let parsed = AlsoftDriver::from_str_lossy(drv.as_str());
            if let Ok(mut guard) = state.lock() {
                if !guard.has_active_instance() {
                    return;
                }
                guard.active_instance.alsoft_driver = parsed;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.alsoft_driver = parsed;
                    }
                }
            }
            w.set_alsoft_driver(SharedString::from(parsed.as_str()));
        });
    }

    {
        let weak_gpu = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_gpu_preference_changed(move |pref| {
            let Some(w) = weak_gpu.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let normalized = {
                let t = pref.as_str().trim();
                if t.is_empty() || t.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(t.to_string())
                }
            };
            let label = if let Ok(mut guard) = state.lock() {
                if !guard.has_active_instance() {
                    return;
                }
                guard.active_instance.gpu_preference = normalized.clone();
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.gpu_preference = normalized.clone();
                    }
                }
                gpu_preference_label(&guard.detected_gpus, normalized.as_deref())
            } else {
                "Auto (System Default)".to_string()
            };
            w.set_gpu_preference(SharedString::from(
                normalized.as_deref().unwrap_or("Auto"),
            ));
            w.set_gpu_preference_label(SharedString::from(label));
            w.set_gpu_dropdown_open(false);
        });
    }

    {
        let weak_x11 = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_force_x11_toggled(move |enabled| {
            let Some(w) = weak_x11.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.force_x11 = enabled;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.force_x11 = enabled;
                    }
                }
            }
            w.set_force_x11(enabled);
        });
    }

    {
        let weak_skin = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_skin_selected(move |skin_id| {
            let Some(w) = weak_skin.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let next_skin_id = {
                let s = skin_id.as_str().trim();
                if s.is_empty() {
                    None
                } else {
                    Some(s.to_string())
                }
            };
            let updated_inst = if let Ok(mut guard) = state.lock() {
                guard.active_instance.skin_id = next_skin_id.clone();
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_skin_status_is_error(true);
                    w.set_skin_status_text(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.skin_id = next_skin_id.clone();
                    }
                }
                Some(guard.active_instance.clone())
            } else {
                None
            };
            if let Some(inst) = updated_inst {
                w.set_skin_status_is_error(false);
                w.set_skin_status_text(SharedString::from(""));
                refresh_skin_and_cape_ui(&w, &inst);
            }
        });
    }

    {
        let weak_var = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_skin_variant_toggled(move |variant_str| {
            let Some(w) = weak_var.upgrade() else {
                return;
            };
            let variant = SkinVariant::from_label(variant_str.as_str());
            w.set_import_skin_variant(SharedString::from(variant.as_str()));
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let active_inst = state.lock().ok().map(|g| g.active_instance.clone());
            if let Some(inst) = active_inst {
                if let Some(ref sid) = inst.skin_id {
                    if let Err(err) = set_skin_variant(&layout.root, sid, variant) {
                        w.set_skin_status_is_error(true);
                        w.set_skin_status_text(SharedString::from(err.to_string()));
                        return;
                    }
                    w.set_skin_status_is_error(false);
                    w.set_skin_status_text(SharedString::from(""));
                }
                refresh_skin_and_cape_ui(&w, &inst);
            }
        });
    }

    {
        let weak_imp = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_skin_import_clicked(move || {
            let Some(w) = weak_imp.upgrade() else {
                return;
            };
            let Some(picked) = rfd::FileDialog::new()
                .set_title("Import Minecraft Skin PNG (64x64 or 64x32, <= 24 KiB)")
                .add_filter("PNG Image", &["png"])
                .pick_file()
            else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let variant = SkinVariant::from_label(w.get_import_skin_variant().as_str());
            match import_skin_png(&layout.root, &picked, None, variant) {
                Ok(entry) => {
                    let updated_inst = if let Ok(mut guard) = state.lock() {
                        guard.active_instance.skin_id = Some(entry.id.clone());
                        let inst_dir = guard.active_instance.instance_dir(&layout);
                        if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance)
                        {
                            w.set_skin_status_is_error(true);
                            w.set_skin_status_text(SharedString::from(err.to_string()));
                            return;
                        }
                        let active_id = guard.active_instance.id.clone();
                        for item in &mut guard.instances {
                            if item.id == active_id {
                                item.skin_id = Some(entry.id.clone());
                            }
                        }
                        Some(guard.active_instance.clone())
                    } else {
                        None
                    };
                    if let Some(inst) = updated_inst {
                        w.set_skin_status_is_error(false);
                        w.set_skin_status_text(SharedString::from(format!(
                            "Imported '{}' ({})",
                            entry.name,
                            entry.variant.as_str()
                        )));
                        refresh_skin_and_cape_ui(&w, &inst);
                    }
                }
                Err(err) => {
                    w.set_skin_status_is_error(true);
                    w.set_skin_status_text(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_del = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_skin_delete_clicked(move |skin_id| {
            let Some(w) = weak_del.upgrade() else {
                return;
            };
            let sid = skin_id.as_str().trim().to_string();
            if sid.is_empty() {
                return;
            }
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Err(err) = delete_skin(&layout.root, &sid) {
                w.set_skin_status_is_error(true);
                w.set_skin_status_text(SharedString::from(err.to_string()));
                return;
            }
            let updated_inst = if let Ok(mut guard) = state.lock() {
                if guard.active_instance.skin_id.as_deref() == Some(sid.as_str()) {
                    guard.active_instance.skin_id = None;
                    let inst_dir = guard.active_instance.instance_dir(&layout);
                    let _ = save_instance_metadata(&inst_dir, &guard.active_instance);
                }
                for item in &mut guard.instances {
                    if item.skin_id.as_deref() == Some(sid.as_str()) {
                        item.skin_id = None;
                    }
                }
                Some(guard.active_instance.clone())
            } else {
                None
            };
            if let Some(inst) = updated_inst {
                w.set_skin_status_is_error(false);
                w.set_skin_status_text(SharedString::from("Removed skin from library"));
                refresh_skin_and_cape_ui(&w, &inst);
            }
        });
    }

    {
        let weak_cape = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_cape_selected(move |cape_id| {
            let Some(w) = weak_cape.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let next_cape_id = {
                let s = cape_id.as_str().trim();
                if s.is_empty() {
                    None
                } else {
                    Some(s.to_string())
                }
            };
            let updated_inst = if let Ok(mut guard) = state.lock() {
                guard.active_instance.cape_id = next_cape_id.clone();
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_skin_status_is_error(true);
                    w.set_skin_status_text(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.cape_id = next_cape_id.clone();
                    }
                }
                Some(guard.active_instance.clone())
            } else {
                None
            };
            if let Some(inst) = updated_inst {
                w.set_skin_status_is_error(false);
                w.set_skin_status_text(SharedString::from(""));
                refresh_skin_and_cape_ui(&w, &inst);
            }
        });
    }

    {
        let weak_rc = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_refresh_capes_clicked(move || {
            let Some(w) = weak_rc.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let store = load_accounts(&layout);
            let Some(active_account) = store.active_account().cloned() else {
                w.set_skin_status_is_error(true);
                w.set_skin_status_text(SharedString::from(
                    "Sign in with a Microsoft account to fetch owned capes.",
                ));
                return;
            };
            if active_account.kind != AccountKind::Microsoft {
                w.set_skin_status_is_error(false);
                w.set_skin_status_text(SharedString::from(
                    "Cape list requires a Microsoft account (offline accounts skip Mojang sync).",
                ));
                return;
            }
            let Some(token) = active_account.mc_access_token.clone() else {
                w.set_skin_status_is_error(true);
                w.set_skin_status_text(SharedString::from(
                    "Microsoft access token missing; launch or re-sign in to refresh.",
                ));
                return;
            };
            let active_inst = state.lock().ok().map(|g| g.active_instance.clone());
            w.set_is_refreshing_capes(true);
            w.set_skin_status_is_error(false);
            w.set_skin_status_text(SharedString::from("Fetching owned capes from Mojang..."));

            let weak_done = w.as_weak();
            let data_root = layout.root.clone();
            let account_uuid = active_account.uuid.clone();
            thread::spawn(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| LaunchError::Other(e.to_string()))
                    .and_then(|rt| {
                        rt.block_on(fetch_and_cache_mojang_profile(
                            &data_root,
                            &account_uuid,
                            &token,
                        ))
                    });
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = weak_done.upgrade() else {
                        return;
                    };
                    w.set_is_refreshing_capes(false);
                    match res {
                        Ok(cache) => {
                            let count = cache.capes.len();
                            let noun = if count == 1 { "cape" } else { "capes" };
                            w.set_skin_status_is_error(false);
                            w.set_skin_status_text(SharedString::from(format!(
                                "Loaded {count} owned {noun} from Mojang profile"
                            )));
                            if let Some(ref inst) = active_inst {
                                refresh_skin_and_cape_ui(&w, inst);
                            }
                        }
                        Err(err) => {
                            w.set_skin_status_is_error(true);
                            w.set_skin_status_text(SharedString::from(err.to_string()));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_isync = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_instance_sync_toggled(move |enabled| {
            let Some(w) = weak_isync.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.sync_opt_out = !enabled;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.sync_opt_out = !enabled;
                    }
                }
            }
            w.set_instance_sync_enabled(enabled);
        });
    }

    {
        let weak_ipools = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_use_shared_pools_toggled(move |enabled| {
            let Some(w) = weak_ipools.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.use_shared_pools = enabled;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.use_shared_pools = enabled;
                    }
                }
            }
            w.set_instance_use_shared_pools(enabled);
        });
    }

    {
        let weak_wb = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_auto_backup_worlds_toggled(move |enabled| {
            let Some(w) = weak_wb.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.auto_backup_worlds = enabled;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.auto_backup_worlds = enabled;
                    }
                }
            }
            w.set_auto_backup_worlds(enabled);
        });
    }

    {
        let weak_wb_now = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_world_backup_now_clicked(move || {
            let Some(w) = weak_wb_now.upgrade() else {
                return;
            };
            if w.get_is_backing_up_worlds() || w.get_is_launching() {
                return;
            }
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let (inst_dir, max_per_world, max_bytes) = match state.lock() {
                Ok(guard) => (
                    guard.active_instance.instance_dir(&layout),
                    guard.active_instance.max_backups_per_world,
                    guard.active_instance.max_backup_bytes,
                ),
                Err(_) => return,
            };
            w.set_is_backing_up_worlds(true);
            w.set_world_backup_status(SharedString::from("Backing up worlds..."));

            let ui_weak = weak_wb_now.clone();
            thread::spawn(move || {
                let status = match backup_instance_worlds(&inst_dir, max_per_world, max_bytes) {
                    Ok(report) => {
                        let base = format_world_backup_stats_text(
                            report.total_backups,
                            report.total_bytes,
                        );
                        if !report.backed_up_worlds.is_empty() {
                            format!(
                                "Backed up {} world(s) · {base}",
                                report.backed_up_worlds.len()
                            )
                        } else if !report.skipped_locked.is_empty() {
                            format!("Skipped locked world(s) · {base}")
                        } else {
                            format!("All worlds up to date · {base}")
                        }
                    }
                    Err(err) => format!("Backup failed: {err}"),
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_is_backing_up_worlds(false);
                        ui.set_world_backup_status(SharedString::from(status));
                    }
                });
            });
        });
    }

    {
        let weak_qp = window.as_weak();
        let state_qp = Arc::clone(&mod_state);
        window.on_quick_play_launch_clicked(move |is_world, target_id| {
            let Some(w) = weak_qp.upgrade() else {
                return;
            };
            let trimmed = target_id.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let target = if is_world {
                QuickPlayTarget::Singleplayer { folder: trimmed }
            } else {
                QuickPlayTarget::Multiplayer { address: trimmed }
            };
            trigger_launch_flow_with_quick_play(&w, &state_qp, Some(target));
        });
    }

    {
        let weak_scale = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_ui_scale_changed(move |scale| {
            let Some(w) = weak_scale.upgrade() else {
                return;
            };
            let normalized = normalize_ui_scale(scale);
            w.global::<Theme>().set_ui_scale(normalized);
            w.set_ui_scale_value(normalized);
            persist_window_config_async(&w, &rt);
        });
    }

    {
        let weak_sc = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_sync_config_changed(move || {
            if let Some(w) = weak_sc.upgrade() {
                persist_window_config_async(&w, &rt);
            }
        });
    }

    {
        let weak_sp = window.as_weak();
        let rt = Arc::clone(&tokio_rt);
        window.on_shared_pools_config_changed(move || {
            if let Some(w) = weak_sp.upgrade() {
                persist_window_config_async(&w, &rt);
                let pools_cfg = SharedPoolsConfig {
                    share_resource_packs: w.get_share_resource_packs(),
                    share_shader_packs: w.get_share_shader_packs(),
                    share_screenshots: w.get_share_screenshots(),
                };
                if pools_cfg.any_enabled() {
                    rt.spawn(async move {
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Ok(layout) = DataLayout::resolve(None) {
                                if let Err(err) =
                                    sync_all_instances_to_pool(&layout.root, pools_cfg)
                                {
                                    eprintln!(
                                        "[deostone] warning: background shared pool sync failed: {err}"
                                    );
                                }
                            }
                        })
                        .await;
                    });
                }
            }
        });
    }

    {
        let weak_seed = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_sync_seed_from_instance_clicked(move |inst_id| {
            let Some(w) = weak_seed.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_sync_seed_is_error(true);
                w.set_sync_seed_status(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let target = state.lock().ok().and_then(|g| {
                g.instances
                    .iter()
                    .find(|i| i.id == inst_id.as_str())
                    .cloned()
            });
            let Some(inst) = target else {
                w.set_sync_seed_is_error(true);
                w.set_sync_seed_status(SharedString::from("Select an instance to seed from."));
                return;
            };
            let sync_cfg = SettingsSyncConfig {
                sync_controls: w.get_sync_controls(),
                sync_video: w.get_sync_video(),
                sync_audio: w.get_sync_audio(),
                sync_accessibility: w.get_sync_accessibility(),
                sync_servers: w.get_sync_servers(),
            };
            let inst_dir = inst.instance_dir(&layout);
            match seed_sync_from_instance(
                &layout.root,
                &inst_dir,
                &inst.mc_version,
                &sync_cfg,
                true,
            ) {
                Ok(summary) => {
                    if summary.servers_seeded > 0 && !w.get_sync_servers() {
                        w.set_sync_servers(true);
                        persist_window_config_async(&w, &rt);
                    }
                    w.set_sync_seed_is_error(false);
                    w.set_sync_seed_status(SharedString::from(format!(
                        "Seeded {} options, {} keybinds, {} servers from {}.",
                        summary.options_seeded,
                        summary.keys_seeded,
                        summary.servers_seeded,
                        inst.name
                    )));
                }
                Err(err) => {
                    w.set_sync_seed_is_error(true);
                    w.set_sync_seed_status(SharedString::from(format!("Seed failed: {err}")));
                }
            }
        });
    }

    {
        let weak_rt = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_retune_hardware_clicked(move || {
            let Some(w) = weak_rt.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let hw = probe_system();
            let result = if let Ok(mut guard) = state.lock() {
                let inst_dir = guard.active_instance.instance_dir(&layout);
                let res = tune_instance_mod_configs(&inst_dir, &hw);
                if res.is_ok() {
                    guard.active_instance.hardware_tuned = true;
                    let _ = save_instance_metadata(&inst_dir, &guard.active_instance);
                    let active_id = guard.active_instance.id.clone();
                    for item in &mut guard.instances {
                        if item.id == active_id {
                            item.hardware_tuned = true;
                        }
                    }
                }
                Some(res)
            } else {
                None
            };
            match result {
                Some(Ok(report)) => {
                    let mut parts = Vec::new();
                    if let Some(w_cnt) = report.c2me_workers {
                        parts.push(format!("C2ME ({w_cnt} workers)"));
                    }
                    if let (Some(t), Some(ra)) = (report.sodium_threads, report.sodium_render_ahead)
                    {
                        parts.push(format!("Sodium ({t} threads, ahead={ra})"));
                    }
                    let msg = if let Some(warn) = report.c2me_warning {
                        if parts.is_empty() {
                            warn
                        } else {
                            format!("Tuned {}; {warn}", parts.join(", "))
                        }
                    } else if parts.is_empty() {
                        "No C2ME or Sodium mod detected in this instance".to_string()
                    } else {
                        format!("Tuned {}", parts.join(" & "))
                    };
                    w.set_retune_status(SharedString::from(msg));
                }
                Some(Err(err)) => {
                    w.set_retune_status(SharedString::from(format!("Re-tune failed: {err}")));
                }
                None => {}
            }
        });
    }

    {
        let weak_api = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_graphics_api_changed(move |api_str| {
            let Some(w) = weak_api.upgrade() else {
                return;
            };
            let api = GraphicsApiOverride::from_label(api_str.as_str());
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.graphics_api_override = api;
                guard.active_instance.force_opengl = api == GraphicsApiOverride::OpenGL;
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                if parse_mc_26_minor(&guard.active_instance.mc_version).is_some_and(|m| m >= 2) {
                    let mut managed = BTreeMap::new();
                    managed.insert(
                        "graphicsApiPreference".to_string(),
                        api.to_options_preference().to_string(),
                    );
                    let _ = merge_options_file(&inst_dir.join("options.txt"), &managed);
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.graphics_api_override = api;
                        item.force_opengl = api == GraphicsApiOverride::OpenGL;
                    }
                }
                refresh_low_vram_warning(&w, &guard);
            }
            w.set_manage_graphics_api(SharedString::from(api.as_str()));
            w.set_manage_instance_error(SharedString::from(""));
        });
    }

    {
        let weak_qp = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_manage_quick_play_saved(move |server_str| {
            let Some(w) = weak_qp.upgrade() else {
                return;
            };
            let trimmed = server_str.trim();
            let next_val = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.active_instance.quick_play_server = next_val.clone();
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.quick_play_server = next_val.clone();
                    }
                }
            }
            w.set_manage_quick_play_server(SharedString::from(
                next_val.as_deref().unwrap_or(""),
            ));
            w.set_manage_instance_error(SharedString::from(""));
            w.set_manage_import_status(SharedString::from(if next_val.is_some() {
                "Quick-Play server saved."
            } else {
                "Quick-Play server cleared."
            }));
        });
    }

    {
        let weak_open = window.as_weak();
        window.on_import_world_modal_opened(move || {
            let Some(w) = weak_open.upgrade() else {
                return;
            };
            let target_id = w.get_selected_instance_id().to_string();
            w.set_is_scanning_worlds(true);
            w.set_is_copying_world(false);
            w.set_import_world_status(SharedString::from(""));
            w.set_import_world_error(SharedString::from(""));
            w.set_importable_worlds(ModelRc::new(VecModel::from(
                Vec::<GuiImportableWorld>::new(),
            )));

            let weak_done = weak_open.clone();
            thread::spawn(move || {
                let res = scan_importable_worlds(&target_id);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak_done.upgrade() else {
                        return;
                    };
                    ui.set_is_scanning_worlds(false);
                    match res {
                        Ok(worlds) => {
                            let rows: Vec<GuiImportableWorld> = worlds
                                .into_iter()
                                .map(|world| {
                                    let (relation_kind, relation_badge) =
                                        match world.assessment.relation {
                                            WorldVersionRelation::Same => (0, "Same"),
                                            WorldVersionRelation::Upgrade => (1, "Upgrade"),
                                            WorldVersionRelation::Downgrade => (2, "Downgrade"),
                                            WorldVersionRelation::Unknown => (3, "Check"),
                                        };
                                    GuiImportableWorld {
                                        world_dir: SharedString::from(world.world_dir),
                                        source_instance_id: SharedString::from(
                                            world.source_instance_id,
                                        ),
                                        source_instance_name: SharedString::from(
                                            world.source_instance_name,
                                        ),
                                        source_mc_version: SharedString::from(
                                            world.source_mc_version,
                                        ),
                                        size_text: SharedString::from(format_world_size(
                                            world.size_bytes,
                                        )),
                                        modified_text: SharedString::from(
                                            format_world_modified_age(world.last_modified_secs),
                                        ),
                                        relation_kind,
                                        relation_badge: SharedString::from(relation_badge),
                                        safety_notice: SharedString::from(world.assessment.notice),
                                        requires_confirm: world.assessment.requires_confirmation,
                                        confirmed: false,
                                    }
                                })
                                .collect();
                            ui.set_importable_worlds(ModelRc::new(VecModel::from(rows)));
                        }
                        Err(err) => {
                            ui.set_import_world_error(SharedString::from(format!(
                                "Failed to scan worlds: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_toggle = window.as_weak();
        window.on_import_world_toggle_confirm(move |idx| {
            let Some(w) = weak_toggle.upgrade() else {
                return;
            };
            use slint::Model;
            if idx < 0 {
                return;
            }
            let model = w.get_importable_worlds();
            let row_idx = idx as usize;
            let Some(mut row) = model.row_data(row_idx) else {
                return;
            };
            row.confirmed = !row.confirmed;
            model.set_row_data(row_idx, row);
        });
    }

    {
        let weak_copy = window.as_weak();
        window.on_import_world_copy_clicked(move |idx| {
            let Some(w) = weak_copy.upgrade() else {
                return;
            };
            use slint::Model;
            if idx < 0 || w.get_is_copying_world() {
                return;
            }
            let model = w.get_importable_worlds();
            let Some(row) = model.row_data(idx as usize) else {
                return;
            };
            if row.requires_confirm && !row.confirmed {
                w.set_import_world_error(SharedString::from(
                    "Enable the downgrade confirmation toggle before copying this world.",
                ));
                return;
            }

            let target_id = w.get_selected_instance_id().to_string();
            let source_id = row.source_instance_id.to_string();
            let source_name = row.source_instance_name.to_string();
            let world_dir = row.world_dir.to_string();
            let allow_downgrade = row.confirmed;

            w.set_is_copying_world(true);
            w.set_import_world_error(SharedString::from(""));
            w.set_import_world_status(SharedString::from(format!(
                "Copying '{}' from {}...",
                world_dir, source_name
            )));

            let weak_done = weak_copy.clone();
            thread::spawn(move || {
                let res = import_world_with_confirmation(
                    &source_id,
                    &world_dir,
                    &target_id,
                    allow_downgrade,
                );
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak_done.upgrade() else {
                        return;
                    };
                    ui.set_is_copying_world(false);
                    match res {
                        Ok(result) => {
                            let renamed_note = if result.imported_world_dir != result.source_world_dir
                            {
                                format!(" as '{}'", result.imported_world_dir)
                            } else {
                                String::new()
                            };
                            ui.set_import_world_error(SharedString::from(""));
                            ui.set_import_world_status(SharedString::from(format!(
                                "Copied '{}'{} ({} files, {}). Original intact in {}.",
                                result.source_world_dir,
                                renamed_note,
                                result.files_copied,
                                format_world_size(result.bytes_copied),
                                result.source_instance_name
                            )));
                        }
                        Err(err) => {
                            ui.set_import_world_status(SharedString::from(""));
                            ui.set_import_world_error(SharedString::from(format!(
                                "Failed to copy world: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_open = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_upgrade_modal_opened(move || {
            let Some(w) = weak_open.upgrade() else {
                return;
            };
            use slint::Model;
            let default_target = w
                .get_new_instance_quick_versions()
                .row_data(0)
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "26.4".to_string());
            w.set_upgrade_target_version(SharedString::from(default_target.clone()));
            w.set_upgrade_plan_ready(false);
            w.set_upgrade_error_text(SharedString::from(""));
            w.set_upgrade_status_text(SharedString::from(""));
            w.set_upgrade_mods_list(ModelRc::new(VecModel::from(Vec::<GuiMigrationMod>::new())));
            if let Ok(mut guard) = state.lock() {
                guard.pending_migration_plan = None;
            }
            run_upgrade_dry_run_async(&w, &state, &rt, default_target);
        });
    }

    {
        let weak_chk = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_upgrade_check_clicked(move |target_ver| {
            let Some(w) = weak_chk.upgrade() else {
                return;
            };
            let target = target_ver.trim().to_string();
            if target.is_empty() {
                w.set_upgrade_error_text(SharedString::from(
                    "Please enter a target Minecraft version.",
                ));
                return;
            }
            run_upgrade_dry_run_async(&w, &state, &rt, target);
        });
    }

    {
        let weak_exec = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_upgrade_execute_clicked(move |clone_mode| {
            let Some(w) = weak_exec.upgrade() else {
                return;
            };
            let plan = match state.lock() {
                Ok(g) => g.pending_migration_plan.clone(),
                Err(_) => None,
            };
            let Some(plan) = plan else {
                w.set_upgrade_error_text(SharedString::from(
                    "Run compatibility check first before upgrading.",
                ));
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_upgrade_error_text(SharedString::from("Failed to resolve data directory."));
                return;
            };

            let mode = if clone_mode {
                MigrationMode::CloneToNew
            } else {
                MigrationMode::UpgradeInPlace
            };
            w.set_is_executing_upgrade(true);
            w.set_upgrade_error_text(SharedString::from(""));
            w.set_upgrade_status_text(SharedString::from(if clone_mode {
                format!(
                    "Cloning & upgrading mods for MC {}...",
                    plan.target_mc_version
                )
            } else {
                format!(
                    "Creating backup & upgrading in place to MC {}...",
                    plan.target_mc_version
                )
            }));

            let weak_cb = weak_exec.clone();
            let state_cb = Arc::clone(&state);
            let rt_cb = Arc::clone(&rt);
            rt.spawn(async move {
                let res = execute_instance_migration(&layout, &plan, mode).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = weak_cb.upgrade() else {
                        return;
                    };
                    w.set_is_executing_upgrade(false);
                    match res {
                        Ok(result) => {
                            let target = result.target_instance.clone();
                            let summary = result.summary_text();
                            let fresh_list =
                                list_instances(&layout).unwrap_or_else(|_| vec![target.clone()]);
                            if let Ok(mut guard) = state_cb.lock() {
                                guard.invalidate_instance_cache(&target.id);
                                guard.instances = fresh_list;
                                guard.mods_dir = target.mods_dir(&layout);
                                guard.active_instance = target.clone();
                                guard.updates.clear();
                                guard.search_hits.clear();
                                guard.installed_project_ids.clear();
                                guard.pending_migration_plan = None;
                            }
                            w.set_show_upgrade_modal(false);
                            w.set_upgrade_plan_ready(false);
                            w.set_upgrade_status_text(SharedString::from(""));
                            w.set_upgrade_error_text(SharedString::from(""));
                            w.set_use_performance_profile(
                                target.profile_preset == LaunchProfileKind::Performance,
                            );
                            w.set_status_text(SharedString::from(summary));
                            w.set_is_error(false);
                            apply_instances_to_window(&w, &state_cb, &rt_cb);
                            persist_window_config_async(&w, &rt_cb);
                            refresh_mods_ui_async(&w, &state_cb, &rt_cb, true);
                        }
                        Err(err) => {
                            w.set_upgrade_status_text(SharedString::from(""));
                            w.set_upgrade_error_text(SharedString::from(err.to_string()));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_clone = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_clone_instance_clicked(move |new_name| {
            let Some(w) = weak_clone.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let source_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match clone_instance(&layout, &source_id, new_name.as_str()) {
                Ok(cloned) => {
                    let fresh_list =
                        list_instances(&layout).unwrap_or_else(|_| vec![cloned.clone()]);
                    if let Ok(mut guard) = state.lock() {
                        guard.instances = fresh_list;
                        guard.mods_dir = cloned.mods_dir(&layout);
                        guard.active_instance = cloned.clone();
                        guard.updates.clear();
                        guard.search_hits.clear();
                        guard.installed_project_ids.clear();
                    }
                    w.set_show_manage_instance_modal(false);
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_use_performance_profile(
                        cloned.profile_preset == LaunchProfileKind::Performance,
                    );
                    w.set_status_text(SharedString::from(format!(
                        "Cloned instance '{}'",
                        cloned.name
                    )));
                    w.set_is_error(false);
                    apply_instances_to_window(&w, &state, &rt);
                    persist_window_config_async(&w, &rt);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_imp = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_import_minecraft_clicked(move || {
            let Some(w) = weak_imp.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let instance_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match import_from_default_minecraft(&layout, &instance_id, true, true, true) {
                Ok(summary) => {
                    let msg = summary.format_summary();
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_manage_import_status(SharedString::from(msg.clone()));
                    w.set_status_text(SharedString::from(msg));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_of = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_add_local_optifine_clicked(move || {
            let Some(w) = weak_of.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let active = {
                let Ok(guard) = state.lock() else {
                    return;
                };
                guard.active_instance.clone()
            };
            if !is_legacy_optifine_eligible(&active.mc_version, active.loader) {
                w.set_manage_instance_error(SharedString::from(
                    "Local OptiFine JAR slot is only available on <= 1.12.2 Forge or Vanilla.",
                ));
                return;
            }
            let Some(picked) = rfd::FileDialog::new()
                .set_title("Select Local OptiFine JAR")
                .add_filter("OptiFine JAR", &["jar"])
                .pick_file()
            else {
                return;
            };
            let inst_dir = active.instance_dir(&layout);
            match install_local_optifine_jar(&inst_dir, &picked) {
                Ok(dest) => {
                    let fname = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("OptiFine.jar");
                    w.set_show_manage_instance_modal(false);
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_status_text(SharedString::from(format!(
                        "Installed local OptiFine JAR: {fname}"
                    )));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_imp = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_import_minecraft_clicked(move || {
            let Some(w) = weak_imp.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let instance_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match import_from_default_minecraft(&layout, &instance_id, true, true, true) {
                Ok(summary) => {
                    let msg = summary.format_summary();
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_manage_import_status(SharedString::from(msg.clone()));
                    w.set_status_text(SharedString::from(msg));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_export = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_export_mrpack_clicked(move || {
            let Some(w) = weak_export.upgrade() else {
                return;
            };
            let active_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            w.set_manage_instance_error(SharedString::from(""));
            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            let rt_bg = Arc::clone(&rt);

            thread::spawn(move || {
                let selected = rfd::FileDialog::new()
                    .add_filter("Modrinth Modpack", &["mrpack"])
                    .set_file_name(format!("{active_id}.mrpack"))
                    .save_file();
                let Some(save_path) = selected else {
                    return;
                };
                let Ok(layout) = DataLayout::resolve(None) else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            ui.set_manage_instance_error(SharedString::from(
                                "Failed to resolve data directory.",
                            ));
                        }
                    });
                    return;
                };

                let ui_start = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_start.upgrade() {
                        ui.set_is_exporting_mrpack(true);
                    }
                });

                rt_bg.spawn(async move {
                    let res = export_mrpack(&layout, &active_id, &save_path).await;
                    let _ = state_bg;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        ui.set_is_exporting_mrpack(false);
                        match res {
                            Ok(summary) => {
                                ui.set_show_manage_instance_modal(false);
                                ui.set_manage_instance_error(SharedString::from(""));
                                ui.set_status_text(SharedString::from(format!(
                                    "Exported .mrpack ({} mod(s), {} override(s))",
                                    summary.modrinth_files, summary.override_files
                                )));
                                ui.set_is_error(false);
                            }
                            Err(err) => {
                                ui.set_manage_instance_error(SharedString::from(format!(
                                    "Export failed: {err}"
                                )));
                            }
                        }
                    });
                });
            });
        });
    }

    {
        let weak_srv = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_export_server_clicked(move || {
            let Some(w) = weak_srv.upgrade() else {
                return;
            };
            let active_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            w.set_manage_instance_error(SharedString::from(""));
            w.set_manage_server_export_status(SharedString::from(""));
            let ui_weak = w.as_weak();

            thread::spawn(move || {
                let selected = rfd::FileDialog::new()
                    .set_title("Select SMP Server Export Folder")
                    .pick_folder();
                let Some(output_dir) = selected else {
                    return;
                };

                let ui_start = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_start.upgrade() {
                        ui.set_is_exporting_server(true);
                    }
                });

                let res = export_smp_server_for_instance(&active_id, &output_dir);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_exporting_server(false);
                    match res {
                        Ok(summary) => {
                            let mut msg = format!(
                                "{} server mods exported, {} client-only mods stripped",
                                summary.exported_mods.len(),
                                summary.stripped_client_mods.len()
                            );
                            if !summary.unknown_mods.is_empty() {
                                msg.push_str(&format!(
                                    " ({} unknown-side — see README-SERVER.txt)",
                                    summary.unknown_mods.len()
                                ));
                            }
                            ui.set_manage_server_export_status(SharedString::from(msg.clone()));
                            ui.set_remote_pack_status(SharedString::from(msg.clone()));
                            ui.set_manage_instance_error(SharedString::from(""));
                            ui.set_status_text(SharedString::from(msg));
                            ui.set_is_error(false);
                        }
                        Err(err) => {
                            let msg = format!("SMP server export failed: {err}");
                            ui.set_manage_instance_error(SharedString::from(msg.clone()));
                            ui.set_remote_pack_status(SharedString::from(msg));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_wi = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_worlds_inspector_opened(move || {
            let Some(w) = weak_wi.upgrade() else {
                return;
            };
            let inst_dir = match state.lock() {
                Ok(g) => g.active_instance_dir(),
                Err(_) => return,
            };
            w.set_is_loading_worlds_inspector(true);
            w.set_worlds_inspector_status(SharedString::from(""));
            w.set_worlds_inspector_error(SharedString::from(""));
            let ui_weak = w.as_weak();

            thread::spawn(move || {
                let worlds = scan_instance_worlds(&inst_dir);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    let rows: Vec<GuiInspectedWorld> = worlds
                        .into_iter()
                        .map(|world| {
                            let version_badge = match (world.version_name, world.data_version) {
                                (Some(ver), _) => ver,
                                (None, Some(dv)) => format!("DV {dv}"),
                                (None, None) => String::new(),
                            };
                            let (has_seed, seed_text) = match world.seed {
                                Some(s) => (true, s.to_string()),
                                None => (false, String::new()),
                            };
                            GuiInspectedWorld {
                                folder_name: SharedString::from(world.folder_name),
                                level_name: SharedString::from(world.level_name),
                                version_badge: SharedString::from(version_badge),
                                game_mode: SharedString::from(world.game_mode),
                                size_text: SharedString::from(format_world_size(world.size_bytes)),
                                seed_text: SharedString::from(seed_text),
                                has_seed,
                            }
                        })
                        .collect();
                    ui.set_inspected_worlds(ModelRc::new(VecModel::from(rows)));
                    ui.set_is_loading_worlds_inspector(false);
                });
            });
        });
    }

    {
        let weak_seed = window.as_weak();
        window.on_world_copy_seed_clicked(move |seed| {
            let Some(w) = weak_seed.upgrade() else {
                return;
            };
            let seed_str = seed.to_string();
            if seed_str.trim().is_empty() {
                return;
            }
            match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(seed_str.clone())) {
                Ok(()) => {
                    w.set_worlds_inspector_error(SharedString::from(""));
                    w.set_worlds_inspector_status(SharedString::from(format!(
                        "Copied seed {seed_str} to clipboard."
                    )));
                }
                Err(err) => {
                    w.set_worlds_inspector_error(SharedString::from(format!(
                        "Failed to copy seed: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_wb = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_world_backup_single_clicked(move |folder_name| {
            let Some(w) = weak_wb.upgrade() else {
                return;
            };
            if w.get_is_backing_up_single_world() {
                return;
            }
            let (inst_dir, max_per_world, max_bytes) = match state.lock() {
                Ok(g) => (
                    g.active_instance_dir(),
                    g.active_instance.max_backups_per_world,
                    g.active_instance.max_backup_bytes,
                ),
                Err(_) => return,
            };
            let folder = folder_name.to_string();
            w.set_is_backing_up_single_world(true);
            w.set_worlds_inspector_error(SharedString::from(""));
            w.set_worlds_inspector_status(SharedString::from(format!(
                "Backing up '{folder}' (.tar.zst)..."
            )));
            let ui_weak = w.as_weak();

            thread::spawn(move || {
                let res = backup_single_world(&inst_dir, &folder, max_per_world, max_bytes);
                let stats = world_backup_stats(&inst_dir);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_backing_up_single_world(false);
                    if stats.backup_count > 0 {
                        ui.set_world_backup_status(SharedString::from(format!(
                            "{} backup(s) ({})",
                            stats.backup_count,
                            format_backup_bytes(stats.total_bytes)
                        )));
                    }
                    match res {
                        Ok(path) => {
                            let fname = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("backup.tar.zst");
                            let msg = format!("Backed up '{folder}' -> {fname}");
                            ui.set_worlds_inspector_status(SharedString::from(msg.clone()));
                            ui.set_worlds_inspector_error(SharedString::from(""));
                            ui.set_status_text(SharedString::from(msg));
                            ui.set_is_error(false);
                        }
                        Err(err) => {
                            ui.set_worlds_inspector_error(SharedString::from(format!(
                                "World backup failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_upd = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_update_mrpack_clicked(move |keep_edited_configs| {
            let Some(w) = weak_upd.upgrade() else {
                return;
            };
            let active_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            w.set_manage_instance_error(SharedString::from(""));
            w.set_manage_mrpack_update_status(SharedString::from(""));
            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            let rt_bg = Arc::clone(&rt);
            let rt_ui = Arc::clone(&rt);

            thread::spawn(move || {
                let selected = rfd::FileDialog::new()
                    .add_filter("Modrinth Modpack", &["mrpack"])
                    .set_title("Select Updated .mrpack")
                    .pick_file();
                let Some(mrpack_path) = selected else {
                    return;
                };

                let ui_start = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_start.upgrade() {
                        ui.set_is_updating_mrpack(true);
                    }
                });

                rt_bg.spawn(async move {
                    let res = update_instance_from_mrpack(
                        &active_id,
                        &mrpack_path,
                        !keep_edited_configs,
                    )
                    .await;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        ui.set_is_updating_mrpack(false);
                        match res {
                            Ok(summary) => {
                                let msg = format!(
                                    "Updated pack: +{}/-{} mods, kept {} custom configs (backup saved)",
                                    summary.added_mods,
                                    summary.removed_mods,
                                    summary.preserved_user_configs.len()
                                );
                                ui.set_manage_mrpack_update_status(SharedString::from(msg.clone()));
                                ui.set_manage_instance_error(SharedString::from(""));
                                ui.set_status_text(SharedString::from(msg));
                                ui.set_is_error(false);
                                if let Ok(mut guard) = state_bg.lock() {
                                    guard.invalidate_instance_cache(&active_id);
                                }
                                refresh_backup_status_async(&ui, &state_bg, &rt_ui, &active_id, true);
                                refresh_mods_ui_async(&ui, &state_bg, &rt_ui, true);
                            }
                            Err(err) => {
                                ui.set_manage_instance_error(SharedString::from(format!(
                                    "Pack update failed: {err}"
                                )));
                            }
                        }
                    });
                });
            });
        });
    }

    {
        let weak_del = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_delete_instance_clicked(move || {
            let Some(w) = weak_del.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let active_id = match state.lock() {
                Ok(g) if g.has_active_instance() => g.active_instance.id.clone(),
                _ => return,
            };
            match delete_instance(&layout, &active_id) {
                Ok(Some(fallback)) => {
                    let fresh_list =
                        list_instances(&layout).unwrap_or_else(|_| vec![fallback.clone()]);
                    if let Ok(mut guard) = state.lock() {
                        guard.invalidate_instance_cache(&active_id);
                        guard.instances = fresh_list;
                        guard.mods_dir = fallback.mods_dir(&layout);
                        guard.active_instance = fallback.clone();
                        guard.updates.clear();
                        guard.search_hits.clear();
                        guard.installed_project_ids.clear();
                    }
                    w.set_show_manage_instance_modal(false);
                    w.set_manage_confirm_delete(false);
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_use_performance_profile(
                        fallback.profile_preset == LaunchProfileKind::Performance,
                    );
                    w.set_status_text(SharedString::from(format!(
                        "Deleted instance; switched to '{}'",
                        fallback.name
                    )));
                    w.set_is_error(false);
                    apply_instances_to_window(&w, &state, &rt);
                    persist_window_config_async(&w, &rt);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Ok(None) => {
                    if let Ok(mut guard) = state.lock() {
                        guard.invalidate_instance_cache(&active_id);
                        guard.instances.clear();
                        guard.mods_dir = PathBuf::new();
                        guard.active_instance = empty_placeholder_instance();
                        guard.installed.clear();
                        guard.updates.clear();
                        guard.search_hits.clear();
                        guard.installed_project_ids.clear();
                    }
                    w.set_show_manage_instance_modal(false);
                    w.set_manage_confirm_delete(false);
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_status_text(SharedString::from(""));
                    w.set_is_error(false);
                    apply_instances_to_window(&w, &state, &rt);
                    persist_window_config_async(&w, &rt);
                }
                Err(err) => {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_imp = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_import_minecraft_clicked(move || {
            let Some(w) = weak_imp.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let instance_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match import_from_default_minecraft(&layout, &instance_id, true, true, true) {
                Ok(summary) => {
                    let msg = summary.format_summary();
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_manage_import_status(SharedString::from(msg.clone()));
                    w.set_status_text(SharedString::from(msg));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_of = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_add_local_optifine_clicked(move || {
            let Some(w) = weak_of.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let active = {
                let Ok(guard) = state.lock() else {
                    return;
                };
                guard.active_instance.clone()
            };
            if !is_legacy_optifine_eligible(&active.mc_version, active.loader) {
                w.set_manage_instance_error(SharedString::from(
                    "Local OptiFine JAR slot is only available on <= 1.12.2 Forge or Vanilla.",
                ));
                return;
            }
            let Some(picked) = rfd::FileDialog::new()
                .set_title("Select Local OptiFine JAR")
                .add_filter("OptiFine JAR", &["jar"])
                .pick_file()
            else {
                return;
            };
            let inst_dir = active.instance_dir(&layout);
            match install_local_optifine_jar(&inst_dir, &picked) {
                Ok(dest) => {
                    let fname = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("OptiFine.jar");
                    w.set_show_manage_instance_modal(false);
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_status_text(SharedString::from(format!(
                        "Installed local OptiFine JAR: {fname}"
                    )));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_imp = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_import_minecraft_clicked(move || {
            let Some(w) = weak_imp.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_manage_instance_error(SharedString::from("Failed to resolve data directory."));
                return;
            };
            let instance_id = match state.lock() {
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match import_from_default_minecraft(&layout, &instance_id, true, true, true) {
                Ok(summary) => {
                    let msg = summary.format_summary();
                    w.set_manage_instance_error(SharedString::from(""));
                    w.set_manage_import_status(SharedString::from(msg.clone()));
                    w.set_status_text(SharedString::from(msg));
                    w.set_is_error(false);
                    refresh_mods_ui_async(&w, &state, &rt, true);
                }
                Err(err) => {
                    w.set_manage_import_status(SharedString::from(""));
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                }
            }
        });
    }

    {
        let weak_vk = window.as_weak();
        let state_vk = Arc::clone(&mod_state);
        window.on_switch_opengl_relaunch_clicked(move || {
            let Some(w) = weak_vk.upgrade() else {
                return;
            };
            if let Ok(layout) = DataLayout::resolve(None) {
                if let Ok(mut guard) = state_vk.lock() {
                    guard.active_instance.force_opengl = true;
                    guard.active_instance.graphics_api_override = GraphicsApiOverride::OpenGL;
                    let inst_dir = guard.active_instance.instance_dir(&layout);
                    let _ = save_instance_metadata(&inst_dir, &guard.active_instance);
                    let mut managed = BTreeMap::new();
                    managed.insert("preferredGraphicsBackend".to_string(), "opengl".to_string());
                    managed.insert(
                        "graphicsApiPreference".to_string(),
                        GraphicsApiOverride::OpenGL
                            .to_options_preference()
                            .to_string(),
                    );
                    let _ = merge_options_file(&inst_dir.join("options.txt"), &managed);
                    let active_id = guard.active_instance.id.clone();
                    for item in &mut guard.instances {
                        if item.id == active_id {
                            item.force_opengl = true;
                            item.graphics_api_override = GraphicsApiOverride::OpenGL;
                        }
                    }
                    refresh_low_vram_warning(&w, &guard);
                }
            }
            w.set_manage_graphics_api(SharedString::from(GraphicsApiOverride::OpenGL.as_str()));
            w.set_has_vulkan_crash(false);
            w.set_has_crash_banner(false);
            trigger_launch_flow(&w, &state_vk);
        });
    }

    {
        let weak_fix = window.as_weak();
        let state_fix = Arc::clone(&mod_state);
        let diag_fix = Arc::clone(&active_crash_diagnosis);
        window.on_apply_crash_fix_clicked(move || {
            let Some(w) = weak_fix.upgrade() else {
                return;
            };
            let primary_fix = diag_fix
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|d| d.primary_fix.clone()));
            let Some(fix) = primary_fix else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            let inst_dir = match state_fix.lock() {
                Ok(guard) => guard.active_instance.instance_dir(&layout),
                Err(_) => return,
            };
            match apply_crash_fix(&inst_dir, &fix) {
                Ok(msg) => {
                    if let Ok(mut guard) = state_fix.lock() {
                        match &fix {
                            CrashFix::SwitchGraphicsBackend { backend }
                                if backend.eq_ignore_ascii_case("opengl") =>
                            {
                                guard.active_instance.force_opengl = true;
                                guard.active_instance.graphics_api_override =
                                    GraphicsApiOverride::OpenGL;
                                let active_id = guard.active_instance.id.clone();
                                for item in &mut guard.instances {
                                    if item.id == active_id {
                                        item.force_opengl = true;
                                        item.graphics_api_override = GraphicsApiOverride::OpenGL;
                                    }
                                }
                                w.set_manage_graphics_api(SharedString::from(
                                    GraphicsApiOverride::OpenGL.as_str(),
                                ));
                                w.set_has_vulkan_crash(false);
                                refresh_low_vram_warning(&w, &guard);
                            }
                            CrashFix::RaiseHeap { target_mb }
                            | CrashFix::LowerHeap { target_mb } => {
                                guard.active_instance.heap_override_mb = Some(*target_mb);
                                let active_id = guard.active_instance.id.clone();
                                for item in &mut guard.instances {
                                    if item.id == active_id {
                                        item.heap_override_mb = Some(*target_mb);
                                    }
                                }
                                w.set_jvm_summary(SharedString::from(format!(
                                    "heap: {}M override",
                                    target_mb
                                )));
                            }
                            _ => {}
                        }
                    }
                    w.set_crash_fix_applied(true);
                    w.set_crash_fix_status(SharedString::from(format!(
                        "{msg} Click Relaunch to start Minecraft."
                    )));
                    w.set_status_text(SharedString::from(msg));
                    w.set_is_error(false);
                }
                Err(err) => {
                    w.set_status_text(SharedString::from(format!("Fix failed: {err}")));
                    w.set_is_error(true);
                }
            }
        });
    }

    {
        let weak_relaunch = window.as_weak();
        let state_relaunch = Arc::clone(&mod_state);
        window.on_crash_relaunch_clicked(move || {
            let Some(w) = weak_relaunch.upgrade() else {
                return;
            };
            w.set_has_vulkan_crash(false);
            w.set_has_crash_banner(false);
            w.set_crash_fix_applied(false);
            trigger_launch_flow(&w, &state_relaunch);
        });
    }

    let weak_launch = window.as_weak();
    let state_launch = Arc::clone(&mod_state);
    window.on_launch_clicked(move || {
        if let Some(w) = weak_launch.upgrade() {
            trigger_launch_flow(&w, &state_launch);
        }
    });

    {
        let weak_tab = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_tab_changed(move |tab| {
            if tab == 1 {
                if let Some(w) = weak_tab.upgrade() {
                    refresh_mods_ui_async(&w, &state, &rt, false);
                }
            } else if tab == 2 {
                if let Some(w) = weak_tab.upgrade() {
                    if let Ok(guard) = state.lock() {
                        refresh_low_vram_warning(&w, &guard);
                    }
                }
            }
        });
    }

    {
        let weak_clear = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_clear_search_clicked(move || {
            if let Some(w) = weak_clear.upgrade() {
                if let Ok(mut guard) = state.lock() {
                    guard.search_hits.clear();
                }
                w.set_showing_search_results(false);
                refresh_mods_ui_async(&w, &state, &rt, false);
            }
        });
    }

    {
        let weak_kind = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_content_kind_changed(move |kind_idx| {
            let Some(w) = weak_kind.upgrade() else {
                return;
            };
            if kind_idx == 3 {
                w.set_showing_search_results(false);
                w.set_mod_search_query(SharedString::from(""));
                w.set_search_mods(ModelRc::new(VecModel::<GuiSearchMod>::default()));
                refresh_mods_ui_async(&w, &state, &rt, false);
                return;
            }
            let kind = match kind_idx {
                1 => ContentKind::ResourcePack,
                2 => ContentKind::ShaderPack,
                _ => ContentKind::Mod,
            };
            if let Ok(mut guard) = state.lock() {
                guard.content_kind = kind;
                guard.search_hits.clear();
                guard.updates.clear();
                guard.installed_project_ids.clear();
            }
            w.set_showing_search_results(false);
            w.set_mod_search_query(SharedString::from(""));
            w.set_search_mods(ModelRc::new(VecModel::<GuiSearchMod>::default()));
            refresh_mods_ui_async(&w, &state, &rt, false);
        });
    }

    {
        let weak_shot_copy = window.as_weak();
        window.on_screenshot_copy_clicked(move |path_str| {
            let Some(w) = weak_shot_copy.upgrade() else {
                return;
            };
            match copy_screenshot_to_clipboard(Path::new(path_str.as_str())) {
                Ok(()) => {
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from("Copied screenshot to clipboard"));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!("Copy failed: {err}")));
                }
            }
        });
    }

    {
        let weak_shot_open = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_screenshot_open_folder_clicked(move || {
            let Some(w) = weak_shot_open.upgrade() else {
                return;
            };
            let dir = match state.lock() {
                Ok(g) => g
                    .mods_dir
                    .parent()
                    .unwrap_or(&g.mods_dir)
                    .join("screenshots"),
                Err(_) => return,
            };
            let _ = fs::create_dir_all(&dir);
            if let Err(err) = open_path_native(&dir) {
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from(format!(
                    "Failed to open screenshots folder: {err}"
                )));
            }
        });
    }

    {
        let weak_shot_del = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_screenshot_delete_clicked(move |path_str| {
            let Some(w) = weak_shot_del.upgrade() else {
                return;
            };
            match delete_screenshot(Path::new(path_str.as_str())) {
                Ok(()) => {
                    refresh_mods_ui_async(&w, &state, &rt, true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from("Deleted screenshot"));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!("Delete failed: {err}")));
                }
            }
        });
    }

    {
        let weak_prov = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_mods_provider_changed(move |provider| {
            let Some(w) = weak_prov.upgrade() else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.mod_provider = provider;
                w.set_search_mods(build_search_mod_model(&guard));
            }
            if provider == 1 {
                let has_key = DataLayout::resolve(None)
                    .ok()
                    .map(|l| load_config(&l))
                    .and_then(|c| resolve_curseforge_api_key(&c))
                    .is_some();
                w.set_cf_has_api_key(has_key);
            }
        });
    }

    {
        let weak_cf_key = window.as_weak();
        window.on_mods_cf_save_key_clicked(move |key_input| {
            let Some(w) = weak_cf_key.upgrade() else {
                return;
            };
            let trimmed = key_input.trim();
            if trimmed.is_empty() {
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from("Please paste a valid CurseForge API key."));
                return;
            }
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from("Failed to resolve data directory."));
                return;
            };
            match save_curseforge_api_key(&layout, trimmed) {
                Ok(()) => {
                    w.set_cf_api_key_input(SharedString::from(""));
                    w.set_cf_has_api_key(true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(
                        "Saved CurseForge API key locally — ready to search CurseForge.",
                    ));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to save CurseForge API key: {err}"
                    )));
                }
            }
        });
    }

    {
        window.on_mods_cf_open_console_clicked(move || {
            open_url_in_browser(CURSEFORGE_CONSOLE_URL);
        });
    }

    {
        let weak_cancel = window.as_weak();
        let state = Arc::clone(&mod_state);
        window.on_mods_cf_cancel_download_clicked(move || {
            if let Ok(mut guard) = state.lock() {
                if let Some(flag) = guard.cf_download_cancel.take() {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            if let Some(w) = weak_cancel.upgrade() {
                w.set_cf_waiting_download(false);
                w.set_cf_waiting_filename(SharedString::from(""));
            }
        });
    }

    {
        let weak_local = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_add_local_jar_clicked(move || {
            let Some(w) = weak_local.upgrade() else {
                return;
            };
            let mods_dir = match state.lock() {
                Ok(g) => g.mods_dir.clone(),
                Err(_) => return,
            };
            let Some(selected) = rfd::FileDialog::new()
                .set_title("Select Local Mod JAR(s)")
                .add_filter("Minecraft Mod JAR", &["jar"])
                .pick_files()
            else {
                return;
            };
            if selected.is_empty() {
                return;
            }
            match import_local_mod_jars(&mods_dir, &selected) {
                Ok(imported) => {
                    let count = imported.len();
                    refresh_mods_ui_async(&w, &state, &rt, true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Imported {count} local mod JAR(s) and registered SHA-256 hashes."
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to import local JAR(s): {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_search = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_search_clicked(move |query| {
            let Some(w) = weak_search.upgrade() else {
                return;
            };
            let trimmed = query.trim().to_string();
            if trimmed.is_empty() {
                if let Ok(mut guard) = state.lock() {
                    guard.search_hits.clear();
                }
                w.set_showing_search_results(false);
                refresh_mods_ui_async(&w, &state, &rt, false);
                return;
            }

            let (kind, mod_provider, mc_ver, loader, loader_opt) = state
                .lock()
                .map(|g| {
                    (
                        g.content_kind,
                        g.mod_provider,
                        g.active_instance.mc_version.clone(),
                        g.active_instance.loader,
                        g.active_instance.loader.modrinth_loader().map(str::to_string),
                    )
                })
                .unwrap_or_else(|_| {
                    (
                        ContentKind::Mod,
                        0,
                        "1.8.9".to_string(),
                        ModLoader::Ornithe,
                        Some("ornithe".to_string()),
                    )
                });

            if kind == ContentKind::Mod && mod_provider == 1 {
                let api_key = DataLayout::resolve(None)
                    .ok()
                    .map(|l| load_config(&l))
                    .and_then(|c| resolve_curseforge_api_key(&c));
                let Some(api_key) = api_key else {
                    w.set_cf_has_api_key(false);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(
                        "Enter a CurseForge API key above to search CurseForge mods.",
                    ));
                    return;
                };
                if curseforge_loader_type(loader).is_none() {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "CurseForge does not support {} instances — switch to Modrinth.",
                        loader.as_str()
                    )));
                    return;
                }

                w.set_is_mods_busy(true);
                w.set_showing_search_results(true);
                w.set_mods_is_error(false);
                w.set_mods_status_text(SharedString::from(format!(
                    "Searching CurseForge ({mc_ver} {})...",
                    loader.as_str()
                )));
                w.set_search_mods(ModelRc::new(VecModel::<GuiSearchMod>::default()));

                let ui_weak = w.as_weak();
                let state_bg = Arc::clone(&state);
                rt.spawn(async move {
                    let res = search_curseforge_mods(&api_key, &trimmed, &mc_ver, loader).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        ui.set_is_mods_busy(false);
                        match res {
                            Ok(hits) => {
                                let count = hits.len();
                                if let Ok(mut guard) = state_bg.lock() {
                                    guard.cf_search_hits = hits;
                                    ui.set_search_mods(build_search_mod_model(&guard));
                                }
                                ui.set_mods_is_error(false);
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "Found {count} mods on CurseForge"
                                )));
                            }
                            Err(err) => {
                                ui.set_mods_is_error(true);
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "CurseForge search failed: {err}"
                                )));
                            }
                        }
                    });
                });
                return;
            }

            if kind == ContentKind::Mod && loader_opt.is_none() {
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from(
                    "Vanilla instances have no mod loader — select an Ornithe or Fabric instance.",
                ));
                return;
            }

            w.set_is_mods_busy(true);
            w.set_showing_search_results(true);
            w.set_mods_is_error(false);
            let scope_desc = match (kind, loader_opt.as_deref()) {
                (ContentKind::Mod, Some(l)) => format!("{mc_ver} {l}"),
                _ => mc_ver.clone(),
            };
            w.set_mods_status_text(SharedString::from(format!(
                "Searching Modrinth ({scope_desc})..."
            )));
            w.set_search_mods(ModelRc::new(VecModel::<GuiSearchMod>::default()));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            rt.spawn(async move {
                let res = search_modrinth_content(
                    kind,
                    &trimmed,
                    &mc_ver,
                    loader_opt.as_deref(),
                )
                .await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_mods_busy(false);
                    match res {
                        Ok(hits) => {
                            let count = hits.len();
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.search_hits = hits;
                                ui.set_search_mods(build_search_mod_model(&guard));
                            }
                            ui.set_mods_is_error(false);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Found {count} {} on Modrinth",
                                kind.label_plural()
                            )));
                        }
                        Err(err) => {
                            ui.set_mods_is_error(true);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Modrinth search failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_upd = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_check_updates_clicked(move || {
            let Some(w) = weak_upd.upgrade() else {
                return;
            };
            let (installed_snapshot, mods_dir, mc_ver, loader, loader_opt, update_channel, locked_mods) =
                match state.lock() {
                    Ok(mut guard) => {
                        if let Ok(fresh) = scan_installed_mods(&guard.mods_dir) {
                            guard.installed = fresh;
                        }
                        (
                            guard.installed.clone(),
                            guard.mods_dir.clone(),
                            guard.active_instance.mc_version.clone(),
                            guard.active_instance.loader,
                            guard
                                .active_instance
                                .loader
                                .modrinth_loader()
                                .map(str::to_string),
                            guard.active_instance.update_channel,
                            guard.active_instance.locked_mods.clone(),
                        )
                    }
                    Err(_) => return,
                };

            let Some(loader_str) = loader_opt else {
                w.set_updates_btn_text(SharedString::from("Check Updates"));
                w.set_has_mod_updates(false);
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from(
                    "Vanilla instances have no mod loader to check updates for.",
                ));
                return;
            };

            if installed_snapshot.is_empty() {
                w.set_updates_btn_text(SharedString::from("Up to date"));
                w.set_has_mod_updates(false);
                w.set_mods_is_error(false);
                w.set_mods_status_text(SharedString::from("No installed mods to check."));
                return;
            }

            let cf_api_key = DataLayout::resolve(None)
                .ok()
                .map(|l| load_config(&l))
                .and_then(|c| resolve_curseforge_api_key(&c));
            w.set_is_mods_busy(true);
            w.set_updates_btn_text(SharedString::from("Checking..."));
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(if cf_api_key.is_some() {
                format!("Checking Modrinth & CurseForge updates ({mc_ver} {loader_str})...")
            } else {
                format!("Checking installed JAR hashes against Modrinth ({mc_ver} {loader_str})...")
            }));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            rt.spawn(async move {
                let res = check_unified_mod_updates(
                    &installed_snapshot,
                    &mods_dir,
                    &mc_ver,
                    loader,
                    update_channel,
                    &locked_mods,
                    cf_api_key.as_deref(),
                )
                .await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_mods_busy(false);
                    match res {
                        Ok(updates) => {
                            let count = updates.len();
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.updates = updates;
                                ui.set_installed_mods(build_installed_mod_model(&guard));
                            }
                            apply_update_badge(&ui, count);
                            ui.set_mods_is_error(false);
                            if count == 0 {
                                ui.set_updates_btn_text(SharedString::from("Up to date"));
                                ui.set_mods_status_text(SharedString::from(
                                    "All recognized Modrinth mods are up to date.",
                                ));
                            } else {
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "{count} update(s) available on Modrinth."
                                )));
                            }
                        }
                        Err(err) => {
                            ui.set_updates_btn_text(SharedString::from("Check Updates"));
                            ui.set_has_mod_updates(false);
                            ui.set_mods_is_error(true);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Update check failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_chan = window.as_weak();
        let state_chan = Arc::clone(&mod_state);
        let rt_chan = Arc::clone(&tokio_rt);
        window.on_mods_cycle_channel_clicked(move || {
            let Some(w) = weak_chan.upgrade() else {
                return;
            };
            let (inst_id, next_channel) = match state_chan.lock() {
                Ok(guard) => (
                    guard.active_instance.id.clone(),
                    guard.active_instance.update_channel.cycle(),
                ),
                Err(_) => return,
            };
            match set_instance_update_channel(&inst_id, next_channel) {
                Ok(saved_ch) => {
                    if let Ok(mut guard) = state_chan.lock() {
                        guard.active_instance.update_channel = saved_ch;
                        if let Some(item) = guard.instances.iter_mut().find(|i| i.id == inst_id) {
                            item.update_channel = saved_ch;
                        }
                        guard.updates.clear();
                    }
                    w.set_mod_update_channel(SharedString::from(saved_ch.as_str()));
                    w.set_has_mod_updates(false);
                    w.set_updates_btn_text(SharedString::from("Check Updates"));
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Update channel set to {}. Click Check Updates to refresh.",
                        saved_ch.as_str()
                    )));
                    refresh_mods_ui_async(&w, &state_chan, &rt_chan, false);
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to update channel: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_bundle = window.as_weak();
        let state_bundle = Arc::clone(&mod_state);
        let rt_bundle = Arc::clone(&tokio_rt);
        window.on_mods_bundle_deostone_client_toggled(move |enabled| {
            let Some(w) = weak_bundle.upgrade() else {
                return;
            };
            let inst_id = match state_bundle.lock() {
                Ok(guard) => guard.active_instance.id.clone(),
                Err(_) => return,
            };
            match set_instance_bundle_deostone_client(&inst_id, enabled) {
                Ok(saved) => {
                    if let Ok(mut guard) = state_bundle.lock() {
                        guard.active_instance.bundle_deostone_client = saved;
                        if let Some(item) = guard.instances.iter_mut().find(|i| i.id == inst_id) {
                            item.bundle_deostone_client = saved;
                        }
                    }
                    w.set_bundle_deostone_client(saved);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(if saved {
                        "Bundle Deostone Client enabled (will auto-sync on next launch)."
                    } else {
                        "Bundle Deostone Client disabled (managed JAR removed)."
                    }));
                    refresh_mods_ui_async(&w, &state_bundle, &rt_bundle, false);
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to update Bundle Deostone Client: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_lock = window.as_weak();
        let state_lock = Arc::clone(&mod_state);
        let rt_lock = Arc::clone(&tokio_rt);
        window.on_mods_lock_toggle_clicked(move |filename| {
            let Some(w) = weak_lock.upgrade() else {
                return;
            };
            let (inst_dir, installed_mod, mod_id) = match state_lock.lock() {
                Ok(guard) => {
                    let inst_dir = guard.active_instance_dir();
                    let found = guard
                        .installed
                        .iter()
                        .find(|m| m.filename == filename.as_str())
                        .cloned();
                    let canonical = filename
                        .as_str()
                        .strip_suffix(".disabled")
                        .unwrap_or(filename.as_str());
                    let mod_id = guard.mod_id_map.get(canonical).cloned();
                    (inst_dir, found, mod_id)
                }
                Err(_) => return,
            };
            let Some(installed_mod) = installed_mod else {
                return;
            };
            match toggle_mod_pin(&inst_dir, &installed_mod, mod_id.as_deref()) {
                Ok(now_pinned) => {
                    if let Ok(mut guard) = state_lock.lock() {
                        if now_pinned {
                            let effective = effective_pinned_mod_keys(
                                &inst_dir,
                                &guard.active_instance.locked_mods,
                            );
                            guard.updates.retain(|_, u| {
                                let fname = u
                                    .installed_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("");
                                !is_mod_locked(&effective, fname)
                            });
                        }
                    }
                    refresh_mods_ui_async(&w, &state_lock, &rt_lock, false);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "{} {}",
                        if now_pinned { "Pinned" } else { "Unpinned" },
                        clean_mod_display_name(filename.as_str())
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to toggle pin: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_orig = window.as_weak();
        let state_orig = Arc::clone(&mod_state);
        let rt_orig = Arc::clone(&tokio_rt);
        window.on_mods_toggle_origin_clicked(move |filename| {
            let Some(w) = weak_orig.upgrade() else {
                return;
            };
            let mods_dir = match state_orig.lock() {
                Ok(guard) => guard.mods_dir.clone(),
                Err(_) => return,
            };
            match toggle_mod_origin(&mods_dir, filename.as_str()) {
                Ok(new_origin) => {
                    if let Ok(mut guard) = state_orig.lock() {
                        let inst_id = guard.active_instance.id.clone();
                        guard.invalidate_instance_cache(&inst_id);
                    }
                    refresh_mods_ui_async(&w, &state_orig, &rt_orig, true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Moved {} to {}",
                        clean_mod_display_name(filename.as_str()),
                        match new_origin {
                            ModOrigin::Pack => "Server Pack",
                            ModOrigin::Personal => "Personal Mods",
                            ModOrigin::Managed => "Managed",
                        }
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to update mod ownership: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_filt = window.as_weak();
        let state_filt = Arc::clone(&mod_state);
        window.on_mods_origin_filter_changed(move |filter_id| {
            let Some(w) = weak_filt.upgrade() else {
                return;
            };
            if let Ok(mut guard) = state_filt.lock() {
                guard.origin_filter = filter_id;
                apply_content_models_to_window(&w, &guard);
            }
        });
    }

    {
        let weak_sync = window.as_weak();
        let state_sync = Arc::clone(&mod_state);
        let rt_sync = Arc::clone(&tokio_rt);
        window.on_mods_pack_sync_clicked(move |url_raw| {
            let Some(w) = weak_sync.upgrade() else {
                return;
            };
            let url = url_raw.trim().to_string();
            if url.is_empty() {
                w.set_remote_pack_status(SharedString::from(
                    "Enter a deostone-pack.json URL first.",
                ));
                return;
            }
            let (instance_id, instance_dir) = match state_sync.lock() {
                Ok(guard) => (
                    guard.active_instance.id.clone(),
                    guard.active_instance_dir(),
                ),
                Err(_) => return,
            };

            if let Ok(updated) = set_instance_remote_pack_url(&instance_id, Some(url.clone())) {
                if let Ok(mut guard) = state_sync.lock() {
                    guard.active_instance = updated.clone();
                    if let Some(slot) = guard.instances.iter_mut().find(|i| i.id == updated.id) {
                        *slot = updated;
                    }
                }
            }

            w.set_is_pack_syncing(true);
            w.set_remote_pack_status(SharedString::from("Fetching deostone-pack.json..."));
            let weak_bg = w.as_weak();
            let state_bg = Arc::clone(&state_sync);
            let rt_bg = Arc::clone(&rt_sync);
            rt_sync.spawn(async move {
                let result = sync_remote_pack(&instance_dir, &url).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak_bg.upgrade() else {
                        return;
                    };
                    ui.set_is_pack_syncing(false);
                    match result {
                        Ok(report) => {
                            if report.offline_fallback {
                                let msg = report
                                    .warnings
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| {
                                        "Offline/unreachable — kept local mods.".to_string()
                                    });
                                ui.set_remote_pack_status(SharedString::from(msg));
                            } else {
                                if let Some(ref ver) = report.pack_version {
                                    ui.set_remote_pack_last_version(SharedString::from(
                                        ver.as_str(),
                                    ));
                                    if let Ok(mut guard) = state_bg.lock() {
                                        guard.active_instance.last_synced_pack_version =
                                            Some(ver.clone());
                                        if let Some(slot) = guard
                                            .instances
                                            .iter_mut()
                                            .find(|i| i.id == instance_id)
                                        {
                                            slot.last_synced_pack_version = Some(ver.clone());
                                        }
                                        guard.invalidate_instance_cache(&instance_id);
                                    }
                                }
                                let summary = format!(
                                    "Synced {}: +{} updated, -{} removed, {} unchanged ({} cfg applied)",
                                    report.pack_name.as_deref().unwrap_or("SMP Pack"),
                                    report.added_or_updated_mods.len(),
                                    report.removed_mods.len(),
                                    report.unchanged_mods.len(),
                                    report.configs_applied,
                                );
                                ui.set_remote_pack_status(SharedString::from(summary));
                                refresh_mods_ui_async(&ui, &state_bg, &rt_bg, true);
                            }
                        }
                        Err(err) => {
                            ui.set_remote_pack_status(SharedString::from(format!(
                                "Sync failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_clr = window.as_weak();
        let state_clr = Arc::clone(&mod_state);
        window.on_mods_pack_url_cleared(move || {
            let Some(w) = weak_clr.upgrade() else {
                return;
            };
            let instance_id = match state_clr.lock() {
                Ok(guard) => guard.active_instance.id.clone(),
                Err(_) => return,
            };
            if let Ok(updated) = set_instance_remote_pack_url(&instance_id, None) {
                if let Ok(mut guard) = state_clr.lock() {
                    guard.active_instance = updated.clone();
                    if let Some(slot) = guard.instances.iter_mut().find(|i| i.id == updated.id) {
                        *slot = updated;
                    }
                }
            }
            w.set_remote_pack_url(SharedString::from(""));
            w.set_remote_pack_last_version(SharedString::from(""));
            w.set_remote_pack_status(SharedString::from(
                "Cleared remote SMP pack URL (local mods kept).",
            ));
        });
    }

    {
        let weak_exp = window.as_weak();
        let state_exp = Arc::clone(&mod_state);
        window.on_mods_pack_export_clicked(move || {
            let Some(w) = weak_exp.upgrade() else {
                return;
            };
            let (instance_dir, inst_name) = match state_exp.lock() {
                Ok(guard) => (
                    guard.active_instance_dir(),
                    guard.active_instance.name.clone(),
                ),
                Err(_) => return,
            };
            let Some(dest) = rfd::FileDialog::new()
                .set_title("Export SMP Pack Manifest (deostone-pack.json)")
                .set_file_name(REMOTE_PACK_FILENAME)
                .add_filter("Deostone SMP Pack JSON", &["json"])
                .save_file()
            else {
                return;
            };
            match export_smp_pack_manifest(
                &instance_dir,
                &dest,
                Some(&inst_name),
                Some("1.0.0"),
                &HashSet::new(),
            ) {
                Ok(report) => {
                    let skipped_note = if report.skipped_local_mods.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({} local JAR(s) without URL skipped)",
                            report.skipped_local_mods.len()
                        )
                    };
                    w.set_remote_pack_status(SharedString::from(format!(
                        "Exported {} mod(s) to {}{}",
                        report.exported_mod_count,
                        dest.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(REMOTE_PACK_FILENAME),
                        skipped_note
                    )));
                }
                Err(err) => {
                    w.set_remote_pack_status(SharedString::from(format!(
                        "Export failed: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_lib = window.as_weak();
        let state_lib = Arc::clone(&mod_state);
        window.on_mods_toggle_collapse_libraries_clicked(move || {
            let Some(w) = weak_lib.upgrade() else {
                return;
            };
            if let Ok(mut guard) = state_lib.lock() {
                guard.collapse_libraries = !guard.collapse_libraries;
                apply_content_models_to_window(&w, &guard);
            }
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_start_clicked(move |create_backup| {
            let Some(w) = weak_bs.upgrade() else {
                return;
            };
            let (inst_dir, inst_id, locked_mods) = match state_bs.lock() {
                Ok(guard) => {
                    let dir = guard.active_instance_dir();
                    let lock = load_mods_lock(&dir);
                    let mut locked: Vec<String> = lock
                        .entries
                        .values()
                        .filter(|e| e.pinned)
                        .map(|e| e.jar_name.clone())
                        .collect();
                    for legacy in &guard.active_instance.locked_mods {
                        if !locked.iter().any(|l| l.eq_ignore_ascii_case(legacy)) {
                            locked.push(legacy.clone());
                        }
                    }
                    (dir, guard.active_instance.id.clone(), locked)
                }
                Err(_) => return,
            };
            match start_bisect(&inst_dir, &inst_id, &locked_mods, create_backup) {
                Ok(bs) => {
                    if let Ok(mut g) = state_bs.lock() {
                        g.content_cache.remove(&(inst_id.clone(), ContentKind::Mod));
                    }
                    apply_bisect_state_to_window(&w, Some(&bs));
                    refresh_mods_ui_async(&w, &state_bs, &rt_bs, true);
                    w.set_active_tab(0);
                    w.set_is_error(false);
                    w.set_status_text(SharedString::from(format!(
                        "Bisect started (Round 1 · {} suspects). Launching...",
                        bs.suspects_remaining()
                    )));
                    if matches!(bs.phase, BisectPhase::Testing) {
                        trigger_launch_flow(&w, &state_bs);
                    }
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to start bisect: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_bug_reproduced_clicked(move || {
            handle_bisect_step(&weak_bs, &state_bs, &rt_bs, BisectOutcome::BugReproduced);
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_worked_cleanly_clicked(move || {
            handle_bisect_step(&weak_bs, &state_bs, &rt_bs, BisectOutcome::WorkedCleanly);
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_relaunch_same_clicked(move || {
            handle_bisect_step(&weak_bs, &state_bs, &rt_bs, BisectOutcome::RelaunchSameSet);
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_cancel_restore_clicked(move || {
            let Some(w) = weak_bs.upgrade() else {
                return;
            };
            let (inst_dir, inst_id) = match state_bs.lock() {
                Ok(g) => (g.active_instance_dir(), g.active_instance.id.clone()),
                Err(_) => return,
            };
            match cancel_and_restore_bisect(&inst_dir) {
                Ok(()) => {
                    if let Ok(mut g) = state_bs.lock() {
                        g.content_cache.remove(&(inst_id, ContentKind::Mod));
                    }
                    apply_bisect_state_to_window(&w, None);
                    refresh_mods_ui_async(&w, &state_bs, &rt_bs, true);
                    w.set_is_error(false);
                    w.set_status_text(SharedString::from(
                        "Bisect cancelled. All mods restored to initial state.",
                    ));
                }
                Err(err) => {
                    w.set_is_error(true);
                    w.set_status_text(SharedString::from(format!(
                        "Failed to restore bisect: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_finish_keep_disabled_clicked(move || {
            let Some(w) = weak_bs.upgrade() else {
                return;
            };
            let (inst_dir, inst_id) = match state_bs.lock() {
                Ok(g) => (g.active_instance_dir(), g.active_instance.id.clone()),
                Err(_) => return,
            };
            match finish_bisect_keep_culprit_disabled(&inst_dir) {
                Ok(culprits) => {
                    if let Ok(mut g) = state_bs.lock() {
                        g.content_cache.remove(&(inst_id, ContentKind::Mod));
                    }
                    apply_bisect_state_to_window(&w, None);
                    refresh_mods_ui_async(&w, &state_bs, &rt_bs, true);
                    w.set_is_error(false);
                    w.set_status_text(SharedString::from(format!(
                        "Bisect finished. Kept disabled: {}",
                        culprits.join(", ")
                    )));
                }
                Err(err) => {
                    w.set_is_error(true);
                    w.set_status_text(SharedString::from(format!(
                        "Failed to finish bisect: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_bs = window.as_weak();
        let state_bs = Arc::clone(&mod_state);
        let rt_bs = Arc::clone(&tokio_rt);
        window.on_bisect_second_pass_clicked(move || {
            let Some(w) = weak_bs.upgrade() else {
                return;
            };
            let (inst_dir, inst_id) = match state_bs.lock() {
                Ok(g) => (g.active_instance_dir(), g.active_instance.id.clone()),
                Err(_) => return,
            };
            match start_second_pass_bisect(&inst_dir) {
                Ok(bs) => {
                    if let Ok(mut g) = state_bs.lock() {
                        g.content_cache.remove(&(inst_id, ContentKind::Mod));
                    }
                    apply_bisect_state_to_window(&w, Some(&bs));
                    refresh_mods_ui_async(&w, &state_bs, &rt_bs, true);
                    w.set_is_error(false);
                    w.set_status_text(SharedString::from(format!(
                        "Pass {} started ({} suspects left). Launching...",
                        bs.pass,
                        bs.suspects_remaining()
                    )));
                    if matches!(bs.phase, BisectPhase::Testing) {
                        trigger_launch_flow(&w, &state_bs);
                    }
                }
                Err(err) => {
                    w.set_is_error(true);
                    w.set_status_text(SharedString::from(format!(
                        "Failed to start second pass: {err}"
                    )));
                }
            }
        });
    }

    {
        let weak_ram = window.as_weak();
        let state_ram = Arc::clone(&mod_state);
        window.on_ram_clamp_clicked(move || {
            let Some(w) = weak_ram.upgrade() else {
                return;
            };
            let target_mb = w.get_ram_safe_clamp_mb().clamp(1024, 32768) as u32;
            let Ok(layout) = DataLayout::resolve(None) else {
                return;
            };
            if let Ok(mut guard) = state_ram.lock() {
                guard.active_instance.heap_override_mb = Some(target_mb);
                let inst_dir = guard.active_instance.instance_dir(&layout);
                let meta_clone = guard.active_instance.clone();
                if let Some(item) = guard
                    .instances
                    .iter_mut()
                    .find(|i| i.id == meta_clone.id)
                {
                    item.heap_override_mb = Some(target_mb);
                }
                if save_instance_metadata(&inst_dir, &meta_clone).is_ok() {
                    w.set_has_ram_warning(false);
                    w.set_is_error(false);
                    w.set_status_text(SharedString::from(format!(
                        "Clamped instance max heap (-Xmx) to {target_mb} MB."
                    )));
                }
            }
        });
    }

    {
        let weak_fb = window.as_weak();
        let state_fb = Arc::clone(&mod_state);
        window.on_launch_offline_fallback_clicked(move || {
            let Some(w) = weak_fb.upgrade() else {
                return;
            };
            let offline_acc = state_fb
                .lock()
                .ok()
                .and_then(|mut g| g.pending_offline_fallback.take());
            w.set_has_offline_fallback(false);
            if let Some(acc) = offline_acc {
                trigger_launch_flow_with_options(&w, &state_fb, None, Some(acc));
            }
        });
    }

    {
        let weak_upd_all = window.as_weak();
        let state_upd_all = Arc::clone(&mod_state);
        let rt_upd_all = Arc::clone(&tokio_rt);
        window.on_mods_update_all_clicked(move || {
            let Some(w) = weak_upd_all.upgrade() else {
                return;
            };
            let (inst_id, updates_vec, locked_mods) = match state_upd_all.lock() {
                Ok(guard) => (
                    guard.active_instance.id.clone(),
                    guard.updates.values().cloned().collect::<Vec<_>>(),
                    guard.active_instance.locked_mods.clone(),
                ),
                Err(_) => return,
            };
            if updates_vec.is_empty() {
                return;
            }
            w.set_is_mods_busy(true);
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(
                "Creating pre-upgrade backup and updating unlocked mods...",
            ));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state_upd_all);
            let rt_ui = Arc::clone(&rt_upd_all);
            rt_upd_all.spawn(async move {
                let res = update_all_mods(&inst_id, &updates_vec, &locked_mods).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_mods_busy(false);
                    match res {
                        Ok(updated_paths) => {
                            let count = updated_paths.len();
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.updates.clear();
                            }
                            refresh_mods_ui_async(&ui, &state_bg, &rt_ui, true);
                            refresh_backup_status_async(&ui, &state_bg, &rt_ui, &inst_id, true);
                            ui.set_has_mod_updates(false);
                            ui.set_updates_btn_text(SharedString::from("Up to date"));
                            ui.set_mods_is_error(false);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Updated {count} mod(s) (pre-upgrade backup saved)."
                            )));
                        }
                        Err(err) => {
                            ui.set_mods_is_error(true);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Bulk update failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_toggle = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_toggle_clicked(move |sha1| {
            let Some(w) = weak_toggle.upgrade() else {
                return;
            };
            let (kind, target_mod) = match state.lock() {
                Ok(g) => (
                    g.content_kind,
                    g.installed
                        .iter()
                        .find(|m| m.sha1.eq_ignore_ascii_case(sha1.as_str()))
                        .cloned(),
                ),
                Err(_) => return,
            };
            let Some(item) = target_mod else {
                return;
            };
            match toggle_content_file(&item.path, kind) {
                Ok(new_path) => {
                    if kind == ContentKind::Mod {
                        sync_optional_play_toggle(&w, &item.filename, !item.enabled);
                    }
                    if let Ok(mut guard) = state.lock() {
                        if let Some(upd) = guard.updates.get_mut(&item.sha1.to_ascii_lowercase()) {
                            upd.installed_path = new_path;
                        }
                    }
                    refresh_mods_ui_async(&w, &state, &rt, true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "{} {}",
                        if item.enabled { "Disabled" } else { "Enabled" },
                        clean_mod_display_name(&item.filename)
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!("Toggle failed: {err}")));
                }
            }
        });
    }

    {
        let weak_del = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_delete_clicked(move |sha1| {
            let Some(w) = weak_del.upgrade() else {
                return;
            };
            let (kind, target_mod) = match state.lock() {
                Ok(g) => (
                    g.content_kind,
                    g.installed
                        .iter()
                        .find(|m| m.sha1.eq_ignore_ascii_case(sha1.as_str()))
                        .cloned(),
                ),
                Err(_) => return,
            };
            let Some(item) = target_mod else {
                return;
            };
            if item.is_core {
                w.set_mods_is_error(true);
                w.set_mods_status_text(SharedString::from(
                    "Core required mods are protected from deletion.",
                ));
                return;
            }
            match delete_content_file(&item.path, kind) {
                Ok(()) => {
                    if let Ok(mut guard) = state.lock() {
                        guard.updates.remove(&item.sha1.to_ascii_lowercase());
                    }
                    refresh_mods_ui_async(&w, &state, &rt, true);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Deleted {}",
                        item.filename
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!("Delete failed: {err}")));
                }
            }
        });
    }

    {
        let weak_upd_row = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_update_clicked(move |sha1| {
            let Some(w) = weak_upd_row.upgrade() else {
                return;
            };
            let sha_key = sha1.to_ascii_lowercase();
            let upd = state
                .lock()
                .ok()
                .and_then(|g| g.updates.get(&sha_key).cloned());
            let Some(update_info) = upd else {
                return;
            };

            w.set_is_mods_busy(true);
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(format!(
                "Updating to {}...",
                update_info.new_file.filename
            )));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            let rt_ui = Arc::clone(&rt);
            rt.spawn(async move {
                let res = update_mod_from_info(&update_info).await;
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_mods_busy(false);
                    match res {
                        Ok(dest) => {
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.updates.remove(&sha_key);
                            }
                            refresh_mods_ui_async(&ui, &state_bg, &rt_ui, true);
                            ui.set_mods_is_error(false);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Updated to {}",
                                dest.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("new version")
                            )));
                        }
                        Err(err) => {
                            ui.set_mods_is_error(true);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Update failed: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    {
        let weak_install = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_mods_install_clicked(move |project_id| {
            let Some(w) = weak_install.upgrade() else {
                return;
            };
            let pid = project_id.to_string();
            let (kind, target_dir, mods_dir, instance_dir, mc_ver, loader, loader_opt, update_channel) =
                match state.lock() {
                    Ok(mut guard) => {
                        guard.installing_ids.insert(pid.clone());
                        w.set_search_mods(build_search_mod_model(&guard));
                        w.set_recommended_mods(build_recommended_mod_model(&guard));
                        (
                            guard.content_kind,
                            guard.active_content_dir(),
                            guard.mods_dir.clone(),
                            guard.active_instance_dir(),
                            guard.active_instance.mc_version.clone(),
                            guard.active_instance.loader,
                            guard
                                .active_instance
                                .loader
                                .modrinth_loader()
                                .map(str::to_string),
                            guard.active_instance.update_channel,
                        )
                    }
                    Err(_) => return,
                };

            // CurseForge mod install (dispatched when project_id has "cf:" prefix)
            if let Some(cf_id_str) = pid.strip_prefix("cf:") {
                let Ok(cf_mod_id) = cf_id_str.parse::<u64>() else {
                    if let Ok(mut guard) = state.lock() {
                        guard.installing_ids.remove(&pid);
                    }
                    return;
                };
                let api_key = DataLayout::resolve(None)
                    .ok()
                    .map(|l| load_config(&l))
                    .and_then(|c| resolve_curseforge_api_key(&c));
                let Some(api_key) = api_key else {
                    if let Ok(mut guard) = state.lock() {
                        guard.installing_ids.remove(&pid);
                        w.set_search_mods(build_search_mod_model(&guard));
                    }
                    w.set_cf_has_api_key(false);
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(
                        "CurseForge API key required to install CurseForge mods.",
                    ));
                    return;
                };

                w.set_is_mods_busy(true);
                w.set_mods_is_error(false);
                w.set_mods_status_text(SharedString::from(
                    "Installing CurseForge mod + required dependencies...",
                ));

                let ui_weak = w.as_weak();
                let state_bg = Arc::clone(&state);
                let rt_ui = Arc::clone(&rt);
                rt.spawn(async move {
                    let res = install_curseforge_mod(
                        &api_key,
                        &mods_dir,
                        cf_mod_id,
                        &mc_ver,
                        loader,
                        update_channel,
                    )
                    .await;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        ui.set_is_mods_busy(false);
                        match res {
                            Ok(outcome) => {
                                if let Ok(mut guard) = state_bg.lock() {
                                    guard.installing_ids.remove(&pid);
                                    if outcome.blocked_downloads.is_empty() {
                                        guard.installed_project_ids.insert(pid.clone());
                                    }
                                    ui.set_search_mods(build_search_mod_model(&guard));
                                }
                                refresh_mods_ui_async(&ui, &state_bg, &rt_ui, true);

                                if let Some(pending) = outcome.blocked_downloads.into_iter().next() {
                                    open_url_in_browser(&pending.browser_url);
                                    let filename = pending.filename.clone();
                                    let Some(dl_dir) = user_downloads_dir() else {
                                        ui.set_mods_is_error(true);
                                        ui.set_mods_status_text(SharedString::from(format!(
                                            "Opened CurseForge in browser — move '{filename}' into mods/ manually."
                                        )));
                                        return;
                                    };
                                    let cancel = Arc::new(AtomicBool::new(false));
                                    if let Ok(mut guard) = state_bg.lock() {
                                        if let Some(prev) = guard.cf_download_cancel.replace(Arc::clone(&cancel)) {
                                            prev.store(true, Ordering::Relaxed);
                                        }
                                    }
                                    ui.set_cf_waiting_filename(SharedString::from(filename.clone()));
                                    ui.set_cf_waiting_download(true);
                                    ui.set_mods_is_error(false);
                                    ui.set_mods_status_text(SharedString::from(format!(
                                        "Author blocked direct downloads — waiting for '{filename}' in Downloads..."
                                    )));

                                    let ui_poll = ui.as_weak();
                                    let state_poll = Arc::clone(&state_bg);
                                    let rt_poll = Arc::clone(&rt_ui);
                                    let mods_dir_poll = mods_dir.clone();
                                    let pid_poll = pid.clone();
                                    rt_ui.spawn(async move {
                                        let poll_res = poll_and_import_curseforge_download(
                                            dl_dir,
                                            mods_dir_poll,
                                            pending,
                                            cancel,
                                            Duration::from_secs(1),
                                            Duration::from_secs(300),
                                        )
                                        .await;
                                        let _ = slint::invoke_from_event_loop(move || {
                                            let Some(ui) = ui_poll.upgrade() else {
                                                return;
                                            };
                                            ui.set_cf_waiting_download(false);
                                            ui.set_cf_waiting_filename(SharedString::from(""));
                                            match poll_res {
                                                Ok(Some(dest)) => {
                                                    if let Ok(mut guard) = state_poll.lock() {
                                                        guard.installed_project_ids.insert(pid_poll);
                                                        ui.set_search_mods(build_search_mod_model(&guard));
                                                    }
                                                    refresh_mods_ui_async(&ui, &state_poll, &rt_poll, true);
                                                    ui.set_mods_is_error(false);
                                                    ui.set_mods_status_text(SharedString::from(format!(
                                                        "Auto-imported '{}' from Downloads!",
                                                        dest.file_name()
                                                            .and_then(|n| n.to_str())
                                                            .unwrap_or(&filename)
                                                    )));
                                                }
                                                Ok(None) => {
                                                    ui.set_mods_is_error(false);
                                                    ui.set_mods_status_text(SharedString::from(format!(
                                                        "Cancelled waiting for '{filename}'."
                                                    )));
                                                }
                                                Err(err) => {
                                                    ui.set_mods_is_error(true);
                                                    ui.set_mods_status_text(SharedString::from(
                                                        err.to_string(),
                                                    ));
                                                }
                                            }
                                        });
                                    });
                                } else {
                                    ui.set_mods_is_error(false);
                                    let count = outcome.installed_files.len();
                                    ui.set_mods_status_text(SharedString::from(format!(
                                        "Installed {count} CurseForge mod file(s)."
                                    )));
                                }
                            }
                            Err(err) => {
                                if let Ok(mut guard) = state_bg.lock() {
                                    guard.installing_ids.remove(&pid);
                                    ui.set_search_mods(build_search_mod_model(&guard));
                                }
                                ui.set_mods_is_error(true);
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "CurseForge install failed: {err}"
                                )));
                            }
                        }
                    });
                });
                return;
            }

            if kind == ContentKind::Mod && loader_opt.is_none() {
                if let Ok(mut guard) = state.lock() {
                    guard.installing_ids.remove(&pid);
                }
                return;
            }

            w.set_is_mods_busy(true);
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(match kind {
                ContentKind::Mod => "Installing mod + required dependencies...",
                ContentKind::ResourcePack => "Installing resource pack...",
                ContentKind::ShaderPack => "Installing shader pack (+ checking Iris)...",
            }));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            let rt_ui = Arc::clone(&rt);
            rt.spawn(async move {
                enum InstallResult {
                    Standard(deostone_launch::InstallModOutcome),
                    Shader(deostone_launch::ShaderInstallOutcome),
                }

                let res = match kind {
                    ContentKind::ShaderPack => install_shader_with_iris_setup(
                        &target_dir,
                        &mods_dir,
                        &instance_dir,
                        &pid,
                        &mc_ver,
                        loader_opt.as_deref(),
                    )
                    .await
                    .map(InstallResult::Shader),
                    _ => install_content_with_channel(
                        &target_dir,
                        kind,
                        &pid,
                        &mc_ver,
                        loader_opt.as_deref(),
                        update_channel,
                    )
                    .await
                    .map(InstallResult::Standard),
                };

                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_mods_busy(false);
                    if let Ok(mut guard) = state_bg.lock() {
                        guard.installing_ids.remove(&pid);
                        match res {
                            Ok(result) => {
                                guard.installed_project_ids.insert(pid);
                                let scan_dir = guard.active_content_dir();
                                if let Ok(fresh) = scan_installed_content(&scan_dir, kind) {
                                    let cache_key = (guard.active_instance.id.clone(), kind);
                                    guard.content_cache.insert(cache_key, fresh.clone());
                                    guard.installed = fresh;
                                }
                                let (outcome, iris_files, pinned_gl) = match result {
                                    InstallResult::Standard(o) => (o, Vec::new(), false),
                                    InstallResult::Shader(s) => (
                                        s.shader_outcome,
                                        s.iris_auto_installed,
                                        s.pinned_opengl_for_26_3,
                                    ),
                                };
                                if pinned_gl {
                                    guard.active_instance.force_opengl = true;
                                    guard.active_instance.graphics_api_override =
                                        GraphicsApiOverride::OpenGL;
                                    let active_id = guard.active_instance.id.clone();
                                    for item in &mut guard.instances {
                                        if item.id == active_id {
                                            item.force_opengl = true;
                                            item.graphics_api_override =
                                                GraphicsApiOverride::OpenGL;
                                        }
                                    }
                                    let _ = save_instance_metadata(
                                        &guard.active_instance_dir(),
                                        &guard.active_instance,
                                    );
                                }
                                ui.set_installed_mods(build_installed_mod_model(&guard));
                                ui.set_search_mods(build_search_mod_model(&guard));
                                ui.set_recommended_mods(build_recommended_mod_model(&guard));
                                ui.set_mods_is_error(false);
                                if outcome.installed_files.is_empty() && iris_files.is_empty() {
                                    ui.set_mods_status_text(SharedString::from(
                                        "Already installed.",
                                    ));
                                } else {
                                    let badge = format_version_type_badge(
                                        outcome.resolved_version_type.as_deref(),
                                    );
                                    let mut msg = if badge.is_empty() {
                                        format!("Installed: {}", outcome.installed_files.join(", "))
                                    } else {
                                        format!(
                                            "Installed [{badge}]: {}",
                                            outcome.installed_files.join(", ")
                                        )
                                    };
                                    if !iris_files.is_empty() {
                                        msg.push_str(&format!(
                                            " | Auto-installed Iris: {}",
                                            iris_files.join(", ")
                                        ));
                                    }
                                    if pinned_gl {
                                        msg.push_str(" | Pinned OpenGL for 26.3");
                                    }
                                    ui.set_mods_status_text(SharedString::from(msg));
                                }
                                if pinned_gl {
                                    drop(guard);
                                    apply_instances_to_window(&ui, &state_bg, &rt_ui);
                                }
                            }
                            Err(LaunchError::VersionNotFound(_)) => {
                                ui.set_search_mods(build_search_mod_model(&guard));
                                ui.set_recommended_mods(build_recommended_mod_model(&guard));
                                ui.set_mods_is_error(false);
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "Skipped '{pid}': no compatible {mc_ver} ({}) build on Modrinth yet.",
                                    loader_opt.as_deref().unwrap_or("vanilla")
                                )));
                            }
                            Err(err) => {
                                ui.set_search_mods(build_search_mod_model(&guard));
                                ui.set_recommended_mods(build_recommended_mod_model(&guard));
                                ui.set_mods_is_error(true);
                                ui.set_mods_status_text(SharedString::from(format!(
                                    "Install failed: {err}"
                                )));
                            }
                        }
                    }
                });
            });
        });
    }

    // Account Switcher & Microsoft Device Code callbacks
    {
        let ui_weak = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_account_selected(move |acc_id| {
            let Some(w) = ui_weak.upgrade() else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                let id_str = acc_id.to_string();
                if guard.accounts.accounts.iter().any(|a| a.id == id_str) {
                    guard.accounts.active_account_id = Some(id_str);
                    if let Ok(layout) = DataLayout::resolve(None) {
                        let _ = save_accounts(&layout, &guard.accounts);
                    }
                }
            }
            apply_accounts_to_window(&w, &state);
            persist_window_config_async(&w, &rt);
            w.set_show_account_modal(false);
        });
    }

    {
        let ui_weak = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_account_delete_clicked(move |acc_id| {
            let Some(w) = ui_weak.upgrade() else {
                return;
            };
            if let Ok(mut guard) = state.lock() {
                guard.accounts.remove_account(acc_id.as_str());
                guard.accounts.ensure_default_offline("Player");
                if let Ok(layout) = DataLayout::resolve(None) {
                    let _ = save_accounts(&layout, &guard.accounts);
                }
            }
            apply_accounts_to_window(&w, &state);
            persist_window_config_async(&w, &rt);
        });
    }

    {
        let ui_weak = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_account_add_offline_clicked(move |raw_name| {
            let Some(w) = ui_weak.upgrade() else {
                return;
            };
            let trimmed = raw_name.trim().to_string();
            if trimmed.is_empty() {
                w.set_msa_is_error(true);
                w.set_msa_status_text(SharedString::from("Enter a username to add an offline account."));
                return;
            }
            if let Ok(mut guard) = state.lock() {
                guard.accounts.upsert_offline(&trimmed);
                if let Ok(layout) = DataLayout::resolve(None) {
                    let _ = save_accounts(&layout, &guard.accounts);
                }
            }
            w.set_offline_add_username(SharedString::from(""));
            w.set_msa_is_error(false);
            w.set_msa_status_text(SharedString::from(""));
            apply_accounts_to_window(&w, &state);
            persist_window_config_async(&w, &rt);
            w.set_show_account_modal(false);
        });
    }

    {
        let ui_weak = window.as_weak();
        let state = Arc::clone(&mod_state);
        let rt = Arc::clone(&tokio_rt);
        window.on_account_msa_start_clicked(move || {
            let Some(w) = ui_weak.upgrade() else {
                return;
            };
            let Ok(layout) = DataLayout::resolve(None) else {
                w.set_msa_is_error(true);
                w.set_msa_status_text(SharedString::from("Could not resolve Deostone data directory."));
                return;
            };
            let cfg = load_config(&layout);
            let client_id = match resolve_msa_client_id(&cfg) {
                Ok(id) => id,
                Err(err) => {
                    w.set_msa_is_error(true);
                    w.set_msa_status_text(SharedString::from(err.to_string()));
                    return;
                }
            };

            w.set_msa_is_polling(true);
            w.set_msa_is_error(false);
            w.set_msa_user_code(SharedString::from(""));
            w.set_msa_verification_uri(SharedString::from(""));
            w.set_msa_status_text(SharedString::from("Requesting Microsoft device code..."));

            let ui_bg = ui_weak.clone();
            let state_bg = Arc::clone(&state);
            let rt_bg = Arc::clone(&rt);
            let rt_ui = Arc::clone(&rt);
            thread::spawn(move || {
                let res: Result<SavedAccount, String> = rt_bg.block_on(async {
                    let client = msa_http_client().map_err(|e| e.to_string())?;

                    let dc = request_device_code(&client, &client_id)
                        .await
                        .map_err(|e| e.to_string())?;

                    let code_ui = dc.user_code.clone();
                    let uri_ui = dc.verification_uri.clone();
                    let ui_code_cb = ui_bg.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_code_cb.upgrade() {
                            ui.set_msa_user_code(SharedString::from(code_ui));
                            ui.set_msa_verification_uri(SharedString::from(uri_ui.clone()));
                            ui.set_msa_status_text(SharedString::from(format!(
                                "Open {uri_ui} and enter the code above..."
                            )));
                        }
                    });

                    let msa_tok = poll_device_code_token(
                        &client,
                        &client_id,
                        &dc.device_code,
                        dc.interval,
                        dc.expires_in,
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let ui_xbl_cb = ui_bg.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_xbl_cb.upgrade() {
                            ui.set_msa_status_text(SharedString::from(
                                "Completing Xbox Live & Minecraft login...",
                            ));
                        }
                    });

                    let mc = complete_msa_to_minecraft(&client, &msa_tok.access_token)
                        .await
                        .map_err(|e| e.to_string())?;

                    let refresh_tok = msa_tok.refresh_token.unwrap_or_default();
                    let mut store = load_accounts(&layout);
                    let saved = store.upsert_microsoft(
                        &mc.username,
                        &mc.uuid,
                        refresh_tok,
                        mc.access_token,
                        mc.expires_in,
                    );
                    save_accounts(&layout, &store).map_err(|e| e.to_string())?;
                    Ok(saved)
                });

                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_bg.upgrade() else {
                        return;
                    };
                    ui.set_msa_is_polling(false);
                    match res {
                        Ok(saved) => {
                            if let Ok(mut guard) = state_bg.lock() {
                                if let Ok(l) = DataLayout::resolve(None) {
                                    guard.accounts = load_accounts(&l);
                                } else {
                                    guard.accounts.upsert_offline(&saved.username);
                                }
                            }
                            ui.set_msa_user_code(SharedString::from(""));
                            ui.set_msa_verification_uri(SharedString::from(""));
                            ui.set_msa_is_error(false);
                            ui.set_msa_status_text(SharedString::from(""));
                            apply_accounts_to_window(&ui, &state_bg);
                            persist_window_config_async(&ui, &rt_ui);
                            ui.set_show_account_modal(false);
                            ui.set_status_text(SharedString::from(format!(
                                "Signed in as {}",
                                saved.display_label()
                            )));
                        }
                        Err(err) => {
                            ui.set_msa_is_error(true);
                            ui.set_msa_status_text(SharedString::from(err));
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = window.as_weak();
        window.on_account_msa_copy_open_clicked(move || {
            let Some(w) = ui_weak.upgrade() else {
                return;
            };
            let code = w.get_msa_user_code().to_string();
            let uri = w.get_msa_verification_uri().to_string();
            if !code.is_empty() {
                let _ = copy_to_clipboard(&code);
            }
            if !uri.is_empty() {
                open_url_in_browser(&uri);
            }
            w.set_msa_is_error(false);
            w.set_msa_status_text(SharedString::from(
                "Code copied to clipboard. Complete sign-in in your browser...",
            ));
        });
    }

    {
        let ui_weak = window.as_weak();
        window.on_account_modal_closed(move || {
            if let Some(w) = ui_weak.upgrade() {
                if !w.get_msa_is_polling() {
                    w.set_msa_user_code(SharedString::from(""));
                    w.set_msa_verification_uri(SharedString::from(""));
                    w.set_msa_status_text(SharedString::from(""));
                    w.set_msa_is_error(false);
                }
            }
        });
    }

    window.run()
}

fn apply_accounts_to_window(w: &DeostoneWindow, state: &Arc<Mutex<ModManagerState>>) {
    let Ok(guard) = state.lock() else {
        return;
    };
    let active_id = guard
        .accounts
        .active_account()
        .map(|a| a.id.clone())
        .unwrap_or_default();
    if let Some(active) = guard.accounts.active_account() {
        w.set_active_account_label(SharedString::from(active.display_label()));
        w.set_active_account_is_msa(active.kind == AccountKind::Microsoft);
    } else {
        w.set_active_account_label(SharedString::from("Player (Offline)"));
        w.set_active_account_is_msa(false);
    }
    let items: Vec<GuiAccount> = guard
        .accounts
        .accounts
        .iter()
        .map(|acc| GuiAccount {
            id: SharedString::from(acc.id.clone()),
            label: SharedString::from(acc.display_label()),
            kind: SharedString::from(match acc.kind {
                AccountKind::Microsoft => "microsoft",
                AccountKind::Offline => "offline",
            }),
            active: acc.id == active_id,
        })
        .collect();
    w.set_accounts_list(ModelRc::new(VecModel::from(items)));
}

fn copy_to_clipboard(text: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut child = Command::new("clip")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let _ = child.wait();
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let _ = child.wait();
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for cmd in ["wl-copy", "xclip", "xsel"] {
            let mut c = Command::new(cmd);
            if cmd == "xclip" {
                c.args(["-selection", "clipboard"]);
            } else if cmd == "xsel" {
                c.args(["--clipboard", "--input"]);
            }
            if let Ok(mut child) = c
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
                return Ok(());
            }
        }
        Ok(())
    }
}

fn open_url_in_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = spawn_xdg_open_sanitized(std::ffi::OsStr::new(url));
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_xdg_open_sanitized(target: &std::ffi::OsStr) -> std::io::Result<()> {
    let mut cmd = Command::new("xdg-open");
    cmd.arg(target)
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD")
        .env_remove("XDG_DATA_DIRS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_unix_sigpipe_default(&mut cmd);
    cmd.spawn()?;
    Ok(())
}

struct WindowConfigSnapshot {
    use_performance_profile: bool,
    use_zgc: bool,
    zgc_eligible: bool,
    enable_sarcio: bool,
    enable_dynamic_fps: bool,
    enable_spark: bool,
    enable_sandbox: bool,
    enable_vram_guard: bool,
    enable_gamemode: bool,
    enable_mangohud: bool,
    ui_scale: f32,
    sync_controls: bool,
    sync_video: bool,
    sync_audio: bool,
    sync_accessibility: bool,
    sync_servers: bool,
    share_resource_packs: bool,
    share_shader_packs: bool,
    share_screenshots: bool,
    selected_instance_id: String,
}

impl WindowConfigSnapshot {
    fn from_window(w: &DeostoneWindow) -> Self {
        Self {
            use_performance_profile: w.get_use_performance_profile(),
            use_zgc: w.get_use_zgc(),
            zgc_eligible: w.get_zgc_eligible(),
            enable_sarcio: w.get_enable_sarcio(),
            enable_dynamic_fps: w.get_enable_dynamic_fps(),
            enable_spark: w.get_enable_spark(),
            enable_sandbox: w.get_enable_sandbox(),
            enable_vram_guard: w.get_enable_vram_guard(),
            enable_gamemode: w.get_enable_gamemode(),
            enable_mangohud: w.get_enable_mangohud(),
            ui_scale: normalize_ui_scale(w.get_ui_scale_value()),
            sync_controls: w.get_sync_controls(),
            sync_video: w.get_sync_video(),
            sync_audio: w.get_sync_audio(),
            sync_accessibility: w.get_sync_accessibility(),
            sync_servers: w.get_sync_servers(),
            share_resource_packs: w.get_share_resource_packs(),
            share_shader_packs: w.get_share_shader_packs(),
            share_screenshots: w.get_share_screenshots(),
            selected_instance_id: w.get_selected_instance_id().to_string(),
        }
    }

    fn save_blocking(self) {
        let Ok(layout) = DataLayout::resolve(None) else {
            return;
        };
        let existing = load_config(&layout);
        let active_username = load_accounts(&layout)
            .active_account()
            .map(|a| a.username.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(existing.username);
        let cfg = DeostoneConfig {
            username: active_username,
            profile: if self.use_performance_profile {
                LaunchProfileKind::Performance
            } else {
                LaunchProfileKind::Vanilla
            },
            gc: if self.use_zgc && self.zgc_eligible {
                GcKind::GenZGC
            } else {
                GcKind::G1GC
            },
            enable_sarcio: self.enable_sarcio,
            enable_dynamic_fps: self.enable_dynamic_fps,
            enable_spark: self.enable_spark,
            auto_copy_screenshots: existing.auto_copy_screenshots,
            enable_sandbox: self.enable_sandbox,
            enable_vram_guard: self.enable_vram_guard,
            enable_gamemode: self.enable_gamemode,
            enable_mangohud: self.enable_mangohud,
            ui_scale: self.ui_scale,
            settings_sync: SettingsSyncConfig {
                sync_controls: self.sync_controls,
                sync_video: self.sync_video,
                sync_audio: self.sync_audio,
                sync_accessibility: self.sync_accessibility,
                sync_servers: self.sync_servers,
            },
            shared_pools: SharedPoolsConfig {
                share_resource_packs: self.share_resource_packs,
                share_shader_packs: self.share_shader_packs,
                share_screenshots: self.share_screenshots,
            },
            selected_instance_id: (!self.selected_instance_id.trim().is_empty())
                .then_some(self.selected_instance_id),
            msa_client_id: existing.msa_client_id,
            update_repo: existing.update_repo,
            curseforge_api_key: existing.curseforge_api_key,
        };
        let _ = save_config(&layout, &cfg);
    }
}

fn persist_window_config(w: &DeostoneWindow) {
    WindowConfigSnapshot::from_window(w).save_blocking();
}

fn persist_window_config_async(w: &DeostoneWindow, rt: &Arc<tokio::runtime::Runtime>) {
    let snap = WindowConfigSnapshot::from_window(w);
    rt.spawn(async move {
        let _ = tokio::task::spawn_blocking(move || snap.save_blocking()).await;
    });
}

fn trigger_launch_flow(w: &DeostoneWindow, state_launch: &Arc<Mutex<ModManagerState>>) {
    trigger_launch_flow_with_options(w, state_launch, None, None);
}

fn trigger_launch_flow_with_quick_play(
    w: &DeostoneWindow,
    state_launch: &Arc<Mutex<ModManagerState>>,
    quick_play_override: Option<QuickPlayTarget>,
) {
    trigger_launch_flow_with_options(w, state_launch, quick_play_override, None);
}

fn trigger_launch_flow_with_options(
    w: &DeostoneWindow,
    state_launch: &Arc<Mutex<ModManagerState>>,
    quick_play_override: Option<QuickPlayTarget>,
    account_override: Option<SavedAccount>,
) {
    w.set_has_offline_fallback(false);
    let active_account = account_override.unwrap_or_else(|| {
        state_launch
            .lock()
            .ok()
            .and_then(|g| g.accounts.active_account().cloned())
            .unwrap_or_else(|| SavedAccount::offline("Player"))
    });
    if active_account.username.trim().is_empty() {
        w.set_status_text(SharedString::from("Select or add an account before launching."));
        w.set_is_error(true);
        return;
    }

    if let Ok(layout) = DataLayout::resolve(None) {
        let hw = probe_system();
        if let Some(gl) =
            probe_graphics_cached(&layout, &hw, env::current_exe().ok().as_deref())
        {
            if !gl.accelerated {
                let msg = remediation_message_for_gl_probe(&gl);
                w.set_has_crash_banner(true);
                w.set_has_vulkan_crash(false);
                w.set_crash_banner_text(SharedString::from(msg.clone()));
                w.set_status_text(SharedString::from(msg));
                w.set_is_error(true);
                return;
            }
        }
    }

    persist_window_config(w);

    let Some(active_inst) = state_launch
        .lock()
        .ok()
        .filter(|g| g.has_active_instance())
        .map(|g| g.active_instance.clone())
    else {
        w.set_new_instance_error(SharedString::from(""));
        w.set_show_new_instance_modal(true);
        return;
    };

    let profile = if w.get_use_performance_profile() {
        LaunchProfileKind::Performance
    } else {
        LaunchProfileKind::Vanilla
    };
    let gc = if w.get_use_zgc() && w.get_zgc_eligible() {
        Some(GcKind::GenZGC)
    } else {
        Some(GcKind::G1GC)
    };
    let mods = ModSelection {
        sarcio: w.get_enable_sarcio(),
        dynamic_fps: w.get_enable_dynamic_fps(),
        spark: w.get_enable_spark(),
    };

    w.set_is_launching(true);
    w.set_is_error(false);
    w.set_has_crash_banner(false);
    w.set_has_vulkan_crash(false);
    w.set_progress_value(0.02);
    w.set_status_text(SharedString::from(format!(
        "Preparing {} ({})...",
        active_inst.name, active_inst.mc_version
    )));

    let ui_weak = w.as_weak();
    let state_bg = Arc::clone(state_launch);
    thread::spawn(move || {
        let progress_weak = ui_weak.clone();
        let progress_cb: ProgressCallback = Arc::new(move |event| {
            let (text, frac) = format_progress_event(&event);
            let weak_inner = progress_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak_inner.upgrade() {
                    ui.set_status_text(SharedString::from(text));
                    ui.set_progress_value(frac);
                }
            });
        });

        let resolved_account = if active_account.kind == AccountKind::Microsoft {
            let auth_weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = auth_weak.upgrade() {
                    ui.set_status_text(SharedString::from("Refreshing Microsoft session..."));
                }
            });
            match DataLayout::resolve(None) {
                Ok(layout) => {
                    let cfg = load_config(&layout);
                    match ensure_valid_minecraft_session_with_offline_fallback_blocking(
                        &layout,
                        &cfg,
                        &active_account,
                    ) {
                        Ok(AuthRefreshOutcome::Valid(acc)) => {
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.accounts = load_accounts(&layout);
                            }
                            let ui_acc = ui_weak.clone();
                            let state_acc = Arc::clone(&state_bg);
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_acc.upgrade() {
                                    apply_accounts_to_window(&ui, &state_acc);
                                }
                            });
                            acc
                        }
                        Ok(AuthRefreshOutcome::OfflineFallbackAvailable {
                            cached_offline,
                            reason: _,
                        }) => {
                            let uname = cached_offline.username.clone();
                            if let Ok(mut guard) = state_bg.lock() {
                                guard.pending_offline_fallback = Some(cached_offline);
                            }
                            let ui_fb = ui_weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_fb.upgrade() {
                                    ui.set_is_launching(false);
                                    ui.set_is_error(false);
                                    ui.set_progress_value(0.0);
                                    ui.set_has_offline_fallback(true);
                                    ui.set_offline_fallback_text(SharedString::from(format!(
                                        "Auth servers unreachable — launch offline as '{uname}'?"
                                    )));
                                    ui.set_status_text(SharedString::from(
                                        "Auth servers unreachable. Offline fallback available.",
                                    ));
                                }
                            });
                            return;
                        }
                        Err(err) => {
                            let err_msg = err.to_string();
                            let ui_err = ui_weak.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_err.upgrade() {
                                    ui.set_is_launching(false);
                                    ui.set_is_error(true);
                                    ui.set_progress_value(0.0);
                                    ui.set_status_text(SharedString::from(err_msg));
                                }
                            });
                            return;
                        }
                    }
                }
                Err(err) => {
                    let err_msg = err.to_string();
                    let ui_err = ui_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_err.upgrade() {
                            ui.set_is_launching(false);
                            ui.set_is_error(true);
                            ui.set_progress_value(0.0);
                            ui.set_status_text(SharedString::from(err_msg));
                        }
                    });
                    return;
                }
            }
        } else {
            active_account
        };

        let (quick_play_server, quick_play_world) = match quick_play_override {
            Some(QuickPlayTarget::Singleplayer { folder }) => (None, Some(folder)),
            Some(QuickPlayTarget::Multiplayer { address }) => (Some(address), None),
            None => (active_inst.quick_play_server, None),
        };

        let req = LaunchRequest {
            version: active_inst.mc_version,
            username: resolved_account.username,
            uuid: Some(resolved_account.uuid),
            access_token: if resolved_account.kind == AccountKind::Microsoft {
                resolved_account.mc_access_token
            } else {
                None
            },
            user_type: Some(
                if resolved_account.kind == AccountKind::Microsoft {
                    "msa"
                } else {
                    "legacy"
                }
                .to_string(),
            ),
            profile,
            loader: Some(active_inst.loader),
            loader_version: active_inst.loader_version,
            gc,
            mods,
            rescue: false,
            force_opengl: active_inst.force_opengl,
            quick_play_server,
            quick_play_world,
            instance: Some(active_inst.id),
            data_dir: None,
            java_path: None,
            dry_run: false,
        };

        match prepare_launch_spec_blocking(req, Some(progress_cb)) {
            Ok(spec) => {
                let spec_path =
                    env::temp_dir().join(format!("deostone-spec-{}.json", Uuid::new_v4()));

                let write_res = serde_json::to_vec(&spec)
                    .map_err(|e| format!("failed to serialize launch spec: {e}"))
                    .and_then(|bytes| {
                        fs::write(&spec_path, bytes)
                            .map_err(|e| format!("failed to write {}: {e}", spec_path.display()))
                    })
                    .and_then(|()| {
                        let exe = env::current_exe()
                            .map_err(|e| format!("failed to locate current executable: {e}"))?;
                        let mut cmd = Command::new(&exe);
                        if let Some(exe_dir) = exe.parent() {
                            cmd.current_dir(exe_dir);
                        }
                        cmd.arg("--supervise")
                            .arg(&spec_path)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null());
                        #[cfg(windows)]
                        {
                            use std::os::windows::process::CommandExt;
                            cmd.creation_flags(0x0800_0000);
                        }
                        cmd.spawn()
                            .map_err(|e| format!("failed to spawn supervisor: {e}"))?;
                        Ok(())
                    });

                match write_res {
                    Ok(()) => {
                        let weak_exit = ui_weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_exit.upgrade() {
                                ui.set_progress_value(1.0);
                                ui.set_status_text(SharedString::from(
                                    "Handing off to supervisor...",
                                ));
                            }
                            // Exit GUI immediately so OS reclaims 100% of GUI RAM/VRAM.
                            std::process::exit(0);
                        });
                    }
                    Err(err) => {
                        let _ = fs::remove_file(&spec_path);
                        report_gui_error(&ui_weak, err);
                    }
                }
            }
            Err(err) => {
                let msg = err.to_string();
                if matches!(err, deostone_launch::LaunchError::SecurityAlert { .. }) {
                    let weak_alert = ui_weak.clone();
                    let alert_msg = msg.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_alert.upgrade() {
                            ui.set_has_crash_banner(true);
                            ui.set_has_vulkan_crash(false);
                            ui.set_crash_banner_text(SharedString::from(alert_msg));
                        }
                    });
                }
                report_gui_error(&ui_weak, msg);
            }
        }
    });
}

fn report_gui_error(ui_weak: &slint::Weak<DeostoneWindow>, msg: String) {
    let weak = ui_weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_is_launching(false);
            ui.set_is_error(true);
            ui.set_status_text(SharedString::from(msg));
        }
    });
}

fn open_path_native(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        Command::new("explorer").arg(dir).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(dir).spawn()?;
        Ok(())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        spawn_xdg_open_sanitized(dir.as_os_str())
    }
}

fn open_file_in_editor(file: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(file).spawn()?;
        Ok(())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        spawn_xdg_open_sanitized(file.as_os_str())
    }
}

/// Generates a crisp 64x64 RGBA faceted diamond emblem in `#C93B3B` and `#EAEAEA`
/// on a true `alpha = 0` transparent background (matching `assets/deostone.png` / `.ico`).
fn build_geometric_window_icon() -> Image {
    let size = 64usize;
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(size as u32, size as u32);
    let slice = pixels.make_mut_slice();

    let center = (size as f32 - 1.0) * 0.5;
    let inv = 1.0 / (size as f32 * 0.5);
    let radius = 0.88f32;
    let aa = 1.5 * inv;

    for y in 0..size {
        let ny = (y as f32 - center) * inv;
        for x in 0..size {
            let nx = (x as f32 - center) * inv;
            let d1 = (nx.abs() + ny.abs() - radius) * std::f32::consts::FRAC_1_SQRT_2;
            let d2 = nx.abs().max(ny.abs()) - radius * 0.72;
            let sdf = d1.max(d2);

            if sdf >= aa {
                slice[y * size + x] = Rgba8Pixel::new(0, 0, 0, 0);
                continue;
            }

            let alpha = ((aa - sdf) / (2.0 * aa)).clamp(0.0, 1.0);
            let a_u8 = (alpha * 255.0).round() as u8;
            let core_d = nx.abs() + ny.abs();

            let (r, g, b) = if sdf > -0.075 || core_d < 0.30 {
                (234u8, 234u8, 234u8) // #EAEAEA bevel & core facet
            } else if nx + ny < -0.04 {
                (217u8, 72u8, 72u8) // #D94848 lit crimson facet
            } else if nx - ny < 0.0 {
                (201u8, 59u8, 59u8) // #C93B3B primary crimson facet
            } else {
                (145u8, 36u8, 36u8) // #912424 shaded crimson facet
            };

            slice[y * size + x] = Rgba8Pixel::new(r, g, b, a_u8);
        }
    }

    Image::from_rgba8(pixels)
}

fn format_hardware_summary(hw: &HardwareProfile) -> String {
    let cpu_short = shorten_cpu_brand(&hw.cpu_brand);
    let gpu_short = hw
        .primary_gpu
        .as_ref()
        .map(|g| shorten_gpu_name(&g.name))
        .unwrap_or_else(|| "No GPU".to_string());
    let ram_gb = ((hw.usable_ram_mb as f64) / 1024.0).round().max(1.0) as u64;
    format!(
        "{cpu_short} ({}c) | {gpu_short} | {ram_gb} GB",
        hw.physical_cores
    )
}

fn shorten_cpu_brand(brand: &str) -> String {
    let mut s = brand.replace("(R)", "").replace("(TM)", "");

    for noise in [
        "Six-Core Processor",
        "Eight-Core Processor",
        "Quad-Core Processor",
        "12-Core Processor",
        "16-Core Processor",
        "with Radeon Graphics",
        "Processor",
        "CPU",
        "AMD ",
        "Intel ",
        "Core ",
    ] {
        s = s.replace(noise, "");
    }
    if let Some(idx) = s.find('@') {
        s.truncate(idx);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten_gpu_name(name: &str) -> String {
    let mut s = name
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("NVIDIA GeForce ", "")
        .replace("NVIDIA ", "")
        .replace("AMD Radeon ", "")
        .replace("Intel ", "");

    if s.contains("Iris") || s.contains("UHD") || s.contains("HD Graphics") {
        s = s.replace(" Graphics", "");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg_attr(not(test), allow(dead_code))]
fn format_timings_readout(t: &LaunchTimings) -> String {
    format!(
        "manifest: {}ms | runtime: {}ms | libs: {}ms | assets: {}ms | mods: {}ms | total: {}ms",
        t.manifest_ms, t.runtime_ms, t.libraries_ms, t.assets_ms, t.mods_ms, t.total_prepare_ms
    )
}

#[derive(Clone)]
struct CachedScreenshot {
    filename: String,
    path: String,
    size_text: String,
    timestamp: String,
}

const EMBEDDED_DEOSTONE_PNG: &[u8] = include_bytes!("../assets/deostone.png");

fn format_desktop_exec_path(exe_path: &Path) -> String {
    let raw = exe_path.to_string_lossy();
    let needs_quotes = raw.chars().any(|c| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | '$' | '`' | ';' | '&' | '|' | '<' | '>' | '(' | ')')
    });
    if needs_quotes {
        let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        raw.into_owned()
    }
}

fn render_linux_desktop_entry(exe_path: &Path) -> String {
    let exec = format_desktop_exec_path(exe_path);
    format!(
        "[Desktop Entry]\n\
         Name=Deostone\n\
         Exec={exec}\n\
         Icon=deostone-gui\n\
         Type=Application\n\
         Categories=Game;\n\
         StartupWMClass=deostone-gui\n"
    )
}

fn install_linux_desktop_integration_in_dir(
    data_home: &Path,
    exe_path: &Path,
) -> std::io::Result<()> {
    let icon_path = data_home
        .join("icons")
        .join("hicolor")
        .join("256x256")
        .join("apps")
        .join("deostone-gui.png");
    if let Some(parent) = icon_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let needs_icon_write = fs::read(&icon_path)
        .map(|existing| existing != EMBEDDED_DEOSTONE_PNG)
        .unwrap_or(true);
    if needs_icon_write {
        fs::write(&icon_path, EMBEDDED_DEOSTONE_PNG)?;
    }

    let desktop_path = data_home.join("applications").join("deostone-gui.desktop");
    if let Some(parent) = desktop_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let desktop_content = render_linux_desktop_entry(exe_path);
    let needs_desktop_write = fs::read_to_string(&desktop_path)
        .map(|existing| existing != desktop_content)
        .unwrap_or(true);
    if needs_desktop_write {
        fs::write(&desktop_path, desktop_content)?;
    }

    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn linux_xdg_app_id_for_flatpak(is_flatpak: bool) -> &'static str {
    if is_flatpak {
        "io.github.x7ssss.Deostone"
    } else {
        "deostone-gui"
    }
}

#[cfg(target_os = "linux")]
fn is_flatpak_sandbox() -> bool {
    Path::new("/.flatpak-info").exists()
}

#[cfg(target_os = "linux")]
fn linux_xdg_app_id() -> &'static str {
    linux_xdg_app_id_for_flatpak(is_flatpak_sandbox())
}

#[cfg(target_os = "linux")]
fn ensure_linux_desktop_integration(portable: bool) {
    if portable || is_flatpak_sandbox() {
        return;
    }
    let Ok(exe_path) = env::current_exe() else {
        return;
    };
    if exe_path
        .parent()
        .is_some_and(|dir| dir.join(PORTABLE_MARKER_FILE).exists())
    {
        return;
    }
    let Some(data_home) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| PathBuf::from(home).join(".local").join("share"))
        })
    else {
        return;
    };
    let _ = install_linux_desktop_integration_in_dir(&data_home, &exe_path);
}

fn empty_placeholder_instance() -> InstanceMetadata {
    InstanceMetadata {
        id: String::new(),
        name: String::new(),
        mc_version: String::new(),
        loader: ModLoader::Vanilla,
        loader_version: None,
        profile_preset: LaunchProfileKind::Performance,
        force_opengl: false,
        graphics_api_override: GraphicsApiOverride::Auto,
        quick_play_server: None,
        playtime_secs: 0,
        locked_mods: Vec::new(),
        update_channel: UpdateChannel::Release,
        bundle_deostone_client: false,
        compact_object_headers: true,
        force_x11: false,
        alsoft_driver: AlsoftDriver::Auto,
        gpu_preference: None,
        hardware_tuned: false,
        sync_opt_out: false,
        use_shared_pools: true,
        heap_override_mb: None,
        auto_backup_worlds: false,
        max_backups_per_world: DEFAULT_MAX_BACKUPS_PER_WORLD,
        max_backup_bytes: DEFAULT_MAX_BACKUP_BYTES,
        skin_id: None,
        cape_id: None,
        remote_pack_url: None,
        last_synced_pack_version: None,
        created_at: String::new(),
    }
}

fn select_initial_active_instance(
    instances: &[InstanceMetadata],
    crash_instance: Option<&str>,
    reopen_instance: Option<&str>,
    saved_selected_id: Option<&str>,
) -> Option<InstanceMetadata> {
    crash_instance
        .or(reopen_instance)
        .and_then(|id| instances.iter().find(|i| i.id == id))
        .or_else(|| {
            saved_selected_id.and_then(|id| instances.iter().find(|i| i.id == id))
        })
        .or_else(|| instances.first())
        .cloned()
}

struct ModManagerState {
    mods_dir: PathBuf,
    content_kind: ContentKind,
    active_instance: InstanceMetadata,
    instances: Vec<InstanceMetadata>,
    accounts: AccountsStore,
    installed: Vec<InstalledMod>,
    updates: BTreeMap<String, ModUpdateInfo>,
    mod_provider: i32,
    search_hits: Vec<ModrinthSearchHit>,
    cf_search_hits: Vec<CurseForgeSearchMod>,
    cf_download_cancel: Option<Arc<AtomicBool>>,
    installing_ids: HashSet<String>,
    installed_project_ids: HashSet<String>,
    content_cache: HashMap<(String, ContentKind), Vec<InstalledMod>>,
    screenshots_cache: HashMap<String, Vec<CachedScreenshot>>,
    backup_status_cache: HashMap<String, String>,
    pending_migration_plan: Option<MigrationPlan>,
    vram_tier: VramTier,
    collapse_libraries: bool,
    library_mods: HashSet<String>,
    mod_id_map: HashMap<String, String>,
    origin_filter: i32,
    pending_offline_fallback: Option<SavedAccount>,
    detected_gpus: Vec<DetectedLinuxGpu>,
}

impl ModManagerState {
    fn new(
        mods_dir: PathBuf,
        active_instance: InstanceMetadata,
        instances: Vec<InstanceMetadata>,
        accounts: AccountsStore,
        vram_tier: VramTier,
    ) -> Self {
        Self {
            mods_dir,
            content_kind: ContentKind::Mod,
            active_instance,
            instances,
            accounts,
            installed: Vec::new(),
            updates: BTreeMap::new(),
            mod_provider: 0,
            search_hits: Vec::new(),
            cf_search_hits: Vec::new(),
            cf_download_cancel: None,
            installing_ids: HashSet::new(),
            installed_project_ids: HashSet::new(),
            content_cache: HashMap::new(),
            screenshots_cache: HashMap::new(),
            backup_status_cache: HashMap::new(),
            pending_migration_plan: None,
            vram_tier,
            collapse_libraries: true,
            library_mods: HashSet::new(),
            mod_id_map: HashMap::new(),
            origin_filter: 0,
            pending_offline_fallback: None,
            detected_gpus: enumerate_linux_gpus(),
        }
    }

    fn has_active_instance(&self) -> bool {
        !self.instances.is_empty() && !self.active_instance.id.is_empty()
    }

    fn invalidate_instance_cache(&mut self, instance_id: &str) {
        self.content_cache.retain(|(id, _), _| id != instance_id);
        self.screenshots_cache.remove(instance_id);
        self.backup_status_cache.remove(instance_id);
    }

    fn active_instance_dir(&self) -> PathBuf {
        self.mods_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.mods_dir.clone())
    }

    fn active_content_dir(&self) -> PathBuf {
        self.content_kind.dir_in_instance(&self.active_instance_dir())
    }
}

fn apply_selected_instance_to_window(w: &DeostoneWindow, guard: &ModManagerState) {
    let has_inst = guard.has_active_instance();
    w.set_has_instances(has_inst);
    if !has_inst {
        w.set_selected_instance_id(SharedString::from(""));
        w.set_selected_instance_name(SharedString::from(""));
        w.set_selected_instance_version(SharedString::from(""));
        w.set_selected_instance_loader(SharedString::from(""));
        w.set_manage_graphics_api(SharedString::from("Auto"));
        w.set_manage_quick_play_server(SharedString::from(""));
        w.set_manage_playtime_text(SharedString::from("0m"));
        w.set_manage_backup_status(SharedString::from(""));
        w.set_manage_show_graphics_api(false);
        w.set_manage_show_optifine_slot(false);
        w.set_show_bundle_deostone_client(false);
        w.set_bundle_deostone_client(false);
        w.set_remote_pack_url(SharedString::from(""));
        w.set_remote_pack_last_version(SharedString::from(""));
        w.set_remote_pack_status(SharedString::from(""));
        w.set_retune_status(SharedString::from(""));
        w.set_bisect_active(false);
        w.set_quick_play_has_resume(false);
        w.set_quick_play_resume_label(SharedString::from(""));
        w.set_quick_play_resume_target_id(SharedString::from(""));
        w.set_quick_play_resume_is_world(false);
        w.set_quick_play_worlds(ModelRc::new(VecModel::<GuiQuickPlayItem>::default()));
        w.set_quick_play_servers(ModelRc::new(VecModel::<GuiQuickPlayItem>::default()));
        w.set_installed_mods(ModelRc::new(VecModel::<GuiInstalledMod>::default()));
        w.set_screenshots_list(ModelRc::new(VecModel::<GuiScreenshot>::default()));
        w.set_show_manage_instance_modal(false);
        w.set_show_upgrade_modal(false);
        w.set_show_import_world_modal(false);
        w.set_show_worlds_inspector_modal(false);
        if w.get_active_tab() == 1 || w.get_active_tab() == 2 {
            w.set_active_tab(0);
        }
        return;
    }

    w.set_selected_instance_id(SharedString::from(guard.active_instance.id.clone()));
    w.set_selected_instance_name(SharedString::from(guard.active_instance.name.clone()));
    w.set_selected_instance_version(SharedString::from(guard.active_instance.mc_version.clone()));
    w.set_selected_instance_loader(SharedString::from(guard.active_instance.loader.as_str()));
    w.set_manage_graphics_api(SharedString::from(
        guard.active_instance.graphics_api_override.as_str(),
    ));
    w.set_manage_quick_play_server(SharedString::from(
        guard
            .active_instance
            .quick_play_server
            .as_deref()
            .unwrap_or(""),
    ));
    w.set_manage_playtime_text(SharedString::from(format_playtime(
        guard.active_instance.playtime_secs,
    )));
    w.set_manage_show_graphics_api(
        parse_mc_26_minor(&guard.active_instance.mc_version).is_some_and(|m| m >= 2),
    );
    w.set_manage_show_optifine_slot(is_legacy_optifine_eligible(
        &guard.active_instance.mc_version,
        guard.active_instance.loader,
    ));
    w.set_mod_update_channel(SharedString::from(
        guard.active_instance.update_channel.as_str(),
    ));
    let show_bundle = supports_bundled_deostone_client(
        &guard.active_instance.mc_version,
        guard.active_instance.loader,
    );
    w.set_show_bundle_deostone_client(show_bundle);
    w.set_bundle_deostone_client(show_bundle && guard.active_instance.bundle_deostone_client);
    w.set_remote_pack_url(SharedString::from(
        guard
            .active_instance
            .remote_pack_url
            .as_deref()
            .unwrap_or(""),
    ));
    w.set_remote_pack_last_version(SharedString::from(
        guard
            .active_instance
            .last_synced_pack_version
            .as_deref()
            .unwrap_or(""),
    ));
    w.set_remote_pack_status(SharedString::from(""));
    w.set_compact_object_headers(guard.active_instance.compact_object_headers);
    w.set_force_x11(guard.active_instance.force_x11);
    w.set_alsoft_driver(SharedString::from(guard.active_instance.alsoft_driver.as_str()));
    let gpu_pref_str = guard
        .active_instance
        .gpu_preference
        .as_deref()
        .unwrap_or("Auto");
    w.set_gpu_preference(SharedString::from(gpu_pref_str));
    w.set_gpu_preference_label(SharedString::from(gpu_preference_label(
        &guard.detected_gpus,
        guard.active_instance.gpu_preference.as_deref(),
    )));
    w.set_gpu_dropdown_open(false);
    w.set_instance_sync_enabled(!guard.active_instance.sync_opt_out);
    w.set_instance_use_shared_pools(guard.active_instance.use_shared_pools);
    w.set_auto_backup_worlds(guard.active_instance.auto_backup_worlds);
    if w.get_sync_seed_instance_id().is_empty() {
        w.set_sync_seed_instance_id(SharedString::from(guard.active_instance.id.as_str()));
    }
    w.set_retune_status(SharedString::from(""));
    refresh_quick_play_and_world_backups_ui(w, &guard.active_instance);
    refresh_skin_and_cape_ui(w, &guard.active_instance);
    refresh_low_vram_warning(w, guard);
}

fn gpu_preference_label(gpus: &[DetectedLinuxGpu], pref: Option<&str>) -> String {
    let Some(slot) = pref
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    else {
        return "Auto (System Default)".to_string();
    };
    gpus.iter()
        .find(|g| g.pci_slot.eq_ignore_ascii_case(slot))
        .map(|g| g.label.clone())
        .unwrap_or_else(|| format!("Custom ({slot})"))
}

fn skin_preview_to_slint_image(preview: &SkinPreviewRgba) -> Image {
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&preview.rgba, preview.width, preview.height);
    Image::from_rgba8(buffer)
}

fn refresh_skin_and_cape_ui(w: &DeostoneWindow, instance: &InstanceMetadata) {
    let Ok(layout) = DataLayout::resolve(None) else {
        let placeholder = render_default_skin_placeholder_rgba(4);
        w.set_skin_preview_image(skin_preview_to_slint_image(&placeholder));
        return;
    };

    let selected_skin_id = instance.skin_id.as_deref().unwrap_or("");
    let skin_index = load_skin_index(&layout.root);

    let mut skin_options = Vec::with_capacity(skin_index.skins.len() + 1);
    skin_options.push(GuiSkinOption {
        id: SharedString::from(""),
        name: SharedString::from("Account Default"),
        variant: SharedString::from(""),
        selected: selected_skin_id.is_empty(),
    });

    let mut selected_entry = None;
    for entry in &skin_index.skins {
        let is_selected = entry.id == selected_skin_id;
        if is_selected {
            selected_entry = Some(entry.clone());
        }
        skin_options.push(GuiSkinOption {
            id: SharedString::from(entry.id.as_str()),
            name: SharedString::from(entry.name.as_str()),
            variant: SharedString::from(entry.variant.as_str()),
            selected: is_selected,
        });
    }

    w.set_skin_options(ModelRc::new(VecModel::from(skin_options)));
    if let Some(entry) = selected_entry {
        w.set_selected_skin_id(SharedString::from(entry.id.as_str()));
        w.set_selected_skin_name(SharedString::from(entry.name.as_str()));
        w.set_import_skin_variant(SharedString::from(entry.variant.as_str()));
        let preview = render_saved_skin_preview_2d_rgba(&layout.root, &entry, 4)
            .unwrap_or_else(|_| render_default_skin_placeholder_rgba(4));
        w.set_skin_preview_image(skin_preview_to_slint_image(&preview));
    } else {
        w.set_selected_skin_id(SharedString::from(""));
        w.set_selected_skin_name(SharedString::from("Account Default"));
        let placeholder = render_default_skin_placeholder_rgba(4);
        w.set_skin_preview_image(skin_preview_to_slint_image(&placeholder));
    }

    let selected_cape_id = instance.cape_id.as_deref().unwrap_or("");
    w.set_selected_cape_id(SharedString::from(selected_cape_id));

    let mut cape_options = vec![
        GuiCapeOption {
            id: SharedString::from(""),
            label: SharedString::from("Default (keep account cape)"),
            selected: selected_cape_id.is_empty(),
        },
        GuiCapeOption {
            id: SharedString::from(CAPE_HIDDEN_SENTINEL),
            label: SharedString::from("Hidden (no cape)"),
            selected: selected_cape_id.eq_ignore_ascii_case(CAPE_HIDDEN_SENTINEL),
        },
    ];

    let accounts = load_accounts(&layout);
    if let Some(acc) = accounts.active_account() {
        if acc.kind == AccountKind::Microsoft {
            let cache_store = load_skin_profile_cache(&layout.root);
            let norm_uuid = normalize_account_uuid(&acc.uuid);
            if let Some(profile) = cache_store.accounts.get(&norm_uuid) {
                for cape in &profile.capes {
                    let label = if cape.alias.trim().is_empty() {
                        cape.id.clone()
                    } else {
                        cape.alias.clone()
                    };
                    cape_options.push(GuiCapeOption {
                        id: SharedString::from(cape.id.as_str()),
                        label: SharedString::from(label),
                        selected: selected_cape_id.eq_ignore_ascii_case(&cape.id),
                    });
                }
            }
        }
    }

    w.set_cape_options(ModelRc::new(VecModel::from(cape_options)));
}

fn format_world_backup_stats_text(count: usize, total_bytes: u64) -> String {
    if count == 0 {
        "No world backups yet".to_string()
    } else {
        let noun = if count == 1 { "backup" } else { "backups" };
        format!("{count} {noun} ({})", format_backup_bytes(total_bytes))
    }
}

fn apply_bisect_state_to_window(
    w: &DeostoneWindow,
    state: Option<&deostone_launch::BisectState>,
) {
    let Some(bs) = state else {
        w.set_bisect_active(false);
        w.set_bisect_isolated(false);
        w.set_bisect_header_text(SharedString::from(""));
        w.set_bisect_detail_text(SharedString::from(""));
        return;
    };
    w.set_bisect_active(true);
    match &bs.phase {
        BisectPhase::Testing => {
            w.set_bisect_isolated(false);
            let left = bs.suspects_remaining();
            let noun = if left == 1 { "suspect" } else { "suspects" };
            w.set_bisect_header_text(SharedString::from(format!(
                "Round {} · {left} {noun} left",
                bs.round
            )));
            w.set_bisect_detail_text(SharedString::from(format!(
                "Pass {} · {} enabled",
                bs.pass,
                bs.closure_enabled.len()
            )));
        }
        BisectPhase::Isolated { culprit } => {
            w.set_bisect_isolated(true);
            w.set_bisect_header_text(SharedString::from(format!(
                "Culprit isolated: {}",
                clean_mod_display_name(culprit)
            )));
            w.set_bisect_detail_text(SharedString::from(format!("Pass {}", bs.pass)));
        }
        BisectPhase::NoCulpritFound => {
            w.set_bisect_isolated(true);
            w.set_bisect_header_text(SharedString::from(
                "No single culprit found among unlocked suspects.",
            ));
            w.set_bisect_detail_text(SharedString::from(""));
        }
    }
}

fn handle_bisect_step(
    weak: &slint::Weak<DeostoneWindow>,
    state: &Arc<Mutex<ModManagerState>>,
    rt: &Arc<tokio::runtime::Runtime>,
    outcome: BisectOutcome,
) {
    let Some(w) = weak.upgrade() else {
        return;
    };
    let (inst_dir, inst_id) = match state.lock() {
        Ok(g) => (g.active_instance_dir(), g.active_instance.id.clone()),
        Err(_) => return,
    };
    match record_bisect_result(&inst_dir, outcome) {
        Ok(bs) => {
            if let Ok(mut g) = state.lock() {
                g.content_cache.remove(&(inst_id, ContentKind::Mod));
            }
            apply_bisect_state_to_window(&w, Some(&bs));
            refresh_mods_ui_async(&w, state, rt, true);
            if matches!(bs.phase, BisectPhase::Testing) {
                w.set_is_error(false);
                w.set_status_text(SharedString::from(format!(
                    "Bisect Round {} · {} suspects left. Launching...",
                    bs.round,
                    bs.suspects_remaining()
                )));
                trigger_launch_flow(&w, state);
            } else if let BisectPhase::Isolated { ref culprit } = bs.phase {
                w.set_is_error(false);
                w.set_status_text(SharedString::from(format!(
                    "Culprit isolated: {}. Choose how to finish above.",
                    clean_mod_display_name(culprit)
                )));
            }
        }
        Err(err) => {
            w.set_is_error(true);
            w.set_status_text(SharedString::from(format!("Bisect step failed: {err}")));
        }
    }
}

fn refresh_host_ram_warning_ui(
    w: &DeostoneWindow,
    layout: &DataLayout,
    inst: &InstanceMetadata,
) {
    let profile_kind = if w.get_use_performance_profile() {
        LaunchProfileKind::Performance
    } else {
        LaunchProfileKind::Vanilla
    };
    let check = check_instance_ram_safety(layout, &inst.id, profile_kind, w.get_use_zgc());
    w.set_has_ram_warning(check.is_low_ram);
    w.set_ram_safe_clamp_mb(check.safe_clamp_mb as i32);
    w.set_ram_warning_text(SharedString::from(
        check.warning_message.unwrap_or_default(),
    ));
}

fn refresh_quick_play_and_world_backups_ui(w: &DeostoneWindow, inst: &InstanceMetadata) {
    let sp_supported = supports_singleplayer_quick_play(&inst.mc_version);
    w.set_quick_play_sp_supported(sp_supported);

    let Ok(layout) = DataLayout::resolve(None) else {
        w.set_quick_play_has_resume(false);
        w.set_quick_play_worlds(ModelRc::new(VecModel::<GuiQuickPlayItem>::default()));
        w.set_quick_play_servers(ModelRc::new(VecModel::<GuiQuickPlayItem>::default()));
        w.set_world_backup_status(SharedString::from("No world backups yet"));
        apply_bisect_state_to_window(w, None);
        w.set_has_ram_warning(false);
        return;
    };

    let inst_dir = inst.instance_dir(&layout);
    let bisect_state = load_bisect_state(&inst_dir);
    apply_bisect_state_to_window(w, bisect_state.as_ref());
    refresh_host_ram_warning_ui(w, &layout, inst);

    let targets = enumerate_quick_play_targets(&inst_dir);

    if let Some(resume) = targets.resume_last {
        let (is_world, target_id) = match resume.target {
            QuickPlayTarget::Singleplayer { folder } => (true, folder),
            QuickPlayTarget::Multiplayer { address } => (false, address),
        };
        w.set_quick_play_has_resume(true);
        w.set_quick_play_resume_label(SharedString::from(resume.display_name));
        w.set_quick_play_resume_target_id(SharedString::from(target_id));
        w.set_quick_play_resume_is_world(is_world);
    } else {
        w.set_quick_play_has_resume(false);
        w.set_quick_play_resume_label(SharedString::from(""));
        w.set_quick_play_resume_target_id(SharedString::from(""));
        w.set_quick_play_resume_is_world(false);
    }

    let world_items: Vec<GuiQuickPlayItem> = targets
        .worlds
        .into_iter()
        .take(4)
        .map(|world| GuiQuickPlayItem {
            label: SharedString::from(world.level_name),
            target_id: SharedString::from(world.folder_name),
            is_world: true,
            sublabel: SharedString::from(""),
        })
        .collect();
    w.set_quick_play_worlds(ModelRc::new(VecModel::from(world_items)));

    let server_items: Vec<GuiQuickPlayItem> = targets
        .servers
        .into_iter()
        .take(4)
        .map(|srv| GuiQuickPlayItem {
            label: SharedString::from(srv.name),
            target_id: SharedString::from(srv.address),
            is_world: false,
            sublabel: SharedString::from(""),
        })
        .collect();
    w.set_quick_play_servers(ModelRc::new(VecModel::from(server_items)));

    let stats = world_backup_stats(&inst_dir);
    w.set_world_backup_status(SharedString::from(format_world_backup_stats_text(
        stats.backup_count,
        stats.total_bytes,
    )));
}

fn sync_new_instance_loaders_for_window(
    w: &DeostoneWindow,
    mc_ver: &str,
    prefer_recommended: bool,
) {
    let allowed = available_loaders_for_version(mc_ver);
    let labels: Vec<SharedString> =
        allowed.iter().map(|l| SharedString::from(l.as_str())).collect();
    w.set_new_instance_loaders(ModelRc::new(VecModel::from(labels.clone())));
    let current = w.get_new_instance_loader();
    let is_perf = w.get_new_instance_perf();
    let rec = recommended_loader_for_version(mc_ver);
    let should_pick_rec = !labels.iter().any(|l| l == &current)
        || (prefer_recommended && is_perf && current.as_str() == "Vanilla")
        || (is_perf && rec == ModLoader::Ornithe && current.as_str() != "Ornithe" && !labels.iter().any(|l| l == &current));
    if should_pick_rec {
        w.set_new_instance_loader(SharedString::from(rec.as_str()));
    }
}

fn apply_quick_pick_versions_to_window(
    w: &DeostoneWindow,
    versions: &[String],
    update_default_version: bool,
) {
    if versions.is_empty() {
        return;
    }
    let labels: Vec<SharedString> = versions.iter().map(|v| SharedString::from(v.as_str())).collect();
    w.set_new_instance_quick_versions(ModelRc::new(VecModel::from(labels)));
    if update_default_version {
        let default_ver = versions[0].as_str();
        w.set_new_instance_version(SharedString::from(default_ver));
        sync_new_instance_loaders_for_window(w, default_ver, true);
    }
}

const VRAM_WARNING_2GB_MSG: &str = "<=2GB VRAM detected: high OOM risk with shaders or Vulkan — keep render distance low.";
const VRAM_WARNING_4GB_MSG: &str = "<=4GB VRAM detected: avoid heavy shader packs to prevent VRAM exhaustion.";
const VRAM_WARNING_6GB_MSG: &str = "<=6GB VRAM + Vulkan shaders: close GPU-accelerated apps (browsers, overlays) to prevent TDR/driver resets.";

fn vram_warning_message_for_tier(
    tier: VramTier,
    is_26_3_plus: bool,
    using_vulkan: bool,
    vulkan_shaders_active: bool,
) -> Option<&'static str> {
    match tier {
        VramTier::UltraLow2Gb => Some(VRAM_WARNING_2GB_MSG),
        VramTier::Low4Gb => Some(VRAM_WARNING_4GB_MSG),
        VramTier::Mid6Gb => {
            if is_26_3_plus && using_vulkan && vulkan_shaders_active {
                Some(VRAM_WARNING_6GB_MSG)
            } else {
                None
            }
        }
        VramTier::High8GbPlus => None,
    }
}

fn refresh_low_vram_warning(w: &DeostoneWindow, guard: &ModManagerState) {
    let is_26_3_plus = parse_mc_26_minor(&guard.active_instance.mc_version).is_some_and(|m| m >= 3);
    let using_vulkan = guard.active_instance.graphics_api_override != GraphicsApiOverride::OpenGL
        && !guard.active_instance.force_opengl;
    let shaders_active = if guard.vram_tier == VramTier::Mid6Gb && is_26_3_plus && using_vulkan {
        detect_vulkan_shaders_active(&guard.active_instance_dir())
    } else {
        false
    };
    let warning = vram_warning_message_for_tier(
        guard.vram_tier,
        is_26_3_plus,
        using_vulkan,
        shaders_active,
    );
    w.set_show_low_vram_warning(warning.is_some());
    w.set_low_vram_warning_text(SharedString::from(warning.unwrap_or("")));
}

fn run_upgrade_dry_run_async(
    w: &DeostoneWindow,
    state: &Arc<Mutex<ModManagerState>>,
    rt: &Arc<tokio::runtime::Runtime>,
    target_mc_version: String,
) {
    let Ok(layout) = DataLayout::resolve(None) else {
        w.set_upgrade_error_text(SharedString::from("Failed to resolve data directory."));
        return;
    };
    let instance_id = match state.lock() {
        Ok(g) => g.active_instance.id.clone(),
        Err(_) => return,
    };

    w.set_is_checking_upgrade(true);
    w.set_upgrade_plan_ready(false);
    w.set_upgrade_error_text(SharedString::from(""));
    w.set_upgrade_status_text(SharedString::from(format!(
        "Checking Modrinth compatibility for MC {target_mc_version}..."
    )));
    w.set_upgrade_mods_list(ModelRc::new(VecModel::from(Vec::<GuiMigrationMod>::new())));

    let weak_cb = w.as_weak();
    let state_cb = Arc::clone(state);
    rt.spawn(async move {
        let res = plan_instance_migration(&layout, &instance_id, &target_mc_version).await;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(w) = weak_cb.upgrade() else {
                return;
            };
            w.set_is_checking_upgrade(false);
            match res {
                Ok(plan) => {
                    let ready = plan.ready_release_count() as i32;
                    let beta = plan.ready_beta_alpha_count() as i32;
                    let disabled = plan.not_updated_count() as i32;
                    let managed = plan.managed_count() as i32;
                    let items: Vec<GuiMigrationMod> = plan
                        .entries
                        .iter()
                        .map(|e| GuiMigrationMod {
                            filename: SharedString::from(e.filename.clone()),
                            bucket: SharedString::from(e.bucket.label()),
                            note: SharedString::from(e.note.clone()),
                            bucket_kind: match e.bucket {
                                ModMigrationBucket::ReadyRelease => 0,
                                ModMigrationBucket::ReadyBetaAlpha => 1,
                                ModMigrationBucket::NotUpdatedYet => 2,
                                ModMigrationBucket::Managed => 3,
                            },
                        })
                        .collect();

                    if let Ok(mut guard) = state_cb.lock() {
                        guard.pending_migration_plan = Some(plan);
                    }
                    w.set_upgrade_ready_count(ready);
                    w.set_upgrade_beta_count(beta);
                    w.set_upgrade_disabled_count(disabled);
                    w.set_upgrade_managed_count(managed);
                    w.set_upgrade_mods_list(ModelRc::new(VecModel::from(items)));
                    w.set_upgrade_plan_ready(true);
                    w.set_upgrade_status_text(SharedString::from(""));
                    w.set_upgrade_error_text(SharedString::from(""));
                }
                Err(err) => {
                    if let Ok(mut guard) = state_cb.lock() {
                        guard.pending_migration_plan = None;
                    }
                    w.set_upgrade_plan_ready(false);
                    w.set_upgrade_status_text(SharedString::from(""));
                    w.set_upgrade_error_text(SharedString::from(err.to_string()));
                }
            }
        });
    });
}

fn apply_instances_to_window(
    w: &DeostoneWindow,
    state: &Arc<Mutex<ModManagerState>>,
    rt: &Arc<tokio::runtime::Runtime>,
) {
    let Ok(guard) = state.lock() else {
        return;
    };
    let rows: Vec<GuiInstance> = guard
        .instances
        .iter()
        .map(|i| GuiInstance {
            id: SharedString::from(i.id.clone()),
            name: SharedString::from(i.name.clone()),
            mc_version: SharedString::from(i.mc_version.clone()),
            loader: SharedString::from(i.loader.as_str()),
            is_performance: i.profile_preset == LaunchProfileKind::Performance,
        })
        .collect();
    w.set_instances_list(ModelRc::new(VecModel::from(rows)));
    apply_selected_instance_to_window(w, &guard);
    let active_id = if guard.has_active_instance() {
        Some(guard.active_instance.id.clone())
    } else {
        None
    };
    drop(guard);
    if let Some(active_id) = active_id {
        refresh_backup_status_async(w, state, rt, &active_id, false);
    }
}

fn refresh_backup_status_async(
    w: &DeostoneWindow,
    state: &Arc<Mutex<ModManagerState>>,
    rt: &Arc<tokio::runtime::Runtime>,
    instance_id: &str,
    force_refresh: bool,
) {
    if !force_refresh {
        if let Ok(guard) = state.lock() {
            if let Some(cached) = guard.backup_status_cache.get(instance_id) {
                w.set_manage_backup_status(SharedString::from(cached.clone()));
                return;
            }
        }
    }
    let id = instance_id.to_string();
    let weak = w.as_weak();
    let state_bg = Arc::clone(state);
    rt.spawn(async move {
        let text = tokio::task::spawn_blocking({
            let id = id.clone();
            move || match list_backups(&id) {
                Ok(list) if !list.is_empty() => {
                    let count = list.len();
                    let noun = if count == 1 { "backup" } else { "backups" };
                    format!("{count} {noun} (latest: {})", list[0].timestamp_label)
                }
                Ok(_) => "No backups yet".to_string(),
                Err(_) => "Unavailable".to_string(),
            }
        })
        .await
        .unwrap_or_else(|_| "Unavailable".to_string());

        if let Ok(mut guard) = state_bg.lock() {
            guard.backup_status_cache.insert(id.clone(), text.clone());
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                if ui.get_selected_instance_id().as_str() == id {
                    ui.set_manage_backup_status(SharedString::from(text));
                }
            }
        });
    });
}

fn apply_screenshots_to_window(w: &DeostoneWindow, shots: &[CachedScreenshot]) {
    let count = shots.len();
    let rows: Vec<GuiScreenshot> = shots
        .iter()
        .map(|s| GuiScreenshot {
            filename: SharedString::from(s.filename.clone()),
            path: SharedString::from(s.path.clone()),
            size_text: SharedString::from(s.size_text.clone()),
            timestamp: SharedString::from(s.timestamp.clone()),
        })
        .collect();
    w.set_screenshots_list(ModelRc::new(VecModel::from(rows)));
    w.set_mods_is_error(false);
    w.set_mods_status_text(SharedString::from(format!(
        "{count} screenshot(s) in folder"
    )));
}

fn apply_content_models_to_window(w: &DeostoneWindow, guard: &ModManagerState) {
    let count = guard.installed.len();
    let lib_count = if guard.content_kind == ContentKind::Mod {
        guard
            .installed
            .iter()
            .filter(|m| {
                let canonical = m.filename.strip_suffix(".disabled").unwrap_or(&m.filename);
                guard.library_mods.contains(canonical)
            })
            .count()
    } else {
        0
    };
    w.set_library_mod_count(lib_count as i32);
    w.set_collapse_libraries(guard.collapse_libraries);
    if guard.content_kind == ContentKind::Mod {
        let pack_count = guard
            .installed
            .iter()
            .filter(|m| m.origin == ModOrigin::Pack)
            .count();
        let personal_count = guard
            .installed
            .iter()
            .filter(|m| m.origin == ModOrigin::Personal)
            .count();
        w.set_pack_mod_count(pack_count as i32);
        w.set_personal_mod_count(personal_count as i32);
    } else {
        w.set_pack_mod_count(0);
        w.set_personal_mod_count(0);
    }
    w.set_installed_mods(build_installed_mod_model(guard));
    w.set_recommended_mods(build_recommended_mod_model(guard));
    if !guard.search_hits.is_empty() {
        w.set_search_mods(build_search_mod_model(guard));
    }
    let upd_count = if guard.content_kind == ContentKind::Mod {
        guard.updates.len()
    } else {
        0
    };
    apply_update_badge(w, upd_count);
    if !w.get_showing_search_results() {
        w.set_mods_is_error(false);
        w.set_mods_status_text(SharedString::from(format!(
            "{count} {} in folder",
            guard.content_kind.label_plural()
        )));
    }
}

fn refresh_mods_ui_async(
    w: &DeostoneWindow,
    state: &Arc<Mutex<ModManagerState>>,
    rt: &Arc<tokio::runtime::Runtime>,
    force_refresh: bool,
) {
    let Ok(mut guard) = state.lock() else {
        return;
    };
    if !guard.has_active_instance() {
        drop(guard);
        w.set_installed_mods(ModelRc::new(VecModel::<GuiInstalledMod>::default()));
        w.set_screenshots_list(ModelRc::new(VecModel::<GuiScreenshot>::default()));
        return;
    }
    let active_id = guard.active_instance.id.clone();
    if w.get_active_content_kind() == 3 {
        if !force_refresh {
            if let Some(cached) = guard.screenshots_cache.get(&active_id).cloned() {
                drop(guard);
                apply_screenshots_to_window(w, &cached);
                return;
            }
        }
        let shots_dir = guard.active_instance_dir().join("screenshots");
        drop(guard);
        if !force_refresh {
            w.set_screenshots_list(ModelRc::new(VecModel::<GuiScreenshot>::default()));
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from("Scanning screenshots..."));
        }
        let weak = w.as_weak();
        let state_bg = Arc::clone(state);
        rt.spawn(async move {
            let res = tokio::task::spawn_blocking(move || list_screenshots_in_dir(&shots_dir)).await;
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                match res {
                    Ok(Ok(shots)) => {
                        let cached: Vec<CachedScreenshot> = shots
                            .into_iter()
                            .map(|s| CachedScreenshot {
                                filename: s.filename,
                                path: s.path.to_string_lossy().into_owned(),
                                size_text: format_bytes(s.size_bytes),
                                timestamp: s.timestamp_display,
                            })
                            .collect();
                        let is_current = if let Ok(mut g) = state_bg.lock() {
                            g.screenshots_cache.insert(active_id.clone(), cached.clone());
                            g.active_instance.id == active_id && ui.get_active_content_kind() == 3
                        } else {
                            false
                        };
                        if is_current {
                            apply_screenshots_to_window(&ui, &cached);
                        }
                    }
                    Ok(Err(err)) => {
                        let is_current = state_bg
                            .lock()
                            .map(|g| g.active_instance.id == active_id)
                            .unwrap_or(false);
                        if is_current && ui.get_active_content_kind() == 3 {
                            ui.set_mods_is_error(true);
                            ui.set_mods_status_text(SharedString::from(format!(
                                "Failed to scan screenshots: {err}"
                            )));
                        }
                    }
                    Err(err) => {
                        ui.set_mods_is_error(true);
                        ui.set_mods_status_text(SharedString::from(format!(
                            "Failed to scan screenshots: {err}"
                        )));
                    }
                }
            });
        });
        return;
    }

    let kind = guard.content_kind;
    let cache_key = (active_id.clone(), kind);
    if !force_refresh {
        if let Some(cached_items) = guard.content_cache.get(&cache_key).cloned() {
            guard.installed = cached_items;
            apply_content_models_to_window(w, &guard);
            return;
        }
    }
    let dir = guard.active_content_dir();
    drop(guard);
    if !force_refresh {
        w.set_installed_mods(ModelRc::new(VecModel::<GuiInstalledMod>::default()));
        if !w.get_showing_search_results() {
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(format!(
                "Scanning {}...",
                kind.label_plural()
            )));
        }
    }
    let weak = w.as_weak();
    let state_bg = Arc::clone(state);
    rt.spawn(async move {
        let res = tokio::task::spawn_blocking(move || {
            let scanned = scan_installed_content(&dir, kind)?;
            let (libs, id_map) = if kind == ContentKind::Mod {
                let graph = FabricModGraph::from_mods_dir(&dir);
                let libs: HashSet<String> = graph.classify_library_mods().into_iter().collect();
                let id_map: HashMap<String, String> = graph
                    .mods
                    .into_iter()
                    .filter_map(|(k, v)| v.mod_id.map(|id| (k, id)))
                    .collect();
                (libs, id_map)
            } else {
                (HashSet::new(), HashMap::new())
            };
            Ok::<_, LaunchError>((scanned, libs, id_map))
        })
        .await;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match res {
                Ok(Ok((items, libs, id_map))) => {
                    if let Ok(mut g) = state_bg.lock() {
                        g.content_cache.insert((active_id.clone(), kind), items.clone());
                        if g.active_instance.id == active_id && g.content_kind == kind {
                            g.installed = items;
                            if kind == ContentKind::Mod {
                                g.library_mods = libs;
                                g.mod_id_map = id_map;
                            }
                            if ui.get_active_content_kind() != 3 {
                                apply_content_models_to_window(&ui, &g);
                            }
                        }
                    }
                }
                Ok(Err(err)) => {
                    let is_current = state_bg
                        .lock()
                        .map(|g| g.active_instance.id == active_id && g.content_kind == kind)
                        .unwrap_or(false);
                    if is_current && ui.get_active_content_kind() != 3 {
                        ui.set_mods_is_error(true);
                        ui.set_mods_status_text(SharedString::from(format!(
                            "Failed to scan folder: {err}"
                        )));
                    }
                }
                Err(err) => {
                    ui.set_mods_is_error(true);
                    ui.set_mods_status_text(SharedString::from(format!(
                        "Failed to scan folder: {err}"
                    )));
                }
            }
        });
    });
}

fn apply_update_badge(w: &DeostoneWindow, update_count: usize) {
    if update_count == 0 {
        w.set_has_mod_updates(false);
        if w.get_updates_btn_text() != "Up to date" {
            w.set_updates_btn_text(SharedString::from("Check Updates"));
        }
    } else {
        w.set_has_mod_updates(true);
        let label = if update_count == 1 {
            "1 Update".to_string()
        } else {
            format!("{update_count} Updates")
        };
        w.set_updates_btn_text(SharedString::from(label));
    }
}

fn format_version_type_badge(vtype: Option<&str>) -> &'static str {
    match vtype.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("beta") => "BETA",
        Some("alpha") => "ALPHA",
        _ => "",
    }
}

fn build_installed_mod_model(state: &ModManagerState) -> ModelRc<GuiInstalledMod> {
    let inst_dir = state.active_instance_dir();
    let effective_pinned =
        effective_pinned_mod_keys(&inst_dir, &state.active_instance.locked_mods);
    let hide_libs = state.content_kind == ContentKind::Mod && state.collapse_libraries;
    let origin_filter = if state.content_kind == ContentKind::Mod {
        state.origin_filter
    } else {
        0
    };
    let mut filtered: Vec<&InstalledMod> = state
        .installed
        .iter()
        .filter(|m| {
            let canonical = m.filename.strip_suffix(".disabled").unwrap_or(&m.filename);
            let is_library = state.content_kind == ContentKind::Mod
                && state.library_mods.contains(canonical);
            if hide_libs && is_library {
                return false;
            }
            match origin_filter {
                1 => m.origin == ModOrigin::Pack,
                2 => m.origin == ModOrigin::Personal,
                _ => true,
            }
        })
        .collect();
    if state.content_kind == ContentKind::Mod {
        filtered.sort_by(|a, b| {
            let rank = |o: ModOrigin| match o {
                ModOrigin::Pack => 0u8,
                ModOrigin::Personal => 1u8,
                ModOrigin::Managed => 2u8,
            };
            rank(a.origin)
                .cmp(&rank(b.origin))
                .then_with(|| b.is_core.cmp(&a.is_core))
                .then_with(|| {
                    a.filename
                        .to_ascii_lowercase()
                        .cmp(&b.filename.to_ascii_lowercase())
                })
        });
    }
    let rows: Vec<GuiInstalledMod> = filtered
        .into_iter()
        .map(|m| {
            let canonical = m.filename.strip_suffix(".disabled").unwrap_or(&m.filename);
            let is_library = state.content_kind == ContentKind::Mod
                && state.library_mods.contains(canonical);
            let upd = state.updates.get(&m.sha1.to_ascii_lowercase());
            GuiInstalledMod {
                filename: SharedString::from(m.filename.clone()),
                display_name: SharedString::from(clean_mod_display_name(&m.filename)),
                size_text: SharedString::from(format_bytes(m.size_bytes)),
                sha1: SharedString::from(m.sha1.clone()),
                enabled: m.enabled,
                is_core: m.is_core,
                locked: is_mod_locked(&effective_pinned, &m.filename),
                is_library,
                version_type: SharedString::from(format_version_type_badge(
                    m.version_type.as_deref(),
                )),
                has_update: upd.is_some(),
                update_version: SharedString::from(
                    upd.map(|u| u.new_version.version_number.clone())
                        .unwrap_or_default(),
                ),
                update_version_type: SharedString::from(format_version_type_badge(
                    upd.map(|u| u.new_version.version_type.as_str()),
                )),
                origin: SharedString::from(m.origin.as_str()),
                side: SharedString::from(if m.side.badge_label().is_empty() {
                    ""
                } else {
                    m.side.as_str()
                }),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn build_search_mod_model(state: &ModManagerState) -> ModelRc<GuiSearchMod> {
    if state.content_kind == ContentKind::Mod && state.mod_provider == 1 {
        let mc_ver = state.active_instance.mc_version.as_str();
        let loader = state.active_instance.loader;
        let channel = state.active_instance.update_channel;
        let rows: Vec<GuiSearchMod> = state
            .cf_search_hits
            .iter()
            .map(|hit| {
                let cf_pid = format!("cf:{}", hit.id);
                let badge = select_best_curseforge_file(
                    &hit.latest_files,
                    mc_ver,
                    loader,
                    channel,
                    false,
                )
                .map(|f| match f.release_type {
                    2 => "BETA",
                    3 => "ALPHA",
                    _ => "",
                })
                .unwrap_or("");
                let installed = state.installed_project_ids.contains(&cf_pid)
                    || state.installed.iter().any(|m| {
                        m.project_id
                            .as_deref()
                            .is_some_and(|p| p.eq_ignore_ascii_case(&cf_pid))
                    });
                GuiSearchMod {
                    project_id: SharedString::from(cf_pid.clone()),
                    slug: SharedString::from(hit.slug.clone()),
                    title: SharedString::from(hit.name.clone()),
                    description: SharedString::from(hit.summary.clone()),
                    downloads_text: SharedString::from(format_downloads(hit.download_count)),
                    version_type: SharedString::from(badge),
                    installed,
                    installing: state.installing_ids.contains(&cf_pid),
                }
            })
            .collect();
        return ModelRc::new(VecModel::from(rows));
    }

    let rows: Vec<GuiSearchMod> = state
        .search_hits
        .iter()
        .map(|hit| GuiSearchMod {
            project_id: SharedString::from(hit.project_id.clone()),
            slug: SharedString::from(hit.slug.clone()),
            title: SharedString::from(hit.title.clone()),
            description: SharedString::from(hit.description.clone()),
            downloads_text: SharedString::from(format_downloads(hit.downloads)),
            version_type: SharedString::from(""),
            installed: is_search_hit_installed(hit, state),
            installing: state.installing_ids.contains(&hit.project_id),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn build_recommended_mod_model(state: &ModManagerState) -> ModelRc<GuiRecommendedMod> {
    if state.content_kind != ContentKind::Mod {
        return ModelRc::new(VecModel::from(Vec::new()));
    }
    let Some(loader_str) = state.active_instance.loader.modrinth_loader() else {
        return ModelRc::new(VecModel::from(Vec::new()));
    };
    let mut installed_slugs: Vec<String> = state
        .installed
        .iter()
        .map(|m| m.filename.clone())
        .collect();
    installed_slugs.extend(state.installed_project_ids.iter().cloned());

    let recs = get_recommended_mods(
        &state.active_instance.mc_version,
        loader_str,
        &installed_slugs,
    );
    let rows: Vec<GuiRecommendedMod> = recs
        .into_iter()
        .map(|r| GuiRecommendedMod {
            slug: SharedString::from(r.slug),
            title: SharedString::from(r.title),
            description: SharedString::from(r.description),
            installed: r.installed,
            installing: state.installing_ids.contains(r.slug),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn is_search_hit_installed(hit: &ModrinthSearchHit, state: &ModManagerState) -> bool {
    if state.installed_project_ids.contains(&hit.project_id) {
        return true;
    }
    let slug_lower = hit.slug.to_ascii_lowercase();
    state.installed.iter().any(|m| {
        let lower = m.filename.to_ascii_lowercase();
        lower.starts_with(&format!("{slug_lower}-"))
            || lower.starts_with(&format!("{slug_lower}_"))
            || lower == format!("{slug_lower}.jar")
            || lower == format!("{slug_lower}.jar.disabled")
            || lower == format!("{slug_lower}.zip")
            || lower == format!("{slug_lower}.zip.disabled")
    })
}

fn sync_optional_play_toggle(w: &DeostoneWindow, filename: &str, enabled: bool) {
    let lower = filename.to_ascii_lowercase();
    let mut changed = false;
    if lower.starts_with("sarcio-") || lower.starts_with("sarcio_") {
        w.set_enable_sarcio(enabled);
        changed = true;
    } else if lower.starts_with("legacydynamicfps-")
        || lower.starts_with("dynamic-fps-")
        || lower.starts_with("dynamic_fps-")
    {
        w.set_enable_dynamic_fps(enabled);
        changed = true;
    } else if lower.starts_with("spark-") || lower.starts_with("spark_") {
        w.set_enable_spark(enabled);
        changed = true;
    }
    if changed {
        persist_window_config(w);
    }
}

fn clean_mod_display_name(filename: &str) -> String {
    let without_disabled = filename
        .strip_suffix(".disabled")
        .or_else(|| filename.strip_suffix(".DISABLED"))
        .unwrap_or(filename);
    let stem = without_disabled
        .strip_suffix(".jar")
        .or_else(|| without_disabled.strip_suffix(".JAR"))
        .or_else(|| without_disabled.strip_suffix(".zip"))
        .or_else(|| without_disabled.strip_suffix(".ZIP"))
        .unwrap_or(without_disabled);
    if let Some((head, tail)) = stem.split_once('+') {
        let _ = tail;
        return head.to_string();
    }
    stem.to_string()
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn format_downloads(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

fn format_progress_event(event: &LaunchProgress) -> (String, f32) {
    match event {
        LaunchProgress::ResolvingManifest { stage } => {
            (format!("Resolving {stage} manifest..."), 0.08)
        }
        LaunchProgress::DownloadingRuntime { bytes, total } => {
            let mb = *bytes as f64 / (1024.0 * 1024.0);
            match total {
                Some(t) if *t > 0 => {
                    let frac = (*bytes as f32 / *t as f32).clamp(0.0, 1.0);
                    let total_mb = *t as f64 / (1024.0 * 1024.0);
                    (
                        format!("Downloading Temurin 25: {mb:.1} / {total_mb:.1} MB"),
                        0.10 + frac * 0.25,
                    )
                }
                _ => (format!("Downloading Temurin 25: {mb:.1} MB"), 0.20),
            }
        }
        LaunchProgress::DownloadingFiles {
            stage,
            completed,
            total,
        } => {
            let frac = if *total > 0 {
                (*completed as f32 / *total as f32).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let base = match stage.as_str() {
                "libraries" => 0.35,
                "assets" => 0.55,
                "mods" => 0.80,
                _ => 0.50,
            };
            (
                format!("[{stage}] {completed}/{total} verified/downloaded"),
                base + frac * 0.18,
            )
        }
        LaunchProgress::ExtractingNatives => ("Extracting ephemeral natives...".to_string(), 0.96),
        LaunchProgress::MergingOptions => ("Merging options.txt / optionsof.txt...".to_string(), 0.98),
        LaunchProgress::Launching => ("Starting Minecraft...".to_string(), 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deostone_probe::probe::classify_gpu_adapter;
    use deostone_probe::{DisplaySession, GpuVendor, TargetOs};

    #[test]
    fn parses_supervisor_and_crash_report_args() {
        assert_eq!(
            parse_app_mode(&[]),
            AppMode::Gui {
                crash_code: None,
                crash_log: None,
                vulkan_crash: false,
                crash_instance: None,
                reopen_instance: None,
                crash_diagnosis_file: None,
                portable: false,
            }
        );
        assert_eq!(
            parse_app_mode(&["--portable".to_string()]),
            AppMode::Gui {
                crash_code: None,
                crash_log: None,
                vulkan_crash: false,
                crash_instance: None,
                reopen_instance: None,
                crash_diagnosis_file: None,
                portable: true,
            }
        );
        assert_eq!(
            parse_app_mode(&["--supervise".to_string(), "C:\\tmp\\spec.json".to_string()]),
            AppMode::Supervise {
                spec_path: PathBuf::from("C:\\tmp\\spec.json")
            }
        );
        assert_eq!(
            parse_app_mode(&[
                "--reopen-instance".to_string(),
                "26.4-survival".to_string(),
            ]),
            AppMode::Gui {
                crash_code: None,
                crash_log: None,
                vulkan_crash: false,
                crash_instance: None,
                reopen_instance: Some("26.4-survival".to_string()),
                crash_diagnosis_file: None,
                portable: false,
            }
        );
        assert_eq!(
            parse_app_mode(&[
                "--last-crash-code".to_string(),
                "255".to_string(),
                "--last-log".to_string(),
                "C:\\logs\\deostone-latest.log".to_string(),
                "--vulkan-crash".to_string(),
                "--crash-instance".to_string(),
                "26.4-survival".to_string(),
                "--crash-diagnosis".to_string(),
                "C:\\logs\\diag.json".to_string(),
            ]),
            AppMode::Gui {
                crash_code: Some(255),
                crash_log: Some(PathBuf::from("C:\\logs\\deostone-latest.log")),
                vulkan_crash: true,
                crash_instance: Some("26.4-survival".to_string()),
                reopen_instance: None,
                crash_diagnosis_file: Some(PathBuf::from("C:\\logs\\diag.json")),
                portable: false,
            }
        );
    }

    #[test]
    fn empty_instances_startup_state_has_no_active_instance() {
        let selected = select_initial_active_instance(&[], None, None, Some("1.8.9-pvp"));
        assert!(selected.is_none());

        let state = ModManagerState::new(
            PathBuf::new(),
            empty_placeholder_instance(),
            Vec::new(),
            AccountsStore::default(),
            VramTier::High8GbPlus,
        );
        assert!(!state.has_active_instance());
    }

    #[test]
    fn linux_desktop_entry_and_icon_generation() {
        let exe = Path::new("/opt/deostone/deostone-gui");
        let desktop = render_linux_desktop_entry(exe);
        assert!(desktop.contains("[Desktop Entry]\n"));
        assert!(desktop.contains("Name=Deostone\n"));
        assert!(desktop.contains("Exec=/opt/deostone/deostone-gui\n"));
        assert!(desktop.contains("Icon=deostone-gui\n"));
        assert!(desktop.contains("Type=Application\n"));
        assert!(desktop.contains("Categories=Game;\n"));
        assert!(desktop.contains("StartupWMClass=deostone-gui\n"));

        let spaced_exe = Path::new("/home/user/My Games/deostone-gui");
        let spaced_desktop = render_linux_desktop_entry(spaced_exe);
        assert!(spaced_desktop.contains("Exec=\"/home/user/My Games/deostone-gui\"\n"));

        let temp_root = env::temp_dir().join(format!(
            "deostone_desktop_test_{}",
            uuid::Uuid::new_v4()
        ));
        install_linux_desktop_integration_in_dir(&temp_root, exe).unwrap();

        let icon_file = temp_root
            .join("icons")
            .join("hicolor")
            .join("256x256")
            .join("apps")
            .join("deostone-gui.png");
        let desktop_file = temp_root.join("applications").join("deostone-gui.desktop");
        assert_eq!(fs::read(&icon_file).unwrap(), EMBEDDED_DEOSTONE_PNG);
        assert_eq!(fs::read_to_string(&desktop_file).unwrap(), desktop);

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn linux_xdg_app_id_matches_flatpak_environment() {
        assert_eq!(linux_xdg_app_id_for_flatpak(true), "io.github.x7ssss.Deostone");
        assert_eq!(linux_xdg_app_id_for_flatpak(false), "deostone-gui");
    }

    #[test]
    fn shortens_hardware_summary_without_ellipsis() {
        let gpu = classify_gpu_adapter(
            GpuVendor::PCI_NVIDIA,
            0x21C4,
            "NVIDIA GeForce GTX 1660 SUPER",
            5966,
        );
        let hw = HardwareProfile {
            os: TargetOs::Windows,
            display_session: DisplaySession::Windows,
            cpu_brand: "AMD Ryzen 5 2600 Six-Core Processor".to_string(),
            physical_cores: 6,
            logical_threads: 12,
            usable_ram_mb: 16307,
            gpus: vec![gpu.clone()],
            primary_gpu: Some(gpu),
        };
        assert_eq!(
            format_hardware_summary(&hw),
            "Ryzen 5 2600 (6c) | GTX 1660 SUPER | 16 GB"
        );
    }

    #[test]
    fn geometric_icon_has_transparent_corners() {
        let img = build_geometric_window_icon();
        let buf = img.to_rgba8().unwrap();
        assert_eq!(buf.width(), 64);
        assert_eq!(buf.height(), 64);
        let corner = buf.as_slice()[0];
        assert_eq!(corner.a, 0);
        let center = buf.as_slice()[32 * 64 + 32];
        assert_eq!(center.a, 255);
    }

    #[test]
    fn formats_timings_readout_with_ms() {
        let t = LaunchTimings {
            manifest_ms: 120,
            runtime_ms: 5,
            libraries_ms: 42,
            assets_ms: 88,
            mods_ms: 310,
            options_ms: 2,
            natives_ms: 14,
            total_prepare_ms: 567,
            game_session_ms: 0,
        };
        let text = format_timings_readout(&t);
        assert!(text.contains("manifest: 120ms"));
        assert!(text.contains("total: 567ms"));
    }

    #[test]
    fn formats_mod_sizes_downloads_and_names() {
        assert_eq!(format_bytes(950), "950 B");
        assert_eq!(format_bytes(42 * 1024), "42 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.0 MB");
        assert_eq!(format_downloads(850), "850");
        assert_eq!(format_downloads(12_400), "12.4K");
        assert_eq!(format_downloads(2_500_000), "2.5M");
        assert_eq!(
            clean_mod_display_name("deostone-client-0.1.0+mc1.8.9.jar.disabled"),
            "deostone-client-0.1.0"
        );
    }

    #[test]
    fn tiered_vram_warning_messages_match_buckets() {
        assert_eq!(
            vram_warning_message_for_tier(VramTier::UltraLow2Gb, false, false, false),
            Some(VRAM_WARNING_2GB_MSG)
        );
        assert_eq!(
            vram_warning_message_for_tier(VramTier::Low4Gb, false, false, false),
            Some(VRAM_WARNING_4GB_MSG)
        );
        assert_eq!(
            vram_warning_message_for_tier(VramTier::Mid6Gb, true, true, false),
            None
        );
        assert_eq!(
            vram_warning_message_for_tier(VramTier::Mid6Gb, true, true, true),
            Some(VRAM_WARNING_6GB_MSG)
        );
        assert_eq!(
            vram_warning_message_for_tier(VramTier::High8GbPlus, true, true, true),
            None
        );
    }
}
