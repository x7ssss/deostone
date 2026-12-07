use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use reqwest::Client;
use serde::Deserialize;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use zip::ZipArchive;

use crate::downloader::{
    DataLayout, DownloadTask, LoaderOverlay, MAX_CONCURRENT_DOWNLOADS, OverlayLibrary,
    build_http_client, build_maven_candidate_urls, canonicalize_clean_path, fetch_verified_bytes,
    load_json_file, maven_coord_identity, resolve_vanilla_version_json, sha1_hex, verify_file_sha1,
    write_atomic,
};
use crate::error::{LaunchError, Result};
use crate::manifest::{Library, ModernArguments, current_mojang_arch, current_mojang_os, rules_allow};
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

pub const NEOFORGE_MAVEN_BASE: &str = "https://maven.neoforged.net/releases";
pub const FORGE_MAVEN_BASE: &str = "https://maven.minecraftforge.net";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProfileJson {
    #[serde(default)]
    pub spec: u32,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub minecraft: String,
    #[serde(default)]
    pub json: Option<String>,
    #[serde(default)]
    pub data: BTreeMap<String, InstallDataValue>,
    #[serde(default)]
    pub processors: Vec<ProcessorSpec>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub install: Option<LegacyInstallBlock>,
    #[serde(default)]
    pub version_info: Option<ForgeVersionJson>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyInstallBlock {
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    pub path: String,
    #[serde(default)]
    pub version: Option<String>,
    pub file_path: String,
    pub minecraft: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstallDataValue {
    pub client: String,
    #[serde(default)]
    pub server: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessorSpec {
    #[serde(default)]
    pub sides: Option<Vec<String>>,
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeVersionJson {
    pub id: String,
    pub main_class: String,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub arguments: Option<ModernArguments>,
    #[serde(default)]
    pub libraries: Vec<Library>,
}

/// Rewrites legacy Forge Maven URLs (such as `http://files.minecraftforge.net/maven/`) to
/// `https://maven.minecraftforge.net/`.
pub fn rewrite_legacy_forge_maven_url(url: &str) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    for legacy_prefix in [
        "http://files.minecraftforge.net/maven",
        "https://files.minecraftforge.net/maven",
        "http://maven.minecraftforge.net",
    ] {
        if lower.starts_with(legacy_prefix) {
            let suffix = &trimmed[legacy_prefix.len()..];
            return format!("{FORGE_MAVEN_BASE}{suffix}");
        }
    }
    trimmed.to_string()
}

/// Returns NeoForge's `maven-metadata.xml` URL.
pub fn neoforge_metadata_url() -> String {
    format!("{NEOFORGE_MAVEN_BASE}/net/neoforged/neoforge/maven-metadata.xml")
}

/// Returns Forge's `maven-metadata.xml` URL.
pub fn forge_metadata_url() -> String {
    format!("{FORGE_MAVEN_BASE}/net/minecraftforge/forge/maven-metadata.xml")
}

/// Returns the NeoForge installer JAR URL for `neoforge_version`.
pub fn neoforge_installer_url(neoforge_version: &str) -> String {
    format!(
        "{NEOFORGE_MAVEN_BASE}/net/neoforged/neoforge/{neoforge_version}/neoforge-{neoforge_version}-installer.jar"
    )
}

/// Returns the Forge installer JAR URL for `(mc_version, forge_version)`.
pub fn forge_installer_url(mc_version: &str, forge_version: &str) -> String {
    let full = if forge_version.starts_with(&format!("{mc_version}-")) {
        forge_version.to_string()
    } else {
        format!("{mc_version}-{forge_version}")
    };
    format!("{FORGE_MAVEN_BASE}/net/minecraftforge/forge/{full}/forge-{full}-installer.jar")
}

/// Parses `<version>...</version>` entries from Maven `maven-metadata.xml` content.
pub fn parse_maven_metadata_versions(xml: &str) -> Vec<String> {
    let mut versions = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        let after_open = &rest[start + "<version>".len()..];
        let Some(end) = after_open.find("</version>") else {
            break;
        };
        let v = after_open[..end].trim();
        if !v.is_empty() {
            versions.push(v.to_string());
        }
        rest = &after_open[end + "</version>".len()..];
    }
    versions
}

/// Dual-era NeoForge version -> Minecraft version mapper:
/// - `first_segment >= 26` (26.x+ year-based era): `26.3.0.101` -> `"26.3"`, `26.3.1.5` -> `"26.3.1"`.
/// - Pre-26 era (`first_segment < 26`): `21.1.265` -> `"1.21.1"`, `21.0.167` -> `"1.21"`.
pub fn parse_neoforge_mc_version(neoforge_ver: &str) -> Option<String> {
    let core = neoforge_ver.trim().split(['-', '+']).next()?;
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 3 {
        return None;
    }
    let first: u32 = parts[0].parse().ok()?;
    let _second: u32 = parts[1].parse().ok()?;

    if first >= 26 {
        if parts.len() >= 4 && parts[2] != "0" {
            Some(format!("{}.{}.{}", parts[0], parts[1], parts[2]))
        } else {
            Some(format!("{}.{}", parts[0], parts[1]))
        }
    } else if parts[1] == "0" {
        Some(format!("1.{}", parts[0]))
    } else {
        Some(format!("1.{}.{}", parts[0], parts[1]))
    }
}

/// Selects the latest NeoForge version matching `mc_version`, preferring stable builds over
/// `-beta` / `-alpha` builds.
pub fn select_latest_neoforge_version<'a>(
    versions: &'a [String],
    mc_version: &str,
) -> Option<&'a str> {
    let target = mc_version.trim();
    let matches: Vec<&'a str> = versions
        .iter()
        .map(String::as_str)
        .filter(|v| parse_neoforge_mc_version(v).as_deref() == Some(target))
        .collect();
    pick_highest_version(&matches)
}

/// Selects the latest Forge `<mc>-<forge>` version matching `mc_version`.
pub fn select_latest_forge_version<'a>(
    versions: &'a [String],
    mc_version: &str,
) -> Option<&'a str> {
    let prefix = format!("{}-", mc_version.trim());
    let matches: Vec<&'a str> = versions
        .iter()
        .map(String::as_str)
        .filter(|v| v.starts_with(&prefix))
        .collect();
    pick_highest_version(&matches)
}

fn pick_highest_version<'a>(candidates: &[&'a str]) -> Option<&'a str> {
    if candidates.is_empty() {
        return None;
    }
    let stable: Vec<&'a str> = candidates
        .iter()
        .copied()
        .filter(|v| {
            let lower = v.to_ascii_lowercase();
            !lower.contains("beta") && !lower.contains("alpha") && !lower.contains("rc")
        })
        .collect();
    let pool = if stable.is_empty() {
        candidates
    } else {
        &stable
    };
    pool.iter()
        .copied()
        .max_by_key(|v| numeric_version_tuple(v))
}

fn numeric_version_tuple(raw: &str) -> Vec<u64> {
    let tail = raw.split('-').next_back().unwrap_or(raw);
    tail.split(['.', '_', '+'])
        .filter_map(|seg| seg.parse::<u64>().ok())
        .collect()
}

/// Resolves NeoForge or Forge, downloads/unpacks the installer JAR in pure Rust, fetches required
/// installer + runtime libraries, runs only uncached client processors using `java_bin`, and
/// returns the cached [`LoaderOverlay`].
pub async fn resolve_neoforge_or_forge_overlay(
    layout: &DataLayout,
    mc_version: &str,
    pinned_loader_version: Option<&str>,
    is_neoforge: bool,
    java_bin: &Path,
    progress: Option<&ProgressCallback>,
) -> Result<LoaderOverlay> {
    let kind_label = if is_neoforge { "neoforge" } else { "forge" };
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("{kind_label}-{mc_version}"),
        },
    );

    let client = build_http_client()?;
    let loader_ver = match pinned_loader_version.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => v.to_string(),
        None => {
            let meta_url = if is_neoforge {
                neoforge_metadata_url()
            } else {
                forge_metadata_url()
            };
            let xml = client
                .get(&meta_url)
                .send()
                .await
                .map_err(|e| LaunchError::http(format!("GET {meta_url} failed"), e))?
                .error_for_status()
                .map_err(|e| LaunchError::http(format!("HTTP error for {meta_url}"), e))?
                .text()
                .await
                .map_err(|e| LaunchError::http(format!("failed reading {meta_url}"), e))?;

            let all_versions = parse_maven_metadata_versions(&xml);
            let picked = if is_neoforge {
                select_latest_neoforge_version(&all_versions, mc_version)
            } else {
                select_latest_forge_version(&all_versions, mc_version)
            };
            picked
                .ok_or_else(|| {
                    LaunchError::VersionNotFound(format!("{kind_label} for {mc_version}"))
                })?
                .to_string()
        }
    };

    let overlay_id = if is_neoforge {
        format!("neoforge-{loader_ver}")
    } else if loader_ver.starts_with(&format!("{mc_version}-")) {
        format!("forge-{loader_ver}")
    } else {
        format!("forge-{mc_version}-{loader_ver}")
    };

    let version_dir = layout.versions_dir().join(&overlay_id);
    let installer_path = version_dir.join(format!("{overlay_id}-installer.jar"));
    if !installer_path.is_file() {
        let installer_url = if is_neoforge {
            neoforge_installer_url(&loader_ver)
        } else {
            forge_installer_url(mc_version, &loader_ver)
        };
        let bytes = fetch_verified_bytes(&client, &installer_url, &installer_path, None).await?;
        write_atomic(&installer_path, &bytes).await?;
    }

    let work_dir = version_dir.join("installer_data");
    fs::create_dir_all(&work_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", work_dir.display()), e)
    })?;

    let libs_dir = canonicalize_clean_path(&layout.libraries_dir());
    let (install_profile, forge_version_json, is_legacy) =
        unpack_installer_archive(&installer_path, &work_dir, &libs_dir)?;

    let overlay = convert_forge_version_to_overlay(forge_version_json, is_neoforge);
    let cache_json_path = layout.version_json_path(&overlay.id);
    if !cache_json_path.is_file() {
        if let Ok(serialized) = serde_json::to_vec_pretty(&overlay) {
            let _ = write_atomic(&cache_json_path, &serialized).await;
        }
    }

    // Ensure vanilla client jar exists for `{MINECRAFT_JAR}`.
    let vanilla_json = resolve_vanilla_version_json(layout, mc_version).await?;
    let client_jar = layout.version_jar_path(&vanilla_json.id);
    if !verify_file_sha1(&client_jar, &vanilla_json.downloads.client.sha1)
        .await
        .unwrap_or(false)
    {
        let bytes = fetch_verified_bytes(
            &client,
            &vanilla_json.downloads.client.url,
            &client_jar,
            Some(&vanilla_json.downloads.client.sha1),
        )
        .await?;
        write_atomic(&client_jar, &bytes).await?;
    }

    // Download installer libraries + version libraries into shared canonical `libraries/`.
    let mut combined_libs = install_profile.libraries.clone();
    for ov_lib in &overlay.libraries {
        combined_libs.push(Library {
            name: ov_lib.name.clone(),
            downloads: None,
            url: ov_lib.url.clone(),
            rules: None,
            natives: None,
            extract: None,
        });
    }
    let skip_universal_coord = if is_legacy {
        install_profile.install.as_ref().map(|i| i.path.as_str())
    } else {
        None
    };
    download_forge_libraries(
        &client,
        &libs_dir,
        &work_dir,
        &combined_libs,
        is_neoforge,
        skip_universal_coord,
    )
    .await?;

    if !is_legacy {
        // Execute only uncached client-side processors for modern 1.13+ installers.
        let marker_path = version_dir.join(".deostone-processors.ok");
        run_client_processors(
            &install_profile,
            &client_jar,
            &installer_path,
            &libs_dir,
            &work_dir,
            &layout.root,
            java_bin,
        )?;
        let _ = fs::write(&marker_path, format!("{overlay_id}\n"));
    }

    let _ = load_json_file::<LoaderOverlay>(&cache_json_path).await;
    Ok(overlay)
}

/// Converts a Forge `install_profile.json` into a [`LoaderOverlay`] for legacy (pre-1.13)
/// `install` + `versionInfo` profiles.
pub fn parse_legacy_forge_overlay_from_profile(
    install_profile: &InstallProfileJson,
) -> Result<LoaderOverlay> {
    let version_info = install_profile.version_info.clone().ok_or_else(|| {
        LaunchError::MissingField("versionInfo in legacy Forge install_profile.json".to_string())
    })?;
    Ok(convert_forge_version_to_overlay(version_info, false))
}

fn unpack_installer_archive(
    installer_jar: &Path,
    work_dir: &Path,
    libs_dir: &Path,
) -> Result<(InstallProfileJson, ForgeVersionJson, bool)> {
    let file = File::open(installer_jar).map_err(|e| {
        LaunchError::io(format!("failed to open {}", installer_jar.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: installer_jar.to_path_buf(),
        source: e,
    })?;

    let install_profile_bytes = read_zip_entry_bytes(&mut archive, installer_jar, "install_profile.json")?;
    let install_profile: InstallProfileJson = serde_json::from_slice(&install_profile_bytes)
        .map_err(|e| LaunchError::json("failed parsing install_profile.json in installer", e))?;

    if let (Some(install), Some(version_info)) =
        (&install_profile.install, &install_profile.version_info)
    {
        if install_profile.processors.is_empty() {
            let entry_name = install.file_path.trim_start_matches('/');
            let universal_bytes = read_zip_entry_bytes(&mut archive, installer_jar, entry_name)?;
            let rel_path = maven_coord_with_ext_to_path(&install.path).ok_or_else(|| {
                LaunchError::Other(format!(
                    "invalid legacy Forge install.path coordinate: {}",
                    install.path
                ))
            })?;
            let dest = libs_dir.join(&rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    LaunchError::io(format!("failed to create {}", parent.display()), e)
                })?;
            }
            fs::write(&dest, &universal_bytes).map_err(|e| {
                LaunchError::io(format!("failed writing universal JAR {}", dest.display()), e)
            })?;

            return Ok((install_profile.clone(), version_info.clone(), true));
        }
    }

    let version_json_entry = install_profile
        .json
        .as_deref()
        .unwrap_or("version.json")
        .trim_start_matches('/');
    let version_bytes = read_zip_entry_bytes(&mut archive, installer_jar, version_json_entry)?;
    let version_json: ForgeVersionJson = serde_json::from_slice(&version_bytes)
        .map_err(|e| LaunchError::json(format!("failed parsing {version_json_entry} in installer"), e))?;

    // Extract bundled `/data/...` and `maven/...` assets needed by processors.
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: installer_jar.to_path_buf(),
            source: e,
        })?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let norm = rel_path.to_string_lossy().replace('\\', "/");
        if !(norm.starts_with("data/") || norm.starts_with("maven/")) {
            continue;
        }
        let dest = work_dir.join(&rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
        let mut out = File::create(&dest).map_err(|e| {
            LaunchError::io(format!("failed to create {}", dest.display()), e)
        })?;
        io::copy(&mut entry, &mut out).map_err(|e| {
            LaunchError::io(format!("failed extracting {norm}"), e)
        })?;
    }

    Ok((install_profile, version_json, false))
}

fn read_zip_entry_bytes(
    archive: &mut ZipArchive<File>,
    zip_path: &Path,
    entry_name: &str,
) -> Result<Vec<u8>> {
    let mut entry = archive.by_name(entry_name).map_err(|e| LaunchError::Zip {
        path: zip_path.to_path_buf(),
        source: e,
    })?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf).map_err(|e| {
        LaunchError::io(format!("failed reading {entry_name} from {}", zip_path.display()), e)
    })?;
    Ok(buf)
}

fn convert_forge_version_to_overlay(fv: ForgeVersionJson, is_neoforge: bool) -> LoaderOverlay {
    let default_repo = if is_neoforge {
        format!("{NEOFORGE_MAVEN_BASE}/")
    } else {
        format!("{FORGE_MAVEN_BASE}/")
    };
    let os_name = current_mojang_os();
    let arch_name = current_mojang_arch();

    let mut overlay_libs = Vec::new();
    let mut seen = HashSet::new();
    for lib in fv.libraries {
        if !rules_allow(lib.rules.as_deref(), os_name, arch_name) {
            continue;
        }
        let key = maven_coord_identity(&lib.name);
        if !seen.insert(key) {
            continue;
        }
        let (url, sha1, size) = if let Some(dl) = lib.downloads.and_then(|d| d.artifact) {
            let repo_url = if dl.url.is_empty() {
                lib.url
                    .as_deref()
                    .map(rewrite_legacy_forge_maven_url)
                    .or_else(|| Some(default_repo.clone()))
            } else {
                Some(rewrite_legacy_forge_maven_url(&dl.url))
            };
            let sha = (!dl.sha1.is_empty()).then_some(dl.sha1);
            (repo_url, sha, dl.size)
        } else {
            (
                lib.url
                    .as_deref()
                    .map(rewrite_legacy_forge_maven_url)
                    .or_else(|| Some(default_repo.clone())),
                None,
                None,
            )
        };
        overlay_libs.push(OverlayLibrary {
            name: lib.name,
            url,
            sha1,
            sha512: None,
            size,
        });
    }

    LoaderOverlay {
        id: fv.id,
        main_class: fv.main_class,
        minecraft_arguments: fv.minecraft_arguments,
        arguments: fv.arguments,
        libraries: overlay_libs,
    }
}

/// Converts a Forge/NeoForge Maven coordinate (`group:artifact:version[:classifier][@ext]`)
/// into a relative Maven path.
pub fn maven_coord_with_ext_to_path(coord: &str) -> Option<String> {
    let clean = coord.trim().trim_start_matches('[').trim_end_matches(']');
    let (base, ext) = match clean.split_once('@') {
        Some((b, e)) => (b, e),
        None => (clean, "jar"),
    };
    let parts: Vec<&str> = base.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let cls = parts.get(3).copied().filter(|s| !s.is_empty());
    let filename = match cls {
        Some(c) => format!("{artifact}-{version}-{c}.{ext}"),
        None => format!("{artifact}-{version}.{ext}"),
    };
    Some(format!("{group}/{artifact}/{version}/{filename}"))
}

async fn download_forge_libraries(
    client: &Client,
    libs_dir: &Path,
    work_dir: &Path,
    libraries: &[Library],
    is_neoforge: bool,
    skip_coord: Option<&str>,
) -> Result<()> {
    let os_name = current_mojang_os();
    let arch_name = current_mojang_arch();
    let skip_id = skip_coord.map(maven_coord_identity);
    let mut tasks: BTreeMap<PathBuf, DownloadTask> = BTreeMap::new();

    for lib in libraries {
        if !rules_allow(lib.rules.as_deref(), os_name, arch_name) {
            continue;
        }
        if skip_id
            .as_deref()
            .is_some_and(|s| s == maven_coord_identity(&lib.name))
        {
            continue;
        }
        let Some(rel_path) = maven_coord_with_ext_to_path(&lib.name) else {
            continue;
        };
        let dest = libs_dir.join(&rel_path);

        // If bundled inside installer `maven/`, copy it into shared libraries/ directly.
        let bundled = work_dir.join("maven").join(&rel_path);
        if bundled.is_file() && !dest.is_file() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    LaunchError::io(format!("failed to create {}", parent.display()), e)
                })?;
            }
            fs::copy(&bundled, &dest).map_err(|e| {
                LaunchError::io(
                    format!("failed copying bundled lib {} -> {}", bundled.display(), dest.display()),
                    e,
                )
            })?;
            continue;
        }

        let mut urls = Vec::new();
        let mut expected_sha1 = None;
        if let Some(art) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
            if !art.url.trim().is_empty() {
                urls.push(rewrite_legacy_forge_maven_url(&art.url));
            }
            if !art.sha1.trim().is_empty() {
                expected_sha1 = Some(art.sha1.clone());
            }
        }
        if urls.is_empty() {
            let repo = if is_neoforge {
                NEOFORGE_MAVEN_BASE
            } else {
                FORGE_MAVEN_BASE
            };
            let rewritten_base = lib.url.as_deref().map(rewrite_legacy_forge_maven_url);
            let primary_base = rewritten_base.as_deref().unwrap_or(repo);
            urls = build_maven_candidate_urls(Some(primary_base), &rel_path);
            let extra = format!("{}/{}", repo.trim_end_matches('/'), rel_path);
            if !urls.contains(&extra) {
                urls.push(extra);
            }
            let central = format!("https://repo1.maven.org/maven2/{rel_path}");
            if !urls.contains(&central) {
                urls.push(central);
            }
            let mojang_libs = format!("https://libraries.minecraft.net/{rel_path}");
            if !urls.contains(&mojang_libs) {
                urls.push(mojang_libs);
            }
        }

        tasks.insert(
            dest.clone(),
            DownloadTask {
                urls,
                dest,
                expected_sha1,
            },
        );
    }

    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS));
    let mut set = JoinSet::new();

    for task in tasks.into_values() {
        let client = client.clone();
        let sem = Arc::clone(&semaphore);
        set.spawn(async move {
            let _permit = sem
                .acquire()
                .await
                .map_err(|_| LaunchError::Other("download semaphore closed".to_string()))?;
            let cached = match &task.expected_sha1 {
                Some(sha) => verify_file_sha1(&task.dest, sha).await.unwrap_or(false),
                None => task.dest.is_file(),
            };
            if cached {
                return Ok::<(), LaunchError>(());
            }
            let mut last_err = None;
            for url in &task.urls {
                match fetch_verified_bytes(&client, url, &task.dest, task.expected_sha1.as_deref())
                    .await
                {
                    Ok(bytes) => {
                        write_atomic(&task.dest, &bytes).await?;
                        return Ok(());
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            Err(last_err.unwrap_or_else(|| {
                LaunchError::MissingField(format!("download URL for {}", task.dest.display()))
            }))
        });
    }

    while let Some(res) = set.join_next().await {
        res.map_err(|e| LaunchError::Other(format!("library task join error: {e}")))??;
    }

    Ok(())
}

fn run_client_processors(
    profile: &InstallProfileJson,
    vanilla_client_jar: &Path,
    installer_jar: &Path,
    libs_dir: &Path,
    work_dir: &Path,
    data_root: &Path,
    java_bin: &Path,
) -> Result<()> {
    let mut tokens: BTreeMap<String, String> = BTreeMap::new();
    tokens.insert("SIDE".to_string(), "client".to_string());
    tokens.insert(
        "MINECRAFT_JAR".to_string(),
        canonicalize_clean_path(vanilla_client_jar)
            .to_string_lossy()
            .into_owned(),
    );
    tokens.insert(
        "INSTALLER".to_string(),
        canonicalize_clean_path(installer_jar)
            .to_string_lossy()
            .into_owned(),
    );
    tokens.insert(
        "ROOT".to_string(),
        canonicalize_clean_path(data_root)
            .to_string_lossy()
            .into_owned(),
    );
    tokens.insert(
        "LIBRARY_DIR".to_string(),
        canonicalize_clean_path(libs_dir)
            .to_string_lossy()
            .into_owned(),
    );
    tokens.insert(
        "BINPATCH".to_string(),
        work_dir
            .join("data")
            .join("client.lzma")
            .to_string_lossy()
            .into_owned(),
    );

    for (key, val) in &profile.data {
        let resolved = resolve_data_value(&val.client, libs_dir, work_dir);
        tokens.insert(key.clone(), resolved);
    }

    for (idx, proc_spec) in profile.processors.iter().enumerate() {
        let runs_on_client = proc_spec
            .sides
            .as_ref()
            .is_none_or(|s| s.is_empty() || s.iter().any(|side| side.eq_ignore_ascii_case("client")));
        if !runs_on_client {
            continue;
        }

        if processor_outputs_cached(proc_spec, &tokens, libs_dir) {
            continue;
        }

        let proc_jar_rel = maven_coord_with_ext_to_path(&proc_spec.jar).ok_or_else(|| {
            LaunchError::Other(format!("invalid processor jar coord: {}", proc_spec.jar))
        })?;
        let proc_jar = canonicalize_clean_path(&libs_dir.join(proc_jar_rel));
        let main_class = read_jar_main_class(&proc_jar)?;

        let mut cp_entries = vec![proc_jar.clone()];
        for cp_coord in &proc_spec.classpath {
            if let Some(rel) = maven_coord_with_ext_to_path(cp_coord) {
                cp_entries.push(canonicalize_clean_path(&libs_dir.join(rel)));
            }
        }
        let cp = env::join_paths(&cp_entries)
            .map_err(|e| LaunchError::Other(format!("failed joining processor classpath: {e}")))?;

        let resolved_args: Vec<String> = proc_spec
            .args
            .iter()
            .map(|a| resolve_processor_token(a, &tokens, libs_dir))
            .collect();

        let output = Command::new(java_bin)
            .arg("-cp")
            .arg(cp)
            .arg(&main_class)
            .args(&resolved_args)
            .output()
            .map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to execute Forge/NeoForge processor #{idx} ({})",
                        proc_spec.jar
                    ),
                    e,
                )
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(LaunchError::Other(format!(
                "Forge/NeoForge processor {} failed ({}):\n{}\n{}",
                proc_spec.jar, output.status, stdout, stderr
            )));
        }
    }

    Ok(())
}

fn processor_outputs_cached(
    proc_spec: &ProcessorSpec,
    tokens: &BTreeMap<String, String>,
    libs_dir: &Path,
) -> bool {
    let Some(outputs) = &proc_spec.outputs else {
        return false;
    };
    if outputs.is_empty() {
        return false;
    }
    outputs.iter().all(|(raw_path, raw_sha1)| {
        let resolved_path = resolve_processor_token(raw_path, tokens, libs_dir);
        let expected_sha1 = resolve_processor_token(raw_sha1, tokens, libs_dir);
        let expected_trimmed = expected_sha1.trim().trim_matches('\'');
        let Ok(bytes) = fs::read(Path::new(&resolved_path)) else {
            return false;
        };
        sha1_hex(&bytes).eq_ignore_ascii_case(expected_trimmed)
    })
}

fn resolve_data_value(raw: &str, libs_dir: &Path, work_dir: &Path) -> String {
    let trimmed = raw.trim();
    if let Some(unquoted) = trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return unquoted.to_string();
    }
    if trimmed.starts_with('/') {
        let rel = trimmed.trim_start_matches('/');
        if is_safe_relative(Path::new(rel)) {
            return canonicalize_clean_path(&work_dir.join(rel))
                .to_string_lossy()
                .into_owned();
        }
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        if let Some(rel) = maven_coord_with_ext_to_path(trimmed) {
            return canonicalize_clean_path(&libs_dir.join(rel))
                .to_string_lossy()
                .into_owned();
        }
    }
    trimmed.to_string()
}

fn resolve_processor_token(
    raw: &str,
    tokens: &BTreeMap<String, String>,
    libs_dir: &Path,
) -> String {
    let mut s = raw.to_string();
    for (k, v) in tokens {
        let needle = format!("{{{k}}}");
        if s.contains(&needle) {
            s = s.replace(&needle, v);
        }
    }
    if s.starts_with('[') && s.ends_with(']') {
        if let Some(rel) = maven_coord_with_ext_to_path(&s) {
            return canonicalize_clean_path(&libs_dir.join(rel))
                .to_string_lossy()
                .into_owned();
        }
    }
    if let Some(unquoted) = s.strip_prefix('\'').and_then(|u| u.strip_suffix('\'')) {
        return unquoted.to_string();
    }
    s
}

fn read_jar_main_class(jar_path: &Path) -> Result<String> {
    let file = File::open(jar_path).map_err(|e| {
        LaunchError::io(format!("failed to open processor jar {}", jar_path.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: jar_path.to_path_buf(),
        source: e,
    })?;
    let manifest_bytes = read_zip_entry_bytes(&mut archive, jar_path, "META-INF/MANIFEST.MF")?;
    let text = String::from_utf8_lossy(&manifest_bytes);

    // Unfold RFC822-style continuation lines before searching for Main-Class.
    let mut unfolded = Vec::<String>::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(cont) = line.strip_prefix(' ') {
            if let Some(last) = unfolded.last_mut() {
                last.push_str(cont);
            }
        } else if !line.is_empty() {
            unfolded.push(line.to_string());
        }
    }

    for line in unfolded {
        if let Some((key, val)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case("Main-Class") {
                let mc = val.trim();
                if !mc.is_empty() {
                    return Ok(mc.to_string());
                }
            }
        }
    }

    Err(LaunchError::MissingField(format!(
        "Main-Class in {}/META-INF/MANIFEST.MF",
        jar_path.display()
    )))
}

fn is_safe_relative(path: &Path) -> bool {
    !path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
}
