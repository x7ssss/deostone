#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use deostone_launch::{
    AccountKind, AccountsStore, ContentKind, DEFAULT_GITHUB_REPO_SLUG, DEFAULT_INSTANCE_ID,
    DataLayout, DeostoneConfig, GraphicsApiOverride, InstalledMod, InstanceMetadata,
    LaunchProfileKind, LaunchProgress, LaunchRequest, LaunchSpec, LaunchTimings, ModLoader,
    ModSelection, ModUpdateInfo, ModrinthSearchHit, ProgressCallback, SavedAccount, UpdateChannel,
    analyze_crash_logs, available_loaders_for_version, check_github_release_update,
    check_mod_updates_with_policy, clear_server_resource_pack_cache, clone_instance,
    complete_msa_to_minecraft, copy_screenshot_to_clipboard, create_backup, create_instance,
    delete_content_file, delete_instance, delete_screenshot,
    ensure_valid_minecraft_session_blocking, export_local_server, export_mrpack, format_playtime,
    get_recommended_mods, import_from_default_minecraft, import_mrpack, install_content,
    install_local_optifine_jar, install_shader_with_iris_setup, is_legacy_optifine_eligible,
    is_mod_locked, list_backups, list_instances, list_screenshots_in_dir, load_accounts,
    load_config, merge_options_file,
    msa_http_client, poll_device_code_token, prepare_launch_spec_blocking, probe_graphics_cached,
    recommended_loader_for_version, redact_log_for_sharing, request_device_code,
    resolve_msa_client_id, restore_backup, save_accounts, save_config, save_instance_metadata,
    scan_installed_content, scan_installed_mods, search_modrinth_content,
    set_instance_update_channel, supervise_launch_spec, toggle_content_file, toggle_mod_lock,
    update_all_mods, update_instance_from_mrpack, update_mod, upload_to_mclogs,
};
use deostone_probe::{
    GcKind, HardwareProfile, ProfileConfig, parse_mc_26_minor, probe_and_generate, probe_system,
    remediation_message_for_gl_probe, run_gl_vulkan_probe,
};
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use uuid::Uuid;

slint::slint! {
    #[edition = "1.19"]
    import { ScrollView } from "std-widgets.slint";

    export struct GuiInstalledMod {
        filename: string,
        display-name: string,
        size-text: string,
        sha1: string,
        enabled: bool,
        is-core: bool,
        locked: bool,
        has-update: bool,
        update-version: string,
    }

    export struct GuiSearchMod {
        project-id: string,
        slug: string,
        title: string,
        description: string,
        downloads-text: string,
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

    export component DeostoneWindow inherits Window {
        title: "Deostone";
        icon: root.window-icon;
        preferred-width: 860px;
        preferred-height: 540px;
        min-width: 860px;
        min-height: 540px;
        background: #18181B;
        default-font-size: 13px;

        in property <image> window-icon;
        in-out property <int> active-tab: 0; // 0 = Play, 1 = Mods, 2 = Tuning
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
        in property <string> crash-banner-text: "";
        in-out property <string> upload-log-label: "Upload Log";
        in-out property <bool> is-uploading-log: false;
        in property <bool> has-update-available: false;
        in property <string> update-badge-text: "";
        in property <string> update-release-url: "";
        in-out property <bool> is-importing-mrpack: false;

        in property <[GuiInstance]> instances-list: [];
        in-out property <string> selected-instance-id: "1.8.9-pvp";
        in-out property <string> selected-instance-name: "1.8.9 PvP";
        in-out property <string> selected-instance-version: "1.8.9";
        in-out property <string> selected-instance-loader: "Ornithe";
        in-out property <bool> show-new-instance-modal: false;
        in-out property <string> new-instance-name: "";
        in-out property <string> new-instance-version: "1.21.11";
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
        in-out property <string> manage-instance-error: "";
        in-out property <string> manage-import-status: "";
        in-out property <bool> enable-sandbox: true;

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
        in property <bool> has-mod-updates: false;
        in property <bool> is-mods-busy: false;
        in property <string> mods-status-text: "Scanning mods folder...";
        in property <bool> mods-is-error: false;

        callback launch-clicked();
        callback open-instance-clicked();
        callback open-log-clicked();
        callback upload-log-clicked();
        callback config-changed();
        callback tab-changed(int);
        callback instance-selected(string);
        callback create-instance-clicked(string, string, string, bool);
        callback new-instance-version-changed(string);
        callback import-mrpack-clicked();
        callback manage-graphics-api-changed(string);
        callback manage-quick-play-saved(string);
        callback manage-sandbox-toggled(bool);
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
        callback mods-content-kind-changed(int);
        callback screenshot-copy-clicked(string);
        callback screenshot-open-folder-clicked();
        callback screenshot-delete-clicked(string);
        callback mods-search-clicked(string);
        callback mods-clear-search-clicked();
        callback mods-check-updates-clicked();
        callback mods-update-all-clicked();
        callback mods-cycle-channel-clicked();
        callback mods-lock-toggle-clicked(string);
        callback mods-toggle-clicked(string);
        callback mods-delete-clicked(string);
        callback mods-update-clicked(string);
        callback mods-install-clicked(string);
        callback account-selected(string);
        callback account-delete-clicked(string);
        callback account-add-offline-clicked(string);
        callback account-msa-start-clicked();
        callback account-msa-copy-open-clicked();
        callback account-modal-closed();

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
                            height: 48px;

                            HorizontalLayout {
                                padding-left: 16px;
                                padding-right: 12px;
                                alignment: space-between;

                                Text {
                                    text: "Instances";
                                    color: #F4F4F5;
                                    font-size: 13px;
                                    font-weight: 600;
                                    vertical-alignment: center;
                                }

                                Rectangle {
                                    width: 28px;
                                    height: 28px;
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

                            VerticalLayout {
                                padding-top: 6px;
                                padding-bottom: 6px;
                                spacing: 2px;
                                alignment: start;

                                for inst in root.instances-list : Rectangle {
                                    height: 48px;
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
                                            font-size: 13px;
                                            font-weight: 500;
                                            overflow: elide;
                                        }

                                        Text {
                                            text: inst.mc-version + " · " + inst.loader;
                                            color: #8E8E93;
                                            font-size: 11px;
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
                            height: 60px;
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
                                        font-size: 12px;
                                        font-weight: 500;
                                        overflow: elide;
                                    }

                                    Text {
                                        text: root.active-account-is-msa ? "Microsoft account" : "Account";
                                        color: #8E8E93;
                                        font-size: 11px;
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
                            height: 48px;

                            HorizontalLayout {
                                padding-left: 24px;
                                padding-right: 24px;
                                alignment: space-between;

                                // Left: Active instance name + subtle version/loader tag
                                HorizontalLayout {
                                    spacing: 10px;
                                    alignment: start;

                                    Text {
                                        text: root.selected-instance-name;
                                        color: #F4F4F5;
                                        font-size: 16px;
                                        font-weight: 600;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }

                                    Text {
                                        text: root.selected-instance-version + " · " + root.selected-instance-loader;
                                        color: #8E8E93;
                                        font-size: 12px;
                                        vertical-alignment: center;
                                    }
                                }

                                // Right: Underline tabs (Play | Mods | Tuning) + optional Update link
                                HorizontalLayout {
                                    spacing: 20px;
                                    alignment: end;

                                    if root.has-update-available : Rectangle {
                                        height: 48px;
                                        width: update-link-text.preferred-width + 8px;

                                        update-link-text := Text {
                                            text: root.update-badge-text;
                                            color: upd-link-area.has-hover ? #F4F4F5 : #C93B3B;
                                            font-size: 12px;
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
                                        width: 44px;
                                        height: 48px;

                                        Text {
                                            text: "Play";
                                            color: root.active-tab == 0 ? #F4F4F5 : (play-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px;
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
                                    Rectangle {
                                        width: 48px;
                                        height: 48px;

                                        Text {
                                            text: "Mods";
                                            color: root.active-tab == 1 ? #F4F4F5 : (mods-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px;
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
                                    Rectangle {
                                        width: 54px;
                                        height: 48px;

                                        Text {
                                            text: "Tuning";
                                            color: root.active-tab == 2 ? #F4F4F5 : (tuning-tab-area.has-hover ? #D4D4D8 : #8E8E93);
                                            font-size: 13px;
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
                        if root.active-tab == 0 : VerticalLayout {
                            vertical-stretch: 1;
                            spacing: 0px;

                            VerticalLayout {
                                vertical-stretch: 1;
                                padding: 24px;
                                spacing: 20px;
                                alignment: start;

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
                                                text: root.crash-banner-text;
                                                color: #F4F4F5;
                                                font-size: 12px;
                                                wrap: word-wrap;
                                            }

                                            Rectangle {
                                                width: 24px;
                                                height: 24px;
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

                                        HorizontalLayout {
                                            spacing: 8px;
                                            alignment: start;

                                            Rectangle {
                                                width: 96px;
                                                height: 28px;
                                                background: upload-log-area.pressed ? #A82E2E : (upload-log-area.has-hover ? #D94646 : #C93B3B);
                                                border-radius: 5px;
                                                opacity: root.is-uploading-log ? 0.65 : 1.0;

                                                Text {
                                                    text: root.upload-log-label;
                                                    color: #F4F4F5;
                                                    font-size: 12px;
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
                                                width: 88px;
                                                height: 28px;
                                                background: open-log-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #34343B;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Open Log";
                                                    color: #F4F4F5;
                                                    font-size: 12px;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                open-log-area := TouchArea {
                                                    clicked => { root.open-log-clicked(); }
                                                }
                                            }

                                            if root.has-vulkan-crash : Rectangle {
                                                width: 186px;
                                                height: 28px;
                                                background: vk-fallback-area.has-hover ? #27272D : #1F1F24;
                                                border-width: 1px;
                                                border-color: #C93B3B;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Switch to OpenGL & Relaunch";
                                                    color: #F4F4F5;
                                                    font-size: 12px;
                                                    font-weight: 500;
                                                    horizontal-alignment: center;
                                                    vertical-alignment: center;
                                                }

                                                vk-fallback-area := TouchArea {
                                                    clicked => { root.switch-opengl-relaunch-clicked(); }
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
                                        font-size: 12px;
                                        font-weight: 500;
                                    }

                                    HorizontalLayout {
                                        spacing: 10px;
                                        height: 54px;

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
                                                    font-size: 13px;
                                                    font-weight: 600;
                                                }

                                                Text {
                                                    text: "Auto-tuned loader and FPS stack";
                                                    color: #8E8E93;
                                                    font-size: 11px;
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
                                                    font-size: 13px;
                                                    font-weight: 600;
                                                }

                                                Text {
                                                    text: "Stock client without mod loader";
                                                    color: #8E8E93;
                                                    font-size: 11px;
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
                                        font-size: 12px;
                                        font-weight: 500;
                                    }

                                    HorizontalLayout {
                                        spacing: 10px;
                                        height: 36px;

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
                                                    font-size: 12px;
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
                                                    font-size: 12px;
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
                                                    font-size: 12px;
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
                            }

                            // Pinned Bottom Launch Bar (60px height, 1px top divider)
                            Rectangle {
                                height: 60px;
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
                                        font-size: 12px;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }

                                    Rectangle {
                                        width: 136px;
                                        height: 38px;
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
                                                font-size: 13px;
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
                                height: 32px;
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
                                        height: 30px;
                                        background: root.active-content-kind == kind-item.id
                                            ? #231618
                                            : (kind-area.has-hover ? #1F1F24 : transparent);
                                        border-width: 1px;
                                        border-color: root.active-content-kind == kind-item.id ? #C93B3B : #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: kind-item.label;
                                            color: root.active-content-kind == kind-item.id ? #F4F4F5 : #8E8E93;
                                            font-size: 12px;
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
                                        height: 30px;
                                        background: ch-btn.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.mod-update-channel;
                                            color: #D4D4D8;
                                            font-size: 11px;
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
                                        height: 30px;
                                        background: chk-upd-btn.has-hover ? #1F1F24 : #141417;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 5px;

                                        Text {
                                            text: root.updates-btn-text;
                                            color: #F4F4F5;
                                            font-size: 11px;
                                            font-weight: 500;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        chk-upd-btn := TouchArea {
                                            enabled: !root.is-mods-busy;
                                            clicked => { root.mods-check-updates-clicked(); }
                                        }
                                    }

                                    if root.has-mod-updates : Rectangle {
                                        width: 88px;
                                        height: 30px;
                                        background: upd-all-btn.pressed ? #A82E2E : (upd-all-btn.has-hover ? #D94646 : #C93B3B);
                                        border-radius: 5px;

                                        Text {
                                            text: "Update All";
                                            color: #F4F4F5;
                                            font-size: 11px;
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

                            // Search bar (hidden in Shots tab)
                            if root.active-content-kind != 3 : HorizontalLayout {
                                height: 34px;
                                spacing: 8px;

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 34px;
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
                                            font-size: 12px;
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
                                    height: 34px;
                                    background: search-go-area.pressed ? #A82E2E : (search-go-area.has-hover ? #D94646 : #C93B3B);
                                    border-radius: 6px;

                                    Text {
                                        text: "Search";
                                        color: #F4F4F5;
                                        font-size: 12px;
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

                                VerticalLayout {
                                    spacing: 0px;
                                    alignment: start;

                                    if root.active-content-kind == 3 && root.screenshots-list.length == 0 : Rectangle {
                                        height: 80px;
                                        Text {
                                            text: "No .png screenshots in instances/" + root.selected-instance-id + "/screenshots/";
                                            color: #8E8E93;
                                            font-size: 12px;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.active-content-kind == 3 && root.screenshots-list.length > 0 : VerticalLayout {
                                        spacing: 0px;

                                        for shot in root.screenshots-list : Rectangle {
                                            height: 48px;

                                            HorizontalLayout {
                                                spacing: 8px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    Text {
                                                        text: shot.filename;
                                                        color: #F4F4F5;
                                                        font-size: 12px;
                                                        font-weight: 500;
                                                        overflow: elide;
                                                    }

                                                    Text {
                                                        text: shot.size-text + " · " + shot.timestamp;
                                                        color: #8E8E93;
                                                        font-size: 11px;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 54px;
                                                    height: 26px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-copy-btn.has-hover ? #1F1F24 : #141417;
                                                    border-width: 1px;
                                                    border-color: #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Copy";
                                                        color: #F4F4F5;
                                                        font-size: 11px;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    shot-copy-btn := TouchArea {
                                                        clicked => { root.screenshot-copy-clicked(shot.path); }
                                                    }
                                                }

                                                Rectangle {
                                                    width: 82px;
                                                    height: 26px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-open-btn.has-hover ? #1F1F24 : #141417;
                                                    border-width: 1px;
                                                    border-color: #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Open Folder";
                                                        color: #F4F4F5;
                                                        font-size: 11px;
                                                        horizontal-alignment: center;
                                                        vertical-alignment: center;
                                                    }

                                                    shot-open-btn := TouchArea {
                                                        clicked => { root.screenshot-open-folder-clicked(); }
                                                    }
                                                }

                                                Rectangle {
                                                    width: 58px;
                                                    height: 26px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: shot-del-btn.has-hover ? #231618 : #141417;
                                                    border-width: 1px;
                                                    border-color: shot-del-btn.has-hover ? #C93B3B : #242429;
                                                    border-radius: 4px;

                                                    Text {
                                                        text: "Delete";
                                                        color: #EF4444;
                                                        font-size: 11px;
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
                                            font-size: 12px;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.active-content-kind != 3 && !root.showing-search-results : VerticalLayout {
                                        spacing: 0px;

                                        for item in root.installed-mods : Rectangle {
                                            height: 50px;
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
                                                            font-size: 13px;
                                                            font-weight: 500;
                                                            vertical-alignment: center;
                                                        }

                                                        if item.is-core : Text {
                                                            text: "Core";
                                                            color: #8E8E93;
                                                            font-size: 11px;
                                                            vertical-alignment: center;
                                                        }

                                                        if item.has-update : Text {
                                                            text: "Update: " + item.update-version;
                                                            color: #C93B3B;
                                                            font-size: 11px;
                                                            font-weight: 500;
                                                            vertical-alignment: center;
                                                        }
                                                    }

                                                    Text {
                                                        text: item.filename + " · " + item.size-text;
                                                        color: #8E8E93;
                                                        font-size: 11px;
                                                        overflow: elide;
                                                    }
                                                }

                                                HorizontalLayout {
                                                    spacing: 6px;

                                                    if item.has-update : Rectangle {
                                                        width: 68px;
                                                        height: 26px;
                                                        y: (parent.height - self.height) / 2;
                                                        background: upd-row-area.pressed ? #A82E2E : (upd-row-area.has-hover ? #D94646 : #C93B3B);
                                                        border-radius: 4px;

                                                        Text {
                                                            text: "Update";
                                                            color: #F4F4F5;
                                                            font-size: 11px;
                                                            font-weight: 500;
                                                            horizontal-alignment: center;
                                                            vertical-alignment: center;
                                                        }

                                                        upd-row-area := TouchArea {
                                                            enabled: !root.is-mods-busy;
                                                            clicked => { root.mods-update-clicked(item.sha1); }
                                                        }
                                                    }

                                                    if root.active-content-kind == 0 : Rectangle {
                                                        width: 58px;
                                                        height: 26px;
                                                        y: (parent.height - self.height) / 2;
                                                        background: item.locked ? #231618 : (lock-row-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: item.locked ? #C93B3B : #242429;
                                                        border-radius: 4px;

                                                        Text {
                                                            text: item.locked ? "Locked" : "Lock";
                                                            color: item.locked ? #F4F4F5 : #A1A1AA;
                                                            font-size: 11px;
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
                                                        height: 26px;
                                                        y: (parent.height - self.height) / 2;
                                                        background: item.enabled ? #231618 : (toggle-row-area.has-hover ? #1F1F24 : #141417);
                                                        border-width: 1px;
                                                        border-color: item.enabled ? #C93B3B : #242429;
                                                        border-radius: 4px;

                                                        Text {
                                                            text: item.enabled ? "ON" : "OFF";
                                                            color: item.enabled ? #F4F4F5 : #8E8E93;
                                                            font-size: 11px;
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
                                                        height: 26px;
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
                                            font-size: 12px;
                                            font-weight: 500;
                                        }

                                        Rectangle { height: 6px; }

                                        for rec in root.recommended-mods : Rectangle {
                                            height: 50px;

                                            HorizontalLayout {
                                                spacing: 10px;

                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 2px;

                                                    Text {
                                                        text: rec.title;
                                                        color: #F4F4F5;
                                                        font-size: 13px;
                                                        font-weight: 500;
                                                    }

                                                    Text {
                                                        text: rec.description;
                                                        color: #8E8E93;
                                                        font-size: 11px;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 78px;
                                                    height: 28px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: rec.installed ? #141417 : (rec.installing ? #231618 : (rec-inst-area.pressed ? #A82E2E : (rec-inst-area.has-hover ? #D94646 : #C93B3B)));
                                                    border-width: (rec.installed || rec.installing) ? 1px : 0px;
                                                    border-color: rec.installing ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: rec.installed ? "Installed" : (rec.installing ? "Installing" : "Install");
                                                        color: rec.installed ? #8E8E93 : #F4F4F5;
                                                        font-size: 11px;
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
                                            font-size: 12px;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }
                                    }

                                    if root.showing-search-results : VerticalLayout {
                                        spacing: 0px;

                                        for hit in root.search-mods : Rectangle {
                                            height: 52px;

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
                                                            font-size: 13px;
                                                            font-weight: 500;
                                                        }

                                                        Text {
                                                            text: hit.downloads-text;
                                                            color: #8E8E93;
                                                            font-size: 11px;
                                                            vertical-alignment: center;
                                                        }
                                                    }

                                                    Text {
                                                        text: hit.description;
                                                        color: #8E8E93;
                                                        font-size: 11px;
                                                        overflow: elide;
                                                    }
                                                }

                                                Rectangle {
                                                    width: 78px;
                                                    height: 28px;
                                                    y: (parent.height - self.height) / 2;
                                                    background: hit.installed ? #141417 : (hit.installing ? #231618 : (hit-inst-area.pressed ? #A82E2E : (hit-inst-area.has-hover ? #D94646 : #C93B3B)));
                                                    border-width: (hit.installed || hit.installing) ? 1px : 0px;
                                                    border-color: hit.installing ? #C93B3B : #242429;
                                                    border-radius: 5px;

                                                    Text {
                                                        text: hit.installed ? "Installed" : (hit.installing ? "Installing" : "Install");
                                                        color: hit.installed ? #8E8E93 : #F4F4F5;
                                                        font-size: 11px;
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
                                font-size: 11px;
                                overflow: elide;
                            }
                        }

                        // =====================================================
                        // Tuning View (active-tab == 2)
                        // =====================================================
                        if root.active-tab == 2 : ScrollView {
                            vertical-stretch: 1;

                            VerticalLayout {
                                padding: 24px;
                                spacing: 0px;
                                alignment: start;

                                // Row 1: Garbage Collector
                                Rectangle {
                                    height: 56px;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        VerticalLayout {
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Garbage collector";
                                                color: #F4F4F5;
                                                font-size: 13px;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: root.zgc-eligible
                                                    ? "Choose between low-pause G1GC and Generational ZGC"
                                                    : "Auto G1GC (GenZGC requires 6+ cores and 16 GB+ RAM)";
                                                color: #8E8E93;
                                                font-size: 11px;
                                            }
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;
                                            y: (parent.height - 30px) / 2;
                                            height: 30px;

                                            Rectangle {
                                                width: 90px;
                                                height: 30px;
                                                background: !root.use-zgc ? #231618 : (g1-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: !root.use-zgc ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Auto G1GC";
                                                    color: !root.use-zgc ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px;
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
                                                height: 30px;
                                                opacity: root.zgc-eligible ? 1.0 : 0.4;
                                                background: root.use-zgc ? #231618 : (zgc-area.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.use-zgc ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "GenZGC";
                                                    color: root.use-zgc ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px;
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

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 2: Graphics API (26.2+)
                                Rectangle {
                                    height: 56px;
                                    opacity: root.manage-show-graphics-api ? 1.0 : 0.45;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        VerticalLayout {
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Graphics API";
                                                color: #F4F4F5;
                                                font-size: 13px;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: root.manage-show-graphics-api
                                                    ? "Select rendering backend for Minecraft 26.2+"
                                                    : "Available on Minecraft 26.2 and newer";
                                                color: #8E8E93;
                                                font-size: 11px;
                                            }
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;
                                            y: (parent.height - 30px) / 2;
                                            height: 30px;

                                            for api in ["Auto", "Vulkan", "OpenGL"] : Rectangle {
                                                width: 68px;
                                                height: 30px;
                                                background: root.manage-graphics-api == api ? #231618 : (api-btn.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: root.manage-graphics-api == api ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: api;
                                                    color: root.manage-graphics-api == api ? #F4F4F5 : #A1A1AA;
                                                    font-size: 12px;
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

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Row 3: Allocated Heap
                                Rectangle {
                                    height: 52px;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        Text {
                                            text: "Allocated heap";
                                            color: #F4F4F5;
                                            font-size: 13px;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        Text {
                                            text: root.jvm-summary != "" ? root.jvm-summary : "Auto-tuned";
                                            color: #D4D4D8;
                                            font-size: 12px;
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
                                    height: 56px;

                                    HorizontalLayout {
                                        alignment: space-between;
                                        spacing: 16px;

                                        Text {
                                            text: "Quick-play server";
                                            color: #F4F4F5;
                                            font-size: 13px;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 8px;
                                            y: (parent.height - 30px) / 2;
                                            height: 30px;

                                            Rectangle {
                                                width: 220px;
                                                height: 30px;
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
                                                        font-size: 12px;
                                                        vertical-alignment: center;
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: 64px;
                                                height: 30px;
                                                background: qp-tuning-save.pressed ? #26262C : (qp-tuning-save.has-hover ? #1F1F24 : #141417);
                                                border-width: 1px;
                                                border-color: qp-tuning-save.has-hover ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Save";
                                                    color: #F4F4F5;
                                                    font-size: 12px;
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
                                    height: 56px;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        VerticalLayout {
                                            alignment: center;
                                            spacing: 2px;

                                            Text {
                                                text: "Process sandbox";
                                                color: #F4F4F5;
                                                font-size: 13px;
                                                font-weight: 500;
                                            }

                                            Text {
                                                text: "Isolate game process environment and natives";
                                                color: #8E8E93;
                                                font-size: 11px;
                                            }
                                        }

                                        Rectangle {
                                            width: 58px;
                                            height: 30px;
                                            y: (parent.height - self.height) / 2;
                                            background: root.enable-sandbox ? #231618 : (sandbox-tuning-area.has-hover ? #1F1F24 : #141417);
                                            border-width: 1px;
                                            border-color: root.enable-sandbox ? #C93B3B : #242429;
                                            border-radius: 5px;

                                            Text {
                                                text: root.enable-sandbox ? "ON" : "OFF";
                                                color: root.enable-sandbox ? #F4F4F5 : #8E8E93;
                                                font-size: 12px;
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

                                    Rectangle {
                                        y: parent.height - 1px;
                                        width: 100%;
                                        height: 1px;
                                        background: #242429;
                                    }
                                }

                                // Optional Ornithe modules row (when Ornithe instance is active)
                                if root.selected-instance-loader == "Ornithe" : Rectangle {
                                    height: 56px;
                                    opacity: root.use-performance-profile ? 1.0 : 0.45;

                                    HorizontalLayout {
                                        alignment: space-between;

                                        Text {
                                            text: "Ornithe modules";
                                            color: #F4F4F5;
                                            font-size: 13px;
                                            font-weight: 500;
                                            vertical-alignment: center;
                                        }

                                        HorizontalLayout {
                                            spacing: 6px;
                                            y: (parent.height - 30px) / 2;
                                            height: 30px;

                                            Rectangle {
                                                width: 74px;
                                                height: 30px;
                                                background: (root.use-performance-profile && root.enable-sarcio) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-sarcio) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Sarcio";
                                                    color: (root.use-performance-profile && root.enable-sarcio) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px;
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
                                                height: 30px;
                                                background: (root.use-performance-profile && root.enable-dynamic-fps) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-dynamic-fps) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Dynamic FPS";
                                                    color: (root.use-performance-profile && root.enable-dynamic-fps) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px;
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
                                                height: 30px;
                                                background: (root.use-performance-profile && root.enable-spark) ? #231618 : #141417;
                                                border-width: 1px;
                                                border-color: (root.use-performance-profile && root.enable-spark) ? #C93B3B : #242429;
                                                border-radius: 5px;

                                                Text {
                                                    text: "Spark";
                                                    color: (root.use-performance-profile && root.enable-spark) ? #F4F4F5 : #8E8E93;
                                                    font-size: 11px;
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

                                // Row 6: Detected Hardware (single clean muted row at the bottom)
                                Rectangle {
                                    height: 52px;

                                    HorizontalLayout {
                                        alignment: space-between;
                                        spacing: 12px;

                                        Text {
                                            text: "Detected hardware";
                                            color: #8E8E93;
                                            font-size: 12px;
                                            vertical-alignment: center;
                                        }

                                        Text {
                                            horizontal-stretch: 1;
                                            text: root.rescue-mode && root.rescue-badge-text != ""
                                                ? (root.hardware-summary + " · " + root.rescue-badge-text)
                                                : root.hardware-summary;
                                            color: #8E8E93;
                                            font-size: 12px;
                                            horizontal-alignment: right;
                                            vertical-alignment: center;
                                            overflow: elide;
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
                            font-size: 15px;
                            font-weight: 600;
                            vertical-alignment: center;
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px;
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
                            font-size: 12px;
                            font-weight: 500;
                        }

                        Rectangle {
                            height: 34px;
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
                                    font-size: 12px;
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
                            font-size: 12px;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 6px;

                            for ver in ["26.1.2", "1.21.11", "1.21.4", "1.8.9"] : Rectangle {
                                horizontal-stretch: 1;
                                height: 28px;
                                background: root.new-instance-version == ver ? #231618 : #121214;
                                border-width: 1px;
                                border-color: root.new-instance-version == ver ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: ver;
                                    color: root.new-instance-version == ver ? #F4F4F5 : #A1A1AA;
                                    font-size: 11px;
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
                            height: 32px;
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
                                    font-size: 12px;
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
                                font-size: 12px;
                                font-weight: 500;
                            }

                            HorizontalLayout {
                                spacing: 4px;

                                for ldr in root.new-instance-loaders : Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px;
                                    background: root.new-instance-loader == ldr ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: root.new-instance-loader == ldr ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: ldr;
                                        color: root.new-instance-loader == ldr ? #F4F4F5 : #A1A1AA;
                                        font-size: 10px;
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
                                font-size: 12px;
                                font-weight: 500;
                            }

                            HorizontalLayout {
                                spacing: 4px;

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px;
                                    background: root.new-instance-perf ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: root.new-instance-perf ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: "Perf";
                                        color: root.new-instance-perf ? #F4F4F5 : #A1A1AA;
                                        font-size: 11px;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    TouchArea {
                                        clicked => { root.new-instance-perf = true; }
                                    }
                                }

                                Rectangle {
                                    horizontal-stretch: 1;
                                    height: 28px;
                                    background: !root.new-instance-perf ? #231618 : #121214;
                                    border-width: 1px;
                                    border-color: !root.new-instance-perf ? #C93B3B : #242429;
                                    border-radius: 5px;

                                    Text {
                                        text: "Stock";
                                        color: !root.new-instance-perf ? #F4F4F5 : #A1A1AA;
                                        font-size: 11px;
                                        font-weight: 500;
                                        horizontal-alignment: center;
                                        vertical-alignment: center;
                                    }

                                    TouchArea {
                                        clicked => { root.new-instance-perf = false; }
                                    }
                                }
                            }
                        }
                    }

                    if root.new-instance-error != "" : Text {
                        text: root.new-instance-error;
                        color: #EF4444;
                        font-size: 11px;
                        overflow: elide;
                    }

                    HorizontalLayout {
                        spacing: 8px;
                        alignment: space-between;

                        Rectangle {
                            width: 126px;
                            height: 34px;
                            background: import-mrpack-area.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: #242429;
                            border-radius: 5px;
                            opacity: root.is-importing-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-importing-mrpack ? "Importing..." : "Import .mrpack";
                                color: #D4D4D8;
                                font-size: 12px;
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
                                height: 34px;
                                background: cancel-inst-area.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Cancel";
                                    color: #A1A1AA;
                                    font-size: 12px;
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
                                height: 34px;
                                background: create-inst-area.pressed ? #A82E2E : (create-inst-area.has-hover ? #D94646 : #C93B3B);
                                border-radius: 5px;

                                Text {
                                    text: "Create";
                                    color: #F4F4F5;
                                    font-size: 12px;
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
                height: 460px;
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
                                font-size: 15px;
                                font-weight: 600;
                            }

                            Text {
                                text: root.selected-instance-version + " · " + root.selected-instance-loader + " · Playtime " + root.manage-playtime-text;
                                color: #8E8E93;
                                font-size: 11px;
                            }
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px;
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
                        height: 32px;
                        background: optifine-btn.has-hover ? #1F1F24 : #121214;
                        border-width: 1px;
                        border-color: optifine-btn.has-hover ? #C93B3B : #242429;
                        border-radius: 5px;

                        Text {
                            text: "Add Local OptiFine JAR";
                            color: #F4F4F5;
                            font-size: 12px;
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
                            font-size: 12px;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 32px;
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
                                        font-size: 12px;
                                        vertical-alignment: center;
                                    }
                                }
                            }

                            Rectangle {
                                width: 86px;
                                height: 32px;
                                background: clone-btn.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: clone-btn.has-hover ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Clone";
                                    color: #F4F4F5;
                                    font-size: 12px;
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

                    // Import / Cache
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px;
                            background: import-mc-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: import-mc-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Import from .minecraft";
                                color: #F4F4F5;
                                font-size: 11px;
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
                            height: 32px;
                            background: clear-cache-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: clear-cache-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;

                            Text {
                                text: "Clear Server Pack Cache";
                                color: #F4F4F5;
                                font-size: 11px;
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
                            height: 32px;
                            background: backup-now-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: backup-now-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-backing-up ? 0.65 : 1.0;

                            Text {
                                text: root.is-backing-up ? "Working..." : "Backup Now";
                                color: #F4F4F5;
                                font-size: 11px;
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
                            height: 32px;
                            background: restore-latest-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: restore-latest-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-backing-up ? 0.65 : 1.0;

                            Text {
                                text: "Restore Latest";
                                color: #F4F4F5;
                                font-size: 11px;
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
                        font-size: 11px;
                        overflow: elide;
                    }

                    // Modpack update / configs
                    HorizontalLayout {
                        spacing: 8px;

                        Rectangle {
                            horizontal-stretch: 1;
                            height: 32px;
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
                                    font-size: 11px;
                                    vertical-alignment: center;
                                }

                                Text {
                                    text: root.manage-keep-edited-configs ? "ON" : "OFF";
                                    color: root.manage-keep-edited-configs ? #C93B3B : #8E8E93;
                                    font-size: 11px;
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
                            height: 32px;
                            background: upd-mrpack-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: upd-mrpack-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-updating-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-updating-mrpack ? "Updating..." : "Update from .mrpack";
                                color: #F4F4F5;
                                font-size: 11px;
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
                            height: 32px;
                            background: export-mrpack-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: export-mrpack-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-exporting-mrpack ? 0.65 : 1.0;

                            Text {
                                text: root.is-exporting-mrpack ? "Exporting..." : "Export .mrpack";
                                color: #F4F4F5;
                                font-size: 11px;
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
                            height: 32px;
                            background: export-server-btn.has-hover ? #1F1F24 : #121214;
                            border-width: 1px;
                            border-color: export-server-btn.has-hover ? #C93B3B : #242429;
                            border-radius: 5px;
                            opacity: root.is-exporting-server ? 0.65 : 1.0;

                            Text {
                                text: root.is-exporting-server ? "Exporting..." : "Export Server";
                                color: #F4F4F5;
                                font-size: 11px;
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
                        font-size: 11px;
                        overflow: elide;
                    }

                    if root.manage-server-export-status != "" : Text {
                        text: root.manage-server-export-status;
                        color: #D4D4D8;
                        font-size: 11px;
                        overflow: elide;
                    }

                    if root.manage-import-status != "" : Text {
                        text: root.manage-import-status;
                        color: #D4D4D8;
                        font-size: 11px;
                        overflow: elide;
                    }

                    if root.manage-instance-error != "" : Text {
                        text: root.manage-instance-error;
                        color: #EF4444;
                        font-size: 11px;
                        overflow: elide;
                    }

                    // Delete Instance
                    Rectangle {
                        height: 32px;
                        background: root.manage-confirm-delete ? #C93B3B : (del-inst-btn.has-hover ? #231618 : #121214);
                        border-width: 1px;
                        border-color: #C93B3B;
                        border-radius: 5px;

                        Text {
                            text: root.manage-confirm-delete ? "Click again to permanently delete" : "Delete Instance";
                            color: root.manage-confirm-delete ? #F4F4F5 : #EF4444;
                            font-size: 12px;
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
                            font-size: 15px;
                            font-weight: 600;
                            vertical-alignment: center;
                        }

                        Rectangle {
                            width: 26px;
                            height: 26px;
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
                                height: 42px;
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
                                            font-size: 12px;
                                            font-weight: acct.active ? 600 : 400;
                                            overflow: elide;
                                        }

                                        Text {
                                            text: acct.kind;
                                            color: #8E8E93;
                                            font-size: 10px;
                                        }
                                    }

                                    if acct.active : Text {
                                        text: "Active";
                                        color: #C93B3B;
                                        font-size: 11px;
                                        font-weight: 500;
                                        vertical-alignment: center;
                                    }

                                    if !acct.active : Rectangle {
                                        width: 56px;
                                        height: 24px;
                                        y: (parent.height - self.height) / 2;
                                        background: acct-use-area.has-hover ? #27272D : #121214;
                                        border-width: 1px;
                                        border-color: #242429;
                                        border-radius: 4px;

                                        Text {
                                            text: "Use";
                                            color: #F4F4F5;
                                            font-size: 11px;
                                            horizontal-alignment: center;
                                            vertical-alignment: center;
                                        }

                                        acct-use-area := TouchArea {
                                            clicked => { root.account-selected(acct.id); }
                                        }
                                    }

                                    if root.accounts-list.length > 1 : Rectangle {
                                        width: 24px;
                                        height: 24px;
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
                            font-size: 12px;
                            font-weight: 500;
                        }

                        HorizontalLayout {
                            spacing: 8px;

                            Rectangle {
                                horizontal-stretch: 1;
                                height: 32px;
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
                                        font-size: 12px;
                                        vertical-alignment: center;
                                        accepted => {
                                            root.account-add-offline-clicked(root.offline-add-username);
                                        }
                                    }
                                }
                            }

                            Rectangle {
                                width: 86px;
                                height: 32px;
                                background: add-off-btn.has-hover ? #1F1F24 : #121214;
                                border-width: 1px;
                                border-color: add-off-btn.has-hover ? #C93B3B : #242429;
                                border-radius: 5px;

                                Text {
                                    text: "Add";
                                    color: #F4F4F5;
                                    font-size: 12px;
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
                            font-size: 12px;
                            font-weight: 500;
                        }

                        if root.msa-user-code == "" : Rectangle {
                            height: 34px;
                            background: msa-start-btn.pressed ? #A82E2E : (msa-start-btn.has-hover ? #D94646 : #C93B3B);
                            border-radius: 5px;

                            Text {
                                text: root.msa-is-polling ? "Requesting login code..." : "Sign in with Microsoft";
                                color: #F4F4F5;
                                font-size: 12px;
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
                                height: 36px;
                                background: #121214;
                                border-width: 1px;
                                border-color: #C93B3B;
                                border-radius: 5px;

                                Text {
                                    text: root.msa-user-code;
                                    color: #F4F4F5;
                                    font-size: 14px;
                                    font-weight: 600;
                                    letter-spacing: 2px;
                                    horizontal-alignment: center;
                                    vertical-alignment: center;
                                }
                            }

                            Rectangle {
                                width: 146px;
                                height: 36px;
                                background: msa-open-btn.pressed ? #A82E2E : (msa-open-btn.has-hover ? #D94646 : #C93B3B);
                                border-radius: 5px;

                                Text {
                                    text: "Copy Code & Open";
                                    color: #F4F4F5;
                                    font-size: 12px;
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
                            font-size: 11px;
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
            "--crash-instance" => {
                if let Some(inst) = args.get(i + 1) {
                    crash_instance = Some(inst.clone());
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
        } => {
            if let Err(err) = run_gui(crash_code, crash_log, vulkan_crash, crash_instance) {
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
            std::process::exit(1);
        }
    };
    let _ = fs::remove_file(spec_path);

    let spec: LaunchSpec = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("supervisor error: failed to parse launch spec: {err}");
            std::process::exit(1);
        }
    };

    match supervise_launch_spec(&spec, None) {
        Ok(result) => {
            if result.exit_code != 0 {
                reopen_gui_with_crash(
                    &spec.log_file,
                    result.exit_code,
                    result.vulkan_crash_detected,
                    &spec.instance_id,
                );
                std::process::exit(result.exit_code);
            }
        }
        Err(err) => {
            eprintln!("supervisor error: {err}");
            reopen_gui_with_crash(&spec.log_file, 1, false, &spec.instance_id);
            std::process::exit(1);
        }
    }
}

fn reopen_gui_with_crash(log_file: &Path, exit_code: i32, vulkan_crash: bool, instance_id: &str) {
    if let Ok(exe) = env::current_exe() {
        let mut cmd = Command::new(exe);
        cmd.arg("--last-crash-code")
            .arg(exit_code.to_string())
            .arg("--last-log")
            .arg(log_file);
        if vulkan_crash {
            cmd.arg("--vulkan-crash");
        }
        if !instance_id.trim().is_empty() {
            cmd.arg("--crash-instance").arg(instance_id);
        }
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn run_gui(
    crash_code: Option<i32>,
    crash_log: Option<PathBuf>,
    vulkan_crash: bool,
    crash_instance: Option<String>,
) -> Result<(), slint::PlatformError> {
    let layout = DataLayout::resolve(None).ok();
    let saved_cfg = layout.as_ref().map(load_config).unwrap_or_default();

    let probe = probe_and_generate(ProfileConfig { jdk_major: 25 });
    let zgc_eligible = probe.optional_zgc.is_some();

    let window = DeostoneWindow::new()?;
    window.set_window_icon(build_geometric_window_icon());
    window.set_hardware_summary(SharedString::from(format_hardware_summary(&probe.hardware)));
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

    let instances = layout
        .as_ref()
        .and_then(|l| list_instances(l).ok())
        .filter(|list| !list.is_empty())
        .unwrap_or_else(|| {
            vec![InstanceMetadata {
                id: DEFAULT_INSTANCE_ID.to_string(),
                name: "1.8.9 PvP".to_string(),
                mc_version: "1.8.9".to_string(),
                loader: ModLoader::Ornithe,
                loader_version: None,
                profile_preset: LaunchProfileKind::Performance,
                force_opengl: false,
                graphics_api_override: GraphicsApiOverride::Auto,
                quick_play_server: None,
                playtime_secs: 0,
                locked_mods: Vec::new(),
                update_channel: UpdateChannel::Release,
                created_at: String::new(),
            }]
        });

    let active_instance = crash_instance
        .as_deref()
        .and_then(|id| instances.iter().find(|i| i.id == id))
        .or_else(|| {
            saved_cfg
                .selected_instance_id
                .as_deref()
                .and_then(|id| instances.iter().find(|i| i.id == id))
        })
        .or_else(|| instances.first())
        .cloned()
        .expect("instances list is non-empty");

    let default_log = layout
        .as_ref()
        .map(|l| {
            active_instance
                .instance_dir(l)
                .join("logs")
                .join("deostone-latest.log")
        })
        .unwrap_or_else(|| PathBuf::from("deostone-latest.log"));
    let active_log_path = crash_log.unwrap_or(default_log);

    let mods_dir = layout
        .as_ref()
        .map(|l| active_instance.mods_dir(l))
        .unwrap_or_else(|| PathBuf::from(format!("instances/{}/mods", active_instance.id)));

    let active_inst_dir = layout
        .as_ref()
        .map(|l| active_instance.instance_dir(l));

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for GUI"),
    );
    let mod_state = Arc::new(Mutex::new(ModManagerState::new(
        mods_dir,
        active_instance.clone(),
        instances,
        accounts,
    )));
    apply_instances_to_window(&window, &mod_state, &tokio_rt);
    apply_accounts_to_window(&window, &mod_state);
    refresh_mods_ui_async(&window, &mod_state, &tokio_rt, true);

    if let Some(code) = crash_code {
        window.set_has_crash_banner(true);
        window.set_has_vulkan_crash(vulkan_crash);
        if vulkan_crash {
            window.set_crash_banner_text(SharedString::from(format!(
                "Vulkan crash detected (exit {code}). Switch this instance to OpenGL?"
            )));
        } else if let Some(diag) =
            analyze_crash_logs(Some(active_log_path.as_path()), active_inst_dir.as_deref())
        {
            window.set_crash_banner_text(SharedString::from(format!(
                "Crash (exit {code}): {}",
                diag.one_line()
            )));
        } else {
            window.set_crash_banner_text(SharedString::from(format!(
                "Last launch crashed with exit code {code} — check deostone-latest.log for details."
            )));
        }
        window.set_status_text(SharedString::from(format!(
            "Minecraft exited with code {code}"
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
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_else(|_| DEFAULT_INSTANCE_ID.to_string());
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
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_else(|_| DEFAULT_INSTANCE_ID.to_string());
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
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_else(|_| DEFAULT_INSTANCE_ID.to_string());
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
                .map(|g| g.active_instance.id.clone())
                .unwrap_or_else(|_| DEFAULT_INSTANCE_ID.to_string());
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
            let allowed = available_loaders_for_version(mc_ver.as_str());
            let labels: Vec<SharedString> =
                allowed.iter().map(|l| SharedString::from(l.as_str())).collect();
            w.set_new_instance_loaders(ModelRc::new(VecModel::from(labels.clone())));
            let current = w.get_new_instance_loader();
            if !labels.iter().any(|l| l == &current) {
                let rec = recommended_loader_for_version(mc_ver.as_str());
                w.set_new_instance_loader(SharedString::from(rec.as_str()));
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
                if api == GraphicsApiOverride::Vulkan {
                    guard.active_instance.force_opengl = false;
                }
                let inst_dir = guard.active_instance.instance_dir(&layout);
                if let Err(err) = save_instance_metadata(&inst_dir, &guard.active_instance) {
                    w.set_manage_instance_error(SharedString::from(err.to_string()));
                    return;
                }
                let active_id = guard.active_instance.id.clone();
                for item in &mut guard.instances {
                    if item.id == active_id {
                        item.graphics_api_override = api;
                        if api == GraphicsApiOverride::Vulkan {
                            item.force_opengl = false;
                        }
                    }
                }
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
                    .set_title("Select Local Server Export Folder")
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

                let res = export_local_server(&active_id, &output_dir);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_exporting_server(false);
                    match res {
                        Ok(summary) => {
                            let msg = format!(
                                "Server exported: {} mod(s) copied, {} client-only skipped",
                                summary.copied_mods,
                                summary.skipped_client_mods.len()
                            );
                            ui.set_manage_server_export_status(SharedString::from(msg.clone()));
                            ui.set_manage_instance_error(SharedString::from(""));
                            ui.set_status_text(SharedString::from(msg));
                            ui.set_is_error(false);
                        }
                        Err(err) => {
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Server export failed: {err}"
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
                Ok(g) => g.active_instance.id.clone(),
                Err(_) => return,
            };
            match delete_instance(&layout, &active_id) {
                Ok(fallback) => {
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
                    let _ = merge_options_file(&inst_dir.join("options.txt"), &managed);
                    let active_id = guard.active_instance.id.clone();
                    for item in &mut guard.instances {
                        if item.id == active_id {
                            item.force_opengl = true;
                            item.graphics_api_override = GraphicsApiOverride::OpenGL;
                        }
                    }
                }
            }
            w.set_has_vulkan_crash(false);
            w.set_has_crash_banner(false);
            trigger_launch_flow(&w, &state_vk);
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

            let (kind, mc_ver, loader_opt) = state
                .lock()
                .map(|g| {
                    (
                        g.content_kind,
                        g.active_instance.mc_version.clone(),
                        g.active_instance.loader.modrinth_loader().map(str::to_string),
                    )
                })
                .unwrap_or_else(|_| {
                    (
                        ContentKind::Mod,
                        "1.8.9".to_string(),
                        Some("ornithe".to_string()),
                    )
                });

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
            let (installed_snapshot, mods_dir, mc_ver, loader_opt, update_channel, locked_mods) =
                match state.lock() {
                    Ok(mut guard) => {
                        if let Ok(fresh) = scan_installed_mods(&guard.mods_dir) {
                            guard.installed = fresh;
                        }
                        (
                            guard.installed.clone(),
                            guard.mods_dir.clone(),
                            guard.active_instance.mc_version.clone(),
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

            let _ = mods_dir;
            w.set_is_mods_busy(true);
            w.set_updates_btn_text(SharedString::from("Checking..."));
            w.set_mods_is_error(false);
            w.set_mods_status_text(SharedString::from(format!(
                "Checking installed JAR hashes against Modrinth ({mc_ver} {loader_str})..."
            )));

            let ui_weak = w.as_weak();
            let state_bg = Arc::clone(&state);
            rt.spawn(async move {
                let res = check_mod_updates_with_policy(
                    &installed_snapshot,
                    &mc_ver,
                    &loader_str,
                    update_channel,
                    &locked_mods,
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
        let weak_lock = window.as_weak();
        let state_lock = Arc::clone(&mod_state);
        let rt_lock = Arc::clone(&tokio_rt);
        window.on_mods_lock_toggle_clicked(move |filename| {
            let Some(w) = weak_lock.upgrade() else {
                return;
            };
            let inst_id = match state_lock.lock() {
                Ok(guard) => guard.active_instance.id.clone(),
                Err(_) => return,
            };
            match toggle_mod_lock(&inst_id, filename.as_str()) {
                Ok(now_locked) => {
                    if let Ok(layout) = DataLayout::resolve(None) {
                        if let Ok(reloaded) = deostone_launch::load_instance(&layout, &inst_id) {
                            if let Ok(mut guard) = state_lock.lock() {
                                guard.active_instance = reloaded.clone();
                                if let Some(item) =
                                    guard.instances.iter_mut().find(|i| i.id == inst_id)
                                {
                                    item.locked_mods = reloaded.locked_mods.clone();
                                }
                                if now_locked {
                                    guard.updates.retain(|_, u| {
                                        let fname = u
                                            .installed_path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("");
                                        !is_mod_locked(&reloaded.locked_mods, fname)
                                    });
                                }
                            }
                        }
                    }
                    refresh_mods_ui_async(&w, &state_lock, &rt_lock, false);
                    w.set_mods_is_error(false);
                    w.set_mods_status_text(SharedString::from(format!(
                        "{} {}",
                        if now_locked { "Locked" } else { "Unlocked" },
                        clean_mod_display_name(filename.as_str())
                    )));
                }
                Err(err) => {
                    w.set_mods_is_error(true);
                    w.set_mods_status_text(SharedString::from(format!(
                        "Failed to toggle lock: {err}"
                    )));
                }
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
                    .set_title("Select Local Server Export Folder")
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

                let res = export_local_server(&active_id, &output_dir);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_weak.upgrade() else {
                        return;
                    };
                    ui.set_is_exporting_server(false);
                    match res {
                        Ok(summary) => {
                            let msg = format!(
                                "Server exported: {} mod(s) copied, {} client-only skipped",
                                summary.copied_mods,
                                summary.skipped_client_mods.len()
                            );
                            ui.set_manage_server_export_status(SharedString::from(msg.clone()));
                            ui.set_manage_instance_error(SharedString::from(""));
                            ui.set_status_text(SharedString::from(msg));
                            ui.set_is_error(false);
                        }
                        Err(err) => {
                            ui.set_manage_instance_error(SharedString::from(format!(
                                "Server export failed: {err}"
                            )));
                        }
                    }
                });
            });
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
                let res = update_mod(&update_info.installed_path, &update_info.new_version).await;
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
            let (kind, target_dir, mods_dir, instance_dir, mc_ver, loader_opt) = match state.lock() {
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
                        guard
                            .active_instance
                            .loader
                            .modrinth_loader()
                            .map(str::to_string),
                    )
                }
                Err(_) => return,
            };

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
                    _ => install_content(
                        &target_dir,
                        kind,
                        &pid,
                        &mc_ver,
                        loader_opt.as_deref(),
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
                                    let mut msg = format!(
                                        "Installed: {}",
                                        outcome.installed_files.join(", ")
                                    );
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
        let _ = Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

struct WindowConfigSnapshot {
    use_performance_profile: bool,
    use_zgc: bool,
    zgc_eligible: bool,
    enable_sarcio: bool,
    enable_dynamic_fps: bool,
    enable_spark: bool,
    enable_sandbox: bool,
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
            selected_instance_id: Some(self.selected_instance_id),
            msa_client_id: existing.msa_client_id,
            update_repo: existing.update_repo,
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
    let active_account = state_launch
        .lock()
        .ok()
        .and_then(|g| g.accounts.active_account().cloned())
        .unwrap_or_else(|| SavedAccount::offline("Player"));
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

    let active_inst = state_launch
        .lock()
        .map(|g| g.active_instance.clone())
        .unwrap_or_else(|_| InstanceMetadata {
            id: DEFAULT_INSTANCE_ID.to_string(),
            name: "1.8.9 PvP".to_string(),
            mc_version: "1.8.9".to_string(),
            loader: ModLoader::Ornithe,
            loader_version: None,
            profile_preset: LaunchProfileKind::Performance,
            force_opengl: false,
            graphics_api_override: GraphicsApiOverride::Auto,
            quick_play_server: None,
            playtime_secs: 0,
            locked_mods: Vec::new(),
            update_channel: UpdateChannel::Release,
            created_at: String::new(),
        });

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
                    match ensure_valid_minecraft_session_blocking(&layout, &cfg, &active_account) {
                        Ok(acc) => {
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
            quick_play_server: active_inst.quick_play_server,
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
                        let mut cmd = Command::new(exe);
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
        Command::new("xdg-open").arg(dir).spawn()?;
        Ok(())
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
        Command::new("xdg-open").arg(file).spawn()?;
        Ok(())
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

struct ModManagerState {
    mods_dir: PathBuf,
    content_kind: ContentKind,
    active_instance: InstanceMetadata,
    instances: Vec<InstanceMetadata>,
    accounts: AccountsStore,
    installed: Vec<InstalledMod>,
    updates: BTreeMap<String, ModUpdateInfo>,
    search_hits: Vec<ModrinthSearchHit>,
    installing_ids: HashSet<String>,
    installed_project_ids: HashSet<String>,
    content_cache: HashMap<(String, ContentKind), Vec<InstalledMod>>,
    screenshots_cache: HashMap<String, Vec<CachedScreenshot>>,
    backup_status_cache: HashMap<String, String>,
}

impl ModManagerState {
    fn new(
        mods_dir: PathBuf,
        active_instance: InstanceMetadata,
        instances: Vec<InstanceMetadata>,
        accounts: AccountsStore,
    ) -> Self {
        Self {
            mods_dir,
            content_kind: ContentKind::Mod,
            active_instance,
            instances,
            accounts,
            installed: Vec::new(),
            updates: BTreeMap::new(),
            search_hits: Vec::new(),
            installing_ids: HashSet::new(),
            installed_project_ids: HashSet::new(),
            content_cache: HashMap::new(),
            screenshots_cache: HashMap::new(),
            backup_status_cache: HashMap::new(),
        }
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
    let active_id = guard.active_instance.id.clone();
    drop(guard);
    refresh_backup_status_async(w, state, rt, &active_id, false);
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
        let res = tokio::task::spawn_blocking(move || scan_installed_content(&dir, kind)).await;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match res {
                Ok(Ok(items)) => {
                    if let Ok(mut g) = state_bg.lock() {
                        g.content_cache.insert((active_id.clone(), kind), items.clone());
                        if g.active_instance.id == active_id && g.content_kind == kind {
                            g.installed = items;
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

fn build_installed_mod_model(state: &ModManagerState) -> ModelRc<GuiInstalledMod> {
    let rows: Vec<GuiInstalledMod> = state
        .installed
        .iter()
        .map(|m| {
            let upd = state.updates.get(&m.sha1.to_ascii_lowercase());
            GuiInstalledMod {
                filename: SharedString::from(m.filename.clone()),
                display_name: SharedString::from(clean_mod_display_name(&m.filename)),
                size_text: SharedString::from(format_bytes(m.size_bytes)),
                sha1: SharedString::from(m.sha1.clone()),
                enabled: m.enabled,
                is_core: m.is_core,
                locked: is_mod_locked(&state.active_instance.locked_mods, &m.filename),
                has_update: upd.is_some(),
                update_version: SharedString::from(
                    upd.map(|u| u.new_version.version_number.clone())
                        .unwrap_or_default(),
                ),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn build_search_mod_model(state: &ModManagerState) -> ModelRc<GuiSearchMod> {
    let rows: Vec<GuiSearchMod> = state
        .search_hits
        .iter()
        .map(|hit| GuiSearchMod {
            project_id: SharedString::from(hit.project_id.clone()),
            slug: SharedString::from(hit.slug.clone()),
            title: SharedString::from(hit.title.clone()),
            description: SharedString::from(hit.description.clone()),
            downloads_text: SharedString::from(format_downloads(hit.downloads)),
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
                "--last-crash-code".to_string(),
                "255".to_string(),
                "--last-log".to_string(),
                "C:\\logs\\deostone-latest.log".to_string(),
                "--vulkan-crash".to_string(),
                "--crash-instance".to_string(),
                "26.4-survival".to_string(),
            ]),
            AppMode::Gui {
                crash_code: Some(255),
                crash_log: Some(PathBuf::from("C:\\logs\\deostone-latest.log")),
                vulkan_crash: true,
                crash_instance: Some("26.4-survival".to_string()),
            }
        );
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
}
