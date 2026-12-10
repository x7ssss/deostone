use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use sha1::{Digest, Sha1};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::error::{LaunchError, Result};
use crate::manifest::{
    AssetIndexJson, DownloadArtifact, FALLBACK_QUICK_PICK_VERSIONS, Library, LibraryDownloads,
    MOJANG_MANIFEST_URL, ModernArguments, VersionJson, VersionManifestV2,
    build_quick_pick_versions, current_mojang_arch, current_mojang_arch_bits, current_mojang_os,
    evaluate_modern_arguments, maven_coord_to_path, resolve_native_classifier, rules_allow,
};
use crate::natives::NativeJarSpec;
use crate::ornithe::ORNITHE_1_8_9_LIBS;
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

pub const MAX_CONCURRENT_DOWNLOADS: usize = 24;
pub const PORTABLE_MARKER_FILE: &str = "deostone.portable";
pub const PORTABLE_DATA_DIR: &str = "deostone-data";
const RESOURCES_BASE_URL: &str = "https://resources.download.minecraft.net";

/// Resolves the base data directory given an optional explicit override and the
/// current executable path. If `override_dir` is `None` and a `deostone.portable`
/// file exists next to the executable, returns `<exe_dir>/deostone-data`.
pub fn resolve_data_root_with_exe(
    override_dir: Option<PathBuf>,
    exe_path: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(dir) = override_dir {
        return Ok(dir);
    }
    if let Some(exe_dir) = exe_path.and_then(|p| p.parent()) {
        if exe_dir.join(PORTABLE_MARKER_FILE).exists() {
            return Ok(exe_dir.join(PORTABLE_DATA_DIR));
        }
    }
    Ok(dirs::data_local_dir()
        .ok_or(LaunchError::NoDataDir)?
        .join("deostone"))
}

/// Shared cache and per-instance paths under the OS local data directory (or
/// `./deostone-data/` beside the binary when `deostone.portable` is present).
#[derive(Debug, Clone)]
pub struct DataLayout {
    pub root: PathBuf,
}

impl DataLayout {
    /// Resolves `data_dir` override, portable `./deostone-data/`, or `dirs::data_local_dir()/deostone`.
    pub fn resolve(override_dir: Option<PathBuf>) -> Result<Self> {
        let exe_path = std::env::current_exe().ok();
        let root = resolve_data_root_with_exe(override_dir, exe_path.as_deref())?;
        Ok(Self { root })
    }

    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    pub fn version_manifest_cache_path(&self) -> PathBuf {
        self.versions_dir().join("version_manifest_v2.json")
    }

    pub fn libraries_dir(&self) -> PathBuf {
        canonicalize_clean_path(&self.root.join("libraries"))
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.root.join("assets")
    }

    pub fn runtimes_dir(&self) -> PathBuf {
        self.root.join("runtimes")
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }

    pub fn instance_dir(&self, name: &str) -> PathBuf {
        self.instances_dir().join(name)
    }

    /// Global template directory (`<data_dir>/instance-template/`) whose files seed
    /// newly created instances automatically before Settings Sync runs.
    pub fn instance_template_dir(&self) -> PathBuf {
        self.root.join("instance-template")
    }

    pub fn version_json_path(&self, version: &str) -> PathBuf {
        self.versions_dir().join(version).join(format!("{version}.json"))
    }

    pub fn version_jar_path(&self, version: &str) -> PathBuf {
        self.versions_dir().join(version).join(format!("{version}.jar"))
    }

    pub fn asset_index_path(&self, id: &str) -> PathBuf {
        self.assets_dir().join("indexes").join(format!("{id}.json"))
    }

    pub fn asset_object_path(&self, hash: &str) -> PathBuf {
        let prefix = &hash[..2.min(hash.len())];
        self.assets_dir().join("objects").join(prefix).join(hash)
    }
}

/// Prepared game files ready for launching.
#[derive(Debug, Clone)]
pub struct PreparedVersion {
    pub version_json: VersionJson,
    pub modern_jvm_args: Vec<String>,
    pub extra_jvm_args: Vec<String>,
    pub extra_game_args: Vec<String>,
    pub client_jar: PathBuf,
    pub classpath_jars: Vec<PathBuf>,
    pub native_jars: Vec<NativeJarSpec>,
    pub downloaded_count: usize,
    pub verified_cached_count: usize,
    pub manifest_ms: u64,
    pub libraries_ms: u64,
    pub assets_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct DownloadTask {
    pub urls: Vec<String>,
    pub dest: PathBuf,
    pub expected_sha1: Option<String>,
}

/// Optional loader overlay merged on top of a vanilla [`VersionJson`].
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderOverlay {
    pub id: String,
    pub main_class: String,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    pub arguments: Option<ModernArguments>,
    pub libraries: Vec<OverlayLibrary>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OverlayLibrary {
    pub name: String,
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: Option<u64>,
}

/// Resolves and caches the vanilla Mojang [`VersionJson`] for `version`
/// so callers can inspect fields such as `javaVersion.majorVersion` before runtime selection.
pub async fn resolve_vanilla_version_json(
    layout: &DataLayout,
    version: &str,
) -> Result<VersionJson> {
    let client = build_http_client()?;
    fetch_or_load_version_json(&client, layout, version).await
}

/// Downloads and verifies vanilla (and optional loader overlay) version JSON,
/// asset index, client JAR, OS-matching libraries, native JARs, and asset objects.
pub async fn prepare_version(
    layout: &DataLayout,
    version: &str,
    overlay: Option<&LoaderOverlay>,
    progress: Option<&ProgressCallback>,
) -> Result<PreparedVersion> {
    let client = build_http_client()?;

    let manifest_start = std::time::Instant::now();
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("vanilla-{version}"),
        },
    );
    let vanilla_json = fetch_or_load_version_json(&client, layout, version).await?;
    let asset_index = fetch_or_load_asset_index(&client, layout, &vanilla_json).await?;
    let manifest_ms = manifest_start.elapsed().as_millis() as u64;

    let (merged_json, extra_jvm_args, extra_game_args, overlay_urls) = match overlay {
        Some(ov) => merge_overlay_into_version(vanilla_json, ov),
        None => (vanilla_json, Vec::new(), Vec::new(), HashMap::new()),
    };

    let mut lib_tasks: BTreeMap<PathBuf, DownloadTask> = BTreeMap::new();
    let client_jar = layout.version_jar_path(&merged_json.id);
    lib_tasks.insert(
        client_jar.clone(),
        DownloadTask {
            urls: vec![merged_json.downloads.client.url.clone()],
            dest: client_jar.clone(),
            expected_sha1: Some(merged_json.downloads.client.sha1.clone()),
        },
    );

    let os_name = current_mojang_os();
    let arch_name = current_mojang_arch();
    let arch_bits = current_mojang_arch_bits();

    let mut classpath_jars = Vec::new();
    let mut native_jars = Vec::new();

    for lib in &merged_json.libraries {
        if !rules_allow(lib.rules.as_deref(), os_name, arch_name) {
            continue;
        }

        if let Some(downloads) = &lib.downloads {
            let has_natives = lib.natives.as_ref().is_some_and(|n| !n.is_empty());
            if !has_natives {
                if let Some(artifact) = &downloads.artifact {
                    let rel_path = artifact
                        .path
                        .clone()
                        .or_else(|| maven_coord_to_path(&lib.name, None))
                        .ok_or_else(|| {
                            LaunchError::MissingField(format!("library path for {}", lib.name))
                        })?;
                    let dest = layout.libraries_dir().join(&rel_path);
                    let urls = overlay_urls
                        .get(&lib.name)
                        .cloned()
                        .unwrap_or_else(|| vec![artifact.url.clone()]);
                    lib_tasks.insert(
                        dest.clone(),
                        DownloadTask {
                            urls,
                            dest: dest.clone(),
                            expected_sha1: (!artifact.sha1.is_empty()).then(|| artifact.sha1.clone()),
                        },
                    );
                    classpath_jars.push(dest);
                }
            }

            if let Some(cls_key) = resolve_native_classifier(lib, os_name, arch_bits) {
                if let Some(native_art) = downloads.classifiers.get(&cls_key) {
                    let rel_path = native_art
                        .path
                        .clone()
                        .or_else(|| maven_coord_to_path(&lib.name, Some(&cls_key)))
                        .ok_or_else(|| {
                            LaunchError::MissingField(format!(
                                "native library path for {} ({cls_key})",
                                lib.name
                            ))
                        })?;
                    let dest = layout.libraries_dir().join(rel_path);
                    lib_tasks.insert(
                        dest.clone(),
                        DownloadTask {
                            urls: vec![native_art.url.clone()],
                            dest: dest.clone(),
                            expected_sha1: (!native_art.sha1.is_empty())
                                .then(|| native_art.sha1.clone()),
                        },
                    );
                    let exclude_prefixes = lib
                        .extract
                        .as_ref()
                        .map(|e| e.exclude.clone())
                        .unwrap_or_default();
                    native_jars.push(NativeJarSpec {
                        path: dest,
                        exclude_prefixes,
                    });
                }
            }
        } else if let Some(rel_path) = maven_coord_to_path(&lib.name, None) {
            let dest = layout.libraries_dir().join(&rel_path);
            let urls = overlay_urls
                .get(&lib.name)
                .cloned()
                .unwrap_or_else(|| build_maven_candidate_urls(lib.url.as_deref(), &rel_path));
            lib_tasks.insert(
                dest.clone(),
                DownloadTask {
                    urls,
                    dest: dest.clone(),
                    expected_sha1: None,
                },
            );
            classpath_jars.push(dest);
        }
    }

    classpath_jars.push(client_jar.clone());

    let mut asset_tasks: BTreeMap<PathBuf, DownloadTask> = BTreeMap::new();
    for obj in asset_index.objects.values() {
        if obj.hash.len() < 2 {
            continue;
        }
        let prefix = &obj.hash[..2];
        let dest = layout.asset_object_path(&obj.hash);
        let url = format!("{RESOURCES_BASE_URL}/{prefix}/{}", obj.hash);
        asset_tasks.insert(
            dest.clone(),
            DownloadTask {
                urls: vec![url],
                dest,
                expected_sha1: Some(obj.hash.clone()),
            },
        );
    }

    let lib_start = std::time::Instant::now();
    let (lib_dl, lib_cached) =
        download_all_concurrent(&client, lib_tasks.into_values().collect(), "libraries", progress)
            .await?;
    let libraries_ms = lib_start.elapsed().as_millis() as u64;

    let asset_start = std::time::Instant::now();
    let (asset_dl, asset_cached) =
        download_all_concurrent(&client, asset_tasks.into_values().collect(), "assets", progress)
            .await?;
    let assets_ms = asset_start.elapsed().as_millis() as u64;

    let modern_jvm_args = merged_json
        .arguments
        .as_ref()
        .map(|args| evaluate_modern_arguments(&args.jvm, os_name, arch_name))
        .unwrap_or_default();

    Ok(PreparedVersion {
        version_json: merged_json,
        modern_jvm_args,
        extra_jvm_args,
        extra_game_args,
        client_jar,
        classpath_jars,
        native_jars,
        downloaded_count: lib_dl + asset_dl,
        verified_cached_count: lib_cached + asset_cached,
        manifest_ms,
        libraries_ms,
        assets_ms,
    })
}

/// Merges a [`LoaderOverlay`] (e.g. Ornithe) on top of a vanilla [`VersionJson`],
/// overriding `main_class`, upgrading/injecting Ornithe's modern 1.8.9 runtime libraries
/// (`fastutil`, `slf4j-api`, `log4j 2.22.1`, `gson 2.10`, `jopt-simple 5.0.4`,
/// `log4j-patch`, `brigadier`), deduplicating overlapping Maven coordinates, and
/// collecting extra loader JVM/game args and Maven fallback URLs.
pub fn merge_overlay_into_version(
    mut vanilla: VersionJson,
    overlay: &LoaderOverlay,
) -> (
    VersionJson,
    Vec<String>,
    Vec<String>,
    HashMap<String, Vec<String>>,
) {
    vanilla.main_class = overlay.main_class.clone();
    if let Some(mc_args) = &overlay.minecraft_arguments {
        vanilla.minecraft_arguments = Some(mc_args.clone());
    }

    let os_name = current_mojang_os();
    let arch_name = current_mojang_arch();
    let mut extra_jvm_args = Vec::new();
    let mut extra_game_args = Vec::new();
    if let Some(args) = &overlay.arguments {
        extra_jvm_args = evaluate_modern_arguments(&args.jvm, os_name, arch_name);
        extra_game_args = evaluate_modern_arguments(&args.game, os_name, arch_name);
    }

    let mut effective_overlay_libs = overlay.libraries.clone();
    if overlay.id.contains("ornithe")
        || (vanilla.id == "1.8.9" && overlay.id.contains("fabric-loader"))
    {
        for &(coord, repo_url, sha1) in ORNITHE_1_8_9_LIBS {
            let target_id = maven_coord_identity(coord);
            let already_in_overlay = effective_overlay_libs
                .iter()
                .any(|l| maven_coord_identity(&l.name) == target_id);
            if !already_in_overlay {
                effective_overlay_libs.push(OverlayLibrary {
                    name: coord.to_string(),
                    url: Some(repo_url.to_string()),
                    sha1: Some(sha1.to_string()),
                    sha512: None,
                    size: None,
                });
            }
        }
    }

    let mut overlay_urls: HashMap<String, Vec<String>> = HashMap::new();
    let mut overlay_libs: Vec<Library> = Vec::with_capacity(effective_overlay_libs.len());
    let mut overlay_keys: Vec<String> = Vec::with_capacity(effective_overlay_libs.len());

    for ov_lib in &effective_overlay_libs {
        let rel_path = maven_coord_to_path(&ov_lib.name, None).unwrap_or_default();
        let urls = build_maven_candidate_urls(ov_lib.url.as_deref(), &rel_path);
        let primary_url = urls.first().cloned().unwrap_or_default();
        overlay_urls.insert(ov_lib.name.clone(), urls);

        overlay_keys.push(maven_coord_identity(&ov_lib.name));
        overlay_libs.push(Library {
            name: ov_lib.name.clone(),
            downloads: Some(LibraryDownloads {
                artifact: Some(DownloadArtifact {
                    path: Some(rel_path),
                    sha1: ov_lib.sha1.clone().unwrap_or_default(),
                    size: ov_lib.size,
                    url: primary_url,
                }),
                classifiers: BTreeMap::new(),
            }),
            url: ov_lib.url.clone(),
            rules: None,
            natives: None,
            extract: None,
        });
    }

    // Remove vanilla libraries whose (group, artifact, classifier) is overridden by the overlay,
    // and deduplicate any identical coordinates within vanilla/overlay.
    let mut seen_keys = std::collections::HashSet::new();
    for key in &overlay_keys {
        seen_keys.insert(key.clone());
    }

    let mut merged_libs = Vec::with_capacity(overlay_libs.len() + vanilla.libraries.len());
    let mut added_overlay = std::collections::HashSet::new();
    for lib in overlay_libs {
        let key = maven_coord_identity(&lib.name);
        if added_overlay.insert(key) {
            merged_libs.push(lib);
        }
    }

    for lib in vanilla.libraries {
        let key = maven_coord_identity(&lib.name);
        // Preserve vanilla libraries that have native classifiers even if artifact overlaps,
        // otherwise skip overridden coordinates.
        let has_natives = lib.natives.as_ref().is_some_and(|n| !n.is_empty());
        if !seen_keys.contains(&key) {
            seen_keys.insert(key);
            merged_libs.push(lib);
        } else if has_natives {
            let mut natives_only = lib;
            if let Some(dl) = natives_only.downloads.as_mut() {
                dl.artifact = None;
            }
            merged_libs.push(natives_only);
        }
    }

    vanilla.libraries = merged_libs;
    (vanilla, extra_jvm_args, extra_game_args, overlay_urls)
}

/// Normalizes a Maven coordinate (`group:artifact:version[:classifier]`) to `group:artifact[:classifier]`
/// so different versions of the same artifact are deduplicated.
pub fn maven_coord_identity(coord: &str) -> String {
    let parts: Vec<&str> = coord.split(':').collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        2 => format!("{}:{}", parts[0], parts[1]),
        3 => format!("{}:{}", parts[0], parts[1]),
        _ => format!("{}:{}:{}", parts[0], parts[1], parts[3]),
    }
}

/// Builds candidate Maven URLs for an overlay library with Ornithe/Fabric/Central fallbacks.
pub fn build_maven_candidate_urls(base_url: Option<&str>, rel_path: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut push_base = |base: &str| {
        let trimmed = base.trim_end_matches('/');
        let full = format!("{trimmed}/{rel_path}");
        if !urls.contains(&full) {
            urls.push(full);
        }
    };

    if let Some(base) = base_url {
        if !base.trim().is_empty() {
            push_base(base);
        }
    }
    push_base("https://maven.ornithemc.net/releases");
    push_base("https://maven.fabricmc.net");
    push_base("https://repo1.maven.org/maven2");
    push_base("https://libraries.minecraft.net");
    urls
}

pub(crate) fn build_http_client() -> Result<Client> {
    Client::builder()
        .user_agent(concat!("deostone/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| LaunchError::http("failed to build HTTP client", e))
}

async fn fetch_or_load_version_json(
    client: &Client,
    layout: &DataLayout,
    version: &str,
) -> Result<VersionJson> {
    let local_path = layout.version_json_path(version);
    if local_path.exists() {
        if let Ok(parsed) = load_json_file::<VersionJson>(&local_path).await {
            if let Ok(manifest) = fetch_json::<VersionManifestV2>(client, MOJANG_MANIFEST_URL).await
            {
                if let Some(entry) = manifest.versions.iter().find(|v| v.id == version) {
                    if let Some(expected_sha1) = &entry.sha1 {
                        if verify_file_sha1(&local_path, expected_sha1).await.unwrap_or(false) {
                            return Ok(parsed);
                        }
                        return download_and_parse_json(
                            client,
                            &entry.url,
                            &local_path,
                            Some(expected_sha1.as_str()),
                        )
                        .await;
                    }
                }
            }
            return Ok(parsed);
        }
    }

    let manifest: VersionManifestV2 = fetch_json(client, MOJANG_MANIFEST_URL).await?;
    let entry = manifest
        .versions
        .into_iter()
        .find(|v| v.id == version)
        .ok_or_else(|| LaunchError::VersionNotFound(version.to_string()))?;

    download_and_parse_json(client, &entry.url, &local_path, entry.sha1.as_deref()).await
}

/// Synchronously loads cached Mojang `version_manifest_v2.json` quick-pick versions from disk,
/// falling back to [`FALLBACK_QUICK_PICK_VERSIONS`] when absent or unreadable.
pub fn load_cached_quick_pick_versions(layout: &DataLayout) -> Vec<String> {
    let cache_path = layout.version_manifest_cache_path();
    if let Ok(bytes) = std::fs::read(&cache_path) {
        if let Ok(manifest) = serde_json::from_slice::<VersionManifestV2>(&bytes) {
            return build_quick_pick_versions(&manifest);
        }
    }
    FALLBACK_QUICK_PICK_VERSIONS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Fetches Mojang's `version_manifest_v2.json` asynchronously with a short timeout, updates the
/// local cache on success, and returns the 4 smart quick-pick versions. Falls back to the cached
/// manifest (or built-in defaults) when offline.
pub async fn fetch_quick_pick_versions(layout: &DataLayout) -> Vec<String> {
    let client = match Client::builder()
        .user_agent("deostone/0.1")
        .connect_timeout(std::time::Duration::from_secs(4))
        .timeout(std::time::Duration::from_secs(6))
        .build()
    {
        Ok(c) => c,
        Err(_) => return load_cached_quick_pick_versions(layout),
    };

    if let Ok(resp) = client.get(MOJANG_MANIFEST_URL).send().await {
        if let Ok(resp) = resp.error_for_status() {
            if let Ok(bytes) = resp.bytes().await {
                if let Ok(manifest) = serde_json::from_slice::<VersionManifestV2>(&bytes) {
                    let cache_path = layout.version_manifest_cache_path();
                    if let Some(parent) = cache_path.parent() {
                        let _ = tokio::fs::create_dir_all(parent).await;
                    }
                    let tmp_path = cache_path.with_extension("json.tmp");
                    if tokio::fs::write(&tmp_path, &bytes).await.is_ok() {
                        let _ = tokio::fs::rename(&tmp_path, &cache_path).await;
                    }
                    return build_quick_pick_versions(&manifest);
                }
            }
        }
    }

    load_cached_quick_pick_versions(layout)
}

async fn fetch_or_load_asset_index(
    client: &Client,
    layout: &DataLayout,
    version_json: &VersionJson,
) -> Result<AssetIndexJson> {
    let path = layout.asset_index_path(&version_json.asset_index.id);
    if verify_file_sha1(&path, &version_json.asset_index.sha1)
        .await
        .unwrap_or(false)
    {
        if let Ok(parsed) = load_json_file::<AssetIndexJson>(&path).await {
            return Ok(parsed);
        }
    }

    download_and_parse_json(
        client,
        &version_json.asset_index.url,
        &path,
        Some(version_json.asset_index.sha1.as_str()),
    )
    .await
}

pub(crate) async fn fetch_json<T: DeserializeOwned>(client: &Client, url: &str) -> Result<T> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {url}"), e))?;
    resp.json::<T>()
        .await
        .map_err(|e| LaunchError::http(format!("failed to decode JSON from {url}"), e))
}

pub(crate) async fn load_json_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed to parse {}", path.display()), e))
}

async fn download_and_parse_json<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    dest: &Path,
    expected_sha1: Option<&str>,
) -> Result<T> {
    let bytes = fetch_verified_bytes(client, url, dest, expected_sha1).await?;
    write_atomic(dest, &bytes).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed to parse JSON from {url}"), e))
}

async fn download_all_concurrent(
    client: &Client,
    tasks: Vec<DownloadTask>,
    stage: &str,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    let total = tasks.len();
    let completed = Arc::new(AtomicUsize::new(0));
    emit_progress(
        progress,
        LaunchProgress::DownloadingFiles {
            stage: stage.to_string(),
            completed: 0,
            total,
        },
    );

    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS));
    let mut set = JoinSet::new();

    for task in tasks {
        let client = client.clone();
        let permit_sem = Arc::clone(&semaphore);
        let done_counter = Arc::clone(&completed);
        let stage_name = stage.to_string();
        let cb = progress.cloned();

        set.spawn(async move {
            let _permit = permit_sem
                .acquire()
                .await
                .map_err(|_| LaunchError::Other("download semaphore closed".to_string()))?;

            let cached_ok = match &task.expected_sha1 {
                Some(sha) => verify_file_sha1(&task.dest, sha).await.unwrap_or(false),
                None => tokio::fs::metadata(&task.dest)
                    .await
                    .map(|m| m.len() > 0)
                    .unwrap_or(false),
            };

            let was_downloaded = if cached_ok {
                false
            } else {
                let bytes = fetch_with_fallbacks(
                    &client,
                    &task.urls,
                    &task.dest,
                    task.expected_sha1.as_deref(),
                )
                .await?;
                write_atomic(&task.dest, &bytes).await?;
                true
            };

            let now = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
            emit_progress(
                cb.as_ref(),
                LaunchProgress::DownloadingFiles {
                    stage: stage_name,
                    completed: now,
                    total,
                },
            );

            Ok::<bool, LaunchError>(was_downloaded)
        });
    }

    let mut downloaded = 0usize;
    let mut cached = 0usize;
    while let Some(res) = set.join_next().await {
        let was_downloaded = res.map_err(|e| LaunchError::Other(format!("task join error: {e}")))??;
        if was_downloaded {
            downloaded += 1;
        } else {
            cached += 1;
        }
    }

    Ok((downloaded, cached))
}

async fn fetch_with_fallbacks(
    client: &Client,
    urls: &[String],
    dest: &Path,
    expected_sha1: Option<&str>,
) -> Result<Vec<u8>> {
    let mut last_err = None;
    for url in urls {
        match fetch_verified_bytes(client, url, dest, expected_sha1).await {
            Ok(bytes) => return Ok(bytes),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| LaunchError::MissingField(format!("download URL for {}", dest.display()))))
}

pub(crate) async fn fetch_verified_bytes(
    client: &Client,
    url: &str,
    dest: &Path,
    expected_sha1: Option<&str>,
) -> Result<Vec<u8>> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {url}"), e))?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading body from {url}"), e))?;

    if let Some(expected) = expected_sha1 {
        let actual = sha1_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(LaunchError::Sha1Mismatch {
                path: dest.to_path_buf(),
                expected: expected.to_string(),
                actual,
            });
        }
    }

    Ok(bytes.to_vec())
}

pub(crate) async fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| {
            LaunchError::io(format!("failed to create directory {}", parent.display()), e)
        })?;
    }
    let tmp = dest.with_extension("part");
    tokio::fs::write(&tmp, bytes)
        .await
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp.display()), e))?;
    if dest.exists() {
        let _ = tokio::fs::remove_file(dest).await;
    }
    tokio::fs::rename(&tmp, dest).await.map_err(|e| {
        LaunchError::io(
            format!("failed to finalize downloaded file {}", dest.display()),
            e,
        )
    })?;
    Ok(())
}

/// Computes lowercase SHA-1 hex for a byte slice.
pub fn sha1_hex(bytes: &[u8]) -> String {
    let digest = Sha1::digest(bytes);
    let mut out = String::with_capacity(40);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Verifies an existing file on disk against an expected SHA-1 hex digest.
pub async fn verify_file_sha1(path: &Path, expected_sha1: &str) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
    Ok(sha1_hex(&bytes).eq_ignore_ascii_case(expected_sha1))
}

/// Canonicalizes `path` via `std::fs::canonicalize()` (resolving symlinks/junctions to
/// prevent JPMS duplicate-module errors), falling back to canonicalizing the parent directory
/// when `path` does not exist yet, and stripping Windows `\\?\` verbatim prefixes so Java
/// tools receive clean native filesystem paths.
pub fn canonicalize_clean_path(path: &Path) -> PathBuf {
    let resolved = match std::fs::canonicalize(path) {
        Ok(canon) => canon,
        Err(_) => {
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                    canon_parent.join(name)
                } else {
                    return path.to_path_buf();
                }
            } else {
                return path.to_path_buf();
            }
        }
    };

    #[cfg(windows)]
    {
        let s = resolved.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }

    resolved
}
