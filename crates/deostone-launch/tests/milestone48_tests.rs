use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use deostone_launch::{
    BisectOutcome, BisectPhase, DataLayout, FabricModGraph, InstalledMod, LaunchError,
    LaunchProfileKind, ModLoader, ModUpdateInfo, ModrinthFile, ModrinthVersion,
    cancel_and_restore_bisect, check_host_free_ram, create_instance, filter_unpinned_mod_updates,
    finish_bisect_keep_culprit_disabled, is_network_offline_error, load_bisect_state,
    load_mods_lock, record_bisect_result, start_bisect, start_second_pass_bisect, toggle_mod_pin,
};
use zip::write::SimpleFileOptions;

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "deostone-m48-{tag}-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn write_fabric_mod_jar(path: &Path, fabric_mod_json: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let file = File::create(path).expect("create jar");
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .expect("start fabric.mod.json");
    zip.write_all(fabric_mod_json.as_bytes())
        .expect("write fabric.mod.json");
    zip.finish().expect("finish zip");
}

#[test]
fn bisect_binary_search_state_transitions_and_second_pass() {
    let inst_dir = temp_test_dir("bisect-transitions");
    let mods_dir = inst_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    // 4 enabled mods + 1 already-disabled mod + 1 locked mod
    for name in ["alpha.jar", "beta.jar", "gamma.jar", "delta.jar", "core-api.jar"] {
        write_fabric_mod_jar(
            &mods_dir.join(name),
            &format!(r#"{{"schemaVersion":1,"id":"{}"}}"#, name.trim_end_matches(".jar")),
        );
    }
    write_fabric_mod_jar(
        &mods_dir.join("pre-disabled.jar.disabled"),
        r#"{"schemaVersion":1,"id":"predisabled"}"#,
    );

    // Start bisect with core-api.jar locked; suspects sorted = [alpha, beta, delta, gamma]
    let st1 = start_bisect(
        &inst_dir,
        "test-inst",
        &["core-api.jar".to_string()],
        false,
    )
    .expect("start_bisect");
    assert_eq!(st1.round, 1);
    assert_eq!(st1.phase, BisectPhase::Testing);
    assert_eq!(st1.suspects.len(), 4);
    assert_eq!(st1.active_half, vec!["alpha.jar", "beta.jar"]);
    // core-api.jar + alpha + beta enabled on disk; delta + gamma + pre-disabled disabled
    assert!(mods_dir.join("core-api.jar").exists());
    assert!(mods_dir.join("alpha.jar").exists());
    assert!(mods_dir.join("beta.jar").exists());
    assert!(mods_dir.join("delta.jar.disabled").exists());
    assert!(mods_dir.join("gamma.jar.disabled").exists());
    assert!(mods_dir.join("pre-disabled.jar.disabled").exists());

    // RelaunchSameSet keeps exact state
    let st_same = record_bisect_result(&inst_dir, BisectOutcome::RelaunchSameSet).unwrap();
    assert_eq!(st_same.round, 1);
    assert_eq!(st_same.active_half, st1.active_half);

    // Suppose culprit is gamma.jar -> Round 1 (alpha, beta) WorkedCleanly -> narrows to [delta, gamma]
    let st2 = record_bisect_result(&inst_dir, BisectOutcome::WorkedCleanly).unwrap();
    assert_eq!(st2.round, 2);
    assert_eq!(st2.suspects, vec!["delta.jar", "gamma.jar"]);
    assert_eq!(st2.active_half, vec!["delta.jar"]);
    assert!(mods_dir.join("delta.jar").exists());
    assert!(mods_dir.join("gamma.jar.disabled").exists());

    // Round 2 (delta) WorkedCleanly -> isolates gamma.jar!
    let st3 = record_bisect_result(&inst_dir, BisectOutcome::WorkedCleanly).unwrap();
    assert_eq!(
        st3.phase,
        BisectPhase::Isolated {
            culprit: "gamma.jar".to_string()
        }
    );

    // Second-pass search locks gamma.jar to find a two-mod conflict among [alpha, beta, delta]
    let pass2 = start_second_pass_bisect(&inst_dir).unwrap();
    assert_eq!(pass2.pass, 2);
    assert_eq!(pass2.round, 1);
    assert!(pass2.locked_mods.contains(&"gamma.jar".to_string()));
    assert!(mods_dir.join("gamma.jar").exists());
    assert_eq!(pass2.suspects, vec!["alpha.jar", "beta.jar", "delta.jar"]);

    // BugReproduced on active_half = [alpha.jar] -> isolates alpha.jar as second culprit!
    let pass2_done = record_bisect_result(&inst_dir, BisectOutcome::BugReproduced).unwrap();
    assert_eq!(
        pass2_done.phase,
        BisectPhase::Isolated {
            culprit: "alpha.jar".to_string()
        }
    );

    // Finish keeping culprits disabled -> gamma.jar & alpha.jar disabled, beta/delta/core-api enabled, pre-disabled stays disabled
    let disabled = finish_bisect_keep_culprit_disabled(&inst_dir).unwrap();
    assert!(disabled.contains(&"gamma.jar".to_string()));
    assert!(disabled.contains(&"alpha.jar".to_string()));
    assert!(load_bisect_state(&inst_dir).is_none());
    assert!(mods_dir.join("gamma.jar.disabled").exists());
    assert!(mods_dir.join("alpha.jar.disabled").exists());
    assert!(mods_dir.join("beta.jar").exists());
    assert!(mods_dir.join("delta.jar").exists());
    assert!(mods_dir.join("core-api.jar").exists());
    assert!(mods_dir.join("pre-disabled.jar.disabled").exists());

    let _ = fs::remove_dir_all(&inst_dir);
}

#[test]
fn bisect_preserves_transitive_depends_closure_and_restores_on_cancel() {
    let inst_dir = temp_test_dir("bisect-deps");
    let mods_dir = inst_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    // Alphabetical order: a-app.jar -> depends on z-mid -> depends on z-base
    // Also b-other.jar has no deps.
    write_fabric_mod_jar(
        &mods_dir.join("a-app.jar"),
        r#"{"schemaVersion":1,"id":"a-app","depends":{"z-mid":"*","minecraft":"*"}}"#,
    );
    write_fabric_mod_jar(
        &mods_dir.join("b-other.jar"),
        r#"{"schemaVersion":1,"id":"b-other"}"#,
    );
    write_fabric_mod_jar(
        &mods_dir.join("z-mid.jar"),
        r#"{"schemaVersion":1,"id":"z-mid","depends":{"z-base":"*"}}"#,
    );
    write_fabric_mod_jar(
        &mods_dir.join("z-base.jar"),
        r#"{"schemaVersion":1,"id":"z-base"}"#,
    );

    let st = start_bisect(&inst_dir, "dep-inst", &[], false).unwrap();
    // suspects = [a-app.jar, b-other.jar, z-base.jar, z-mid.jar], active_half = [a-app.jar, b-other.jar]
    assert_eq!(st.active_half, vec!["a-app.jar", "b-other.jar"]);
    // Because a-app depends on z-mid which depends on z-base, transitive closure MUST enable both!
    assert!(st.closure_enabled.contains(&"z-mid.jar".to_string()));
    assert!(st.closure_enabled.contains(&"z-base.jar".to_string()));
    assert!(mods_dir.join("a-app.jar").exists());
    assert!(mods_dir.join("z-mid.jar").exists());
    assert!(mods_dir.join("z-base.jar").exists());

    // Cancel & restore restores everything and removes bisect.json
    cancel_and_restore_bisect(&inst_dir).unwrap();
    assert!(load_bisect_state(&inst_dir).is_none());
    for name in ["a-app.jar", "b-other.jar", "z-mid.jar", "z-base.jar"] {
        assert!(mods_dir.join(name).exists(), "{name} should be restored");
    }

    let _ = fs::remove_dir_all(&inst_dir);
}

#[test]
fn pinned_mods_persisted_in_mods_lock_toml_and_excluded_from_bulk_updates() {
    let inst_dir = temp_test_dir("mods-pin");
    let mods_dir = inst_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    let pinned_mod = InstalledMod {
        path: mods_dir.join("sodium-0.6.jar"),
        filename: "sodium-0.6.jar".to_string(),
        size_bytes: 1024,
        sha1: "aaa111".to_string(),
        enabled: true,
        is_core: false,
        project_id: Some("AANobbMI".to_string()),
        version_id: Some("v1".to_string()),
        version_number: Some("0.6.0".to_string()),
        version_type: Some("release".to_string()),
        sha256: Some("sha256_a".to_string()),
        sha512: Some("sha512_sodium".to_string()),
        origin: deostone_launch::ModOrigin::Personal,
        side: deostone_launch::ModSide::ClientOnly,
    };

    let now_pinned = toggle_mod_pin(&inst_dir, &pinned_mod, Some("sodium")).unwrap();
    assert!(now_pinned);

    // Reload from .deostone/mods_lock.toml and verify all metadata fields round-trip
    let lock = load_mods_lock(&inst_dir);
    assert!(lock.is_pinned("sodium-0.6.jar"));
    let entry = lock.entries.get("sodium-0.6.jar").expect("lock entry");
    assert_eq!(entry.jar_name, "sodium-0.6.jar");
    assert_eq!(entry.mod_id, "sodium");
    assert_eq!(entry.sha512, "sha512_sodium");
    assert_eq!(entry.source_project_id, "AANobbMI");
    assert!(entry.pinned);

    let dummy_update = |fname: &str, sha1: &str| ModUpdateInfo {
        installed_sha1: sha1.to_string(),
        installed_path: mods_dir.join(fname),
        new_version: ModrinthVersion {
            id: "v2".to_string(),
            project_id: "proj".to_string(),
            version_number: "0.7.0".to_string(),
            version_type: "release".to_string(),
            game_versions: vec!["1.21.11".to_string()],
            loaders: vec!["fabric".to_string()],
            files: Vec::new(),
        },
        new_file: ModrinthFile {
            url: "https://example.invalid/mod.jar".to_string(),
            filename: format!("new-{fname}"),
            primary: true,
            hashes: BTreeMap::new(),
        },
        source: "modrinth".to_string(),
        curseforge_mod_id: None,
        curseforge_file: None,
        curseforge_slug: None,
    };

    let updates = vec![
        dummy_update("sodium-0.6.jar", "aaa111"),
        dummy_update("lithium-0.14.jar", "bbb222"),
    ];
    let eligible = filter_unpinned_mod_updates(&updates, Some(&inst_dir), &[]);
    assert_eq!(eligible.len(), 1);
    assert_eq!(
        eligible[0].installed_path.file_name().unwrap().to_str().unwrap(),
        "lithium-0.14.jar"
    );

    // Unpinning makes it eligible again
    let now_pinned2 = toggle_mod_pin(&inst_dir, &pinned_mod, Some("sodium")).unwrap();
    assert!(!now_pinned2);
    let eligible2 = filter_unpinned_mod_updates(&updates, Some(&inst_dir), &[]);
    assert_eq!(eligible2.len(), 2);

    let _ = fs::remove_dir_all(&inst_dir);
}

#[test]
fn library_mod_classification_handles_badges_and_dependency_graph() {
    let inst_dir = temp_test_dir("lib-classify");
    let mods_dir = inst_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    // 1. Explicit ModMenu "library" badge
    write_fabric_mod_jar(
        &mods_dir.join("cloth-config.jar"),
        r#"{"schemaVersion":1,"id":"cloth-config","custom":{"modmenu":{"badges":["library"]}}}"#,
    );
    // 2. Implicit library (only present as dependency of feature-mod)
    write_fabric_mod_jar(
        &mods_dir.join("architectury.jar"),
        r#"{"schemaVersion":1,"id":"architectury"}"#,
    );
    // 3. Regular user mod depending on architectury & sodium
    write_fabric_mod_jar(
        &mods_dir.join("feature-mod.jar"),
        r#"{"schemaVersion":1,"id":"feature-mod","depends":{"architectury":"*","sodium":"*"}}"#,
    );
    // 4. User-facing root mod (sodium) should NOT be hidden as a library even if depended on
    write_fabric_mod_jar(
        &mods_dir.join("sodium.jar"),
        r#"{"schemaVersion":1,"id":"sodium"}"#,
    );

    let graph = FabricModGraph::from_mods_dir(&mods_dir);
    let libs = graph.classify_library_mods();

    assert!(libs.contains("cloth-config.jar"), "library badge must classify as library");
    assert!(libs.contains("architectury.jar"), "dependency-only mod must classify as library");
    assert!(!libs.contains("feature-mod.jar"), "top-level mod must not classify as library");
    assert!(!libs.contains("sodium.jar"), "user-facing root mod sodium must not be hidden");

    let _ = fs::remove_dir_all(&inst_dir);
}

#[test]
fn instance_template_seeds_newly_created_instances() {
    let root = temp_test_dir("inst-template");
    let layout = DataLayout::resolve(Some(root.clone())).expect("resolve layout");
    let tpl_dir = layout.instance_template_dir();
    fs::create_dir_all(tpl_dir.join("config")).unwrap();
    fs::write(tpl_dir.join("options.txt"), "fov:0.5\ngamma:1.0\n").unwrap();
    fs::write(tpl_dir.join("config").join("custom.toml"), "enabled = true\n").unwrap();
    // Should NOT overwrite the newly created instance's instance.json
    fs::write(tpl_dir.join("instance.json"), r#"{"id":"bogus"}"#).unwrap();

    let meta = create_instance(
        &layout,
        "Template Test",
        "1.21.11",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .expect("create_instance");

    let inst_dir = layout.instance_dir(&meta.id);
    assert_eq!(
        fs::read_to_string(inst_dir.join("options.txt")).unwrap(),
        "fov:0.5\ngamma:1.0\n"
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("custom.toml")).unwrap(),
        "enabled = true\n"
    );
    assert_eq!(meta.name, "Template Test");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pre_launch_ram_safety_and_offline_error_detection() {
    let low = check_host_free_ram(4096, 2800);
    assert!(low.is_low_ram);
    assert!(low.safe_clamp_mb <= 2304 && low.safe_clamp_mb >= 1024);
    assert!(low.warning_message.is_some());

    let ok = check_host_free_ram(4096, 8192);
    assert!(!ok.is_low_ram);
    assert_eq!(ok.safe_clamp_mb, 4096);
    assert!(ok.warning_message.is_none());

    let auth_rejected = LaunchError::Other("Microsoft sign-in error (invalid_grant)".to_string());
    assert!(!is_network_offline_error(&auth_rejected));
}
