use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use deostone_launch::manifest::{
    AssetIndexRef, DownloadArtifact, GameArgContext, JavaVersionSpec, Library, LibraryDownloads,
    ModernArguments, Rule, VersionDownloads, VersionJson, evaluate_modern_arguments,
    maven_coord_to_path, resolve_native_classifier, rules_allow, substitute_jvm_placeholders,
};
use deostone_launch::natives::{
    NativeJarSpec, SPLIT_NATIVE_SUBDIRS, ensure_split_native_subdirs, prepare_ephemeral_natives,
};
use deostone_launch::{
    AccountKind, AccountsStore, BRIGADIER_COORD, ContentKind, DEFAULT_INSTANCE_ID, DataLayout,
    DeostoneConfig, ExportCandidateFile, FASTUTIL_COORD, FabricLoaderListing, FabricLoaderVersion,
    GraphicsApiOverride, InstallProfileJson, InstalledMod, InstanceMetadata, JvmFlagCache,
    LaunchProfileKind, LaunchSpec, LaunchTimings, LoaderOverlay, MODERN_FABRIC_PERF_MODS,
    MODERN_NEOFORGE_PERF_MODS, MODRINTH_SEARCH_FACETS, MODRINTH_USER_AGENT, ModLoader, ModOrigin,
    ModSelection, ModrinthFile,
    ModrinthVersion, MrpackEnv, MrpackFile, MrpackIndex, OrnitheLoaderListing,
    OrnitheLoaderVersion, OverlayLibrary, PERFORMANCE_MOD_SLUGS, PORTABLE_DATA_DIR,
    PORTABLE_MARKER_FILE, ProbeCache, adoptium_temurin_url, available_loaders_for_version,
    build_maven_candidate_urls, build_mod_plan, build_mod_plan_with_rescue,
    build_modrinth_content_search_facets, build_modrinth_content_search_url,
    build_modrinth_search_url, build_mrpack_export_plan, build_vanilla_optifine_overlay,
    clone_instance, config_path, create_instance, delete_content_file, delete_instance,
    delete_mod, disable_mod_jars, ensure_brigadier_in_overlay, ensure_immediatelyfast_intel_fix,
    ensure_ornithe_required_libraries, evaluate_game_args_for_os, evaluate_vulkan_watchdog,
    extract_probed_gc_header_flags, fabric_v2_loader_list_url, fabric_v2_profile_json_url,
    filter_supported_jvm_flags_cached, find_optifine_mod_jar, flag_cache_path, get_recommended_mods,
    gpu_cache_key, has_iris_installed, install_local_optifine_jar, is_iris_filename,
    is_jvm_flag_output_supported, is_legacy_optifine_eligible, is_modern_iris_eligible,
    is_opengl_only_iris_for_26_3, is_vulkan_crash_log_line, list_instances, load_config,
    load_instance, load_accounts, map_adoptium_target, map_xsts_error, maven_coord_identity,
    merge_colon_kv_content, redact_game_args, resolve_msa_client_id, save_accounts,
    merge_instance_options_with_override, merge_overlay_into_version, offline_player_uuid,
    ornithe_v3_libraries_url, ornithe_v3_loader_list_url, ornithe_v3_profile_json_url,
    parse_batch_update_response, parse_java_major_version,
    parse_legacy_forge_overlay_from_profile, parse_neoforge_mc_version, probe_cache_path,
    probe_graphics_cached, quilt_v3_loader_list_url, quilt_v3_profile_json_url,
    resolve_data_root_with_exe, resolve_mrpack_loader_and_mc, rewrite_legacy_forge_maven_url,
    save_config, save_jvm_flag_cache, save_probe_cache, scan_installed_content,
    scan_installed_mods, select_fabric_loader_version, select_latest_modrinth_content_version,
    select_latest_modrinth_version, select_latest_neoforge_version, select_ornithe_loader_version,
    select_quilt_loader_version, select_required_java_major, should_include_mrpack_file,
    strip_compact_object_headers_if_unsupported, sync_local_deostone_client_mod,
    sync_local_deostone_client_modern_mod, toggle_content_file, toggle_mod,
    validate_mrpack_rel_path,
};
use deostone_probe::{GcKind, GraphicsBackend, ProfileConfig, probe_and_generate};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}_{nanos}"))
}

#[test]
fn offline_uuid_v3_matches_java_steve() {
    assert_eq!(
        offline_player_uuid("Steve"),
        "5627dd98-e6be-3c21-b8a8-e92344183641"
    );
    // Case sensitivity check: "steve" != "Steve".
    assert_ne!(
        offline_player_uuid("steve"),
        "5627dd98-e6be-3c21-b8a8-e92344183641"
    );
}

#[test]
fn options_txt_non_destructive_merge_preserves_keybinds_and_updates_managed_keys() {
    let existing = "\
key_key.attack:key.mouse.left
key_key.forward:17
soundCategory_master:0.5
lang:en_US
useVbo:false
renderDistance:20
ofRenderRegions:false
";

    let mut managed = BTreeMap::new();
    managed.insert("useVbo".to_string(), "true".to_string());
    managed.insert("fboEnable".to_string(), "true".to_string());
    managed.insert("renderDistance".to_string(), "12".to_string());

    let merged = merge_colon_kv_content(existing, &managed);

    // Existing user keys remain intact.
    assert!(merged.contains("key_key.attack:key.mouse.left\n"));
    assert!(merged.contains("key_key.forward:17\n"));
    assert!(merged.contains("soundCategory_master:0.5\n"));
    assert!(merged.contains("lang:en_US\n"));
    assert!(merged.contains("ofRenderRegions:false\n"));

    // Managed keys are updated or appended without duplicating existing keys.
    assert!(merged.contains("useVbo:true\n"));
    assert!(!merged.contains("useVbo:false\n"));
    assert!(merged.contains("renderDistance:12\n"));
    assert!(!merged.contains("renderDistance:20\n"));
    assert!(merged.contains("fboEnable:true\n"));
}

#[test]
fn ephemeral_native_extraction_excludes_meta_inf_and_sweeps_orphans() {
    let root = temp_test_dir("deostone_natives_test");
    let instance_dir = root.join("instance");
    let orphan_dir = instance_dir.join("natives").join("old-orphan-dir");
    fs::create_dir_all(&orphan_dir).unwrap();
    fs::write(orphan_dir.join("stale.dll"), b"stale").unwrap();

    fs::create_dir_all(&root).unwrap();
    let jar_path = root.join("lwjgl-platform-natives.jar");
    {
        let file = File::create(&jar_path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zip.add_directory("META-INF/", opts).unwrap();
        zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
        zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
        zip.start_file("META-INF/INDEX.LIST", opts).unwrap();
        zip.write_all(b"index\n").unwrap();
        zip.start_file("lwjgl64.dll", opts).unwrap();
        zip.write_all(b"fake-native-binary").unwrap();
        zip.finish().unwrap();
    }

    let specs = vec![NativeJarSpec {
        path: jar_path,
        exclude_prefixes: vec!["META-INF/".to_string()],
    }];

    let guard = prepare_ephemeral_natives(&instance_dir, &specs).unwrap();
    let natives_dir = guard.path().to_path_buf();

    // Orphaned directory was swept on launch.
    assert!(!orphan_dir.exists());

    // Native binary was extracted, while META-INF was excluded.
    assert!(natives_dir.join("lwjgl64.dll").is_file());
    assert!(!natives_dir.join("META-INF").exists());
    assert!(!natives_dir.join("META-INF/MANIFEST.MF").exists());

    // Cleanup removes ephemeral natives directory.
    guard.cleanup();
    assert!(!natives_dir.exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mojang_rules_and_native_classifier_expansion() {
    let osx_only_rules = vec![Rule {
        action: "allow".to_string(),
        os: Some(deostone_launch::manifest::OsRule {
            name: Some("osx".to_string()),
            arch: None,
            version: None,
        }),
        features: None,
    }];
    assert!(rules_allow(Some(&osx_only_rules), "osx", "x86_64"));
    assert!(!rules_allow(Some(&osx_only_rules), "windows", "x86_64"));

    let disallow_osx_rules = vec![
        Rule {
            action: "allow".to_string(),
            os: None,
            features: None,
        },
        Rule {
            action: "disallow".to_string(),
            os: Some(deostone_launch::manifest::OsRule {
                name: Some("osx".to_string()),
                arch: None,
                version: None,
            }),
            features: None,
        },
    ];
    assert!(rules_allow(Some(&disallow_osx_rules), "windows", "x86_64"));
    assert!(rules_allow(Some(&disallow_osx_rules), "linux", "x86_64"));
    assert!(!rules_allow(Some(&disallow_osx_rules), "osx", "x86_64"));

    let mut natives = BTreeMap::new();
    natives.insert("windows".to_string(), "natives-windows-${arch}".to_string());
    natives.insert("linux".to_string(), "natives-linux".to_string());
    let lib = Library {
        name: "tv.twitch:twitch-platform:6.5".to_string(),
        downloads: None,
        url: None,
        rules: None,
        natives: Some(natives),
        extract: None,
    };
    assert_eq!(
        resolve_native_classifier(&lib, "windows", "64").as_deref(),
        Some("natives-windows-64")
    );
    assert_eq!(
        resolve_native_classifier(&lib, "linux", "64").as_deref(),
        Some("natives-linux")
    );
    assert_eq!(
        maven_coord_to_path("org.lwjgl.lwjgl:lwjgl:2.9.4-nightly-20150209", None).as_deref(),
        Some("org/lwjgl/lwjgl/lwjgl/2.9.4-nightly-20150209/lwjgl-2.9.4-nightly-20150209.jar")
    );
}

#[test]
fn parses_java_major_versions() {
    assert_eq!(
        parse_java_major_version("java version \"1.8.0_401\"\nJava(TM) SE Runtime Environment"),
        Some(8)
    );
    assert_eq!(
        parse_java_major_version("openjdk version \"17.0.10\" 2024-01-16"),
        Some(17)
    );
    assert_eq!(
        parse_java_major_version("openjdk version \"21.0.5\" 2024-10-15 LTS"),
        Some(21)
    );
    assert_eq!(
        parse_java_major_version("openjdk version \"25-ea\" 2025-09-16"),
        Some(25)
    );
}

#[test]
fn ornithe_merge_deduplicates_libraries_and_overrides_main_class() {
    let vanilla = VersionJson {
        id: "1.8.9".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: Some("--username ${auth_player_name}".to_string()),
        arguments: None,
        java_version: None,
        asset_index: AssetIndexRef {
            id: "1.8".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/1.8.json".to_string(),
        },
        assets: Some("1.8".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: vec![
            Library {
                name: "org.ow2.asm:asm:5.0.3".to_string(),
                downloads: Some(LibraryDownloads {
                    artifact: Some(DownloadArtifact {
                        path: Some("org/ow2/asm/asm/5.0.3/asm-5.0.3.jar".to_string()),
                        sha1: "aaaa".to_string(),
                        size: None,
                        url: "https://libraries.minecraft.net/org/ow2/asm/asm/5.0.3/asm-5.0.3.jar"
                            .to_string(),
                    }),
                    classifiers: BTreeMap::new(),
                }),
                url: None,
                rules: None,
                natives: None,
                extract: None,
            },
            Library {
                name: "com.google.guava:guava:17.0".to_string(),
                downloads: Some(LibraryDownloads {
                    artifact: Some(DownloadArtifact {
                        path: Some("com/google/guava/guava/17.0/guava-17.0.jar".to_string()),
                        sha1: "bbbb".to_string(),
                        size: None,
                        url: "https://libraries.minecraft.net/com/google/guava/guava/17.0/guava-17.0.jar"
                            .to_string(),
                    }),
                    classifiers: BTreeMap::new(),
                }),
                url: None,
                rules: None,
                natives: None,
                extract: None,
            },
        ],
    };

    let ornithe = LoaderOverlay {
        id: "fabric-loader-0.20.1-1.8.9-ornithe-gen2".to_string(),
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        minecraft_arguments: None,
        arguments: Some(ModernArguments {
            jvm: vec![
                serde_json::json!("-Dfabric.fixPackageAccess=true"),
                serde_json::json!("-Dfabric.gameVersion=1.8.9"),
            ],
            game: vec![],
        }),
        libraries: vec![
            OverlayLibrary {
                name: "org.ow2.asm:asm:9.10.1".to_string(),
                url: Some("https://maven.fabricmc.net/".to_string()),
                sha1: Some("cccc".to_string()),
                sha512: None,
                size: None,
            },
            OverlayLibrary {
                name: "net.ornithemc:calamus-intermediary-gen2:1.8.9".to_string(),
                url: Some("https://maven.ornithemc.net/releases/".to_string()),
                sha1: None,
                sha512: None,
                size: None,
            },
        ],
    };

    let (merged, extra_jvm, extra_game, overlay_urls) =
        merge_overlay_into_version(vanilla, &ornithe);

    assert_eq!(
        merged.main_class,
        "net.fabricmc.loader.impl.launch.knot.KnotClient"
    );
    assert_eq!(
        extra_jvm,
        vec![
            "-Dfabric.fixPackageAccess=true".to_string(),
            "-Dfabric.gameVersion=1.8.9".to_string(),
        ]
    );
    assert!(extra_game.is_empty());

    // org.ow2.asm:asm:5.0.3 was overridden by 9.10.1 without duplication.
    let asm_entries: Vec<&Library> = merged
        .libraries
        .iter()
        .filter(|l| maven_coord_identity(&l.name) == "org.ow2.asm:asm")
        .collect();
    assert_eq!(asm_entries.len(), 1);
    assert_eq!(asm_entries[0].name, "org.ow2.asm:asm:9.10.1");

    // Non-overlapping vanilla libraries remain present.
    assert!(
        merged
            .libraries
            .iter()
            .any(|l| l.name == "com.google.guava:guava:17.0")
    );
    assert!(
        merged
            .libraries
            .iter()
            .any(|l| l.name == "net.ornithemc:calamus-intermediary-gen2:1.8.9")
    );

    let calamus_urls = overlay_urls
        .get("net.ornithemc:calamus-intermediary-gen2:1.8.9")
        .unwrap();
    assert!(calamus_urls[0].starts_with("https://maven.ornithemc.net/releases/"));
    assert!(
        build_maven_candidate_urls(None, "org/ow2/asm/asm/9.10.1/asm-9.10.1.jar")
            .iter()
            .any(|u| u.starts_with("https://repo1.maven.org/maven2/"))
    );

    let listings = vec![
        OrnitheLoaderListing {
            loader: OrnitheLoaderVersion {
                version: "0.21.0-beta".to_string(),
                stable: false,
            },
        },
        OrnitheLoaderListing {
            loader: OrnitheLoaderVersion {
                version: "0.20.1".to_string(),
                stable: true,
            },
        },
    ];
    assert_eq!(select_ornithe_loader_version(&listings), Some("0.20.1"));
}

#[test]
fn modrinth_version_filtering_picks_latest_1_8_9_ornithe_release_primary_jar() {
    let mut hashes_beta = BTreeMap::new();
    hashes_beta.insert("sha512".to_string(), "beta512".to_string());
    let mut hashes_rel = BTreeMap::new();
    hashes_rel.insert("sha512".to_string(), "rel512".to_string());

    let versions = vec![
        // Wrong loader
        ModrinthVersion {
            id: "v_fabric".to_string(),
            project_id: String::new(),
            version_number: "2.0.0".to_string(),
            version_type: "release".to_string(),
            game_versions: vec!["1.8.9".to_string()],
            loaders: vec!["fabric".to_string()],
            files: vec![ModrinthFile {
                hashes: hashes_beta.clone(),
                url: "https://cdn.modrinth.com/wrong-loader.jar".to_string(),
                filename: "wrong-loader.jar".to_string(),
                primary: true,
            }],
        },
        // Wrong game version
        ModrinthVersion {
            id: "v_112".to_string(),
            project_id: String::new(),
            version_number: "1.5.0".to_string(),
            version_type: "release".to_string(),
            game_versions: vec!["1.12.2".to_string()],
            loaders: vec!["ornithe".to_string()],
            files: vec![ModrinthFile {
                hashes: hashes_beta.clone(),
                url: "https://cdn.modrinth.com/wrong-mc.jar".to_string(),
                filename: "wrong-mc.jar".to_string(),
                primary: true,
            }],
        },
        // Matching beta (skipped because a release exists)
        ModrinthVersion {
            id: "v_beta".to_string(),
            project_id: String::new(),
            version_number: "1.2.0-beta".to_string(),
            version_type: "beta".to_string(),
            game_versions: vec!["1.8.9".to_string()],
            loaders: vec!["ornithe".to_string()],
            files: vec![ModrinthFile {
                hashes: hashes_beta,
                url: "https://cdn.modrinth.com/beta.jar".to_string(),
                filename: "argentum-1.2.0-beta.jar".to_string(),
                primary: true,
            }],
        },
        // Matching release with non-primary sources jar first and primary jar second
        ModrinthVersion {
            id: "v_rel".to_string(),
            project_id: String::new(),
            version_number: "1.1.0".to_string(),
            version_type: "release".to_string(),
            game_versions: vec!["1.8.9".to_string(), "1.8.8".to_string()],
            loaders: vec!["ornithe".to_string()],
            files: vec![
                ModrinthFile {
                    hashes: BTreeMap::new(),
                    url: "https://cdn.modrinth.com/sources.jar".to_string(),
                    filename: "argentum-1.1.0-sources.jar".to_string(),
                    primary: false,
                },
                ModrinthFile {
                    hashes: hashes_rel,
                    url: "https://cdn.modrinth.com/argentum-1.1.0.jar".to_string(),
                    filename: "argentum-1.1.0.jar".to_string(),
                    primary: true,
                },
            ],
        },
    ];

    let (ver, file) = select_latest_modrinth_version(&versions, "1.8.9", "ornithe").unwrap();
    assert_eq!(ver.id, "v_rel");
    assert_eq!(file.filename, "argentum-1.1.0.jar");
    assert_eq!(file.hashes.get("sha512").map(String::as_str), Some("rel512"));
}

#[test]
fn adoptium_api_url_generation_across_windows_and_linux_arches() {
    let (win_os, win_x64) = map_adoptium_target("windows", "x86_64").unwrap();
    assert_eq!(
        adoptium_temurin_url(25, win_os, win_x64),
        "https://api.adoptium.net/v3/binary/latest/25/ga/windows/x64/jdk/hotspot/normal/eclipse"
    );

    let (win_os2, win_arm) = map_adoptium_target("windows", "aarch64").unwrap();
    assert_eq!(
        adoptium_temurin_url(25, win_os2, win_arm),
        "https://api.adoptium.net/v3/binary/latest/25/ga/windows/aarch64/jdk/hotspot/normal/eclipse"
    );

    let (lin_os, lin_x64) = map_adoptium_target("linux", "x86_64").unwrap();
    assert_eq!(
        adoptium_temurin_url(25, lin_os, lin_x64),
        "https://api.adoptium.net/v3/binary/latest/25/ga/linux/x64/jdk/hotspot/normal/eclipse"
    );

    let (lin_os2, lin_arm) = map_adoptium_target("linux", "aarch64").unwrap();
    assert_eq!(
        adoptium_temurin_url(25, lin_os2, lin_arm),
        "https://api.adoptium.net/v3/binary/latest/25/ga/linux/aarch64/jdk/hotspot/normal/eclipse"
    );
}

#[test]
fn ornithe_v3_urls_and_performance_mod_stack() {
    assert_eq!(
        ornithe_v3_loader_list_url("1.8.9"),
        "https://meta.ornithemc.net/v3/versions/fabric-loader/1.8.9"
    );
    assert_eq!(
        ornithe_v3_profile_json_url("1.8.9", "0.20.1"),
        "https://meta.ornithemc.net/v3/versions/fabric-loader/1.8.9/0.20.1/profile/json"
    );
    assert!(PERFORMANCE_MOD_SLUGS.contains(&"osl"));
    assert!(PERFORMANCE_MOD_SLUGS.contains(&"moehreag-legacy-lwjgl3"));
    assert!(PERFORMANCE_MOD_SLUGS.contains(&"argentum"));

    let data_root = PathBuf::from("test-root").join("data");
    let instance_dir = data_root.join("instances").join("1.8.9");
    let natives_dir = instance_dir.join("natives").join("123");
    let spec = LaunchSpec {
        profile: LaunchProfileKind::Performance,
        java_bin: PathBuf::from("javaw.exe"),
        jdk_major: 25,
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        username: "Steve".to_string(),
        uuid: offline_player_uuid("Steve"),
        instance_dir: instance_dir.clone(),
        instance_id: "1.8.9".to_string(),
        data_root: data_root.clone(),
        library_dir: data_root.join("libraries"),
        version_name: "1.8.9".to_string(),
        graphics_backend: None,
        vulkan_watchdog_eligible: false,
        log_file: instance_dir.join("logs").join("deostone-latest.log"),
        env_vars: BTreeMap::new(),
        env_removals: Vec::new(),
        preflight_notes: Vec::new(),
        jvm_flags: vec!["-Xms4G".to_string(), "-Xmx4G".to_string()],
        modern_jvm_args: vec![],
        extra_jvm_args: vec!["-Dfabric.fixPackageAccess=true".to_string()],
        classpath_jars: vec![data_root.join("versions").join("1.8.9").join("1.8.9.jar")],
        native_jars: vec![],
        game_args: vec!["--username".to_string(), "Steve".to_string()],
        downloaded_count: 0,
        verified_cached_count: 1,
        mods_downloaded_count: 0,
        mods_cached_count: 3,
        rescue_mode: false,
        rescue_reason: None,
        auto_copy_screenshots: true,
        enable_sandbox: true,
        enable_gamemode: true,
        enable_mangohud: false,
        force_x11: false,
        mc_version: "1.8.9".to_string(),
        sync_opt_out: false,
        shared_pools: Default::default(),
        timings: LaunchTimings::default(),
    };

    let args = spec.build_java_args(&natives_dir).unwrap();
    assert_eq!(
        args[0],
        format!("-Djava.library.path={}", natives_dir.display())
    );
    assert!(args.contains(&"-Dfabric.fixPackageAccess=true".to_string()));
    assert!(args.contains(&"net.fabricmc.loader.impl.launch.knot.KnotClient".to_string()));
}

#[test]
fn log4j_2_0_beta9_is_upgraded_to_2_22_1_in_ornithe_merge() {
    let make_vanilla_lib = |coord: &str, path: &str| Library {
        name: coord.to_string(),
        downloads: Some(LibraryDownloads {
            artifact: Some(DownloadArtifact {
                path: Some(path.to_string()),
                sha1: "deadbeef".to_string(),
                size: None,
                url: format!("https://libraries.minecraft.net/{path}"),
            }),
            classifiers: BTreeMap::new(),
        }),
        url: None,
        rules: None,
        natives: None,
        extract: None,
    };

    let vanilla = VersionJson {
        id: "1.8.9".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: Some("--username ${auth_player_name}".to_string()),
        arguments: None,
        java_version: None,
        asset_index: AssetIndexRef {
            id: "1.8".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/1.8.json".to_string(),
        },
        assets: Some("1.8".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: vec![
            make_vanilla_lib(
                "org.apache.logging.log4j:log4j-api:2.0-beta9",
                "org/apache/logging/log4j/log4j-api/2.0-beta9/log4j-api-2.0-beta9.jar",
            ),
            make_vanilla_lib(
                "org.apache.logging.log4j:log4j-core:2.0-beta9",
                "org/apache/logging/log4j/log4j-core/2.0-beta9/log4j-core-2.0-beta9.jar",
            ),
        ],
    };

    let ornithe = LoaderOverlay {
        id: "fabric-loader-0.20.1-1.8.9-ornithe-gen2".to_string(),
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![OverlayLibrary {
            name: "net.fabricmc:fabric-loader:0.20.1".to_string(),
            url: Some("https://maven.fabricmc.net/".to_string()),
            sha1: None,
            sha512: None,
            size: None,
        }],
    };

    let (merged, _jvm, _game, urls) = merge_overlay_into_version(vanilla, &ornithe);
    let names: Vec<&str> = merged.libraries.iter().map(|l| l.name.as_str()).collect();

    assert!(names.contains(&"org.apache.logging.log4j:log4j-api:2.22.1"));
    assert!(names.contains(&"org.apache.logging.log4j:log4j-core:2.22.1"));
    assert!(!names.iter().any(|n| n.contains("2.0-beta9")));

    assert_eq!(
        urls.get("org.apache.logging.log4j:log4j-api:2.22.1")
            .unwrap()
            .first()
            .map(String::as_str),
        Some("https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-api/2.22.1/log4j-api-2.22.1.jar")
    );
    assert_eq!(
        urls.get("org.apache.logging.log4j:log4j-core:2.22.1")
            .unwrap()
            .first()
            .map(String::as_str),
        Some("https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-core/2.22.1/log4j-core-2.22.1.jar")
    );
}

#[test]
fn config_json_round_trip() {
    let root = temp_test_dir("deostone_config_test");
    let layout = DataLayout { root: root.clone() };

    // Missing config returns defaults.
    assert_eq!(load_config(&layout), DeostoneConfig::default());

    let custom = DeostoneConfig {
        username: "PvPPlayer".to_string(),
        profile: LaunchProfileKind::Vanilla,
        gc: GcKind::GenZGC,
        enable_sarcio: false,
        enable_dynamic_fps: true,
        enable_spark: true,
        auto_copy_screenshots: false,
        enable_sandbox: false,
        enable_vram_guard: true,
        enable_gamemode: true,
        enable_mangohud: false,
        ui_scale: 1.25,
        settings_sync: Default::default(),
        shared_pools: Default::default(),
        selected_instance_id: Some("1.21.11-survival".to_string()),
        msa_client_id: None,
        update_repo: None,
        curseforge_api_key: None,
    };
    save_config(&layout, &custom).unwrap();
    assert_eq!(load_config(&layout), custom);

    // Backwards compatibility: older config.json lacking module fields gets sensible defaults.
    fs::write(
        config_path(&layout),
        r#"{"username":"Legacy","profile":"performance","gc":"g1gc"}"#,
    )
    .unwrap();
    let loaded_legacy = load_config(&layout);
    assert!(loaded_legacy.enable_sarcio);
    assert!(loaded_legacy.enable_dynamic_fps);
    assert!(!loaded_legacy.enable_spark);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mod_plan_and_disable_mod_jars_behavior() {
    let (enabled_default, disabled_default) = build_mod_plan(ModSelection::default());
    assert_eq!(
        enabled_default,
        vec![
            "osl",
            "moehreag-legacy-lwjgl3",
            "argentum",
            "sarcio",
            "legacydynamicfps"
        ]
    );
    assert_eq!(disabled_default, vec!["spark"]);

    let (enabled_pvp, disabled_pvp) = build_mod_plan(ModSelection {
        sarcio: false,
        dynamic_fps: false,
        spark: true,
    });
    assert_eq!(
        enabled_pvp,
        vec![
            "osl",
            "moehreag-legacy-lwjgl3",
            "argentum",
            "spark"
        ]
    );
    assert_eq!(disabled_pvp, vec!["sarcio", "legacydynamicfps"]);

    let root = temp_test_dir("deostone_mods_disable_test");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("argentum-1.1.0.jar"), b"req").unwrap();
    fs::write(root.join("Sarcio-1.2.0.jar"), b"sarcio").unwrap();
    fs::write(root.join("dynamic-fps-1.0.0.jar"), b"dfps").unwrap();
    fs::write(root.join("spark-1.10.0.jar"), b"spark").unwrap();

    let count = disable_mod_jars(&root, &["sarcio", "legacydynamicfps", "spark"]).unwrap();
    assert_eq!(count, 3);
    assert!(root.join("argentum-1.1.0.jar").is_file());
    assert!(!root.join("Sarcio-1.2.0.jar").exists());
    assert!(root.join("Sarcio-1.2.0.jar.disabled").is_file());
    assert!(!root.join("dynamic-fps-1.0.0.jar").exists());
    assert!(root.join("dynamic-fps-1.0.0.jar.disabled").is_file());
    assert!(!root.join("spark-1.10.0.jar").exists());
    assert!(root.join("spark-1.10.0.jar.disabled").is_file());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn brigadier_and_fastutil_and_ornithe_upgrades_present_without_vanilla_shadowing() {
    let make_vanilla_lib = |coord: &str, path: &str| Library {
        name: coord.to_string(),
        downloads: Some(LibraryDownloads {
            artifact: Some(DownloadArtifact {
                path: Some(path.to_string()),
                sha1: "deadbeef".to_string(),
                size: None,
                url: format!("https://libraries.minecraft.net/{path}"),
            }),
            classifiers: BTreeMap::new(),
        }),
        url: None,
        rules: None,
        natives: None,
        extract: None,
    };

    let vanilla = VersionJson {
        id: "1.8.9".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: Some("--username ${auth_player_name}".to_string()),
        arguments: None,
        java_version: None,
        asset_index: AssetIndexRef {
            id: "1.8".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/1.8.json".to_string(),
        },
        assets: Some("1.8".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: vec![
            make_vanilla_lib(
                "com.google.code.gson:gson:2.2.4",
                "com/google/code/gson/gson/2.2.4/gson-2.2.4.jar",
            ),
            make_vanilla_lib(
                "net.sf.jopt-simple:jopt-simple:4.6",
                "net/sf/jopt-simple/jopt-simple/4.6/jopt-simple-4.6.jar",
            ),
        ],
    };

    let mut ornithe = LoaderOverlay {
        id: "fabric-loader-0.20.1-1.8.9-ornithe-gen2".to_string(),
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![OverlayLibrary {
            name: "net.fabricmc:fabric-loader:0.20.1".to_string(),
            url: Some("https://maven.fabricmc.net/".to_string()),
            sha1: None,
            sha512: None,
            size: None,
        }],
    };

    ensure_ornithe_required_libraries(&mut ornithe);
    // Calling a second time must not duplicate any injected library.
    ensure_brigadier_in_overlay(&mut ornithe);

    let (merged, _jvm, _game, urls) = merge_overlay_into_version(vanilla, &ornithe);
    let names: Vec<&str> = merged.libraries.iter().map(|l| l.name.as_str()).collect();

    assert_eq!(
        ornithe_v3_libraries_url("1.8.9"),
        "https://meta.ornithemc.net/v3/versions/libraries/1.8.9"
    );

    let brigadier_libs: Vec<&Library> = merged
        .libraries
        .iter()
        .filter(|l| maven_coord_identity(&l.name) == "com.mojang:brigadier")
        .collect();
    assert_eq!(brigadier_libs.len(), 1);
    assert_eq!(brigadier_libs[0].name, BRIGADIER_COORD);
    assert_eq!(
        urls.get(BRIGADIER_COORD)
            .unwrap()
            .first()
            .map(String::as_str),
        Some("https://libraries.minecraft.net/com/mojang/brigadier/1.0.18/brigadier-1.0.18.jar")
    );

    let fastutil_libs: Vec<&Library> = merged
        .libraries
        .iter()
        .filter(|l| maven_coord_identity(&l.name) == "it.unimi.dsi:fastutil")
        .collect();
    assert_eq!(fastutil_libs.len(), 1);
    assert_eq!(fastutil_libs[0].name, FASTUTIL_COORD);
    assert_eq!(
        urls.get(FASTUTIL_COORD)
            .unwrap()
            .first()
            .map(String::as_str),
        Some("https://repo1.maven.org/maven2/it/unimi/dsi/fastutil/8.5.12/fastutil-8.5.12.jar")
    );

    assert!(names.contains(&"org.slf4j:slf4j-api:2.0.17"));
    assert!(names.contains(&"org.apache.logging.log4j:log4j-slf4j2-impl:2.22.1"));
    assert!(names.contains(&"net.ornithemc:log4j-patch:1.0.0"));
    assert!(names.contains(&"com.google.code.gson:gson:2.10"));
    assert!(!names.contains(&"com.google.code.gson:gson:2.2.4"));
    assert!(names.contains(&"net.sf.jopt-simple:jopt-simple:5.0.4"));
    assert!(!names.contains(&"net.sf.jopt-simple:jopt-simple:4.6"));
}

#[test]
fn sync_local_deostone_client_mod_picks_newest_remapped_jar_and_replaces_old() {
    let root = temp_test_dir("deostone_client_sync");
    let build_libs = root.join("build_libs");
    let instance_dir = root.join("instance");
    let mods_dir = instance_dir.join("mods");
    fs::create_dir_all(&build_libs).unwrap();
    fs::create_dir_all(&mods_dir).unwrap();

    // Seed an older bundled client jar plus an unrelated performance mod in mods/.
    let stale_mod = mods_dir.join("deostone-client-0.0.1+mc1.8.9.jar");
    let unrelated_mod = mods_dir.join("argentum-1.1.0.jar");
    fs::write(&stale_mod, b"old-client").unwrap();
    fs::write(&unrelated_mod, b"keep-me").unwrap();

    // Create older compiled jar, newer compiled jar, and -sources / -dev artifacts.
    fs::write(build_libs.join("deostone-client-0.1.0+mc1.8.9.jar"), b"v1").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    fs::write(build_libs.join("deostone-client-0.2.0+mc1.8.9.jar"), b"v2").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    fs::write(
        build_libs.join("deostone-client-0.2.0+mc1.8.9-sources.jar"),
        b"sources",
    )
    .unwrap();
    fs::write(
        build_libs.join("deostone-client-0.2.0+mc1.8.9-dev.jar"),
        b"dev",
    )
    .unwrap();

    let copied = sync_local_deostone_client_mod(&instance_dir, &[build_libs.clone()])
        .unwrap()
        .expect("should locate newest remapped jar");

    assert_eq!(
        copied.file_name().and_then(|s| s.to_str()),
        Some("deostone-client-0.2.0+mc1.8.9.jar")
    );
    assert_eq!(fs::read(&copied).unwrap(), b"v2");
    assert!(!stale_mod.exists(), "stale deostone-client jar must be removed");
    assert!(unrelated_mod.exists(), "unrelated mods must stay untouched");
    assert!(!mods_dir.join("deostone-client-0.2.0+mc1.8.9-sources.jar").exists());
    assert!(!mods_dir.join("deostone-client-0.2.0+mc1.8.9-dev.jar").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sync_local_deostone_client_modern_mod_picks_newest_jar_and_replaces_old() {
    let root = temp_test_dir("deostone_client_modern_sync");
    let build_libs = root.join("build_libs");
    let instance_dir = root.join("instance");
    let mods_dir = instance_dir.join("mods");
    fs::create_dir_all(&build_libs).unwrap();
    fs::create_dir_all(&mods_dir).unwrap();

    let stale_mod = mods_dir.join("deostone-client-modern-0.0.1+mc26.3.jar");
    let unrelated_mod = mods_dir.join("sodium-fabric-0.9.0.jar");
    fs::write(&stale_mod, b"old-modern").unwrap();
    fs::write(&unrelated_mod, b"keep-me").unwrap();

    fs::write(build_libs.join("deostone-client-modern-0.1.0+mc26.3.jar"), b"v1").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    fs::write(build_libs.join("deostone-client-modern-0.2.0+mc26.3.jar"), b"v2").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    fs::write(
        build_libs.join("deostone-client-modern-0.2.0+mc26.3-sources.jar"),
        b"sources",
    )
    .unwrap();

    let copied = sync_local_deostone_client_modern_mod(&instance_dir, &[build_libs])
        .unwrap()
        .expect("should locate newest modern jar");

    assert_eq!(
        copied.file_name().and_then(|s| s.to_str()),
        Some("deostone-client-modern-0.2.0+mc26.3.jar")
    );
    assert_eq!(fs::read(&copied).unwrap(), b"v2");
    assert!(!stale_mod.exists(), "stale modern jar must be removed");
    assert!(unrelated_mod.exists(), "unrelated mods must stay untouched");
    assert!(!mods_dir.join("deostone-client-modern-0.2.0+mc26.3-sources.jar").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rescue_mode_mod_plan_excludes_and_disables_argentum() {
    let (enabled, disabled) = build_mod_plan_with_rescue(ModSelection::default(), true);
    assert!(enabled.contains(&"osl"));
    assert!(enabled.contains(&"moehreag-legacy-lwjgl3"));
    assert!(enabled.contains(&"sarcio"));
    assert!(enabled.contains(&"legacydynamicfps"));
    assert!(!enabled.contains(&"argentum"), "Rescue Mode must exclude Argentum");
    assert!(disabled.contains(&"argentum"), "Rescue Mode must disable existing Argentum JARs");
}

#[test]
fn mod_manager_scans_toggles_and_deletes_mods() {
    let root = temp_test_dir("mod_manager_toggle");
    let mods_dir = root.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    let core_jar = mods_dir.join("osl-0.15.0.jar");
    let optional_jar = mods_dir.join("some-custom-mod-1.0.jar");
    let disabled_jar = mods_dir.join("sarcio-1.2.0.jar.disabled");
    fs::write(&core_jar, b"osl-bytes").unwrap();
    fs::write(&optional_jar, b"custom-bytes").unwrap();
    fs::write(&disabled_jar, b"sarcio-bytes").unwrap();
    fs::write(mods_dir.join(".deostone-managed.json"), br#"{"osl":"osl-0.15.0.jar"}"#).unwrap();

    let scanned = scan_installed_mods(&mods_dir).unwrap();
    assert_eq!(scanned.len(), 3);

    let osl_entry = scanned.iter().find(|m| m.filename == "osl-0.15.0.jar").unwrap();
    assert!(osl_entry.enabled);
    assert!(osl_entry.is_core);
    assert_eq!(osl_entry.size_bytes, 9);
    assert_eq!(osl_entry.sha1.len(), 40);

    let sarcio_entry = scanned
        .iter()
        .find(|m| m.filename == "sarcio-1.2.0.jar.disabled")
        .unwrap();
    assert!(!sarcio_entry.enabled);
    assert!(sarcio_entry.is_core);

    let custom_entry = scanned
        .iter()
        .find(|m| m.filename == "some-custom-mod-1.0.jar")
        .unwrap();
    assert!(custom_entry.enabled);
    assert!(!custom_entry.is_core);

    // Toggle custom mod .jar -> .jar.disabled -> .jar
    let toggled_off = toggle_mod(&optional_jar).unwrap();
    assert_eq!(
        toggled_off.file_name().and_then(|n| n.to_str()),
        Some("some-custom-mod-1.0.jar.disabled")
    );
    assert!(!optional_jar.exists());
    assert!(toggled_off.exists());

    let toggled_on = toggle_mod(&toggled_off).unwrap();
    assert_eq!(
        toggled_on.file_name().and_then(|n| n.to_str()),
        Some("some-custom-mod-1.0.jar")
    );
    assert!(toggled_on.exists());

    // Delete custom mod cleanly
    delete_mod(&toggled_on).unwrap();
    assert!(!toggled_on.exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn modrinth_search_url_and_facets_formatting() {
    assert_eq!(
        MODRINTH_USER_AGENT,
        "deostone-launcher/1.0 (https://github.com/deostone)"
    );
    let url = build_modrinth_search_url("dynamic fps", "1.8.9", "ornithe", 25).unwrap();
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.host_str(), Some("api.modrinth.com"));
    assert_eq!(url.path(), "/v2/search");

    let pairs: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(pairs.get("query").map(String::as_str), Some("dynamic fps"));
    assert_eq!(
        pairs.get("facets").map(String::as_str),
        Some(MODRINTH_SEARCH_FACETS)
    );
    assert_eq!(pairs.get("limit").map(String::as_str), Some("25"));

    let fabric_url = build_modrinth_search_url("sodium", "1.21.11", "fabric", 25).unwrap();
    let fabric_pairs: BTreeMap<String, String> = fabric_url.query_pairs().into_owned().collect();
    assert_eq!(
        fabric_pairs.get("facets").map(String::as_str),
        Some(r#"[["versions:1.21.11"],["categories:fabric"],["project_type:mod"]]"#)
    );
}

#[test]
fn modrinth_batch_update_response_parsing() {
    let installed = vec![
        InstalledMod {
            path: PathBuf::from("mods/old-mod-1.0.jar"),
            filename: "old-mod-1.0.jar".to_string(),
            size_bytes: 100,
            sha1: "1111111111111111111111111111111111111111".to_string(),
            enabled: true,
            is_core: false,
            project_id: None,
            version_id: None,
            version_number: None,
            version_type: None,
            sha256: None,
            sha512: None,
            origin: ModOrigin::Personal,
            side: deostone_launch::ModSide::Unknown,
        },
        InstalledMod {
            path: PathBuf::from("mods/latest-mod-2.0.jar"),
            filename: "latest-mod-2.0.jar".to_string(),
            size_bytes: 200,
            sha1: "2222222222222222222222222222222222222222".to_string(),
            enabled: true,
            is_core: false,
            project_id: None,
            version_id: None,
            version_number: None,
            version_type: None,
            sha256: None,
            sha512: None,
            origin: ModOrigin::Personal,
            side: deostone_launch::ModSide::Unknown,
        },
    ];

    let json = br#"{
        "1111111111111111111111111111111111111111": {
            "id": "ver-new",
            "version_number": "1.1.0",
            "version_type": "release",
            "game_versions": ["1.8.9"],
            "loaders": ["ornithe"],
            "files": [
                {
                    "hashes": { "sha1": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
                    "url": "https://cdn.modrinth.com/data/abc/versions/ver-new/old-mod-1.1.0.jar",
                    "filename": "old-mod-1.1.0.jar",
                    "primary": true
                }
            ]
        },
        "2222222222222222222222222222222222222222": {
            "id": "ver-same",
            "version_number": "2.0.0",
            "version_type": "release",
            "game_versions": ["1.8.9"],
            "loaders": ["ornithe"],
            "files": [
                {
                    "hashes": { "sha1": "2222222222222222222222222222222222222222" },
                    "url": "https://cdn.modrinth.com/data/xyz/versions/ver-same/latest-mod-2.0.0.jar",
                    "filename": "latest-mod-2.0.0.jar",
                    "primary": true
                }
            ]
        }
    }"#;

    let updates = parse_batch_update_response(&installed, json, "1.8.9", "ornithe").unwrap();
    assert_eq!(updates.len(), 1);
    let upd = updates
        .get("1111111111111111111111111111111111111111")
        .unwrap();
    assert_eq!(upd.new_version.version_number, "1.1.0");
    assert_eq!(upd.new_file.filename, "old-mod-1.1.0.jar");
    assert!(
        !updates.contains_key("2222222222222222222222222222222222222222"),
        "already-latest SHA-1 must not be flagged as outdated"
    );
}

#[test]
fn modern_arguments_rules_placeholders_and_java_selection() {
    let modern_json = VersionJson {
        id: "1.21.11".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: None,
        arguments: Some(ModernArguments {
            game: vec![
                serde_json::json!("--username"),
                serde_json::json!("${auth_player_name}"),
                serde_json::json!("--gameDir"),
                serde_json::json!("${game_directory}"),
                serde_json::json!("--assetsDir"),
                serde_json::json!("${assets_root}"),
                serde_json::json!("--assetIndex"),
                serde_json::json!("${assets_index_name}"),
                serde_json::json!({
                    "rules": [{ "action": "allow", "features": { "is_demo_user": true } }],
                    "value": "--demo"
                }),
            ],
            jvm: vec![
                serde_json::json!({
                    "rules": [{ "action": "allow", "os": { "name": "osx" } }],
                    "value": ["-XstartOnFirstThread"]
                }),
                serde_json::json!({
                    "rules": [{ "action": "allow", "os": { "name": "windows" } }],
                    "value": "-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump"
                }),
                serde_json::json!("-Djava.library.path=${natives_directory}"),
                serde_json::json!("-Dminecraft.launcher.brand=${launcher_name}"),
                serde_json::json!("-cp"),
                serde_json::json!("${classpath}"),
            ],
        }),
        java_version: Some(JavaVersionSpec {
            component: Some("java-runtime-delta".to_string()),
            major_version: 21,
        }),
        asset_index: AssetIndexRef {
            id: "19".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/19.json".to_string(),
        },
        assets: Some("19".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: vec![],
    };

    assert_eq!(
        select_required_java_major(
            modern_json.java_version.as_ref().map(|j| j.major_version),
            "1.21.11",
            ModLoader::Fabric
        ),
        21
    );
    assert_eq!(
        select_required_java_major(Some(25), "26.3", ModLoader::Fabric),
        25
    );
    assert_eq!(
        select_required_java_major(Some(8), "1.8.9", ModLoader::Ornithe),
        25
    );

    let win_jvm = evaluate_modern_arguments(
        &modern_json.arguments.as_ref().unwrap().jvm,
        "windows",
        "x86_64",
    );
    assert!(!win_jvm.contains(&"-XstartOnFirstThread".to_string()));
    assert!(win_jvm.iter().any(|a| a.contains("HeapDumpPath=")));

    let mac_jvm = evaluate_modern_arguments(
        &modern_json.arguments.as_ref().unwrap().jvm,
        "osx",
        "arm64",
    );
    assert!(mac_jvm.contains(&"-XstartOnFirstThread".to_string()));
    assert!(!mac_jvm.iter().any(|a| a.contains("HeapDumpPath=")));

    let data_root = PathBuf::from("test-root").join("deostone");
    let instance_dir = data_root.join("instances").join("survival");
    let assets_root = data_root.join("assets");
    let library_dir = data_root.join("libraries");
    let natives_dir = instance_dir.join("natives").join("tmp");

    let ctx = GameArgContext {
        username: "Alex",
        version_name: "1.21.11",
        game_directory: &instance_dir,
        assets_root: &assets_root,
        assets_index_name: "19",
        auth_uuid: "uuid-123",
        auth_access_token: "0",
        user_type: "legacy",
        version_type: "release",
    };
    let game_args =
        evaluate_game_args_for_os(&modern_json, &[], &ctx, "windows", "x86_64").unwrap();
    assert!(!game_args.contains(&"--demo".to_string()));
    assert!(game_args.contains(&"Alex".to_string()));
    assert!(game_args.contains(&assets_root.display().to_string()));
    assert!(game_args.contains(&"19".to_string()));

    let spec = LaunchSpec {
        profile: LaunchProfileKind::Performance,
        java_bin: PathBuf::from("javaw.exe"),
        jdk_major: 21,
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        username: "Alex".to_string(),
        uuid: "uuid-123".to_string(),
        instance_dir: instance_dir.clone(),
        instance_id: "survival".to_string(),
        data_root: data_root.clone(),
        library_dir: library_dir.clone(),
        version_name: "1.21.11".to_string(),
        graphics_backend: None,
        vulkan_watchdog_eligible: false,
        log_file: instance_dir.join("logs").join("deostone-latest.log"),
        env_vars: BTreeMap::new(),
        env_removals: Vec::new(),
        preflight_notes: Vec::new(),
        jvm_flags: vec!["-Xms4G".to_string(), "-Xmx4G".to_string()],
        modern_jvm_args: win_jvm,
        extra_jvm_args: vec!["-DFabricMcEmu=net.minecraft.client.main.Main".to_string()],
        classpath_jars: vec![data_root.join("versions").join("1.21.11").join("1.21.11.jar")],
        native_jars: vec![],
        game_args,
        downloaded_count: 0,
        verified_cached_count: 1,
        mods_downloaded_count: 0,
        mods_cached_count: 0,
        rescue_mode: false,
        rescue_reason: None,
        auto_copy_screenshots: true,
        enable_sandbox: true,
        enable_gamemode: true,
        enable_mangohud: false,
        force_x11: false,
        mc_version: "1.8.9".to_string(),
        sync_opt_out: false,
        shared_pools: Default::default(),
        timings: LaunchTimings::default(),
    };
    let full_args = spec.build_java_args(&natives_dir).unwrap();
    // Should substitute ${classpath} cleanly once without adding a duplicate -cp
    assert_eq!(full_args.iter().filter(|a| *a == "-cp").count(), 1);
    assert!(
        full_args
            .iter()
            .any(|a| a == "-Dminecraft.launcher.brand=deostone")
    );
    assert!(
        full_args
            .iter()
            .any(|a| a == &format!("-Djava.library.path={}", natives_dir.display()))
    );
    assert_eq!(
        substitute_jvm_placeholders(
            "${library_directory}",
            &deostone_launch::manifest::JvmArgContext {
                natives_directory: Path::new("n"),
                launcher_name: "deostone",
                launcher_version: "0.1.0",
                classpath: "cp",
                classpath_separator: ";",
                library_directory: &library_dir,
                version_name: "1.21.11",
            }
        ),
        library_dir.display().to_string()
    );
}

#[test]
fn fabric_v2_profile_merge_and_deduplication() {
    assert_eq!(
        fabric_v2_loader_list_url("1.21.11"),
        "https://meta.fabricmc.net/v2/versions/loader/1.21.11"
    );
    assert_eq!(
        fabric_v2_profile_json_url("1.21.11", "0.16.10"),
        "https://meta.fabricmc.net/v2/versions/loader/1.21.11/0.16.10/profile/json"
    );

    let listings = vec![
        FabricLoaderListing {
            loader: FabricLoaderVersion {
                version: "0.17.0-beta.1".to_string(),
                stable: false,
            },
        },
        FabricLoaderListing {
            loader: FabricLoaderVersion {
                version: "0.16.10".to_string(),
                stable: true,
            },
        },
    ];
    assert_eq!(select_fabric_loader_version(&listings), Some("0.16.10"));

    let vanilla = VersionJson {
        id: "1.21.11".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: None,
        arguments: Some(ModernArguments {
            game: vec![serde_json::json!("--username"), serde_json::json!("${auth_player_name}")],
            jvm: vec![serde_json::json!("-cp"), serde_json::json!("${classpath}")],
        }),
        java_version: Some(JavaVersionSpec {
            component: Some("java-runtime-delta".to_string()),
            major_version: 21,
        }),
        asset_index: AssetIndexRef {
            id: "19".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/19.json".to_string(),
        },
        assets: Some("19".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: vec![Library {
            name: "org.ow2.asm:asm:9.5".to_string(),
            downloads: Some(LibraryDownloads {
                artifact: Some(DownloadArtifact {
                    path: Some("org/ow2/asm/asm/9.5/asm-9.5.jar".to_string()),
                    sha1: "aaaa".to_string(),
                    size: None,
                    url: "https://libraries.minecraft.net/org/ow2/asm/asm/9.5/asm-9.5.jar"
                        .to_string(),
                }),
                classifiers: BTreeMap::new(),
            }),
            url: None,
            rules: None,
            natives: None,
            extract: None,
        }],
    };

    let fabric_overlay = LoaderOverlay {
        id: "fabric-loader-0.16.10-1.21.11".to_string(),
        main_class: "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        minecraft_arguments: None,
        arguments: Some(ModernArguments {
            jvm: vec![serde_json::json!("-DFabricMcEmu=net.minecraft.client.main.Main")],
            game: vec![],
        }),
        libraries: vec![
            OverlayLibrary {
                name: "org.ow2.asm:asm:9.7.1".to_string(),
                url: Some("https://maven.fabricmc.net/".to_string()),
                sha1: None,
                sha512: None,
                size: None,
            },
            OverlayLibrary {
                name: "net.fabricmc:fabric-loader:0.16.10".to_string(),
                url: Some("https://maven.fabricmc.net/".to_string()),
                sha1: None,
                sha512: None,
                size: None,
            },
        ],
    };

    let (merged, extra_jvm, _extra_game, _urls) =
        merge_overlay_into_version(vanilla, &fabric_overlay);
    assert_eq!(
        merged.main_class,
        "net.fabricmc.loader.impl.launch.knot.KnotClient"
    );
    assert_eq!(
        extra_jvm,
        vec!["-DFabricMcEmu=net.minecraft.client.main.Main".to_string()]
    );
    let asm_libs: Vec<&str> = merged
        .libraries
        .iter()
        .filter(|l| maven_coord_identity(&l.name) == "org.ow2.asm:asm")
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(asm_libs, vec!["org.ow2.asm:asm:9.7.1"]);
    // Modern Fabric merges must never inject Ornithe 1.8.9 runtime patches like log4j-patch.
    assert!(!merged
        .libraries
        .iter()
        .any(|l| l.name.contains("log4j-patch")));

    // Default modern Fabric Performance stack must include fabric-api plus optimization mods.
    assert!(
        MODERN_FABRIC_PERF_MODS.contains(&"fabric-api"),
        "fabric-api must be included in MODERN_FABRIC_PERF_MODS"
    );
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"sodium"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"sodium-extra"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"lithium"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"immediatelyfast"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"entityculling"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"ferrite-core"));
}

#[test]
fn instance_creation_listing_and_legacy_1_8_9_migration() {
    let root = temp_test_dir("deostone_instances");
    let layout = DataLayout { root: root.clone() };

    // Seed legacy `instances/1.8.9` with an existing options.txt and mod.
    let legacy_mods = layout.instance_dir("1.8.9").join("mods");
    fs::create_dir_all(&legacy_mods).unwrap();
    fs::write(layout.instance_dir("1.8.9").join("options.txt"), b"fov:1.0\n").unwrap();
    fs::write(legacy_mods.join("sarcio-1.2.0.jar"), b"sarcio").unwrap();

    let migrated_list = list_instances(&layout).unwrap();
    assert_eq!(migrated_list.len(), 1);
    let def = &migrated_list[0];
    assert_eq!(def.id, DEFAULT_INSTANCE_ID);
    assert_eq!(def.name, "1.8.9 PvP");
    assert_eq!(def.mc_version, "1.8.9");
    assert_eq!(def.loader, ModLoader::Ornithe);
    assert_eq!(def.profile_preset, LaunchProfileKind::Performance);
    assert!(!layout.instance_dir("1.8.9").exists());
    assert!(layout.instance_dir(DEFAULT_INSTANCE_ID).join("options.txt").is_file());
    assert!(
        layout
            .instance_dir(DEFAULT_INSTANCE_ID)
            .join("mods")
            .join("sarcio-1.2.0.jar")
            .is_file()
    );

    // Create modern Fabric instance and verify shared data directories stay at root.
    let created = create_instance(
        &layout,
        "1.21.11 Survival",
        "1.21.11",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    assert_eq!(created.id, "1.21.11-survival");
    assert_eq!(created.mc_version, "1.21.11");
    assert_eq!(created.loader, ModLoader::Fabric);
    assert!(!created.created_at.is_empty());

    let loaded = load_instance(&layout, &created.id).unwrap();
    assert_eq!(loaded, created);

    let all = list_instances(&layout).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, DEFAULT_INSTANCE_ID);
    assert_eq!(all[1].id, "1.21.11-survival");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn split_native_subdirs_and_immediatelyfast_and_watchdog() {
    let root = temp_test_dir("deostone_m17_natives_if");
    let natives_dir = root.join("natives");
    ensure_split_native_subdirs(&natives_dir).unwrap();
    for sub in SPLIT_NATIVE_SUBDIRS {
        assert!(natives_dir.join(sub).is_dir());
    }

    let if_cfg = root.join("config").join("immediatelyfast.json");
    fs::create_dir_all(if_cfg.parent().unwrap()).unwrap();
    fs::write(&if_cfg, r#"{"hud_batching":true}"#).unwrap();
    ensure_immediatelyfast_intel_fix(&if_cfg).unwrap();
    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&if_cfg).unwrap()).unwrap();
    assert_eq!(parsed.get("fast_buffer_upload").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(parsed.get("hud_batching").and_then(|v| v.as_bool()), Some(true));

    // Vulkan watchdog triggers on 26.3+/26.4+ non-zero within 15s or Vulkan fatal log lines
    assert!(is_vulkan_crash_log_line("FATAL: VK_ERROR_DEVICE_LOST"));
    assert!(is_vulkan_crash_log_line("BackendCreationException: failed"));
    assert!(!is_vulkan_crash_log_line("Normal info log"));
    assert!(evaluate_vulkan_watchdog(true, 1, 3_000, false));
    assert!(evaluate_vulkan_watchdog(true, -1, 40_000, true));
    assert!(!evaluate_vulkan_watchdog(true, 0, 2_000, false));
    assert!(!evaluate_vulkan_watchdog(false, 1, 2_000, true));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn neoforge_dual_era_version_parsing_and_selection() {
    assert_eq!(parse_neoforge_mc_version("26.3.0.101").as_deref(), Some("26.3"));
    assert_eq!(parse_neoforge_mc_version("26.3.1.5").as_deref(), Some("26.3.1"));
    assert_eq!(parse_neoforge_mc_version("21.1.265").as_deref(), Some("1.21.1"));
    assert_eq!(parse_neoforge_mc_version("21.0.167-beta").as_deref(), Some("1.21"));

    let versions = vec![
        "21.1.100".to_string(),
        "21.1.265".to_string(),
        "26.3.0.100-beta".to_string(),
        "26.3.0.101".to_string(),
        "26.3.0.102-alpha".to_string(),
    ];
    assert_eq!(
        select_latest_neoforge_version(&versions, "1.21.1"),
        Some("21.1.265")
    );
    assert_eq!(
        select_latest_neoforge_version(&versions, "26.3"),
        Some("26.3.0.101")
    );
}

#[test]
fn mrpack_zip_slip_env_filter_and_loader_resolution() {
    assert!(validate_mrpack_rel_path("mods/sodium.jar").is_ok());
    assert!(validate_mrpack_rel_path("../evil.jar").is_err());
    assert!(validate_mrpack_rel_path("/etc/passwd").is_err());
    assert!(validate_mrpack_rel_path("C:\\Windows\\system32\\cmd.exe").is_err());

    let client_req = MrpackFile {
        path: "mods/a.jar".to_string(),
        hashes: BTreeMap::new(),
        env: Some(MrpackEnv {
            client: Some("required".to_string()),
            server: Some("unsupported".to_string()),
        }),
        downloads: vec![],
        file_size: None,
    };
    let server_only = MrpackFile {
        path: "mods/b.jar".to_string(),
        hashes: BTreeMap::new(),
        env: Some(MrpackEnv {
            client: Some("unsupported".to_string()),
            server: Some("required".to_string()),
        }),
        downloads: vec![],
        file_size: None,
    };
    assert!(should_include_mrpack_file(&client_req));
    assert!(!should_include_mrpack_file(&server_only));

    let mut deps = BTreeMap::new();
    deps.insert("minecraft".to_string(), "26.3".to_string());
    deps.insert("neoforge".to_string(), "26.3.0.101".to_string());
    let idx = MrpackIndex {
        format_version: 1,
        game: "minecraft".to_string(),
        version_id: "1.0.0".to_string(),
        name: "Test Pack".to_string(),
        summary: None,
        files: vec![],
        dependencies: deps,
    };
    let (mc, loader, lver) = resolve_mrpack_loader_and_mc(&idx.dependencies).unwrap();
    assert_eq!(mc, "26.3");
    assert_eq!(loader, ModLoader::NeoForge);
    assert_eq!(lver.as_deref(), Some("26.3.0.101"));
}

#[test]
fn instance_clone_and_delete_preserve_config_and_skip_runtime_dirs() {
    let root = temp_test_dir("deostone_clone_delete");
    let layout = DataLayout::resolve(Some(root.clone())).unwrap();
    let src = create_instance(
        &layout,
        "Source Pack",
        "26.3",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    let src_dir = src.instance_dir(&layout);
    fs::write(src_dir.join("options.txt"), "fov:90.0\n").unwrap();
    fs::create_dir_all(src_dir.join("config")).unwrap();
    fs::write(src_dir.join("config/test.json"), "{}").unwrap();
    fs::write(src_dir.join("mods/example.jar"), b"jarbytes").unwrap();
    for skip in ["logs", "saves", "crash-reports", "natives"] {
        fs::create_dir_all(src_dir.join(skip)).unwrap();
        fs::write(src_dir.join(skip).join("ignored.txt"), "skip").unwrap();
    }

    let cloned = clone_instance(&layout, &src.id, "Cloned Pack").unwrap();
    let cloned_dir = cloned.instance_dir(&layout);
    assert!(cloned_dir.join("instance.json").is_file());
    assert_eq!(
        fs::read_to_string(cloned_dir.join("options.txt")).unwrap(),
        "fov:90.0\n"
    );
    assert!(cloned_dir.join("config/test.json").is_file());
    assert!(cloned_dir.join("mods/example.jar").is_file());
    for skip in ["logs", "saves", "crash-reports", "natives"] {
        assert!(!cloned_dir.join(skip).exists(), "{skip} must not be cloned");
    }

    let fallback = delete_instance(&layout, &cloned.id).unwrap().expect("source instance remains");
    assert!(!cloned_dir.exists());
    assert_eq!(fallback.id, src.id);

    // Deleting the last remaining instance succeeds and returns None without re-seeding a default.
    let after_last = delete_instance(&layout, &src.id).unwrap();
    assert!(after_last.is_none());
    assert!(list_instances(&layout).unwrap().is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn empty_instances_dir_does_not_auto_seed_default_instance() {
    let root = temp_test_dir("deostone_empty_instances");
    let layout = DataLayout { root: root.clone() };

    let initial = list_instances(&layout).unwrap();
    assert!(initial.is_empty(), "first launch should not auto-create 1.8.9 PvP");
    assert!(!layout.instance_dir(DEFAULT_INSTANCE_ID).exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mrpack_export_plan_emits_manifest_and_unmatched_overrides() {
    let inst = InstanceMetadata {
        id: "modern-26-3".to_string(),
        name: "Modern 26.3".to_string(),
        mc_version: "26.3".to_string(),
        loader: ModLoader::Fabric,
        loader_version: Some("0.20.1".to_string()),
        profile_preset: LaunchProfileKind::Performance,
        force_opengl: false,
        graphics_api_override: GraphicsApiOverride::Auto,
        quick_play_server: None,
        playtime_secs: 0,
        locked_mods: Vec::new(),
        update_channel: deostone_launch::UpdateChannel::Release,
        bundle_deostone_client: true,
        compact_object_headers: true,
        force_x11: false,
        alsoft_driver: deostone_launch::AlsoftDriver::Auto,
        gpu_preference: None,
        hardware_tuned: false,
        sync_opt_out: false,
        use_shared_pools: true,
        heap_override_mb: None,
        auto_backup_worlds: false,
        max_backups_per_world: deostone_launch::DEFAULT_MAX_BACKUPS_PER_WORLD,
        max_backup_bytes: deostone_launch::DEFAULT_MAX_BACKUP_BYTES,
        skin_id: None,
        cape_id: None,
        remote_pack_url: None,
        last_synced_pack_version: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
    };

    let matched_sha512 = "a".repeat(128);
    let candidates = vec![
        ExportCandidateFile {
            abs_path: PathBuf::from("mods/sodium.jar"),
            rel_path: "mods/sodium.jar".to_string(),
            sha512: matched_sha512.clone(),
            sha1: "b".repeat(40),
            file_size: 1234,
        },
        ExportCandidateFile {
            abs_path: PathBuf::from("mods/local-client.jar"),
            rel_path: "mods/local-client.jar".to_string(),
            sha512: "c".repeat(128),
            sha1: "d".repeat(40),
            file_size: 456,
        },
    ];

    let mut hashes = BTreeMap::new();
    hashes.insert("sha512".to_string(), matched_sha512.clone());
    let mut resolved = BTreeMap::new();
    resolved.insert(
        matched_sha512,
        ModrinthVersion {
            id: "ver1".to_string(),
            project_id: "AANobbMI".to_string(),
            version_number: "0.9.0".to_string(),
            version_type: "release".to_string(),
            game_versions: vec!["26.3".to_string()],
            loaders: vec!["fabric".to_string()],
            files: vec![ModrinthFile {
                url: "https://cdn.modrinth.com/data/AANobbMI/versions/ver1/sodium.jar".to_string(),
                filename: "sodium.jar".to_string(),
                primary: true,
                hashes,
            }],
        },
    );

    let (index, overrides) = build_mrpack_export_plan(&inst, &candidates, &resolved);
    assert_eq!(index.format_version, 1);
    assert_eq!(index.game, "minecraft");
    assert_eq!(index.dependencies.get("minecraft").map(String::as_str), Some("26.3"));
    assert_eq!(
        index.dependencies.get("fabric-loader").map(String::as_str),
        Some("0.20.1")
    );
    assert_eq!(index.files.len(), 1);
    assert_eq!(index.files[0].path, "mods/sodium.jar");
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0].1, "overrides/mods/local-client.jar");
}

#[test]
fn graphics_api_override_writes_preferred_graphics_backend_to_options_txt() {
    let root = temp_test_dir("deostone_gfx_override");
    fs::create_dir_all(&root).unwrap();
    let profile = probe_and_generate(ProfileConfig::default());

    let backend_gl = merge_instance_options_with_override(
        &root,
        &profile.options,
        &profile.hardware,
        "26.3",
        false,
        GraphicsApiOverride::OpenGL,
    )
    .unwrap();
    assert_eq!(backend_gl, Some(GraphicsBackend::Opengl));
    let opts_gl = fs::read_to_string(root.join("options.txt")).unwrap();
    assert!(opts_gl.contains("preferredGraphicsBackend:opengl"));

    let backend_vk = merge_instance_options_with_override(
        &root,
        &profile.options,
        &profile.hardware,
        "26.3",
        true,
        GraphicsApiOverride::Vulkan,
    )
    .unwrap();
    assert_eq!(backend_vk, Some(GraphicsBackend::Vulkan));
    let opts_vk = fs::read_to_string(root.join("options.txt")).unwrap();
    assert!(opts_vk.contains("preferredGraphicsBackend:vulkan"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn legacy_forge_maven_url_rewrite_and_version_info_merge() {
    assert_eq!(
        rewrite_legacy_forge_maven_url("http://files.minecraftforge.net/maven/"),
        "https://maven.minecraftforge.net/"
    );
    assert_eq!(
        rewrite_legacy_forge_maven_url("https://files.minecraftforge.net/maven/net/minecraftforge/"),
        "https://maven.minecraftforge.net/net/minecraftforge/"
    );
    assert_eq!(
        rewrite_legacy_forge_maven_url("https://repo1.maven.org/maven2/"),
        "https://repo1.maven.org/maven2/"
    );

    let raw_install_profile = r#"{
        "install": {
            "profileName": "Forge",
            "target": "1.8.9-forge1.8.9-11.15.1.2318-1.8.9",
            "path": "net.minecraftforge:forge:1.8.9-11.15.1.2318-1.8.9",
            "version": "Forge 11.15.1.2318",
            "filePath": "forge-1.8.9-11.15.1.2318-1.8.9-universal.jar",
            "minecraft": "1.8.9"
        },
        "versionInfo": {
            "id": "1.8.9-forge1.8.9-11.15.1.2318-1.8.9",
            "mainClass": "net.minecraft.launchwrapper.Launch",
            "minecraftArguments": "--username ${auth_player_name} --version ${version_name} --tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker",
            "libraries": [
                {
                    "name": "net.minecraftforge:forge:1.8.9-11.15.1.2318-1.8.9",
                    "url": "http://files.minecraftforge.net/maven/"
                },
                {
                    "name": "net.minecraft:launchwrapper:1.12"
                }
            ]
        }
    }"#;

    let profile: InstallProfileJson = serde_json::from_str(raw_install_profile).unwrap();
    assert!(profile.processors.is_empty());
    let overlay = parse_legacy_forge_overlay_from_profile(&profile).unwrap();
    assert_eq!(overlay.main_class, "net.minecraft.launchwrapper.Launch");
    assert_eq!(
        overlay.libraries[0].url.as_deref(),
        Some("https://maven.minecraftforge.net/")
    );

    let vanilla = VersionJson {
        id: "1.8.9".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: Some("--username ${auth_player_name}".to_string()),
        arguments: None,
        libraries: vec![],
        asset_index: AssetIndexRef {
            id: "1.8".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/1.8.json".to_string(),
        },
        assets: Some("1.8".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        java_version: None,
    };

    let (merged, _jvm, _game, urls) = merge_overlay_into_version(vanilla, &overlay);
    assert_eq!(merged.main_class, "net.minecraft.launchwrapper.Launch");
    assert!(
        merged
            .minecraft_arguments
            .as_deref()
            .unwrap()
            .contains("--tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker")
    );
    assert!(
        merged
            .libraries
            .iter()
            .any(|l| l.name == "net.minecraftforge:forge:1.8.9-11.15.1.2318-1.8.9")
    );
    assert!(
        !merged
            .libraries
            .iter()
            .any(|l| l.name.contains("fastutil")),
        "Legacy Forge 1.8.9 must not receive Ornithe 1.8.9 fastutil overrides"
    );
    let forge_urls = urls
        .get("net.minecraftforge:forge:1.8.9-11.15.1.2318-1.8.9")
        .unwrap();
    assert!(forge_urls[0].starts_with("https://maven.minecraftforge.net/"));
    assert!(forge_urls.iter().any(|u| u.contains("repo1.maven.org/maven2")));
}

#[test]
fn quilt_meta_v3_urls_selection_and_overlay_merge() {
    assert_eq!(
        quilt_v3_loader_list_url("1.21.11"),
        "https://meta.quiltmc.org/v3/versions/loader/1.21.11"
    );
    assert_eq!(
        quilt_v3_profile_json_url("1.21.11", "0.28.0"),
        "https://meta.quiltmc.org/v3/versions/loader/1.21.11/0.28.0/profile/json"
    );

    let listings = vec![
        FabricLoaderListing {
            loader: FabricLoaderVersion {
                version: "0.28.1-beta.1".to_string(),
                stable: false,
            },
        },
        FabricLoaderListing {
            loader: FabricLoaderVersion {
                version: "0.28.0".to_string(),
                stable: false,
            },
        },
    ];
    assert_eq!(select_quilt_loader_version(&listings), Some("0.28.0"));

    let quilt_profile_json = r#"{
        "id": "quilt-loader-0.28.0-1.21.11",
        "mainClass": "org.quiltmc.loader.impl.launch.knot.KnotClient",
        "arguments": {
            "jvm": ["-Dloader.gameVersion=1.21.11"],
            "game": []
        },
        "libraries": [
            {
                "name": "org.quiltmc:quilt-loader:0.28.0",
                "url": "https://maven.quiltmc.org/repository/release/"
            }
        ]
    }"#;
    let quilt_overlay: LoaderOverlay = serde_json::from_str(quilt_profile_json).unwrap();
    let vanilla = VersionJson {
        id: "1.21.11".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: None,
        arguments: Some(ModernArguments {
            jvm: vec![serde_json::json!("-Djava.library.path=${natives_directory}")],
            game: vec![serde_json::json!("--username")],
        }),
        libraries: vec![],
        asset_index: AssetIndexRef {
            id: "17".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
            url: "https://example.invalid/17.json".to_string(),
        },
        assets: Some("17".to_string()),
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                sha1: "1111".to_string(),
                size: None,
                url: "https://example.invalid/client.jar".to_string(),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        java_version: None,
    };

    let (merged, extra_jvm, _extra_game, urls) = merge_overlay_into_version(vanilla, &quilt_overlay);
    assert_eq!(
        merged.main_class,
        "org.quiltmc.loader.impl.launch.knot.KnotClient"
    );
    assert_eq!(extra_jvm, vec!["-Dloader.gameVersion=1.21.11".to_string()]);
    assert!(
        urls.get("org.quiltmc:quilt-loader:0.28.0")
            .unwrap()
            .iter()
            .any(|u| u.starts_with("https://maven.quiltmc.org/repository/release/"))
    );
}

#[test]
fn optifine_slot_eligibility_overlay_and_era_loaders() {
    assert!(is_legacy_optifine_eligible("1.8.9", ModLoader::Forge));
    assert!(is_legacy_optifine_eligible("1.12.2", ModLoader::Vanilla));
    assert!(!is_legacy_optifine_eligible("1.8.9", ModLoader::Ornithe));
    assert!(!is_legacy_optifine_eligible("1.21.11", ModLoader::Vanilla));

    assert_eq!(
        available_loaders_for_version("1.8.9"),
        vec![ModLoader::Ornithe, ModLoader::Forge, ModLoader::Vanilla]
    );
    assert_eq!(
        available_loaders_for_version("26.3"),
        vec![
            ModLoader::Fabric,
            ModLoader::NeoForge,
            ModLoader::Quilt,
            ModLoader::Vanilla
        ]
    );

    let root = temp_test_dir("deostone_optifine_slot");
    fs::create_dir_all(&root).unwrap();
    let src_jar = root.join("OptiFine_1.8.9_HD_U_M5.jar");
    fs::write(&src_jar, b"optifine-jar").unwrap();
    let inst_dir = root.join("inst");
    let installed = install_local_optifine_jar(&inst_dir, &src_jar).unwrap();
    assert!(installed.is_file());
    assert_eq!(find_optifine_mod_jar(&inst_dir), Some(installed));

    let overlay = build_vanilla_optifine_overlay("1.8.9", Some("--username ${auth_player_name}"));
    assert_eq!(overlay.main_class, "net.minecraft.launchwrapper.Launch");
    assert!(
        overlay
            .minecraft_arguments
            .as_deref()
            .unwrap()
            .contains("--tweakClass optifine.OptiFineTweaker")
    );
    assert_eq!(overlay.libraries[0].name, "net.minecraft:launchwrapper:1.12");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn jvm_flag_cache_fallback_and_output_validation() {
    let zgc_flags = vec![
        "-Xms4G".to_string(),
        "-Xmx4G".to_string(),
        "-XX:+UseCompactObjectHeaders".to_string(),
        "-XX:+UseZGC".to_string(),
        "-XX:-ZUncommit".to_string(),
    ];
    assert_eq!(
        extract_probed_gc_header_flags(&zgc_flags),
        Some(vec![
            "-XX:+UseCompactObjectHeaders".to_string(),
            "-XX:+UseZGC".to_string(),
        ])
    );

    let shen_flags = vec![
        "-XX:+UseCompactObjectHeaders".to_string(),
        "-XX:+UseShenandoahGC".to_string(),
        "-XX:ShenandoahGCMode=generational".to_string(),
    ];
    assert!(extract_probed_gc_header_flags(&shen_flags).is_some());

    let g1_flags = vec![
        "-XX:+UseCompactObjectHeaders".to_string(),
        "-XX:+UseG1GC".to_string(),
    ];
    assert_eq!(extract_probed_gc_header_flags(&g1_flags), None);

    assert!(is_jvm_flag_output_supported(
        true,
        "",
        "openjdk version \"25\"\nOpenJDK 64-Bit Server VM (build 25+36, mixed mode)"
    ));
    assert!(!is_jvm_flag_output_supported(
        false,
        "",
        "Unrecognized VM option 'UseCompactObjectHeaders'"
    ));
    assert!(!is_jvm_flag_output_supported(
        true,
        "",
        "OpenJDK 64-Bit Server VM warning: UseCompactObjectHeaders is not supported with ZGC"
    ));

    let stripped = strip_compact_object_headers_if_unsupported(zgc_flags.clone(), false);
    assert!(!stripped.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert!(stripped.contains(&"-XX:+UseZGC".to_string()));

    // Verify cached `false` entry in `<data_dir>/runtimes/flag_cache.json` strips the flag
    // without needing to spawn a real java binary.
    let root = temp_test_dir("deostone_flag_cache");
    let layout = DataLayout { root: root.clone() };
    let fake_java = root.join("runtimes").join("temurin-25").join("bin").join("java.exe");
    let mut cache = JvmFlagCache::default();
    cache.entries.insert(
        format!(
            "{}::-XX:+UseCompactObjectHeaders -XX:+UseZGC",
            fake_java.display()
        ),
        false,
    );
    save_jvm_flag_cache(&layout, &cache);
    assert!(flag_cache_path(&layout).is_file());

    let filtered = filter_supported_jvm_flags_cached(&layout, &fake_java, zgc_flags);
    assert!(!filtered.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert!(filtered.contains(&"-XX:+UseZGC".to_string()));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn portable_mode_resolves_deostone_data_next_to_executable() {
    let root = temp_test_dir("deostone_portable_mode");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_exe = bin_dir.join("deostone-gui.exe");
    fs::write(&fake_exe, b"").unwrap();

    // Without deostone.portable, resolves to non-portable local data dir.
    let non_portable = resolve_data_root_with_exe(None, Some(&fake_exe)).unwrap();
    assert_ne!(non_portable, bin_dir.join(PORTABLE_DATA_DIR));

    // With deostone.portable beside the binary, resolves to <exe_dir>/deostone-data.
    fs::write(bin_dir.join(PORTABLE_MARKER_FILE), b"").unwrap();
    let portable = resolve_data_root_with_exe(None, Some(&fake_exe)).unwrap();
    assert_eq!(portable, bin_dir.join(PORTABLE_DATA_DIR));

    let layout = DataLayout { root: portable };
    assert_eq!(layout.instances_dir(), bin_dir.join("deostone-data").join("instances"));
    assert_eq!(layout.assets_dir(), bin_dir.join("deostone-data").join("assets"));
    assert_eq!(layout.libraries_dir().file_name().and_then(|s| s.to_str()), Some("libraries"));
    assert_eq!(layout.runtimes_dir(), bin_dir.join("deostone-data").join("runtimes"));
    assert_eq!(config_path(&layout), bin_dir.join("deostone-data").join("config.json"));

    // Explicit --data-dir override still takes precedence over portable marker.
    let explicit = root.join("custom-data");
    assert_eq!(
        resolve_data_root_with_exe(Some(explicit.clone()), Some(&fake_exe)).unwrap(),
        explicit
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn probe_cache_blocks_software_renderer_on_cache_hit() {
    let root = temp_test_dir("deostone_probe_cache");
    let layout = DataLayout { root: root.clone() };
    let hw = deostone_probe::HardwareProfile {
        os: deostone_probe::TargetOs::Windows,
        display_session: deostone_probe::DisplaySession::Windows,
        cpu_brand: "Test CPU".to_string(),
        physical_cores: 4,
        logical_threads: 8,
        usable_ram_mb: 8192,
        gpus: vec![],
        primary_gpu: None,
    };
    let key = gpu_cache_key(&hw);
    let mut cache = ProbeCache::default();
    cache.entries.insert(
        key,
        deostone_probe::GlProbeResult {
            accelerated: false,
            gl_version: Some("1.1.0".to_string()),
            vulkan_1_2_supported: false,
            renderer_name: "GDI Generic".to_string(),
        },
    );
    save_probe_cache(&layout, &cache);
    assert!(probe_cache_path(&layout).is_file());

    let cached = probe_graphics_cached(&layout, &hw, None).expect("cache hit");
    assert!(!cached.accelerated);
    assert_eq!(cached.renderer_name, "GDI Generic");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn modrinth_resourcepack_and_shader_search_urls() {
    let rp_facets =
        build_modrinth_content_search_facets(ContentKind::ResourcePack, "1.21.11", Some("fabric"));
    assert_eq!(
        rp_facets,
        r#"[["versions:1.21.11"],["project_type:resourcepack"]]"#
    );

    let sh_facets =
        build_modrinth_content_search_facets(ContentKind::ShaderPack, "26.3", Some("fabric"));
    assert_eq!(
        sh_facets,
        r#"[["versions:26.3"],["project_type:shader"]]"#
    );

    let rp_url = build_modrinth_content_search_url(
        ContentKind::ResourcePack,
        "faithful",
        "1.21.11",
        None,
        25,
    )
    .unwrap();
    let rp_pairs: BTreeMap<String, String> = rp_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(rp_pairs.get("query").map(String::as_str), Some("faithful"));
    assert_eq!(rp_pairs.get("index").map(String::as_str), Some("relevance"));
    assert!(
        rp_pairs
            .get("facets")
            .is_some_and(|f| f.contains("project_type:resourcepack") && f.contains("versions:1.21.11"))
    );

    let sh_url = build_modrinth_content_search_url(
        ContentKind::ShaderPack,
        "",
        "26.3",
        Some("fabric"),
        25,
    )
    .unwrap();
    let sh_pairs: BTreeMap<String, String> = sh_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(sh_pairs.get("index").map(String::as_str), Some("downloads"));
    assert!(
        sh_pairs
            .get("facets")
            .is_some_and(|f| f.contains("project_type:shader") && f.contains("versions:26.3"))
    );
}

#[test]
fn scan_toggle_and_delete_zip_resource_and_shader_packs() {
    let root = temp_test_dir("deostone_packs_test");
    let rp_dir = ContentKind::ResourcePack.dir_in_instance(&root);
    let sh_dir = ContentKind::ShaderPack.dir_in_instance(&root);
    fs::create_dir_all(&rp_dir).unwrap();
    fs::create_dir_all(&sh_dir).unwrap();

    let rp_zip = rp_dir.join("Faithful-32x.zip");
    let rp_ignored = rp_dir.join("readme.txt");
    fs::write(&rp_zip, b"zip-bytes-1").unwrap();
    fs::write(&rp_ignored, b"ignore-me").unwrap();

    let sh_zip = sh_dir.join("ComplementaryUnbound.zip");
    fs::write(&sh_zip, b"shader-bytes-1").unwrap();

    let scanned_rp = scan_installed_content(&rp_dir, ContentKind::ResourcePack).unwrap();
    assert_eq!(scanned_rp.len(), 1);
    assert_eq!(scanned_rp[0].filename, "Faithful-32x.zip");
    assert!(scanned_rp[0].enabled);
    assert!(!scanned_rp[0].is_core);

    let toggled_off = toggle_content_file(&rp_zip, ContentKind::ResourcePack).unwrap();
    assert_eq!(
        toggled_off.file_name().and_then(|n| n.to_str()),
        Some("Faithful-32x.zip.disabled")
    );
    let scanned_rp_off = scan_installed_content(&rp_dir, ContentKind::ResourcePack).unwrap();
    assert_eq!(scanned_rp_off.len(), 1);
    assert!(!scanned_rp_off[0].enabled);

    let toggled_on = toggle_content_file(&toggled_off, ContentKind::ResourcePack).unwrap();
    assert_eq!(
        toggled_on.file_name().and_then(|n| n.to_str()),
        Some("Faithful-32x.zip")
    );

    assert!(delete_content_file(&rp_ignored, ContentKind::ResourcePack).is_err());
    delete_content_file(&toggled_on, ContentKind::ResourcePack).unwrap();
    assert!(scan_installed_content(&rp_dir, ContentKind::ResourcePack).unwrap().is_empty());

    let scanned_sh = scan_installed_content(&sh_dir, ContentKind::ShaderPack).unwrap();
    assert_eq!(scanned_sh.len(), 1);
    delete_content_file(&sh_zip, ContentKind::ShaderPack).unwrap();
    assert!(scan_installed_content(&sh_dir, ContentKind::ShaderPack).unwrap().is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn iris_dependency_check_and_26_3_opengl_pin() {
    assert!(is_iris_filename("iris-1.8.8+mc1.21.4.jar"));
    assert!(is_iris_filename("iris-1.11.0-mc26.3.jar.disabled"));
    assert!(!is_iris_filename("sodium-fabric-0.6.13.jar"));

    assert!(is_modern_iris_eligible("1.21.11", "fabric"));
    assert!(is_modern_iris_eligible("26.3", "neoforge"));
    assert!(!is_modern_iris_eligible("1.8.9", "ornithe"));

    let without_iris = vec![InstalledMod {
        path: PathBuf::from("sodium-fabric-0.6.13.jar"),
        filename: "sodium-fabric-0.6.13.jar".to_string(),
        size_bytes: 100,
        sha1: "abc".to_string(),
        enabled: true,
        is_core: false,
        project_id: None,
        version_id: None,
        version_number: None,
        version_type: None,
        sha256: None,
        sha512: None,
        origin: ModOrigin::Personal,
        side: deostone_launch::ModSide::ClientOnly,
    }];
    assert!(!has_iris_installed(&without_iris));

    let with_iris = vec![InstalledMod {
        path: PathBuf::from("iris-1.11.0-mc26.3.jar"),
        filename: "iris-1.11.0-mc26.3.jar".to_string(),
        size_bytes: 100,
        sha1: "def".to_string(),
        enabled: true,
        is_core: false,
        project_id: None,
        version_id: None,
        version_number: None,
        version_type: None,
        sha256: None,
        sha512: None,
        origin: ModOrigin::Personal,
        side: deostone_launch::ModSide::ClientOnly,
    }];
    assert!(has_iris_installed(&with_iris));

    assert!(is_opengl_only_iris_for_26_3(
        "26.3",
        &["iris-1.11.0-mc26.3.jar".to_string()]
    ));
    assert!(!is_opengl_only_iris_for_26_3(
        "1.21.11",
        &["iris-1.11.0-mc1.21.11.jar".to_string()]
    ));
    assert!(!is_opengl_only_iris_for_26_3(
        "26.3",
        &["iris-vulkan-2.0.0.jar".to_string()]
    ));

    let shader_versions = vec![ModrinthVersion {
        id: "sh1".to_string(),
        project_id: String::new(),
        version_number: "5.4".to_string(),
        version_type: "release".to_string(),
        game_versions: vec!["26.3".to_string()],
        loaders: vec!["iris".to_string()],
        files: vec![ModrinthFile {
            url: "https://example.invalid/Complementary.zip".to_string(),
            filename: "Complementary.zip".to_string(),
            primary: true,
            hashes: BTreeMap::new(),
        }],
    }];
    let (_, file) = select_latest_modrinth_content_version(
        &shader_versions,
        ContentKind::ShaderPack,
        "26.3",
        Some("fabric"),
    )
    .expect("shader version selected");
    assert_eq!(file.filename, "Complementary.zip");
}

#[test]
fn xsts_error_code_mapping_returns_clear_messages() {
    let no_xbox = map_xsts_error(2148916233);
    assert!(no_xbox.to_ascii_lowercase().contains("xbox profile"));

    let underage = map_xsts_error(2148916238);
    assert!(underage.to_ascii_lowercase().contains("underage"));

    let geo = map_xsts_error(2148916235);
    assert!(geo.to_ascii_lowercase().contains("country or region"));

    let adult = map_xsts_error(2148916236);
    assert!(adult.to_ascii_lowercase().contains("adult"));

    let unknown = map_xsts_error(999999);
    assert!(unknown.contains("999999"));
}

#[test]
fn accounts_store_serialization_and_token_redaction() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("deostone_accounts_store_{nonce}"));
    let layout = DataLayout::resolve(Some(tmp.clone())).unwrap();

    let mut store = AccountsStore::default();
    store.ensure_default_offline("Player");
    assert_eq!(store.accounts.len(), 1);
    assert_eq!(store.active_account().unwrap().kind, AccountKind::Offline);

    let msa = store.upsert_microsoft(
        "RealSteve",
        "1234567890abcdef1234567890abcdef",
        "super-secret-refresh-token".to_string(),
        "super-secret-mc-access-token".to_string(),
        86_400,
    );
    assert_eq!(msa.uuid, "12345678-90ab-cdef-1234-567890abcdef");
    assert_eq!(msa.kind, AccountKind::Microsoft);

    let debug_str = format!("{msa:?}");
    assert!(!debug_str.contains("super-secret-refresh-token"));
    assert!(!debug_str.contains("super-secret-mc-access-token"));
    assert!(debug_str.contains("[REDACTED]"));

    save_accounts(&layout, &store).expect("save accounts.json");
    let loaded = load_accounts(&layout);
    assert_eq!(loaded, store);

    let mut cfg = DeostoneConfig::default();
    assert!(resolve_msa_client_id(&cfg).is_err());
    cfg.msa_client_id = Some("00000000-1111-2222-3333-444444444444".to_string());
    assert_eq!(
        resolve_msa_client_id(&cfg).unwrap(),
        "00000000-1111-2222-3333-444444444444"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn msa_vs_offline_launch_args_and_debug_redaction() {
    let version_json = VersionJson {
        id: "1.8.9".to_string(),
        main_class: "net.minecraft.client.main.Main".to_string(),
        minecraft_arguments: Some(
            "--username ${auth_player_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userType ${user_type}"
                .to_string(),
        ),
        arguments: None,
        assets: Some("1.8".to_string()),
        asset_index: AssetIndexRef {
            id: "1.8".to_string(),
            url: "https://example.invalid/1.8.json".to_string(),
            sha1: "0000".to_string(),
            size: None,
            total_size: None,
        },
        downloads: VersionDownloads {
            client: DownloadArtifact {
                path: None,
                url: "https://example.invalid/client.jar".to_string(),
                sha1: "0000".to_string(),
                size: Some(1),
            },
            client_mappings: None,
            server: None,
            server_mappings: None,
        },
        libraries: Vec::new(),
        java_version: Some(JavaVersionSpec {
            component: None,
            major_version: 8,
        }),
    };

    let data_root = PathBuf::from("test-root").join("deostone");
    let instance_dir = data_root.join("instances").join("pvp");
    let assets_root = data_root.join("assets");

    let offline_ctx = GameArgContext {
        username: "OfflineUser",
        version_name: "1.8.9",
        game_directory: &instance_dir,
        assets_root: &assets_root,
        assets_index_name: "1.8",
        auth_uuid: "offline-uuid-1",
        auth_access_token: "0",
        user_type: "legacy",
        version_type: "release",
    };
    let offline_args =
        evaluate_game_args_for_os(&version_json, &[], &offline_ctx, "windows", "x86_64").unwrap();
    assert_eq!(
        offline_args,
        vec![
            "--username",
            "OfflineUser",
            "--uuid",
            "offline-uuid-1",
            "--accessToken",
            "0",
            "--userType",
            "legacy",
        ]
    );

    let secret_token = "eyJhbGciOiJSUzI1NiJ9.super_secret_payload.sig";
    let msa_ctx = GameArgContext {
        username: "MsaPlayer",
        version_name: "1.8.9",
        game_directory: &instance_dir,
        assets_root: &assets_root,
        assets_index_name: "1.8",
        auth_uuid: "12345678-90ab-cdef-1234-567890abcdef",
        auth_access_token: secret_token,
        user_type: "msa",
        version_type: "release",
    };
    let msa_args =
        evaluate_game_args_for_os(&version_json, &[], &msa_ctx, "windows", "x86_64").unwrap();
    assert_eq!(
        msa_args,
        vec![
            "--username",
            "MsaPlayer",
            "--uuid",
            "12345678-90ab-cdef-1234-567890abcdef",
            "--accessToken",
            secret_token,
            "--userType",
            "msa",
        ]
    );

    let redacted = redact_game_args(&msa_args);
    assert!(!redacted.iter().any(|a| a.contains(secret_token)));
    assert!(redacted.contains(&"[REDACTED]".to_string()));

    let spec = LaunchSpec {
        profile: LaunchProfileKind::Performance,
        java_bin: PathBuf::from("javaw.exe"),
        jdk_major: 25,
        main_class: "net.minecraft.client.main.Main".to_string(),
        username: "MsaPlayer".to_string(),
        uuid: "12345678-90ab-cdef-1234-567890abcdef".to_string(),
        instance_dir: instance_dir.clone(),
        instance_id: "pvp".to_string(),
        data_root: data_root.clone(),
        library_dir: data_root.join("libraries"),
        version_name: "1.8.9".to_string(),
        graphics_backend: None,
        vulkan_watchdog_eligible: false,
        log_file: instance_dir.join("logs").join("deostone-latest.log"),
        env_vars: BTreeMap::new(),
        env_removals: Vec::new(),
        preflight_notes: Vec::new(),
        jvm_flags: Vec::new(),
        modern_jvm_args: Vec::new(),
        extra_jvm_args: Vec::new(),
        classpath_jars: Vec::new(),
        native_jars: Vec::new(),
        game_args: msa_args,
        downloaded_count: 0,
        verified_cached_count: 0,
        mods_downloaded_count: 0,
        mods_cached_count: 0,
        rescue_mode: false,
        rescue_reason: None,
        auto_copy_screenshots: true,
        enable_sandbox: true,
        enable_gamemode: true,
        enable_mangohud: false,
        force_x11: false,
        mc_version: "1.8.9".to_string(),
        sync_opt_out: false,
        shared_pools: Default::default(),
        timings: LaunchTimings::default(),
    };
    let spec_debug = format!("{spec:?}");
    assert!(!spec_debug.contains(secret_token));
    assert!(spec_debug.contains("[REDACTED]"));
}

#[test]
fn modern_performance_stacks_include_sodium_extra() {
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"fabric-api"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"sodium"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"sodium-extra"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"lithium"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"immediatelyfast"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"entityculling"));
    assert!(MODERN_FABRIC_PERF_MODS.contains(&"ferrite-core"));

    assert!(!MODERN_NEOFORGE_PERF_MODS.contains(&"fabric-api"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"sodium"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"sodium-extra"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"lithium"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"immediatelyfast"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"entityculling"));
    assert!(MODERN_NEOFORGE_PERF_MODS.contains(&"ferrite-core"));
}

#[test]
fn recommended_mods_filter_by_version_loader_and_installed_state() {
    let fabric_installed = vec![
        "sodium-extra-0.6.0.jar".to_string(),
        "iris".to_string(),
    ];
    let fabric_recs = get_recommended_mods("26.3", "Fabric", &fabric_installed);
    let fabric_slugs: Vec<&str> = fabric_recs.iter().map(|r| r.slug).collect();
    assert_eq!(
        fabric_slugs,
        vec![
            "sodium-extra",
            "reeses-sodium-options",
            "moreculling",
            "iris",
            "modmenu",
            "simple-voice-chat",
        ]
    );
    assert!(fabric_recs.iter().find(|r| r.slug == "sodium-extra").unwrap().installed);
    assert!(fabric_recs.iter().find(|r| r.slug == "iris").unwrap().installed);
    assert!(!fabric_recs.iter().find(|r| r.slug == "modmenu").unwrap().installed);

    let neoforge_recs = get_recommended_mods("26.3", "NeoForge", &[]);
    let neoforge_slugs: Vec<&str> = neoforge_recs.iter().map(|r| r.slug).collect();
    assert_eq!(
        neoforge_slugs,
        vec![
            "sodium-extra",
            "reeses-sodium-options",
            "moreculling",
            "iris",
            "simple-voice-chat",
        ]
    );
    assert!(!neoforge_slugs.contains(&"modmenu"));

    let ornithe_installed = vec!["sarcio-1.2.0.jar".to_string()];
    let ornithe_recs = get_recommended_mods("1.8.9", "Ornithe", &ornithe_installed);
    let ornithe_slugs: Vec<&str> = ornithe_recs.iter().map(|r| r.slug).collect();
    assert_eq!(ornithe_slugs, vec!["sarcio", "soundfix"]);
    assert!(ornithe_recs.iter().find(|r| r.slug == "sarcio").unwrap().installed);
    assert!(!ornithe_recs.iter().find(|r| r.slug == "soundfix").unwrap().installed);

    assert!(get_recommended_mods("26.3", "Vanilla", &[]).is_empty());
}

#[test]
fn crash_analyzer_diagnoses_missing_dep_oom_vulkan_and_mixin() {
    use deostone_launch::{CrashKind, analyze_crash_text};

    let dep_log = "Mod 'sodium-extra' (sodium-extra) 0.6.0 requires any version of fabric-api, which is missing!";
    let dep_diag = analyze_crash_text(dep_log).expect("should diagnose missing dependency");
    assert_eq!(
        dep_diag.kind,
        CrashKind::MissingModDependency {
            mod_id: "fabric-api".to_string()
        }
    );
    assert!(dep_diag.one_line().contains("fabric-api"));

    let oom_log = "Exception in thread \"Render thread\" java.lang.OutOfMemoryError: Java heap space";
    let oom_diag = analyze_crash_text(oom_log).expect("should diagnose OOM");
    assert_eq!(oom_diag.kind, CrashKind::OutOfMemory);
    assert!(oom_diag.one_line().contains("G1GC"));

    let vk_log = "org.lwjgl.vulkan.VulkanException: VK_ERROR_DEVICE_LOST";
    let vk_diag = analyze_crash_text(vk_log).expect("should diagnose Vulkan crash");
    assert_eq!(vk_diag.kind, CrashKind::GraphicsDriverCrash);
    assert!(vk_diag.one_line().contains("OpenGL"));

    let mixin_log = "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError: \
        MixinApplyError: Mixin [argentum.mixins.json:ChunkMixin] from phase [DEFAULT] in config [argentum.mixins.json] from mod argentum FAILED";
    let mixin_diag = analyze_crash_text(mixin_log).expect("should diagnose Mixin error");
    assert_eq!(
        mixin_diag.kind,
        CrashKind::MixinConflict {
            mod_id: Some("argentum".to_string())
        }
    );
    assert!(mixin_diag.one_line().contains("argentum"));

    let java_log = "java.lang.UnsupportedClassFileVersionError: Unsupported class file major version 65";
    let java_diag = analyze_crash_text(java_log).expect("should diagnose wrong Java version");
    assert_eq!(java_diag.kind, CrashKind::WrongJavaVersion);
}

#[test]
fn updater_semver_comparison_handles_tags_and_prereleases() {
    use deostone_launch::is_newer_version;

    assert!(is_newer_version("v1.6.1", "1.6.0"));
    assert!(is_newer_version("v2.0.0", "1.9.9"));
    assert!(!is_newer_version("v1.6.0", "1.6.0"));
    assert!(!is_newer_version("v1.5.9", "1.6.0"));
    assert!(!is_newer_version("v1.6.0-rc1", "1.6.0"));
    assert!(is_newer_version("v1.6.0", "1.6.0-rc1"));
}

#[test]
fn quick_play_server_formats_args_for_1_8_9_and_26_3() {
    use deostone_launch::build_quick_play_args;

    assert_eq!(
        build_quick_play_args("1.8.9", Some("mc.hypixel.net")),
        vec!["--server", "mc.hypixel.net", "--port", "25565"]
    );
    assert_eq!(
        build_quick_play_args("1.8.9", Some("play.example.org:25566")),
        vec!["--server", "play.example.org", "--port", "25566"]
    );
    assert_eq!(
        build_quick_play_args("26.3", Some("mc.hypixel.net")),
        vec![
            "--quickPlayMultiplayer",
            "mc.hypixel.net",
            "--quickPlayPath",
            "quickPlay/log.json"
        ]
    );
    assert_eq!(
        build_quick_play_args("1.21.11", Some("play.example.org:25566")),
        vec![
            "--quickPlayMultiplayer",
            "play.example.org:25566",
            "--quickPlayPath",
            "quickPlay/log.json"
        ]
    );
    assert!(build_quick_play_args("1.8.9", Some("   ")).is_empty());
    assert!(build_quick_play_args("26.3", None).is_empty());
}

#[test]
fn redact_log_for_sharing_strips_paths_tokens_and_ips() {
    use deostone_launch::redact_log_for_sharing;

    let raw = "\
[STDOUT] Launching C:\\Users\\AliceSmith\\AppData\\Local\\deostone\\instances\\1.8.9\\mods\\a.jar
[STDOUT] Linux path: /home/bob_dev/.local/share/deostone/logs/latest.log
[STDOUT] Args: --accessToken eyJhbGciOiJIUzI1NiJ9.secret.sig --version 1.8.9
[STDOUT] (Session ID is token:super_secret_session_999)
[STDOUT] Connecting to 192.168.1.42:25565 (fallback 10.0.0.5) on MC 1.21.11
";
    let header = "Deostone v1.7.0 | OS: windows | GPU: RTX 4070 | Java: 25 | MC: 1.8.9 (Ornithe)";
    let redacted = redact_log_for_sharing(raw, header);

    assert!(redacted.starts_with(header));
    assert!(!redacted.contains("AliceSmith"));
    assert!(!redacted.contains("bob_dev"));
    assert!(!redacted.contains("eyJhbGciOiJIUzI1NiJ9.secret.sig"));
    assert!(!redacted.contains("super_secret_session_999"));
    assert!(!redacted.contains("192.168.1.42"));
    assert!(!redacted.contains("10.0.0.5"));
    assert!(redacted.contains("C:\\Users\\<REDACTED>\\"));
    assert!(redacted.contains("/home/<REDACTED>/"));
    assert!(redacted.contains("<REDACTED_IP>"));
    assert!(redacted.contains("1.8.9"));
    assert!(redacted.contains("1.21.11"));
}

#[test]
fn java4shell_flags_emitted_on_jdk17_plus_and_skipped_on_jdk8() {
    use deostone_launch::java4shell_mitigation_flags;

    assert!(java4shell_mitigation_flags(8, &[]).is_empty());
    assert!(java4shell_mitigation_flags(11, &[]).is_empty());

    for jdk in [17, 21, 25] {
        let flags = java4shell_mitigation_flags(jdk, &[]);
        assert_eq!(
            flags,
            vec![
                "-XX:+UnlockDiagnosticVMOptions".to_string(),
                "-XX:-UseBASE64Intrinsics".to_string(),
            ]
        );
    }

    let existing = vec![
        "-XX:+UnlockDiagnosticVMOptions".to_string(),
        "-XX:-UseBASE64Intrinsics".to_string(),
    ];
    assert!(java4shell_mitigation_flags(21, &existing).is_empty());
}

#[test]
fn clear_server_resource_pack_cache_removes_downloads_and_server_packs() {
    use deostone_launch::{
        clear_server_resource_pack_cache_in_dir, format_playtime,
    };

    let root = temp_test_dir("pack_cache_clean");
    let downloads = root.join("downloads");
    let server_packs = root.join("server-resource-packs");
    let mods = root.join("mods");
    fs::create_dir_all(downloads.join("nested")).unwrap();
    fs::create_dir_all(&server_packs).unwrap();
    fs::create_dir_all(&mods).unwrap();

    fs::write(downloads.join("nested").join("pack1.zip"), vec![b'a'; 512 * 1024]).unwrap();
    fs::write(server_packs.join("pack2.zip"), vec![b'b'; 512 * 1024]).unwrap();
    fs::write(mods.join("keep.jar"), b"mod-bytes").unwrap();

    let freed_mb = clear_server_resource_pack_cache_in_dir(&root).unwrap();
    assert!((freed_mb - 1.0).abs() < 0.01, "expected ~1.0 MB freed, got {freed_mb}");
    assert!(!downloads.join("nested").join("pack1.zip").exists());
    assert!(!server_packs.join("pack2.zip").exists());
    assert!(mods.join("keep.jar").exists());

    assert_eq!(format_playtime(0), "0m");
    assert_eq!(format_playtime(45), "< 1m");
    assert_eq!(format_playtime(45 * 60), "45m");
    assert_eq!(format_playtime(12 * 3600 + 40 * 60), "12h 40m");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn backup_create_retention_pruning_and_restore_with_zip_slip_rejection() {
    use deostone_launch::{
        DEFAULT_BACKUP_RETENTION, create_backup_in_dir, list_backups_in_dir,
        restore_backup_in_dir,
    };

    let root = temp_test_dir("backups_m28");
    let inst_dir = root.join("instance");
    let backups_dir = root.join("backups");
    fs::create_dir_all(inst_dir.join("config")).unwrap();
    fs::create_dir_all(inst_dir.join("mods")).unwrap();
    fs::create_dir_all(inst_dir.join("saves").join("world1")).unwrap();
    fs::write(inst_dir.join("instance.json"), r#"{"id":"test"}"#).unwrap();
    fs::write(inst_dir.join("options.txt"), "fov:90\n").unwrap();
    fs::write(inst_dir.join("config").join("mod.cfg"), "enabled=true\n").unwrap();
    fs::write(inst_dir.join("mods").join("old-mod-1.0.jar"), b"old-jar").unwrap();
    fs::write(
        inst_dir.join("saves").join("world1").join("level.dat"),
        b"save-data",
    )
    .unwrap();

    // 1) Fast backup (include_saves = false) omits saves/
    let fast_zip = create_backup_in_dir(&inst_dir, &backups_dir, false, DEFAULT_BACKUP_RETENTION)
        .unwrap();
    assert!(fast_zip.is_file());
    {
        let f = File::open(&fast_zip).unwrap();
        let archive = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        assert!(names.contains(&"instance.json".to_string()));
        assert!(names.contains(&"options.txt".to_string()));
        assert!(names.contains(&"config/mod.cfg".to_string()));
        assert!(names.contains(&"mods/old-mod-1.0.jar".to_string()));
        assert!(!names.iter().any(|n| n.starts_with("saves/")));
    }

    // 2) Full backup (include_saves = true) + retention cap (create 6 more -> total 7 -> pruned to 5)
    for _ in 0..6 {
        create_backup_in_dir(&inst_dir, &backups_dir, true, DEFAULT_BACKUP_RETENTION).unwrap();
    }
    let listed = list_backups_in_dir(&backups_dir).unwrap();
    assert_eq!(listed.len(), 5, "retention cap must keep only newest 5 backups");
    let newest_zip = listed[0].path.clone();
    {
        let f = File::open(&newest_zip).unwrap();
        let archive = zip::ZipArchive::new(f).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        assert!(names.contains(&"saves/world1/level.dat".to_string()));
    }

    // 3) Mutate instance_dir (simulate broken upgrade) and restore newest backup
    fs::remove_file(inst_dir.join("mods").join("old-mod-1.0.jar")).unwrap();
    fs::write(inst_dir.join("mods").join("broken-2.0.jar"), b"broken").unwrap();
    fs::write(inst_dir.join("config").join("mod.cfg"), "enabled=false\n").unwrap();

    restore_backup_in_dir(&inst_dir, &newest_zip).unwrap();
    assert!(inst_dir.join("mods").join("old-mod-1.0.jar").is_file());
    assert!(!inst_dir.join("mods").join("broken-2.0.jar").exists());
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("mod.cfg")).unwrap(),
        "enabled=true\n"
    );

    // 4) Zip-Slip rejection must fail before modifying instance_dir
    let evil_zip = root.join("evil.zip");
    {
        let f = File::create(&evil_zip).unwrap();
        let mut writer = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        writer.start_file("../escaped.txt", opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.finish().unwrap();
    }
    let err = restore_backup_in_dir(&inst_dir, &evil_zip).unwrap_err();
    assert!(
        err.to_string().to_lowercase().contains("zip-slip"),
        "expected zip-slip error, got: {err}"
    );
    assert!(!root.join("escaped.txt").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn update_channel_filtering_and_locked_mods_skipping() {
    use deostone_launch::{
        UpdateChannel, is_mod_locked, parse_batch_update_response_with_policy,
        toggle_mod_lock_in_layout,
    };

    let installed = vec![
        InstalledMod {
            filename: "sodium-1.0.jar".to_string(),
            path: PathBuf::from("mods/sodium-1.0.jar"),
            size_bytes: 100,
            sha1: "1111111111111111111111111111111111111111".to_string(),
            enabled: true,
            is_core: false,
            project_id: None,
            version_id: None,
            version_number: None,
            version_type: None,
            sha256: None,
            sha512: None,
            origin: ModOrigin::Personal,
            side: deostone_launch::ModSide::Unknown,
        },
        InstalledMod {
            filename: "lithium-1.0.jar".to_string(),
            path: PathBuf::from("mods/lithium-1.0.jar"),
            size_bytes: 100,
            sha1: "2222222222222222222222222222222222222222".to_string(),
            enabled: true,
            is_core: false,
            project_id: None,
            version_id: None,
            version_number: None,
            version_type: None,
            sha256: None,
            sha512: None,
            origin: ModOrigin::Personal,
            side: deostone_launch::ModSide::Unknown,
        },
        InstalledMod {
            filename: "iris-1.0.jar.disabled".to_string(),
            path: PathBuf::from("mods/iris-1.0.jar.disabled"),
            size_bytes: 100,
            sha1: "3333333333333333333333333333333333333333".to_string(),
            enabled: false,
            is_core: false,
            project_id: None,
            version_id: None,
            version_number: None,
            version_type: None,
            sha256: None,
            sha512: None,
            origin: ModOrigin::Personal,
            side: deostone_launch::ModSide::Unknown,
        },
    ];

    let json = br#"{
        "1111111111111111111111111111111111111111": {
            "id": "ver-rel",
            "version_number": "1.1.0",
            "version_type": "release",
            "game_versions": ["1.21.11"],
            "loaders": ["fabric"],
            "files": [{
                "hashes": { "sha1": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
                "url": "https://cdn.modrinth.com/sodium-1.1.0.jar",
                "filename": "sodium-1.1.0.jar",
                "primary": true
            }]
        },
        "2222222222222222222222222222222222222222": {
            "id": "ver-beta",
            "version_number": "1.1.0-beta.1",
            "version_type": "beta",
            "game_versions": ["1.21.11"],
            "loaders": ["fabric"],
            "files": [{
                "hashes": { "sha1": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" },
                "url": "https://cdn.modrinth.com/lithium-1.1.0-beta.1.jar",
                "filename": "lithium-1.1.0-beta.1.jar",
                "primary": true
            }]
        },
        "3333333333333333333333333333333333333333": {
            "id": "ver-alpha",
            "version_number": "1.1.0-alpha.1",
            "version_type": "alpha",
            "game_versions": ["1.21.11"],
            "loaders": ["fabric"],
            "files": [{
                "hashes": { "sha1": "cccccccccccccccccccccccccccccccccccccccc" },
                "url": "https://cdn.modrinth.com/iris-1.1.0-alpha.1.jar",
                "filename": "iris-1.1.0-alpha.1.jar",
                "primary": true
            }]
        }
    }"#;

    // Release channel: only "release" accepted
    let rel = parse_batch_update_response_with_policy(
        &installed,
        json,
        "1.21.11",
        "fabric",
        UpdateChannel::Release,
        &[],
    )
    .unwrap();
    assert_eq!(rel.len(), 1);
    assert!(rel.contains_key("1111111111111111111111111111111111111111"));

    // Beta channel: "release" + "beta" accepted, "alpha" rejected
    let beta = parse_batch_update_response_with_policy(
        &installed,
        json,
        "1.21.11",
        "fabric",
        UpdateChannel::Beta,
        &[],
    )
    .unwrap();
    assert_eq!(beta.len(), 2);
    assert!(!beta.contains_key("3333333333333333333333333333333333333333"));

    // Alpha channel with locked sodium and iris: only lithium returned
    let locked = vec!["sodium-1.0.jar".to_string(), "iris-1.0.jar".to_string()];
    assert!(is_mod_locked(&locked, "iris-1.0.jar.disabled"));
    let alpha_locked = parse_batch_update_response_with_policy(
        &installed,
        json,
        "1.21.11",
        "fabric",
        UpdateChannel::Alpha,
        &locked,
    )
    .unwrap();
    assert_eq!(alpha_locked.len(), 1);
    assert!(alpha_locked.contains_key("2222222222222222222222222222222222222222"));

    // Backwards-compatible instance.json deserialization + toggle_mod_lock_in_layout
    let root = temp_test_dir("mod_lock_persist");
    let layout = DataLayout { root: root.clone() };
    let inst = create_instance(
        &layout,
        "Lock Test",
        "1.21.11",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    assert!(toggle_mod_lock_in_layout(&layout, &inst.id, "sodium-1.0.jar.disabled").unwrap());
    let reloaded = load_instance(&layout, &inst.id).unwrap();
    assert_eq!(reloaded.locked_mods, vec!["sodium-1.0.jar".to_string()]);
    assert!(!toggle_mod_lock_in_layout(&layout, &inst.id, "sodium-1.0.jar").unwrap());
    let reloaded2 = load_instance(&layout, &inst.id).unwrap();
    assert!(reloaded2.locked_mods.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn screenshots_list_sort_and_delete_work() {
    let root = temp_test_dir("screenshots");
    let shots_dir = root.join("screenshots");
    fs::create_dir_all(&shots_dir).unwrap();

    let older = shots_dir.join("2026-01-01_10.00.00.png");
    let newer = shots_dir.join("2026-01-02_12.00.00.png");
    let non_png = shots_dir.join("notes.txt");

    fs::write(&older, b"older-png-bytes").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    fs::write(&newer, b"newer-png-bytes-longer").unwrap();
    fs::write(&non_png, b"ignored").unwrap();

    let listed = deostone_launch::list_screenshots_in_dir(&shots_dir).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].filename, "2026-01-02_12.00.00.png");
    assert_eq!(listed[1].filename, "2026-01-01_10.00.00.png");
    assert_eq!(listed[0].size_bytes, b"newer-png-bytes-longer".len() as u64);
    assert!(listed[0].timestamp_display.ends_with("UTC"));

    let renamed = deostone_launch::rename_screenshot(&listed[1].path, "base_tour").unwrap();
    assert_eq!(renamed.file_name().and_then(|n| n.to_str()), Some("base_tour.png"));
    assert!(!older.exists());

    deostone_launch::delete_screenshot(&renamed).unwrap();
    let after_del = deostone_launch::list_screenshots_in_dir(&shots_dir).unwrap();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].filename, "2026-01-02_12.00.00.png");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn export_local_server_filters_client_only_mods_and_writes_scripts() {
    let root = temp_test_dir("server_export");
    let inst_dir = root.join("instance");
    let mods_dir = inst_dir.join("mods");
    let config_dir = inst_dir.join("config");
    let out_dir = root.join("server_out");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();

    fs::write(config_dir.join("server.toml"), b"port = 25565\n").unwrap();
    for jar in [
        "sodium-fabric-0.6.0.jar",
        "sodium-extra-0.6.0.jar",
        "reeses-sodium-options-1.8.0.jar",
        "iris-fabric-1.8.0.jar",
        "immediatelyfast-1.3.0.jar",
        "entityculling-1.7.0.jar",
        "moreculling-1.0.0.jar",
        "modmenu-11.0.3.jar",
        "deostone-client-1.0.jar",
        "deostone-client-modern-1.0.jar",
        "argentum-1.0.jar",
        "moehreag-legacy-lwjgl3-1.0.0.jar",
        "lithium-fabric-0.14.0.jar",
        "voicechat-fabric-1.21.1-2.5.0.jar",
        "disabled-server-mod.jar.disabled",
    ] {
        fs::write(mods_dir.join(jar), b"jar").unwrap();
    }

    let java_bin = root.join("temurin-21").join("bin").join("java");
    let summary =
        deostone_launch::export_local_server_in_dir(&inst_dir, &java_bin, &out_dir).unwrap();

    assert_eq!(summary.copied_mods, 2);
    assert_eq!(summary.skipped_client_mods.len(), 12);
    assert!(out_dir.join("mods").join("lithium-fabric-0.14.0.jar").is_file());
    assert!(out_dir.join("mods").join("voicechat-fabric-1.21.1-2.5.0.jar").is_file());
    assert!(!out_dir.join("mods").join("sodium-fabric-0.6.0.jar").exists());
    assert!(!out_dir.join("mods").join("disabled-server-mod.jar.disabled").exists());
    assert!(out_dir.join("config").join("server.toml").is_file());

    let bat = fs::read_to_string(out_dir.join("start.bat")).unwrap();
    let sh = fs::read_to_string(out_dir.join("start.sh")).unwrap();
    assert!(bat.contains("-Xms2G -Xmx4G -XX:+UseG1GC"));
    assert!(sh.contains("-Xms2G -Xmx4G -XX:+UseG1GC"));
    assert!(bat.contains(&java_bin.display().to_string()));
    assert!(sh.contains(&java_bin.display().to_string()));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn recommended_mods_include_simple_voice_chat_for_modern_fabric_and_neoforge() {
    for loader in ["fabric", "neoforge"] {
        let recs = deostone_launch::get_recommended_mods("1.21.1", loader, &[]);
        assert!(
            recs.iter().any(|r| r.slug == "simple-voice-chat"),
            "missing simple-voice-chat for {loader}"
        );
    }
    let legacy = deostone_launch::get_recommended_mods("1.8.9", "ornithe", &[]);
    assert!(!legacy.iter().any(|r| r.slug == "simple-voice-chat"));
}

fn sha512_hex_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha512};
    let mut hasher = Sha512::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn write_test_mrpack(
    path: &Path,
    index: &MrpackIndex,
    overrides: &[(&str, &[u8])],
) {
    let file = File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();
    let idx_bytes = serde_json::to_vec_pretty(index).unwrap();
    writer.start_file("modrinth.index.json", opts).unwrap();
    writer.write_all(&idx_bytes).unwrap();
    for (rel, content) in overrides {
        writer.start_file(*rel, opts).unwrap();
        writer.write_all(content).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn mrpack_three_way_diff_update_preserves_edited_configs_and_manual_mods() {
    let root = temp_test_dir("deostone_mrpack_3way");
    let layout = DataLayout { root: root.clone() };
    let blobs_dir = root.join("blobs").join("sha512");
    fs::create_dir_all(&blobs_dir).unwrap();

    // Pre-populate blobs so import/update runs offline without network calls.
    let mod_old_bytes = b"old-pack-mod-jar";
    let mod_keep_bytes = b"kept-pack-mod-jar";
    let mod_new_bytes = b"new-pack-mod-jar";
    let mod_old_sha512 = sha512_hex_bytes(mod_old_bytes);
    let mod_keep_sha512 = sha512_hex_bytes(mod_keep_bytes);
    let mod_new_sha512 = sha512_hex_bytes(mod_new_bytes);
    fs::write(blobs_dir.join(&mod_old_sha512), mod_old_bytes).unwrap();
    fs::write(blobs_dir.join(&mod_keep_sha512), mod_keep_bytes).unwrap();
    fs::write(blobs_dir.join(&mod_new_sha512), mod_new_bytes).unwrap();

    let mut deps = BTreeMap::new();
    deps.insert("minecraft".to_string(), "1.21.1".to_string());
    deps.insert("fabric-loader".to_string(), "0.16.10".to_string());

    let mk_file = |rel: &str, sha512: &str, len: usize| MrpackFile {
        path: rel.to_string(),
        hashes: BTreeMap::from([("sha512".to_string(), sha512.to_string())]),
        env: None,
        downloads: vec!["https://example.invalid/unused.jar".to_string()],
        file_size: Some(len as u64),
    };

    let v1_index = MrpackIndex {
        format_version: 1,
        game: "minecraft".to_string(),
        version_id: "1.0.0".to_string(),
        name: "TestPack".to_string(),
        summary: None,
        files: vec![
            mk_file("mods/old-mod-1.0.jar", &mod_old_sha512, mod_old_bytes.len()),
            mk_file("mods/shared-mod-1.0.jar", &mod_keep_sha512, mod_keep_bytes.len()),
        ],
        dependencies: deps.clone(),
    };
    let v1_path = root.join("pack-v1.mrpack");
    write_test_mrpack(
        &v1_path,
        &v1_index,
        &[
            ("overrides/config/unedited.json", b"{\"v\":1}\n"),
            ("overrides/config/edited.json", b"{\"user_setting\":false}\n"),
            ("client-overrides/options.txt", b"fov:0.0\n"),
        ],
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let import_summary = rt
        .block_on(deostone_launch::import_mrpack(&layout, &v1_path, Some("PackTest"), None))
        .unwrap();
    let inst_id = import_summary.instance.id.clone();
    let inst_dir = import_summary.instance.instance_dir(&layout);

    // Verify baseline was recorded.
    let baseline_v1 = deostone_launch::load_pack_baseline(&inst_dir).unwrap().unwrap();
    assert_eq!(baseline_v1.pack_name, "TestPack");
    assert_eq!(baseline_v1.pack_version_id, "1.0.0");
    assert!(baseline_v1.override_hashes.contains_key("config/unedited.json"));
    assert!(baseline_v1.override_hashes.contains_key("config/edited.json"));
    assert!(baseline_v1.override_hashes.contains_key("options.txt"));

    // Simulate user edits:
    // 1. User edits `config/edited.json`
    fs::write(
        inst_dir.join("config").join("edited.json"),
        b"{\"user_setting\":true,\"custom\":42}\n",
    )
    .unwrap();
    // 2. User drops a manual JAR into `mods/`
    fs::write(inst_dir.join("mods").join("user-manual-mod.jar"), b"manual-jar").unwrap();

    // Prepare v2 pack: removes old-mod, adds new-mod, updates unedited.json & edited.json & options.txt.
    let v2_index = MrpackIndex {
        format_version: 1,
        game: "minecraft".to_string(),
        version_id: "2.0.0".to_string(),
        name: "TestPack".to_string(),
        summary: None,
        files: vec![
            mk_file("mods/shared-mod-1.0.jar", &mod_keep_sha512, mod_keep_bytes.len()),
            mk_file("mods/new-mod-2.0.jar", &mod_new_sha512, mod_new_bytes.len()),
        ],
        dependencies: deps,
    };
    let v2_path = root.join("pack-v2.mrpack");
    write_test_mrpack(
        &v2_path,
        &v2_index,
        &[
            ("overrides/config/unedited.json", b"{\"v\":2}\n"),
            ("overrides/config/edited.json", b"{\"user_setting\":false,\"v\":2}\n"),
            ("client-overrides/options.txt", b"fov:1.0\n"),
        ],
    );

    // Update with overwrite_modified_configs = false.
    let upd = rt
        .block_on(deostone_launch::update_instance_from_mrpack_in_layout(
            &layout,
            &inst_id,
            &v2_path,
            false,
            None,
        ))
        .unwrap();

    assert_eq!(upd.added_mods, 1);
    assert_eq!(upd.removed_mods, 1);
    assert_eq!(upd.updated_overrides, 2); // config/unedited.json + options.txt
    assert_eq!(upd.preserved_user_configs, vec!["config/edited.json".to_string()]);
    assert!(upd.backup_path.is_file(), "automatic pre-update backup must exist");

    // Verify backups directory contains the pre-update backup.
    let backups = deostone_launch::list_backups_in_dir(&deostone_launch::instance_backups_dir(
        &layout, &inst_id,
    ))
    .unwrap();
    assert_eq!(backups.len(), 1);

    // Verify mods reconciliation: old removed, new added, shared kept, manual untouched.
    assert!(!inst_dir.join("mods").join("old-mod-1.0.jar").exists());
    assert!(inst_dir.join("mods").join("shared-mod-1.0.jar").is_file());
    assert!(inst_dir.join("mods").join("new-mod-2.0.jar").is_file());
    assert!(inst_dir.join("mods").join("user-manual-mod.jar").is_file());

    // Verify 3-way config diff results:
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("unedited.json")).unwrap(),
        "{\"v\":2}\n"
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("options.txt")).unwrap(),
        "fov:1.0\n"
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("edited.json")).unwrap(),
        "{\"user_setting\":true,\"custom\":42}\n"
    );

    // Verify baseline updated to v2.
    let baseline_v2 = deostone_launch::load_pack_baseline(&inst_dir).unwrap().unwrap();
    assert_eq!(baseline_v2.pack_version_id, "2.0.0");

    // Verify overwrite_modified_configs = true overwrites user-edited config.
    let upd_force = rt
        .block_on(deostone_launch::update_instance_from_mrpack_in_layout(
            &layout,
            &inst_id,
            &v2_path,
            true,
            None,
        ))
        .unwrap();
    assert!(upd_force.preserved_user_configs.is_empty());
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("edited.json")).unwrap(),
        "{\"user_setting\":false,\"v\":2}\n"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dynamic_quick_pick_versions_and_legacy_loader_guards() {
    use deostone_launch::manifest::{LatestVersions, ManifestVersionEntry, VersionManifestV2};
    use deostone_launch::{
        FALLBACK_QUICK_PICK_VERSIONS, build_quick_pick_versions, load_cached_quick_pick_versions,
        recommended_loader_for_version,
    };

    let root = temp_test_dir("deostone_quick_pick");
    let layout = DataLayout { root: root.clone() };

    // Offline fallback when no cached manifest exists.
    assert_eq!(
        load_cached_quick_pick_versions(&layout),
        FALLBACK_QUICK_PICK_VERSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>()
    );

    // Dynamic manifest with 26.5 -> ["26.5", "26.4", "1.21.11", "1.8.9"].
    let make_entry = |id: &str, kind: &str| ManifestVersionEntry {
        id: id.to_string(),
        kind: kind.to_string(),
        url: format!("https://example.invalid/{id}.json"),
        sha1: Some("0000000000000000000000000000000000000000".to_string()),
    };
    let manifest_26_5 = VersionManifestV2 {
        latest: LatestVersions {
            release: "26.5".to_string(),
            snapshot: "26.5-rc1".to_string(),
        },
        versions: vec![
            make_entry("26.5", "release"),
            make_entry("26.4", "release"),
            make_entry("1.21.11", "release"),
            make_entry("1.8.9", "release"),
        ],
    };
    assert_eq!(
        build_quick_pick_versions(&manifest_26_5),
        vec!["26.5", "26.4", "1.21.11", "1.8.9"]
    );
    let cache_path = layout.version_manifest_cache_path();
    fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
    fs::write(&cache_path, serde_json::to_vec(&manifest_26_5).unwrap()).unwrap();
    assert_eq!(
        load_cached_quick_pick_versions(&layout),
        vec!["26.5", "26.4", "1.21.11", "1.8.9"]
    );
    let _ = fs::remove_dir_all(&root);

    // Loader compatibility guards:
    // - 1.8.9 exposes Ornithe/Forge/Vanilla and recommends Ornithe.
    let loaders_189 = available_loaders_for_version("1.8.9");
    assert!(loaders_189.contains(&ModLoader::Ornithe));
    assert!(!loaders_189.contains(&ModLoader::Fabric));
    assert!(!loaders_189.contains(&ModLoader::NeoForge));
    assert!(!loaders_189.contains(&ModLoader::Quilt));
    assert_eq!(recommended_loader_for_version("1.8.9"), ModLoader::Ornithe);

    // - Arbitrary legacy <1.14 versions like 1.12.2/1.7.10 disable Fabric/NeoForge/Quilt/Ornithe
    //   and cleanly recommend Vanilla.
    for legacy in ["1.12.2", "1.7.10", "1.13.2"] {
        let loaders = available_loaders_for_version(legacy);
        assert!(!loaders.contains(&ModLoader::Ornithe));
        assert!(!loaders.contains(&ModLoader::Fabric));
        assert!(!loaders.contains(&ModLoader::NeoForge));
        assert!(!loaders.contains(&ModLoader::Quilt));
        assert!(loaders.contains(&ModLoader::Vanilla));
        assert_eq!(recommended_loader_for_version(legacy), ModLoader::Vanilla);
    }

    // Modern >=1.20 hides Ornithe and keeps Fabric/NeoForge/Quilt/Vanilla.
    for modern in ["1.21.11", "26.4"] {
        let loaders = available_loaders_for_version(modern);
        assert!(!loaders.contains(&ModLoader::Ornithe));
        assert!(loaders.contains(&ModLoader::Fabric));
        assert!(loaders.contains(&ModLoader::NeoForge));
        assert!(loaders.contains(&ModLoader::Quilt));
        assert!(loaders.contains(&ModLoader::Vanilla));
        assert_eq!(recommended_loader_for_version(modern), ModLoader::Fabric);
    }
}

#[test]
fn tiered_vram_guard_clamps_2gb_4gb_6gb_and_skips_8gb() {
    use deostone_launch::{
        GraphicsApiOverride, merge_instance_options_full, read_options_kv, resolve_vram_guard_clamp,
    };
    use deostone_probe::{
        DisplaySession, GpuInfo, GpuVendor, GraphicsBackend, HardwareProfile, MinecraftOptions,
        TargetOs,
    };

    let make_hw_vram = |vram_mb: u64| {
        let gpu = GpuInfo {
            name: format!("Test GPU {vram_mb}MB"),
            vendor: GpuVendor::Nvidia,
            vendor_id: 0x10DE,
            device_id: 0x1234,
            dedicated_vram_mb: vram_mb,
            is_igpu_uma: false,
            is_intel_arc: false,
            is_apple_silicon: false,
        };
        HardwareProfile {
            os: TargetOs::Windows,
            display_session: DisplaySession::Windows,
            cpu_brand: "Test CPU".to_string(),
            physical_cores: 6,
            logical_threads: 12,
            usable_ram_mb: 16384,
            gpus: vec![gpu.clone()],
            primary_gpu: Some(gpu),
        }
    };

    let root = temp_test_dir("deostone_tiered_vram");
    fs::create_dir_all(&root).unwrap();
    let mut base_options_txt = BTreeMap::new();
    base_options_txt.insert("renderDistance".to_string(), "16".to_string());
    base_options_txt.insert("simulationDistance".to_string(), "12".to_string());
    base_options_txt.insert("mipmapLevels".to_string(), "4".to_string());
    let base_opts = MinecraftOptions {
        options_txt: base_options_txt,
        optionsof_txt: BTreeMap::new(),
    };

    // 2 GB GPU -> 8/6/1
    let hw_2gb = make_hw_vram(2048);
    merge_instance_options_full(
        &root,
        &base_opts,
        &hw_2gb,
        "26.4",
        false,
        GraphicsApiOverride::Vulkan,
        Some(true),
        true,
    )
    .unwrap();
    let kv2 = read_options_kv(&root);
    assert_eq!(kv2.get("renderDistance").map(String::as_str), Some("8"));
    assert_eq!(kv2.get("simulationDistance").map(String::as_str), Some("6"));
    assert_eq!(kv2.get("mipmapLevels").map(String::as_str), Some("1"));

    // 4 GB GPU -> 10/6/2 (fresh options.txt so 2 GB clamp doesn't carry over)
    let _ = fs::remove_file(root.join("options.txt"));
    let hw_4gb = make_hw_vram(4096);
    merge_instance_options_full(
        &root,
        &base_opts,
        &hw_4gb,
        "26.4",
        false,
        GraphicsApiOverride::Vulkan,
        Some(true),
        true,
    )
    .unwrap();
    let kv4 = read_options_kv(&root);
    assert_eq!(kv4.get("renderDistance").map(String::as_str), Some("10"));
    assert_eq!(kv4.get("simulationDistance").map(String::as_str), Some("6"));
    assert_eq!(kv4.get("mipmapLevels").map(String::as_str), Some("2"));

    // 6 GB GPU without shaders: no clamp.
    let hw_6gb = make_hw_vram(6144);
    assert!(
        resolve_vram_guard_clamp(&hw_6gb, "26.4", Some(GraphicsBackend::Vulkan), &root, true)
            .is_none()
    );

    // 8 GB GPU: never clamps even with shaders.
    let hw_8gb = make_hw_vram(8192);
    fs::create_dir_all(root.join("shaderpacks")).unwrap();
    fs::write(root.join("shaderpacks").join("Complementary.zip"), b"zip").unwrap();
    assert!(
        resolve_vram_guard_clamp(&hw_8gb, "26.4", Some(GraphicsBackend::Vulkan), &root, true)
            .is_none()
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn smart_modrinth_resolver_channel_ranking_manifest_and_conflicts() {
    use deostone_launch::{
        ModManifest, ModManifestEntry, ModrinthDependency, UpdateChannel,
        build_modrinth_project_versions_url, delete_mod, find_incompatible_installed_mod,
        load_mod_manifest, mod_manifest_key, save_mod_manifest, scan_installed_mods,
        select_latest_modrinth_version, select_latest_modrinth_version_with_channel, sha256_hex,
    };

    let make_ver = |id: &str, vtype: &str, fname: &str| ModrinthVersion {
        id: id.to_string(),
        project_id: "proj-sodium".to_string(),
        version_number: id.to_string(),
        version_type: vtype.to_string(),
        game_versions: vec!["26.4".to_string()],
        loaders: vec!["fabric".to_string()],
        files: vec![ModrinthFile {
            hashes: BTreeMap::new(),
            url: format!("https://cdn.modrinth.com/{fname}"),
            filename: fname.to_string(),
            primary: true,
        }],
    };

    // 1. Release channel prefers release -> beta -> alpha (even when alpha appears first).
    let alpha_beta_only = vec![
        make_ver("1.2.0-alpha.1", "alpha", "mod-alpha.jar"),
        make_ver("1.1.0-beta.2", "beta", "mod-beta.jar"),
    ];
    let (chosen_rel_fallback, _) =
        select_latest_modrinth_version(&alpha_beta_only, "26.4", "fabric").unwrap();
    assert_eq!(chosen_rel_fallback.id, "1.1.0-beta.2");
    assert_eq!(chosen_rel_fallback.version_type, "beta");

    // Alpha channel picks newest alpha immediately.
    let (chosen_alpha, _) = select_latest_modrinth_version_with_channel(
        &alpha_beta_only,
        "26.4",
        "fabric",
        UpdateChannel::Alpha,
    )
    .unwrap();
    assert_eq!(chosen_alpha.id, "1.2.0-alpha.1");
    assert_eq!(chosen_alpha.version_type, "alpha");

    // Beta channel picks newest beta when beta is newer than release.
    let beta_and_rel = vec![
        make_ver("2.0.0-alpha.1", "alpha", "mod-2-alpha.jar"),
        make_ver("1.9.0-beta.1", "beta", "mod-19-beta.jar"),
        make_ver("1.8.0", "release", "mod-18.jar"),
    ];
    let (chosen_rel, _) = select_latest_modrinth_version_with_channel(
        &beta_and_rel,
        "26.4",
        "fabric",
        UpdateChannel::Release,
    )
    .unwrap();
    assert_eq!(chosen_rel.id, "1.8.0");
    let (chosen_beta, _) = select_latest_modrinth_version_with_channel(
        &beta_and_rel,
        "26.4",
        "fabric",
        UpdateChannel::Beta,
    )
    .unwrap();
    assert_eq!(chosen_beta.id, "1.9.0-beta.1");

    // 2. Query URL includes exact game_versions & loaders parameters.
    let url = build_modrinth_project_versions_url("sodium", "26.4", &["fabric"]);
    assert!(url.contains("/project/sodium/version"));
    assert!(url.contains("game_versions="));
    assert!(url.contains("loaders="));

    // 3. Mod manifest persistence, scan metadata hydration, conflict detection, and delete cleanup.
    let root = temp_test_dir("deostone_mod_manifest");
    let mods_dir = root.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    let jar_path = mods_dir.join("sodium-0.9.0-beta.1.jar");
    let payload = b"fake-sodium-jar-bytes";
    fs::write(&jar_path, payload).unwrap();

    let mut manifest = ModManifest::default();
    manifest.entries.insert(
        mod_manifest_key("sodium-0.9.0-beta.1.jar"),
        ModManifestEntry {
            filename: "sodium-0.9.0-beta.1.jar".to_string(),
            project_id: "AANobbMI".to_string(),
            slug: Some("sodium".to_string()),
            version_id: "ver-beta-1".to_string(),
            version_number: "0.9.0-beta.1".to_string(),
            version_type: "beta".to_string(),
            sha512: Some("deadbeef".to_string()),
            sha256: sha256_hex(payload),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: None,
            download_url: None,
            client_side: None,
            server_side: None,
        },
    );
    save_mod_manifest(&mods_dir, &manifest).unwrap();

    let scanned = scan_installed_mods(&mods_dir).unwrap();
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].project_id.as_deref(), Some("AANobbMI"));
    assert_eq!(scanned[0].version_type.as_deref(), Some("beta"));
    assert_eq!(scanned[0].sha256.as_deref(), Some(sha256_hex(payload).as_str()));

    // Conflict check catches incompatible Modrinth project ID.
    let deps = vec![ModrinthDependency {
        version_id: None,
        project_id: Some("AANobbMI".to_string()),
        dependency_type: "incompatible".to_string(),
    }];
    let conflict = find_incompatible_installed_mod(&deps, &load_mod_manifest(&mods_dir));
    assert_eq!(
        conflict,
        Some(("AANobbMI".to_string(), "sodium-0.9.0-beta.1.jar".to_string()))
    );

    // Deleting the mod cleans its manifest entry.
    delete_mod(&jar_path).unwrap();
    assert!(load_mod_manifest(&mods_dir).entries.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn deostone_client_compatibility_rules_are_strict() {
    use deostone_launch::{
        DeostoneClientFlavor, deostone_client_flavor_for, supports_bundled_deostone_client,
    };

    // Supported combos
    assert_eq!(
        deostone_client_flavor_for("1.8.9", ModLoader::Ornithe),
        Some(DeostoneClientFlavor::Legacy189)
    );
    assert_eq!(
        deostone_client_flavor_for("26.4", ModLoader::Fabric),
        Some(DeostoneClientFlavor::Modern264)
    );
    assert_eq!(
        deostone_client_flavor_for("26.4.1", ModLoader::Fabric),
        Some(DeostoneClientFlavor::Modern264)
    );
    assert_eq!(
        deostone_client_flavor_for("27.0", ModLoader::Fabric),
        Some(DeostoneClientFlavor::Modern264)
    );

    // Unsupported versions/loaders must NEVER inject a Deostone client JAR
    for (ver, loader) in [
        ("1.12.2", ModLoader::Forge),
        ("1.12.2", ModLoader::Vanilla),
        ("1.20.1", ModLoader::Fabric),
        ("1.21.11", ModLoader::Fabric),
        ("26.2", ModLoader::Fabric),
        ("26.3", ModLoader::Fabric),
        ("26.3.1", ModLoader::Fabric),
        ("1.8.9", ModLoader::Vanilla),
        ("1.8.9", ModLoader::Forge),
        ("26.3", ModLoader::Vanilla),
        ("26.3", ModLoader::NeoForge),
        ("26.3", ModLoader::Quilt),
        ("26.4", ModLoader::NeoForge),
        ("26.4", ModLoader::Quilt),
    ] {
        assert_eq!(
            deostone_client_flavor_for(ver, loader),
            None,
            "expected None for ({ver}, {loader:?})"
        );
        assert!(!supports_bundled_deostone_client(ver, loader));
    }
}

#[test]
fn bundled_deostone_client_discovery_order_sha256_sync_and_opt_out() {
    use deostone_launch::{
        create_instance, load_instance, load_mod_manifest, mod_manifest_key,
        scan_instance_mods_integrity, set_instance_bundle_deostone_client_in_layout, sha256_hex,
        sync_bundled_deostone_client_with_search_dirs,
    };

    let root = temp_test_dir("m39_bundled_client_sync");
    let layout = DataLayout::resolve(Some(root.join("data"))).unwrap();

    // Create supported 26.4 Fabric instance (defaults to bundle_deostone_client = true)
    let inst_264 = create_instance(
        &layout,
        "Modern 26.4",
        "26.4",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    assert!(inst_264.bundle_deostone_client);

    // Create unsupported 26.3 Fabric instance (defaults to bundle_deostone_client = false)
    let inst_263 = create_instance(
        &layout,
        "Modern 26.3",
        "26.3",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    assert!(!inst_263.bundle_deostone_client);

    // Create unsupported 1.21.11 Fabric instance (defaults to bundle_deostone_client = false)
    let inst_121 = create_instance(
        &layout,
        "Modern 1.21.11",
        "1.21.11",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .unwrap();
    assert!(!inst_121.bundle_deostone_client);

    // Legacy instance.json without bundle_deostone_client field defaults smartly by version+loader
    let legacy_json = r#"{
        "id": "legacy-264",
        "name": "Legacy 26.4",
        "mc_version": "26.4",
        "loader": "Fabric",
        "profile_preset": "performance",
        "created_at": "2026-01-01T00:00:00Z"
    }"#;
    let parsed_legacy: InstanceMetadata = serde_json::from_str(legacy_json).unwrap();
    assert!(parsed_legacy.bundle_deostone_client);

    // Existing 26.3 instance with bundle_deostone_client: true from an earlier version coerces to false
    let legacy_263_json = r#"{
        "id": "legacy-263",
        "name": "Legacy 26.3",
        "mc_version": "26.3",
        "loader": "Fabric",
        "profile_preset": "performance",
        "bundle_deostone_client": true,
        "created_at": "2026-01-01T00:00:00Z"
    }"#;
    let parsed_legacy_263: InstanceMetadata = serde_json::from_str(legacy_263_json).unwrap();
    assert!(!parsed_legacy_263.bundle_deostone_client);

    let legacy_unsupported_json = r#"{
        "id": "legacy-1201",
        "name": "Legacy 1.20.1",
        "mc_version": "1.20.1",
        "loader": "Fabric",
        "profile_preset": "performance",
        "created_at": "2026-01-01T00:00:00Z"
    }"#;
    let parsed_unsupported: InstanceMetadata =
        serde_json::from_str(legacy_unsupported_json).unwrap();
    assert!(!parsed_unsupported.bundle_deostone_client);

    // Priority order: packaged dir (tier 1) wins over dev dir (tier 2), ignoring -sources/-dev
    let packaged_dir = root.join("bundled-mods");
    let dev_dir = root.join("dev-libs");
    fs::create_dir_all(&packaged_dir).unwrap();
    fs::create_dir_all(&dev_dir).unwrap();

    let packaged_bytes = b"packaged-modern-client-v1";
    let dev_bytes = b"dev-modern-client-v2";
    fs::write(
        packaged_dir.join("deostone-client-modern-0.2.0-sources.jar"),
        b"sources",
    )
    .unwrap();
    fs::write(
        packaged_dir.join("deostone-client-modern-0.2.0-dev.jar"),
        b"dev",
    )
    .unwrap();
    fs::write(
        packaged_dir.join("deostone-client-modern-0.2.0.jar"),
        packaged_bytes,
    )
    .unwrap();
    fs::write(
        dev_dir.join("deostone-client-modern-0.3.0.jar"),
        dev_bytes,
    )
    .unwrap();

    let instance_dir = layout.instance_dir(&inst_264.id);
    let mods_dir = instance_dir.join("mods");
    let search_dirs = vec![packaged_dir.clone(), dev_dir.clone()];

    // First sync copies from packaged dir and records SHA-256 in .deostone-mod-manifest.json
    let synced = sync_bundled_deostone_client_with_search_dirs(
        &instance_dir,
        "26.4",
        ModLoader::Fabric,
        true,
        &search_dirs,
    )
    .unwrap()
    .expect("should sync from packaged dir");
    assert_eq!(
        synced.file_name().and_then(|n| n.to_str()),
        Some("deostone-client-modern-0.2.0.jar")
    );
    let manifest = load_mod_manifest(&mods_dir);
    let entry = manifest
        .entries
        .get(&mod_manifest_key("deostone-client-modern-0.2.0.jar"))
        .expect("manifest entry recorded");
    assert_eq!(entry.sha256, sha256_hex(packaged_bytes));

    // Pre-launch integrity check passes cleanly
    scan_instance_mods_integrity(&instance_dir, &layout.root).unwrap();

    // Updating packaged JAR content (different SHA-256) replaces stale JAR & updates manifest
    let updated_bytes = b"packaged-modern-client-v1-rebuilt";
    fs::write(
        packaged_dir.join("deostone-client-modern-0.2.0.jar"),
        updated_bytes,
    )
    .unwrap();
    let resynced = sync_bundled_deostone_client_with_search_dirs(
        &instance_dir,
        "26.4",
        ModLoader::Fabric,
        true,
        &search_dirs,
    )
    .unwrap()
    .expect("should resync updated hash");
    assert_eq!(fs::read(&resynced).unwrap(), updated_bytes);
    let manifest_after = load_mod_manifest(&mods_dir);
    assert_eq!(
        manifest_after
            .entries
            .get(&mod_manifest_key("deostone-client-modern-0.2.0.jar"))
            .unwrap()
            .sha256,
        sha256_hex(updated_bytes)
    );

    // Unsupported 26.3 Fabric instance with a stale +mc26.4 JAR does not block launch or re-inject
    let inst_263_dir = layout.instance_dir(&inst_263.id);
    let inst_263_mods = inst_263_dir.join("mods");
    fs::create_dir_all(&inst_263_mods).unwrap();
    let stale_264_jar = inst_263_mods.join("deostone-client-modern-0.1.0+mc26.4.jar");
    fs::write(&stale_264_jar, b"stale-from-earlier-launch").unwrap();
    assert!(
        sync_bundled_deostone_client_with_search_dirs(
            &inst_263_dir,
            "26.3",
            ModLoader::Fabric,
            true,
            &search_dirs,
        )
        .unwrap()
        .is_none()
    );
    assert!(!inst_263_mods.join("deostone-client-modern-0.2.0.jar").exists());
    scan_instance_mods_integrity(&inst_263_dir, &layout.root).unwrap();

    // Unsupported instance receives nothing even when search_dirs have JARs
    let unsupported_dir = layout.instance_dir(&inst_121.id);
    assert!(
        sync_bundled_deostone_client_with_search_dirs(
            &unsupported_dir,
            "1.21.11",
            ModLoader::Fabric,
            true,
            &search_dirs,
        )
        .unwrap()
        .is_none()
    );

    // Missing source JAR logs warning and returns Ok(None) without crashing
    let empty_dir = root.join("empty-search");
    fs::create_dir_all(&empty_dir).unwrap();
    assert!(
        sync_bundled_deostone_client_with_search_dirs(
            &instance_dir,
            "26.4",
            ModLoader::Fabric,
            true,
            &[empty_dir],
        )
        .unwrap()
        .is_none()
    );

    // Toggling opt-out OFF removes managed JAR and cleans manifest entry
    let saved = set_instance_bundle_deostone_client_in_layout(&layout, &inst_264.id, false)
        .unwrap();
    assert!(!saved);
    assert!(!load_instance(&layout, &inst_264.id).unwrap().bundle_deostone_client);
    assert!(!mods_dir.join("deostone-client-modern-0.2.0.jar").exists());
    assert!(load_mod_manifest(&mods_dir).entries.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn fabric_api_presence_checks_manifest_and_filename() {
    use deostone_launch::{
        FABRIC_API_MODRINTH_ID, ModManifest, ModManifestEntry, is_fabric_api_present,
        mod_manifest_key, save_mod_manifest, sha256_hex,
    };

    let root = temp_test_dir("m39_fabric_api_guard");
    let mods_dir = root.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    assert!(!is_fabric_api_present(&mods_dir));

    // Disabled fabric-api JAR does not count as active
    fs::write(mods_dir.join("fabric-api-0.120.0.jar.disabled"), b"fapi").unwrap();
    assert!(!is_fabric_api_present(&mods_dir));

    // Active fabric-api filename counts
    let fapi_jar = mods_dir.join("fabric-api-0.120.0+26.3.jar");
    fs::write(&fapi_jar, b"fapi").unwrap();
    assert!(is_fabric_api_present(&mods_dir));
    fs::remove_file(&fapi_jar).unwrap();
    assert!(!is_fabric_api_present(&mods_dir));

    // Manifest project_id match with active file on disk counts even with custom filename
    let custom_jar = mods_dir.join("custom-fapi.jar");
    fs::write(&custom_jar, b"fapi-custom").unwrap();
    let mut manifest = ModManifest::default();
    manifest.entries.insert(
        mod_manifest_key("custom-fapi.jar"),
        ModManifestEntry {
            filename: "custom-fapi.jar".to_string(),
            project_id: FABRIC_API_MODRINTH_ID.to_string(),
            slug: Some("fabric-api".to_string()),
            version_id: "ver-1".to_string(),
            version_number: "0.120.0".to_string(),
            version_type: "release".to_string(),
            sha512: None,
            sha256: sha256_hex(b"fapi-custom"),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: None,
            download_url: None,
            client_side: None,
            server_side: None,
        },
    );
    save_mod_manifest(&mods_dir, &manifest).unwrap();
    assert!(is_fabric_api_present(&mods_dir));

    // If the file referenced by manifest is missing on disk, it is NOT considered present
    fs::remove_file(&custom_jar).unwrap();
    assert!(!is_fabric_api_present(&mods_dir));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn c2me_and_sodium_thread_budget_math_and_idempotent_mergers() {
    use deostone_launch::{
        apply_linux_launch_env, c2me_worker_threads, merge_c2me_toml_content,
        merge_sodium_options_json, sodium_chunk_builder_threads, sodium_cpu_render_ahead_limit,
        tune_instance_mod_configs, wrap_command_with_gamemode,
    };

    // Thread budget clamping math
    assert_eq!(c2me_worker_threads(4), 2);
    assert_eq!(c2me_worker_threads(8), 3);
    assert_eq!(c2me_worker_threads(16), 6);
    assert_eq!(c2me_worker_threads(32), 12);
    assert_eq!(c2me_worker_threads(64), 12);

    assert_eq!(sodium_chunk_builder_threads(2), 1);
    assert_eq!(sodium_chunk_builder_threads(4), 1);
    assert_eq!(sodium_chunk_builder_threads(8), 2);
    assert_eq!(sodium_chunk_builder_threads(16), 4);
    assert_eq!(sodium_chunk_builder_threads(32), 6);

    let igpu = deostone_probe::GpuInfo {
        name: "Intel Iris Xe".to_string(),
        vendor: deostone_probe::GpuVendor::Intel,
        vendor_id: deostone_probe::GpuVendor::PCI_INTEL,
        device_id: 0x46A6,
        dedicated_vram_mb: 128,
        is_igpu_uma: true,
        is_intel_arc: false,
        is_apple_silicon: false,
    };
    let dgpu = deostone_probe::GpuInfo {
        name: "NVIDIA GeForce RTX 4070".to_string(),
        vendor: deostone_probe::GpuVendor::Nvidia,
        vendor_id: deostone_probe::GpuVendor::PCI_NVIDIA,
        device_id: 0x2786,
        dedicated_vram_mb: 12288,
        is_igpu_uma: false,
        is_intel_arc: false,
        is_apple_silicon: false,
    };

    let hw_low_4 = deostone_probe::HardwareProfile {
        os: deostone_probe::TargetOs::Windows,
        display_session: deostone_probe::DisplaySession::Windows,
        cpu_brand: "Quad Core".to_string(),
        physical_cores: 2,
        logical_threads: 4,
        usable_ram_mb: 8192,
        gpus: vec![igpu.clone()],
        primary_gpu: Some(igpu.clone()),
    };
    let hw_high_16 = deostone_probe::HardwareProfile {
        os: deostone_probe::TargetOs::Linux,
        display_session: deostone_probe::DisplaySession::Wayland,
        cpu_brand: "16-Thread".to_string(),
        physical_cores: 8,
        logical_threads: 16,
        usable_ram_mb: 32768,
        gpus: vec![dgpu.clone()],
        primary_gpu: Some(dgpu),
    };
    assert_eq!(sodium_cpu_render_ahead_limit(&hw_low_4), 3);
    assert_eq!(sodium_cpu_render_ahead_limit(&hw_high_16), 2);

    // C2ME TOML non-destructive idempotent merge
    let existing_c2me = "# user comment\ncustomTopKey = 42\nglobalExecutorParallelism = 1\n\n[ioSystem]\nrecoverFromErrors = true\nasync = false\n\n[userSection]\nfoo = \"bar\"\n";
    let merged_once = merge_c2me_toml_content(existing_c2me, 6);
    assert!(merged_once.contains("# user comment"));
    assert!(merged_once.contains("customTopKey = 42"));
    assert!(merged_once.contains("globalExecutorParallelism = 6"));
    assert!(merged_once.contains("recoverFromErrors = true"));
    assert!(merged_once.contains("async = true"));
    assert!(merged_once.contains("replaceImpl = true"));
    assert!(merged_once.contains("gcFreeChunkSerializer = true"));
    assert!(merged_once.contains("[threadedWorldGen]\nenabled = true"));
    assert!(merged_once.contains("[userSection]\nfoo = \"bar\""));
    assert!(!merged_once.contains("[asyncIO]"));
    let merged_twice = merge_c2me_toml_content(&merged_once, 6);
    assert_eq!(merged_once, merged_twice);

    // When workers < 3, do not emit [threadedWorldGen] enabled = true
    let merged_2 = merge_c2me_toml_content("", 2);
    assert!(merged_2.contains("globalExecutorParallelism = 2"));
    assert!(!merged_2.contains("[threadedWorldGen]"));
    assert!(!merged_2.contains("[asyncIO]"));

    // Sodium JSON non-destructive idempotent merge
    let existing_sodium = r#"{"quality":{"weather_quality":"FAST"},"performance":{"chunk_builder_threads":1,"custom_flag":true},"advanced":{"enable_memory_tracing":false}}"#;
    let sodium_once = merge_sodium_options_json(existing_sodium, &hw_high_16).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&sodium_once).unwrap();
    assert_eq!(parsed["quality"]["weather_quality"], "FAST");
    assert_eq!(parsed["performance"]["custom_flag"], true);
    assert_eq!(parsed["performance"]["chunk_builder_threads"], 4);
    assert_eq!(parsed["performance"]["always_defer_chunk_updates"], true);
    assert_eq!(parsed["performance"]["use_block_face_culling"], true);
    assert_eq!(parsed["performance"]["use_fog_occlusion"], true);
    assert_eq!(parsed["performance"]["use_entity_culling"], true);
    assert_eq!(parsed["performance"]["animate_only_visible_textures"], true);
    assert_eq!(parsed["advanced"]["enable_memory_tracing"], false);
    assert_eq!(parsed["advanced"]["cpu_render_ahead_limit"], 2);
    let sodium_twice = merge_sodium_options_json(&sodium_once, &hw_high_16).unwrap();
    assert_eq!(sodium_once, sodium_twice);

    // End-to-end tune_instance_mod_configs: low-end L=4 warns & skips C2ME, tunes Sodium
    let root = temp_test_dir("m40-mod-tune");
    let mods_dir = root.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(mods_dir.join("c2me-fabric-0.3.0.jar"), b"c2me").unwrap();
    fs::write(mods_dir.join("sodium-fabric-0.6.0.jar"), b"sodium").unwrap();

    let low_report = tune_instance_mod_configs(&root, &hw_low_4).unwrap();
    assert!(!low_report.c2me_tuned);
    assert!(low_report.c2me_warning.is_some());
    assert!(!root.join("config").join("c2me.toml").exists());
    assert!(low_report.sodium_tuned);
    assert_eq!(low_report.sodium_threads, Some(1));
    assert_eq!(low_report.sodium_render_ahead, Some(3));

    // High-end L=16 tunes both C2ME and Sodium
    let high_report = tune_instance_mod_configs(&root, &hw_high_16).unwrap();
    assert!(high_report.c2me_tuned);
    assert_eq!(high_report.c2me_workers, Some(6));
    assert!(high_report.c2me_warning.is_none());
    assert!(root.join("config").join("c2me.toml").is_file());
    assert!(high_report.sodium_tuned);
    assert_eq!(high_report.sodium_threads, Some(4));
    assert_eq!(high_report.sodium_render_ahead, Some(2));

    // Linux OS launch helpers
    let mut env_default = BTreeMap::new();
    apply_linux_launch_env(&mut env_default, false);
    assert!(!env_default.contains_key("SDL_VIDEO_DRIVER"));
    apply_linux_launch_env(&mut env_default, true);
    assert_eq!(
        env_default.get("SDL_VIDEO_DRIVER").map(String::as_str),
        Some("x11")
    );

    let (gm_prog, gm_args) = wrap_command_with_gamemode(
        Path::new("/usr/bin/gamemoderun"),
        Path::new("/usr/bin/java"),
        &["-Xmx6G".to_string(), "-version".to_string()],
    );
    assert_eq!(gm_prog, PathBuf::from("/usr/bin/gamemoderun"));
    assert_eq!(gm_args, vec!["/usr/bin/java", "-Xmx6G", "-version"]);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn linux_mc_312230_wayland_scrub_and_legacy_xrandr_guard() {
    // MC-312230: Force X11 on Wayland removes WAYLAND_DISPLAY and forces XDG_SESSION_TYPE=x11.
    let mut env_vars = BTreeMap::new();
    env_vars.insert("WAYLAND_DISPLAY".to_string(), "wayland-0".to_string());
    let mut removals = Vec::new();
    deostone_launch::apply_linux_display_env(&mut env_vars, &mut removals, true, false, true);
    assert_eq!(env_vars.get("SDL_VIDEO_DRIVER").map(String::as_str), Some("x11"));
    assert_eq!(env_vars.get("XDG_SESSION_TYPE").map(String::as_str), Some("x11"));
    assert!(!env_vars.contains_key("WAYLAND_DISPLAY"));
    assert!(removals.iter().any(|k| k == "WAYLAND_DISPLAY"));

    // MC-312230: Forced OpenGL on Wayland also scrubs WAYLAND_DISPLAY without needing SDL_VIDEO_DRIVER.
    let mut env_gl = BTreeMap::new();
    let mut removals_gl = Vec::new();
    deostone_launch::apply_linux_display_env(&mut env_gl, &mut removals_gl, false, true, true);
    assert!(!env_gl.contains_key("SDL_VIDEO_DRIVER"));
    assert_eq!(env_gl.get("XDG_SESSION_TYPE").map(String::as_str), Some("x11"));
    assert!(removals_gl.iter().any(|k| k == "WAYLAND_DISPLAY"));

    // Legacy <1.13 Wayland xrandr guard
    assert!(deostone_launch::is_legacy_pre_1_13_mc_version("1.8.9"));
    assert!(deostone_launch::is_legacy_pre_1_13_mc_version("1.12.2"));
    assert!(!deostone_launch::is_legacy_pre_1_13_mc_version("1.13"));
    assert!(!deostone_launch::is_legacy_pre_1_13_mc_version("26.4"));

    let err = deostone_launch::check_legacy_wayland_xrandr("1.8.9", true, false).unwrap_err();
    assert!(err.to_string().contains("xorg-xrandr"));
    assert!(deostone_launch::check_legacy_wayland_xrandr("1.8.9", true, true).is_ok());
    assert!(deostone_launch::check_legacy_wayland_xrandr("1.8.9", false, false).is_ok());
    assert!(deostone_launch::check_legacy_wayland_xrandr("26.4", true, false).is_ok());
}

#[test]
fn linux_openal_guard_scheduler_suppression_mangohud_and_bwrap_fallback() {
    // PipeWire / OpenAL guard
    let mut jvm_flags = vec!["-Xmx4G".to_string()];
    let mut env_vars = BTreeMap::new();
    let warn = deostone_launch::apply_linux_openal_args_and_env(
        &mut jvm_flags,
        &mut env_vars,
        Some(Path::new("/usr/lib/libopenal.so.1")),
        deostone_launch::AlsoftDriver::PipeWire,
        true,
    );
    assert!(jvm_flags.iter().any(|f| f == "-Dorg.lwjgl.openal.libname=/usr/lib/libopenal.so.1"));
    assert_eq!(env_vars.get("ALSOFT_DRIVERS").map(String::as_str), Some("pipewire"));
    assert!(warn.as_deref().is_some_and(|w| w.contains(".alsoftrc")));

    // GameMode auto-suppressed when ananicy-cpp is active
    let (gm_suppressed, note_suppressed) = deostone_launch::resolve_gamemode_plan(
        true,
        true,
        Some(Path::new("/usr/bin/gamemoderun")),
    );
    assert!(gm_suppressed.is_none());
    assert!(note_suppressed.as_deref().is_some_and(|n| n.contains("ananicy-cpp")));

    let (gm_active, note_active) = deostone_launch::resolve_gamemode_plan(
        true,
        false,
        Some(Path::new("/usr/bin/gamemoderun")),
    );
    assert_eq!(gm_active, Some(PathBuf::from("/usr/bin/gamemoderun")));
    assert!(note_active.as_deref().is_some_and(|n| n.contains("GameMode active")));

    // API-aware MangoHud: Vulkan sets MANGOHUD=1 directly without wrapper
    let mut vk_env = BTreeMap::new();
    let (vk_prog, vk_args, vk_note) = deostone_launch::apply_mangohud_plan(
        true,
        true,
        Some(Path::new("/usr/bin/mangohud")),
        PathBuf::from("/usr/bin/java"),
        vec!["-version".to_string()],
        &mut vk_env,
    );
    assert_eq!(vk_prog, PathBuf::from("/usr/bin/java"));
    assert_eq!(vk_args, vec!["-version"]);
    assert_eq!(vk_env.get("MANGOHUD").map(String::as_str), Some("1"));
    assert!(!vk_env.contains_key("MANGOHUD_DLSYM"));
    assert!(vk_note.as_deref().is_some_and(|n| n.contains("MANGOHUD=1")));

    // API-aware MangoHud: OpenGL wraps with `mangohud --dlsym` and MANGOHUD_DLSYM=1
    let mut gl_env = BTreeMap::new();
    let (gl_prog, gl_args, gl_note) = deostone_launch::apply_mangohud_plan(
        true,
        false,
        Some(Path::new("/usr/bin/mangohud")),
        PathBuf::from("/usr/bin/java"),
        vec!["-version".to_string()],
        &mut gl_env,
    );
    assert_eq!(gl_prog, PathBuf::from("/usr/bin/mangohud"));
    assert_eq!(gl_args, vec!["--dlsym", "/usr/bin/java", "-version"]);
    assert_eq!(gl_env.get("MANGOHUD_DLSYM").map(String::as_str), Some("1"));
    assert!(gl_note.as_deref().is_some_and(|n| n.contains("--dlsym")));

    // bwrap capability probe fallback when userns is blocked
    let ctx = deostone_launch::SandboxContext {
        instance_dir: PathBuf::from("/tmp/inst"),
        data_root: PathBuf::from("/tmp/data"),
        home_dir: Some(PathBuf::from("/tmp/home")),
        xdg_runtime_dir: None,
        wayland_display: None,
        pulse_server: None,
        display: None,
        shared_pools: deostone_launch::SharedPoolsConfig::default(),
    };
    let prepared = deostone_launch::prepare_linux_sandbox_command(
        &ctx,
        Some(PathBuf::from("/usr/bin/bwrap")),
        false,
        Path::new("/usr/bin/java"),
        &["-version".to_string()],
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(prepared.program, PathBuf::from("/usr/bin/java"));
    assert_eq!(prepared.args, vec!["-version"]);
    assert!(prepared
        .log_note
        .as_deref()
        .is_some_and(|n| n.contains("bwrap capability probe failed")));

    // sched_ext sysfs parsing & runtime summary
    assert_eq!(
        deostone_launch::parse_sched_ext_info(Some("enabled\n"), Some("scx_lavd\n")).as_deref(),
        Some("scx_lavd")
    );
    assert_eq!(
        deostone_launch::parse_sched_ext_info(Some("disabled"), Some("scx_lavd")),
        None
    );
    let rt = deostone_launch::LinuxRuntimeState {
        display_session: "Wayland".to_string(),
        sched_ext_state: Some("enabled".to_string()),
        sched_ext_ops: Some("scx_bpfland".to_string()),
        ananicy_cpp_active: true,
    };
    assert_eq!(
        rt.summary_line(),
        "Wayland · sched_ext: scx_bpfland · ananicy-cpp: active"
    );
}

#[test]
fn milestone54_pci_gpu_selector_nvidia_vs_mesa_opengl_and_vulkan() {
    use std::collections::BTreeMap;

    let gpus = vec![
        deostone_launch::DetectedLinuxGpu {
            pci_slot: "0000:06:00.0".to_string(),
            vendor_id: "1002".to_string(),
            device_id: "164e".to_string(),
            driver: "amdgpu".to_string(),
            boot_vga: true,
            label: "AMD (amdgpu · 0000:06:00.0 · iGPU/Primary)".to_string(),
        },
        deostone_launch::DetectedLinuxGpu {
            pci_slot: "0000:01:00.0".to_string(),
            vendor_id: "10de".to_string(),
            device_id: "2684".to_string(),
            driver: "nvidia".to_string(),
            boot_vga: false,
            label: "NVIDIA (nvidia · 0000:01:00.0 · dGPU)".to_string(),
        },
        deostone_launch::DetectedLinuxGpu {
            pci_slot: "0000:03:00.0".to_string(),
            vendor_id: "1002".to_string(),
            device_id: "744c".to_string(),
            driver: "amdgpu".to_string(),
            boot_vga: false,
            label: "AMD (amdgpu · 0000:03:00.0 · dGPU)".to_string(),
        },
    ];

    // 1. Proprietary NVIDIA dGPU (OpenGL) - must never mix DRI_PRIME
    let mut env = BTreeMap::new();
    env.insert("DRI_PRIME".to_string(), "1".to_string());
    let mut removals = Vec::new();
    let note = deostone_launch::apply_linux_gpu_preference_env(
        Some("0000:01:00.0"),
        &gpus,
        false,
        false,
        &mut env,
        &mut removals,
    );
    assert!(note.is_some());
    assert_eq!(env.get("__NV_PRIME_RENDER_OFFLOAD").map(String::as_str), Some("1"));
    assert_eq!(env.get("__GLX_VENDOR_LIBRARY_NAME").map(String::as_str), Some("nvidia"));
    assert!(!env.contains_key("DRI_PRIME"));
    assert!(removals.iter().any(|k| k == "DRI_PRIME"));

    // 2. Proprietary NVIDIA dGPU (Vulkan inside Flatpak)
    let mut env_vk_fp = BTreeMap::new();
    let mut rem_vk_fp = Vec::new();
    deostone_launch::apply_linux_gpu_preference_env(
        Some("0000:01:00.0"),
        &gpus,
        true,
        true,
        &mut env_vk_fp,
        &mut rem_vk_fp,
    );
    assert_eq!(env_vk_fp.get("__NV_PRIME_RENDER_OFFLOAD").map(String::as_str), Some("1"));
    assert_eq!(env_vk_fp.get("__VK_LAYER_NV_optimus").map(String::as_str), Some("NVIDIA_only"));
    assert_eq!(
        env_vk_fp.get("VK_LOADER_DRIVERS_SELECT").map(String::as_str),
        Some("nvidia_icd.json")
    );
    assert!(!env_vk_fp.contains_key("__GLX_VENDOR_LIBRARY_NAME"));

    // 3. Mesa dGPU (OpenGL)
    let mut env_mesa_gl = BTreeMap::new();
    let mut rem_mesa_gl = Vec::new();
    deostone_launch::apply_linux_gpu_preference_env(
        Some("0000:03:00.0"),
        &gpus,
        false,
        false,
        &mut env_mesa_gl,
        &mut rem_mesa_gl,
    );
    assert_eq!(
        env_mesa_gl.get("DRI_PRIME").map(String::as_str),
        Some("pci-0000_03_00_0")
    );
    assert!(!env_mesa_gl.contains_key("__NV_PRIME_RENDER_OFFLOAD"));

    // 4. Mesa iGPU (Vulkan) - trailing `!` + non_NVIDIA_only
    let mut env_igpu_vk = BTreeMap::new();
    let mut rem_igpu_vk = Vec::new();
    deostone_launch::apply_linux_gpu_preference_env(
        Some("0000:06:00.0"),
        &gpus,
        true,
        false,
        &mut env_igpu_vk,
        &mut rem_igpu_vk,
    );
    assert_eq!(
        env_igpu_vk.get("MESA_VK_DEVICE_SELECT").map(String::as_str),
        Some("1002:164e!")
    );
    assert_eq!(
        env_igpu_vk.get("__VK_LAYER_NV_optimus").map(String::as_str),
        Some("non_NVIDIA_only")
    );

    // 5. Auto leaves env untouched
    let mut env_auto = BTreeMap::new();
    let mut rem_auto = Vec::new();
    assert!(deostone_launch::apply_linux_gpu_preference_env(
        Some("Auto"),
        &gpus,
        true,
        false,
        &mut env_auto,
        &mut rem_auto,
    )
    .is_none());
    assert!(env_auto.is_empty());
}

#[test]
fn milestone54_copy_dir_cow_cloning_and_probe_latch_fallback() {
    let base = temp_test_dir("m54-cow");
    let src = base.join("src");
    let dst = base.join("dst");
    fs::create_dir_all(src.join("nested")).unwrap();
    fs::write(src.join("a.txt"), b"alpha").unwrap();
    fs::write(src.join("b.txt"), b"beta").unwrap();
    fs::write(src.join("nested").join("c.txt"), b"gamma").unwrap();

    // Simulate EOPNOTSUPP on first probe: latch must trip after 1 call, skipping probe for remaining files.
    let mut probe_calls = 0usize;
    let latched = deostone_launch::copy_dir_cow_with_probe(&src, &dst, |_s, _d| {
        probe_calls += 1;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "EOPNOTSUPP simulated",
        ))
    })
    .unwrap();
    assert!(latched);
    assert_eq!(probe_calls, 1, "probe-and-latch must only probe once when unsupported");
    assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(fs::read(dst.join("b.txt")).unwrap(), b"beta");
    assert_eq!(fs::read(dst.join("nested").join("c.txt")).unwrap(), b"gamma");

    // Real copy_dir_cow end-to-end
    let dst2 = base.join("dst2");
    deostone_launch::copy_dir_cow(&src, &dst2).unwrap();
    assert_eq!(fs::read(dst2.join("nested").join("c.txt")).unwrap(), b"gamma");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn milestone54_zgc_version_gating_thp_sysfs_and_malloc_arena_cap() {
    use std::collections::BTreeMap;

    // 1. Java 21..=22 gets -XX:+ZGenerational; Java 23..=25 and >=26 strictly omit it.
    let mut flags_21 = vec!["-XX:+UseZGC".to_string(), "-XX:-ZUncommit".to_string()];
    deostone_launch::apply_version_gated_zgc_flags(&mut flags_21, 21);
    assert!(flags_21.contains(&"-XX:+UseZGC".to_string()));
    assert!(flags_21.contains(&"-XX:+ZGenerational".to_string()));

    let mut flags_25 = vec![
        "-XX:+UseZGC".to_string(),
        "-XX:+ZGenerational".to_string(),
        "-XX:-ZUncommit".to_string(),
    ];
    deostone_launch::apply_version_gated_zgc_flags(&mut flags_25, 25);
    assert!(flags_25.contains(&"-XX:+UseZGC".to_string()));
    assert!(!flags_25.contains(&"-XX:+ZGenerational".to_string()));

    let mut flags_26 = vec![
        "-XX:+UseZGC".to_string(),
        "-XX:+ZGenerational".to_string(),
    ];
    deostone_launch::apply_version_gated_zgc_flags(&mut flags_26, 26);
    assert!(flags_26.contains(&"-XX:+UseZGC".to_string()));
    assert!(!flags_26.contains(&"-XX:+ZGenerational".to_string()));

    // 2. THP sysfs parser & guardrails
    let thp_good = deostone_launch::ThpSysfsConfig {
        enabled: Some("always [madvise] never\n".to_string()),
        shmem_enabled: Some("always [within_size] advise never deny force\n".to_string()),
        defrag: Some("always [defer] defer+madvise madvise never\n".to_string()),
    };
    assert!(deostone_launch::should_enable_thp(&thp_good, true));
    assert!(deostone_launch::should_enable_thp(&thp_good, false));

    let mut thp_flags = vec!["-XX:+UseZGC".to_string()];
    assert!(deostone_launch::apply_linux_thp_flags(&mut thp_flags, &thp_good));
    assert!(thp_flags.contains(&"-XX:+UseLargePages".to_string()));
    assert!(thp_flags.contains(&"-XX:+UseTransparentHugePages".to_string()));

    // defrag=always must be rejected to prevent compact_stall micro-freezes
    let thp_defrag_always = deostone_launch::ThpSysfsConfig {
        enabled: Some("always [madvise] never".to_string()),
        shmem_enabled: Some("always [within_size] advise never deny force".to_string()),
        defrag: Some("[always] defer defer+madvise madvise never".to_string()),
    };
    assert!(!deostone_launch::should_enable_thp(&thp_defrag_always, true));
    assert!(!deostone_launch::should_enable_thp(&thp_defrag_always, false));

    // shmem_enabled=never must be rejected for ZGC, but allowed for G1GC
    let thp_shmem_never = deostone_launch::ThpSysfsConfig {
        enabled: Some("[always] madvise never".to_string()),
        shmem_enabled: Some("always within_size advise [never] deny force".to_string()),
        defrag: Some("always defer defer+madvise madvise [never]".to_string()),
    };
    assert!(!deostone_launch::should_enable_thp(&thp_shmem_never, true));
    assert!(deostone_launch::should_enable_thp(&thp_shmem_never, false));

    // 3. MALLOC_ARENA_MAX=4 default cap without overriding user setting
    let mut env_default = BTreeMap::new();
    deostone_launch::apply_linux_malloc_arena_cap(&mut env_default, false);
    assert_eq!(env_default.get("MALLOC_ARENA_MAX").map(String::as_str), Some("4"));

    let mut env_host_set = BTreeMap::new();
    deostone_launch::apply_linux_malloc_arena_cap(&mut env_host_set, true);
    assert!(!env_host_set.contains_key("MALLOC_ARENA_MAX"));
}
