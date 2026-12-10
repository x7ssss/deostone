use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use deostone_launch::{
    ModManifest, ModManifestEntry, ModOrigin, ModSide, NbtValue, backup_single_world,
    classify_fabric_mod_json_environment, classify_mod_jar_side, classify_modrinth_sides,
    encode_nbt_root, export_smp_server, inspect_level_dat, mod_manifest_key, save_mod_manifest,
    scan_installed_mods, scan_instance_worlds, sha256_hex,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use uuid::Uuid;
use zip::write::SimpleFileOptions;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deostone-m51-{prefix}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn write_fabric_jar(path: &Path, fabric_mod_json: Option<&str>) {
    let file = File::create(path).expect("create jar");
    let mut zip = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default();
    if let Some(json) = fabric_mod_json {
        zip.start_file("fabric.mod.json", opts).unwrap();
        zip.write_all(json.as_bytes()).unwrap();
    } else {
        zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
        zip.write_all(b"Manifest-Version: 1.0\r\n").unwrap();
    }
    zip.finish().unwrap();
}

fn write_gzipped_nbt(path: &Path, root: &NbtValue) {
    let nbt_bytes = encode_nbt_root(root).expect("encode nbt root");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&nbt_bytes).unwrap();
    let gz_bytes = encoder.finish().unwrap();
    fs::write(path, gz_bytes).unwrap();
}

#[test]
fn fabric_mod_json_environment_and_modrinth_side_classification() {
    // Direct fabric.mod.json environment parsing
    assert_eq!(
        classify_fabric_mod_json_environment(r#"{"id":"sodium","environment":"client"}"#),
        Some(ModSide::ClientOnly)
    );
    assert_eq!(
        classify_fabric_mod_json_environment(r#"{"id":"spark-srv","environment":"server"}"#),
        Some(ModSide::ServerOnly)
    );
    assert_eq!(
        classify_fabric_mod_json_environment(r#"{"id":"lithium","environment":"*"}"#),
        Some(ModSide::Both)
    );
    assert_eq!(
        classify_fabric_mod_json_environment(r#"{"id":"ferritecore"}"#),
        Some(ModSide::Both)
    );

    // Modrinth metadata fallback parsing
    assert_eq!(
        classify_modrinth_sides(Some("required"), Some("unsupported")),
        Some(ModSide::ClientOnly)
    );
    assert_eq!(
        classify_modrinth_sides(Some("unsupported"), Some("required")),
        Some(ModSide::ServerOnly)
    );
    assert_eq!(
        classify_modrinth_sides(Some("required"), Some("optional")),
        Some(ModSide::Both)
    );
    assert_eq!(classify_modrinth_sides(None, None), None);

    // End-to-end JAR + manifest scan
    let root = temp_test_dir("classifier");
    let mods_dir = root.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    write_fabric_jar(
        &mods_dir.join("sodium-0.6.jar"),
        Some(r#"{"id":"sodium","environment":"client"}"#),
    );
    write_fabric_jar(
        &mods_dir.join("server-backports-1.0.jar"),
        Some(r#"{"id":"server-backports","environment":"server"}"#),
    );
    write_fabric_jar(
        &mods_dir.join("lithium-0.14.jar"),
        Some(r#"{"id":"lithium","environment":"*"}"#),
    );
    write_fabric_jar(
        &mods_dir.join("deostone-client-modern-1.0.0.jar"),
        None, // Managed client mod must always classify as ClientOnly even without fabric.mod.json
    );
    write_fabric_jar(&mods_dir.join("modrinth-fallback-client.jar"), None);
    write_fabric_jar(&mods_dir.join("mystery-unclassified.jar"), None);

    let fallback_bytes = fs::read(mods_dir.join("modrinth-fallback-client.jar")).unwrap();
    let mut manifest = ModManifest::default();
    manifest.entries.insert(
        mod_manifest_key("modrinth-fallback-client.jar"),
        ModManifestEntry {
            filename: "modrinth-fallback-client.jar".to_string(),
            project_id: "proj123".to_string(),
            slug: Some("fallback-client".to_string()),
            version_id: "v1".to_string(),
            version_number: "1.0.0".to_string(),
            version_type: "release".to_string(),
            sha512: None,
            sha256: sha256_hex(&fallback_bytes),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: None,
            client_side: Some("required".to_string()),
            server_side: Some("unsupported".to_string()),
        },
    );
    save_mod_manifest(&mods_dir, &manifest).unwrap();

    let scanned = scan_installed_mods(&mods_dir).unwrap();
    let side_of = |name: &str| {
        scanned
            .iter()
            .find(|m| m.filename == name)
            .expect(name)
            .side
    };

    assert_eq!(side_of("sodium-0.6.jar"), ModSide::ClientOnly);
    assert_eq!(side_of("server-backports-1.0.jar"), ModSide::ServerOnly);
    assert_eq!(side_of("lithium-0.14.jar"), ModSide::Both);
    assert_eq!(
        side_of("deostone-client-modern-1.0.0.jar"),
        ModSide::ClientOnly
    );
    assert_eq!(side_of("modrinth-fallback-client.jar"), ModSide::ClientOnly);
    assert_eq!(side_of("mystery-unclassified.jar"), ModSide::Unknown);

    // Direct single-jar check
    assert_eq!(
        classify_mod_jar_side(
            &mods_dir.join("deostone-client-modern-1.0.0.jar"),
            "deostone-client-modern-1.0.0.jar",
            None
        ),
        ModSide::ClientOnly
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn smp_server_export_strips_client_mods_and_generates_tuned_scripts() {
    // Case 1: MC 26.4 Fabric -> Java 25 + Generational ZGC
    let root = temp_test_dir("smp-export-26");
    let inst_dir = root.join("instance");
    let mods_dir = inst_dir.join("mods");
    let config_dir = inst_dir.join("config");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();

    let meta_json = serde_json::json!({
        "id": "smp-26-4",
        "name": "SMP 26.4",
        "mc_version": "26.4",
        "loader": "Fabric",
        "profile_preset": "Performance"
    });
    fs::write(
        inst_dir.join("instance.json"),
        serde_json::to_vec_pretty(&meta_json).unwrap(),
    )
    .unwrap();
    fs::write(config_dir.join("lithium.properties"), b"mixin.world=true\n").unwrap();

    write_fabric_jar(
        &mods_dir.join("sodium-0.9.jar"),
        Some(r#"{"id":"sodium","environment":"client"}"#),
    );
    write_fabric_jar(&mods_dir.join("deostone-client-modern-1.0.0.jar"), None);
    write_fabric_jar(
        &mods_dir.join("lithium-0.15.jar"),
        Some(r#"{"id":"lithium","environment":"*"}"#),
    );
    write_fabric_jar(
        &mods_dir.join("chunky-server-1.4.jar"),
        Some(r#"{"id":"chunky","environment":"server"}"#),
    );
    write_fabric_jar(&mods_dir.join("mystery-addon-1.0.jar"), None);
    write_fabric_jar(
        &mods_dir.join("disabled-mod.jar.disabled"),
        Some(r#"{"id":"disabled","environment":"*"}"#),
    );

    let out_dir = root.join("exported-server");
    let summary = export_smp_server(&inst_dir, &out_dir).expect("export_smp_server");

    assert_eq!(summary.java_major, 25);
    assert!(summary.uses_gen_zgc);
    assert!(summary.config_copied);
    assert!(out_dir.join("config/lithium.properties").is_file());

    // Stripped client-only mods
    assert!(
        summary
            .stripped_client_mods
            .contains(&"sodium-0.9.jar".to_string())
    );
    assert!(
        summary
            .stripped_client_mods
            .contains(&"deostone-client-modern-1.0.0.jar".to_string())
    );
    assert!(!out_dir.join("mods/sodium-0.9.jar").exists());
    assert!(!out_dir.join("mods/deostone-client-modern-1.0.0.jar").exists());
    assert!(!out_dir.join("mods/disabled-mod.jar.disabled").exists());

    // Exported Both + ServerOnly + Unknown mods
    assert!(out_dir.join("mods/lithium-0.15.jar").is_file());
    assert!(out_dir.join("mods/chunky-server-1.4.jar").is_file());
    assert!(out_dir.join("mods/mystery-addon-1.0.jar").is_file());
    assert_eq!(summary.exported_mods.len(), 3);
    assert_eq!(summary.unknown_mods, vec!["mystery-addon-1.0.jar".to_string()]);

    // Tuned launch scripts & README-SERVER.txt
    let start_bat = fs::read_to_string(out_dir.join("start.bat")).unwrap();
    let start_sh = fs::read_to_string(out_dir.join("start.sh")).unwrap();
    let readme = fs::read_to_string(out_dir.join("README-SERVER.txt")).unwrap();

    assert!(start_bat.contains("-XX:+UseZGC"));
    assert!(start_bat.contains("-XX:+UseCompactObjectHeaders"));
    assert!(!start_bat.contains("-XX:+ZGenerational"));
    assert!(start_bat.contains("-jar server.jar nogui"));

    assert!(start_sh.starts_with("#!/usr/bin/env sh\n"));
    assert!(start_sh.contains("-XX:+UseZGC"));
    assert!(start_sh.contains("-jar server.jar nogui"));

    assert!(readme.contains("sodium-0.9.jar"));
    assert!(readme.contains("mystery-addon-1.0.jar"));

    // Case 2: MC 1.21.11 Fabric -> Java 21 + G1GC
    let inst_21 = root.join("instance-21");
    fs::create_dir_all(inst_21.join("mods")).unwrap();
    let meta_21_json = serde_json::json!({
        "id": "smp-1-21",
        "name": "SMP 1.21.11",
        "mc_version": "1.21.11",
        "loader": "Fabric",
        "profile_preset": "Performance"
    });
    fs::write(
        inst_21.join("instance.json"),
        serde_json::to_vec_pretty(&meta_21_json).unwrap(),
    )
    .unwrap();
    let out_21 = root.join("exported-server-21");
    let summary_21 = export_smp_server(&inst_21, &out_21).expect("export_smp_server 1.21");
    assert_eq!(summary_21.java_major, 21);
    assert!(!summary_21.uses_gen_zgc);
    let start_sh_21 = fs::read_to_string(out_21.join("start.sh")).unwrap();
    assert!(start_sh_21.contains("-XX:+UseG1GC"));
    assert!(!start_sh_21.contains("-XX:+UseZGC"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn level_dat_world_inspector_modern_and_legacy_seeds_and_disk_size() {
    let root = temp_test_dir("world-inspector");
    let saves_dir = root.join("saves");

    // Modern 26.4 world with Data.WorldGenSettings.seed
    let modern_dir = saves_dir.join("ModernWorld");
    fs::create_dir_all(modern_dir.join("region")).unwrap();
    let modern_nbt = NbtValue::Compound(vec![(
        "Data".to_string(),
        NbtValue::Compound(vec![
            ("LevelName".to_string(), NbtValue::String("Modern SMP".to_string())),
            ("DataVersion".to_string(), NbtValue::Int(4800)),
            ("GameType".to_string(), NbtValue::Int(0)),
            ("LastPlayed".to_string(), NbtValue::Long(1_750_000_000_000)),
            (
                "Version".to_string(),
                NbtValue::Compound(vec![(
                    "Name".to_string(),
                    NbtValue::String("26.4".to_string()),
                )]),
            ),
            (
                "WorldGenSettings".to_string(),
                NbtValue::Compound(vec![(
                    "seed".to_string(),
                    NbtValue::Long(-424_242_424_242),
                )]),
            ),
        ]),
    )]);
    write_gzipped_nbt(&modern_dir.join("level.dat"), &modern_nbt);
    fs::write(modern_dir.join("region/r.0.0.mca"), vec![0xABu8; 4096]).unwrap();

    // Legacy 1.8.9 world with Data.RandomSeed (no WorldGenSettings)
    let legacy_dir = saves_dir.join("LegacyWorld");
    fs::create_dir_all(legacy_dir.join("region")).unwrap();
    let legacy_nbt = NbtValue::Compound(vec![(
        "Data".to_string(),
        NbtValue::Compound(vec![
            (
                "LevelName".to_string(),
                NbtValue::String("Classic 1.8.9".to_string()),
            ),
            ("GameType".to_string(), NbtValue::Int(1)),
            ("LastPlayed".to_string(), NbtValue::Long(1_500_000_000_000)),
            ("RandomSeed".to_string(), NbtValue::Long(8_675_309)),
        ]),
    )]);
    write_gzipped_nbt(&legacy_dir.join("level.dat"), &legacy_nbt);
    fs::write(legacy_dir.join("region/r.0.0.mca"), vec![0xCDu8; 2048]).unwrap();

    // Direct inspect_level_dat assertions
    let modern_meta = inspect_level_dat(&modern_dir.join("level.dat")).unwrap();
    assert_eq!(modern_meta.level_name.as_deref(), Some("Modern SMP"));
    assert_eq!(modern_meta.version_name.as_deref(), Some("26.4"));
    assert_eq!(modern_meta.data_version, Some(4800));
    assert_eq!(modern_meta.game_type, Some(0));
    assert_eq!(modern_meta.seed, Some(-424_242_424_242));

    let legacy_meta = inspect_level_dat(&legacy_dir.join("level.dat")).unwrap();
    assert_eq!(legacy_meta.level_name.as_deref(), Some("Classic 1.8.9"));
    assert_eq!(legacy_meta.version_name, None);
    assert_eq!(legacy_meta.game_type, Some(1));
    assert_eq!(legacy_meta.seed, Some(8_675_309));

    // Full scan_instance_worlds assertions (newest LastPlayed first + disk size)
    let worlds = scan_instance_worlds(&root);
    assert_eq!(worlds.len(), 2);
    assert_eq!(worlds[0].folder_name, "ModernWorld");
    assert_eq!(worlds[0].level_name, "Modern SMP");
    assert_eq!(worlds[0].version_name.as_deref(), Some("26.4"));
    assert_eq!(worlds[0].game_mode, "Survival");
    assert_eq!(worlds[0].seed, Some(-424_242_424_242));
    assert!(worlds[0].size_bytes >= 4096);

    assert_eq!(worlds[1].folder_name, "LegacyWorld");
    assert_eq!(worlds[1].level_name, "Classic 1.8.9");
    assert_eq!(worlds[1].version_name, None);
    assert_eq!(worlds[1].game_mode, "Creative");
    assert_eq!(worlds[1].seed, Some(8_675_309));
    assert!(worlds[1].size_bytes >= 2048);

    // One-click single-world zstd backup
    let archive_path = backup_single_world(&root, "ModernWorld", 5, 100 * 1024 * 1024).unwrap();
    assert!(archive_path.is_file());
    assert!(fs::metadata(&archive_path).unwrap().len() > 0);

    let _ = fs::remove_dir_all(&root);
}
