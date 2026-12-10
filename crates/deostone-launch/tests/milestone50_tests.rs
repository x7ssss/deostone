use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use deostone_launch::{
    ConfigOverwritePolicy, DataLayout, LaunchProfileKind, ModLoader, ModManifest, ModManifestEntry,
    ModOrigin, RemotePackConfig, RemotePackManifest, RemotePackMod, create_instance,
    export_smp_pack_manifest, load_instance, load_mod_manifest, mod_manifest_key,
    parse_remote_pack_manifest, save_mod_manifest, scan_installed_mods,
    set_instance_remote_pack_url_in_layout, sync_remote_pack, sync_remote_pack_with_timeout,
    toggle_mod_origin,
};
use sha2::{Digest, Sha256, Sha512};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

fn temp_test_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deostone-m50-{label}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn hex_sha512(bytes: &[u8]) -> String {
    let mut h = Sha512::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn hex_sha256(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

async fn spawn_static_http_server(
    routes: HashMap<String, Vec<u8>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind tcp");
    let addr = listener.local_addr().expect("local addr");
    let routes = Arc::new(routes);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some(body) = routes.get(path) {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });
    (format!("http://{}", addr), handle)
}

#[test]
fn pack_manifest_parse_and_export_skips_managed_and_excluded() {
    let root = temp_test_dir("export");
    let layout = DataLayout::resolve(Some(root.clone())).expect("resolve layout");
    let inst = create_instance(
        &layout,
        "Friends SMP",
        "26.4",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .expect("create instance");
    let inst_dir = inst.instance_dir(&layout);
    let mods_dir = inst_dir.join("mods");

    // 1. Modrinth mod (included)
    let lithium_bytes = b"fake-lithium-jar-bytes";
    fs::write(mods_dir.join("lithium-0.14.jar"), lithium_bytes).unwrap();
    // 2. CurseForge mod (included)
    let jei_bytes = b"fake-jei-jar-bytes";
    fs::write(mods_dir.join("jei-19.0.jar"), jei_bytes).unwrap();
    // 3. Managed Deostone Client mod (must be skipped)
    let managed_bytes = b"fake-deostone-client-modern";
    fs::write(mods_dir.join("deostone-client-modern-1.0.0.jar"), managed_bytes).unwrap();
    // 4. User-excluded personal mod (must be skipped)
    let hud_bytes = b"fake-personal-hud-jar";
    fs::write(mods_dir.join("my-personal-hud.jar"), hud_bytes).unwrap();
    // 5. Local JAR without URL (must be skipped & reported)
    let local_bytes = b"fake-unhosted-local-jar";
    fs::write(mods_dir.join("custom-local.jar"), local_bytes).unwrap();

    let mut manifest = ModManifest::default();
    manifest.entries.insert(
        mod_manifest_key("lithium-0.14.jar"),
        ModManifestEntry {
            filename: "lithium-0.14.jar".to_string(),
            project_id: "gvQqBUqZ".to_string(),
            slug: Some("lithium".to_string()),
            version_id: "ver123".to_string(),
            version_number: "0.14.0".to_string(),
            version_type: "release".to_string(),
            sha512: Some(hex_sha512(lithium_bytes)),
            sha256: hex_sha256(lithium_bytes),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: Some("https://cdn.modrinth.com/data/gvQqBUqZ/versions/ver123/lithium-0.14.jar".to_string()),
            client_side: None,
            server_side: None,
        },
    );
    manifest.entries.insert(
        mod_manifest_key("jei-19.0.jar"),
        ModManifestEntry {
            filename: "jei-19.0.jar".to_string(),
            project_id: "cf:238222".to_string(),
            slug: Some("jei".to_string()),
            version_id: "5432100".to_string(),
            version_number: "19.0".to_string(),
            version_type: "release".to_string(),
            sha512: Some(hex_sha512(jei_bytes)),
            sha256: hex_sha256(jei_bytes),
            sha1: None,
            source: Some("curseforge".to_string()),
            curseforge_mod_id: Some(238222),
            curseforge_file_id: Some(5432100),
            origin: Some(ModOrigin::Personal),
            download_url: None,
            client_side: None,
            server_side: None,
        },
    );
    manifest.entries.insert(
        mod_manifest_key("deostone-client-modern-1.0.0.jar"),
        ModManifestEntry {
            filename: "deostone-client-modern-1.0.0.jar".to_string(),
            project_id: "deostone-client-modern".to_string(),
            slug: Some("deostone-client-modern".to_string()),
            version_id: "bundled-local".to_string(),
            version_number: "1.0.0".to_string(),
            version_type: "release".to_string(),
            sha512: Some(hex_sha512(managed_bytes)),
            sha256: hex_sha256(managed_bytes),
            sha1: None,
            source: Some("local".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Managed),
            download_url: None,
            client_side: None,
            server_side: None,
        },
    );
    manifest.entries.insert(
        mod_manifest_key("my-personal-hud.jar"),
        ModManifestEntry {
            filename: "my-personal-hud.jar".to_string(),
            project_id: "hudproj".to_string(),
            slug: Some("my-hud".to_string()),
            version_id: "hudver".to_string(),
            version_number: "1.0".to_string(),
            version_type: "release".to_string(),
            sha512: Some(hex_sha512(hud_bytes)),
            sha256: hex_sha256(hud_bytes),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: Some("https://cdn.modrinth.com/data/hudproj/versions/hudver/my-personal-hud.jar".to_string()),
            client_side: None,
            server_side: None,
        },
    );
    save_mod_manifest(&mods_dir, &manifest).unwrap();

    let out_path = root.join("deostone-pack.json");
    let mut excluded = HashSet::new();
    excluded.insert("my-personal-hud.jar".to_string());

    let report = export_smp_pack_manifest(
        &inst_dir,
        &out_path,
        Some("Friends SMP"),
        Some("1.2.0"),
        &excluded,
    )
    .expect("export pack");

    assert_eq!(report.exported_mod_count, 2);
    assert_eq!(report.skipped_managed_mods, vec!["deostone-client-modern-1.0.0.jar"]);
    assert_eq!(report.skipped_excluded_mods, vec!["my-personal-hud.jar"]);
    assert_eq!(report.skipped_local_mods, vec!["custom-local.jar"]);

    let raw_json = fs::read_to_string(&out_path).unwrap();
    assert!(raw_json.contains("\"loader\": \"fabric\""));
    let parsed = parse_remote_pack_manifest(&raw_json).expect("parse exported pack");
    assert_eq!(parsed.name, "Friends SMP");
    assert_eq!(parsed.pack_version, "1.2.0");
    assert_eq!(parsed.mc_version, "26.4");
    assert_eq!(parsed.loader, ModLoader::Fabric);
    assert_eq!(parsed.mods.len(), 2);

    // Toggle ownership test: Personal <-> Pack, Managed stays Managed
    assert_eq!(
        toggle_mod_origin(&mods_dir, "lithium-0.14.jar").unwrap(),
        ModOrigin::Pack
    );
    assert_eq!(
        toggle_mod_origin(&mods_dir, "lithium-0.14.jar").unwrap(),
        ModOrigin::Personal
    );
    assert_eq!(
        toggle_mod_origin(&mods_dir, "deostone-client-modern-1.0.0.jar").unwrap(),
        ModOrigin::Managed
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn delta_sync_adds_removes_pack_mods_and_preserves_personal_and_options() {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async {
    let root = temp_test_dir("delta");
    let layout = DataLayout::resolve(Some(root.clone())).expect("resolve layout");
    let inst = create_instance(
        &layout,
        "SMP Delta",
        "26.4",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .expect("create instance");
    let inst_dir = inst.instance_dir(&layout);
    let mods_dir = inst_dir.join("mods");

    // Pre-existing user options.txt and personal mod
    let options_content = "fov:90.0\nkey_key.attack:key.mouse.left\n";
    fs::write(inst_dir.join("options.txt"), options_content).unwrap();

    let personal_bytes = b"user-personal-qol-mod-bytes";
    fs::write(mods_dir.join("user-qol.jar"), personal_bytes).unwrap();
    let mut initial_manifest = ModManifest::default();
    initial_manifest.entries.insert(
        mod_manifest_key("user-qol.jar"),
        ModManifestEntry {
            filename: "user-qol.jar".to_string(),
            project_id: "qol".to_string(),
            slug: Some("user-qol".to_string()),
            version_id: "1".to_string(),
            version_number: "1.0".to_string(),
            version_type: "release".to_string(),
            sha512: Some(hex_sha512(personal_bytes)),
            sha256: hex_sha256(personal_bytes),
            sha1: None,
            source: Some("modrinth".to_string()),
            curseforge_mod_id: None,
            curseforge_file_id: None,
            origin: Some(ModOrigin::Personal),
            download_url: None,
            client_side: None,
            server_side: None,
        },
    );
    save_mod_manifest(&mods_dir, &initial_manifest).unwrap();

    // Existing user config for if_missing & merge_keys tests
    fs::create_dir_all(inst_dir.join("config")).unwrap();
    fs::write(
        inst_dir.join("config/existing.toml"),
        "user_setting = true\n",
    )
    .unwrap();
    fs::write(
        inst_dir.join("config/mergeable.json"),
        r#"{"user_val": 42}"#,
    )
    .unwrap();

    let mod_a_bytes = b"pack-mod-a-v1-bytes".to_vec();
    let mod_b_bytes = b"pack-mod-b-v1-bytes".to_vec();
    let mod_c_bytes = b"pack-mod-c-v2-bytes".to_vec();
    let cfg_existing_remote = b"user_setting = false\n".to_vec();
    let cfg_new_remote = b"server_motd = \"hello\"\n".to_vec();
    let cfg_merge_remote = br#"{"user_val": 999, "server_default": true}"#.to_vec();

    // Placeholder base URL replaced after server binds
    let mut routes: HashMap<String, Vec<u8>> = HashMap::new();
    routes.insert("/mods/mod-a.jar".to_string(), mod_a_bytes.clone());
    routes.insert("/mods/mod-b.jar".to_string(), mod_b_bytes.clone());
    routes.insert("/mods/mod-c.jar".to_string(), mod_c_bytes.clone());
    routes.insert("/cfg/existing.toml".to_string(), cfg_existing_remote.clone());
    routes.insert("/cfg/new.toml".to_string(), cfg_new_remote.clone());
    routes.insert("/cfg/mergeable.json".to_string(), cfg_merge_remote.clone());

    let (base_url, server_handle) = spawn_static_http_server(routes).await;

    // v1 manifest: mod-a + mod-b + 3 configs + forbidden options.txt attempt
    let manifest_v1 = RemotePackManifest {
        name: "SMP Delta".to_string(),
        pack_version: "1.0.0".to_string(),
        mc_version: "26.4".to_string(),
        loader: ModLoader::Fabric,
        loader_version: "0.16.10".to_string(),
        mods: vec![
            RemotePackMod {
                filename: "mod-a.jar".to_string(),
                url: format!("{base_url}/mods/mod-a.jar"),
                sha512: hex_sha512(&mod_a_bytes),
                required: true,
                mod_id: Some("mod-a".to_string()),
            },
            RemotePackMod {
                filename: "mod-b.jar".to_string(),
                url: format!("{base_url}/mods/mod-b.jar"),
                sha512: hex_sha512(&mod_b_bytes),
                required: true,
                mod_id: Some("mod-b".to_string()),
            },
        ],
        configs: vec![
            RemotePackConfig {
                relative_path: "config/existing.toml".to_string(),
                url: format!("{base_url}/cfg/existing.toml"),
                sha256: hex_sha256(&cfg_existing_remote),
                overwrite_policy: ConfigOverwritePolicy::IfMissing,
            },
            RemotePackConfig {
                relative_path: "config/new.toml".to_string(),
                url: format!("{base_url}/cfg/new.toml"),
                sha256: hex_sha256(&cfg_new_remote),
                overwrite_policy: ConfigOverwritePolicy::IfMissing,
            },
            RemotePackConfig {
                relative_path: "config/mergeable.json".to_string(),
                url: format!("{base_url}/cfg/mergeable.json"),
                sha256: hex_sha256(&cfg_merge_remote),
                overwrite_policy: ConfigOverwritePolicy::MergeKeys,
            },
            RemotePackConfig {
                relative_path: "options.txt".to_string(),
                url: format!("{base_url}/cfg/new.toml"),
                sha256: hex_sha256(&cfg_new_remote),
                overwrite_policy: ConfigOverwritePolicy::MergeKeys,
            },
        ],
    };

    let client = reqwest::Client::new();
    let r1 = deostone_launch::apply_remote_pack_manifest(&client, &inst_dir, &manifest_v1)
        .await
        .expect("apply v1");
    assert_eq!(r1.added_or_updated_mods.len(), 2);
    assert!(r1.removed_mods.is_empty());
    assert_eq!(r1.configs_applied, 2); // new.toml + mergeable.json
    assert_eq!(r1.configs_skipped, 2); // existing.toml (if_missing) + options.txt (protected)
    assert!(mods_dir.join("mod-a.jar").is_file());
    assert!(mods_dir.join("mod-b.jar").is_file());
    assert!(mods_dir.join("user-qol.jar").is_file());

    // Verify configs respected policies
    assert_eq!(
        fs::read_to_string(inst_dir.join("config/existing.toml")).unwrap(),
        "user_setting = true\n"
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("config/new.toml")).unwrap(),
        "server_motd = \"hello\"\n"
    );
    let merged_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(inst_dir.join("config/mergeable.json")).unwrap())
            .unwrap();
    assert_eq!(merged_json["user_val"], 42);
    assert_eq!(merged_json["server_default"], true);
    assert_eq!(
        fs::read_to_string(inst_dir.join("options.txt")).unwrap(),
        options_content
    );

    // v2 manifest: keep mod-a, drop mod-b, add mod-c
    let manifest_v2 = RemotePackManifest {
        name: "SMP Delta".to_string(),
        pack_version: "1.1.0".to_string(),
        mc_version: "26.4".to_string(),
        loader: ModLoader::Fabric,
        loader_version: "0.16.10".to_string(),
        mods: vec![
            RemotePackMod {
                filename: "mod-a.jar".to_string(),
                url: format!("{base_url}/mods/mod-a.jar"),
                sha512: hex_sha512(&mod_a_bytes),
                required: true,
                mod_id: Some("mod-a".to_string()),
            },
            RemotePackMod {
                filename: "mod-c.jar".to_string(),
                url: format!("{base_url}/mods/mod-c.jar"),
                sha512: hex_sha512(&mod_c_bytes),
                required: true,
                mod_id: Some("mod-c".to_string()),
            },
        ],
        configs: vec![],
    };

    let r2 = deostone_launch::apply_remote_pack_manifest(&client, &inst_dir, &manifest_v2)
        .await
        .expect("apply v2");
    assert_eq!(r2.unchanged_mods, vec!["mod-a.jar"]);
    assert_eq!(r2.added_or_updated_mods, vec!["mod-c.jar"]);
    assert_eq!(r2.removed_mods, vec!["mod-b.jar"]);

    // Verify disk state
    assert!(mods_dir.join("mod-a.jar").is_file());
    assert!(!mods_dir.join("mod-b.jar").exists());
    assert!(mods_dir.join("mod-c.jar").is_file());
    // Personal mod and options.txt MUST remain completely untouched!
    assert_eq!(fs::read(mods_dir.join("user-qol.jar")).unwrap(), personal_bytes);
    assert_eq!(
        fs::read_to_string(inst_dir.join("options.txt")).unwrap(),
        options_content
    );

    // Verify ownership tags in manifest and scan_installed_mods
    let final_manifest = load_mod_manifest(&mods_dir);
    assert_eq!(
        final_manifest.entries[&mod_manifest_key("mod-a.jar")].effective_origin(),
        ModOrigin::Pack
    );
    assert_eq!(
        final_manifest.entries[&mod_manifest_key("mod-c.jar")].effective_origin(),
        ModOrigin::Pack
    );
    assert_eq!(
        final_manifest.entries[&mod_manifest_key("user-qol.jar")].effective_origin(),
        ModOrigin::Personal
    );
    let scanned = scan_installed_mods(&mods_dir).unwrap();
    assert_eq!(scanned.len(), 3);

    // Verify instance.json recorded last_synced_pack_version
    let reloaded = load_instance(&layout, &inst.id).unwrap();
    assert_eq!(reloaded.last_synced_pack_version.as_deref(), Some("1.1.0"));

    server_handle.abort();
    let _ = fs::remove_dir_all(&root);
    });
}

#[test]
fn offline_or_unreachable_pack_url_falls_back_gracefully() {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(async {
    let root = temp_test_dir("offline");
    let layout = DataLayout::resolve(Some(root.clone())).expect("resolve layout");
    let inst = create_instance(
        &layout,
        "Offline SMP",
        "26.4",
        ModLoader::Fabric,
        LaunchProfileKind::Performance,
    )
    .expect("create instance");
    let inst_dir = inst.instance_dir(&layout);
    let mods_dir = inst_dir.join("mods");
    fs::write(mods_dir.join("existing-local.jar"), b"keep-me").unwrap();

    // Bind and immediately drop a TCP listener to guarantee a closed local port
    let tmp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = tmp_listener.local_addr().unwrap().port();
    drop(tmp_listener);

    let dead_url = format!("http://127.0.0.1:{dead_port}/deostone-pack.json");
    let updated = set_instance_remote_pack_url_in_layout(&layout, &inst.id, Some(dead_url.clone()))
        .expect("set remote pack url");
    assert_eq!(updated.remote_pack_url.as_deref(), Some(dead_url.as_str()));

    let report = sync_remote_pack_with_timeout(&inst_dir, &dead_url, Duration::from_secs(2))
        .await
        .expect("offline fallback must not fail launch");
    assert!(report.offline_fallback);
    assert!(!report.warnings.is_empty());
    assert!(mods_dir.join("existing-local.jar").is_file());

    // Also verify HTTP 404 returns non-blocking offline_fallback
    let (base_url, handle) = spawn_static_http_server(HashMap::new()).await;
    let missing_url = format!("{base_url}/missing-pack.json");
    let r404 = sync_remote_pack(&inst_dir, &missing_url)
        .await
        .expect("404 must fall back gracefully");
    assert!(r404.offline_fallback);
    assert!(!r404.warnings.is_empty());

    handle.abort();
    let _ = fs::remove_dir_all(&root);
    });
}
