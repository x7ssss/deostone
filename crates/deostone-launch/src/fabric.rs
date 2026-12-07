use std::path::Path;

use serde::Deserialize;

use crate::downloader::{
    DataLayout, LoaderOverlay, build_http_client, fetch_json, load_json_file, write_atomic,
};
use crate::error::{LaunchError, Result};
use crate::mods::ensure_modrinth_mods_for_loader;
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

const FABRIC_META_BASE: &str = "https://meta.fabricmc.net";
const QUILT_META_BASE: &str = "https://meta.quiltmc.org";

/// Default open-source performance stack for modern Fabric instances.
pub const MODERN_FABRIC_PERF_MODS: &[&str] = &[
    "fabric-api",
    "sodium",
    "sodium-extra",
    "lithium",
    "immediatelyfast",
    "entityculling",
    "ferrite-core",
];

/// Default open-source performance stack for modern NeoForge instances.
pub const MODERN_NEOFORGE_PERF_MODS: &[&str] = &[
    "sodium",
    "sodium-extra",
    "lithium",
    "immediatelyfast",
    "entityculling",
    "ferrite-core",
];

/// Default open-source performance stack for modern Quilt instances.
pub const MODERN_QUILT_PERF_MODS: &[&str] = &[
    "qsl",
    "sodium",
    "lithium",
    "immediatelyfast",
    "entityculling",
    "ferrite-core",
];

#[derive(Debug, Clone, Deserialize)]
pub struct FabricLoaderListing {
    pub loader: FabricLoaderVersion,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FabricLoaderVersion {
    pub version: String,
    #[serde(default)]
    pub stable: bool,
}

/// Builds the Fabric Meta v2 loader listing URL for `mc_version`.
pub fn fabric_v2_loader_list_url(mc_version: &str) -> String {
    format!("{FABRIC_META_BASE}/v2/versions/loader/{mc_version}")
}

/// Builds the Fabric Meta v2 profile JSON URL for `(mc_version, loader_version)`.
pub fn fabric_v2_profile_json_url(mc_version: &str, loader_version: &str) -> String {
    format!("{FABRIC_META_BASE}/v2/versions/loader/{mc_version}/{loader_version}/profile/json")
}

/// Selects the latest stable Fabric loader version (or falls back to the first entry).
pub fn select_fabric_loader_version(entries: &[FabricLoaderListing]) -> Option<&str> {
    entries
        .iter()
        .find(|e| e.loader.stable)
        .or_else(|| entries.first())
        .map(|e| e.loader.version.as_str())
}

/// Resolves and caches the Fabric Loader Meta v2 [`LoaderOverlay`] for `mc_version`.
pub async fn resolve_fabric_overlay(
    layout: &DataLayout,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<LoaderOverlay> {
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("fabric-{mc_version}"),
        },
    );

    let client = build_http_client()?;
    let list_url = fabric_v2_loader_list_url(mc_version);
    let entries: Vec<FabricLoaderListing> = fetch_json(&client, &list_url).await?;
    let loader_ver = select_fabric_loader_version(&entries).ok_or_else(|| {
        LaunchError::VersionNotFound(format!("Fabric Meta v2 loader for {mc_version}"))
    })?;

    let profile_url = fabric_v2_profile_json_url(mc_version, loader_ver);
    let expected_id = format!("fabric-loader-{loader_ver}-{mc_version}");
    let cache_path = layout.version_json_path(&expected_id);

    if cache_path.exists() {
        if let Ok(cached) = load_json_file::<LoaderOverlay>(&cache_path).await {
            return Ok(cached);
        }
    }

    let bytes = client
        .get(&profile_url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {profile_url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {profile_url}"), e))?
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading {profile_url}"), e))?;

    let overlay: LoaderOverlay = serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed parsing Fabric profile {profile_url}"), e))?;

    let actual_cache_path = layout.version_json_path(&overlay.id);
    let _ = write_atomic(&actual_cache_path, &bytes).await;
    Ok(overlay)
}

/// Builds the Quilt Meta v3 loader listing URL for `mc_version`.
pub fn quilt_v3_loader_list_url(mc_version: &str) -> String {
    format!("{QUILT_META_BASE}/v3/versions/loader/{mc_version}")
}

/// Builds the Quilt Meta v3 profile JSON URL for `(mc_version, loader_version)`.
pub fn quilt_v3_profile_json_url(mc_version: &str, loader_version: &str) -> String {
    format!("{QUILT_META_BASE}/v3/versions/loader/{mc_version}/{loader_version}/profile/json")
}

/// Selects the latest stable Quilt loader version (preferring non-beta/alpha/rc builds,
/// falling back to the first entry).
pub fn select_quilt_loader_version(entries: &[FabricLoaderListing]) -> Option<&str> {
    entries
        .iter()
        .find(|e| {
            let lower = e.loader.version.to_ascii_lowercase();
            !lower.contains("beta") && !lower.contains("alpha") && !lower.contains("rc")
        })
        .or_else(|| entries.first())
        .map(|e| e.loader.version.as_str())
}

/// Resolves and caches the Quilt Loader Meta v3 [`LoaderOverlay`] for `mc_version`.
pub async fn resolve_quilt_overlay(
    layout: &DataLayout,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<LoaderOverlay> {
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("quilt-{mc_version}"),
        },
    );

    let client = build_http_client()?;
    let list_url = quilt_v3_loader_list_url(mc_version);
    let entries: Vec<FabricLoaderListing> = fetch_json(&client, &list_url).await?;
    let loader_ver = select_quilt_loader_version(&entries).ok_or_else(|| {
        LaunchError::VersionNotFound(format!("Quilt Meta v3 loader for {mc_version}"))
    })?;

    let profile_url = quilt_v3_profile_json_url(mc_version, loader_ver);
    let expected_id = format!("quilt-loader-{loader_ver}-{mc_version}");
    let cache_path = layout.version_json_path(&expected_id);

    if cache_path.exists() {
        if let Ok(cached) = load_json_file::<LoaderOverlay>(&cache_path).await {
            return Ok(cached);
        }
    }

    let bytes = client
        .get(&profile_url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {profile_url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {profile_url}"), e))?
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading {profile_url}"), e))?;

    let overlay: LoaderOverlay = serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed parsing Quilt profile {profile_url}"), e))?;

    let actual_cache_path = layout.version_json_path(&overlay.id);
    let _ = write_atomic(&actual_cache_path, &bytes).await;
    Ok(overlay)
}

/// Provisions the modern Fabric open-source performance stack (`fabric-api`, `sodium`,
/// `sodium-extra`, `lithium`, `immediatelyfast`, `entityculling`, `ferrite-core`) from Modrinth
/// for `mc_version`, skipping any mod without a build for that exact Minecraft version.
pub async fn ensure_modern_fabric_performance_mods(
    instance_dir: &Path,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    ensure_modrinth_mods_for_loader(
        instance_dir,
        mc_version,
        "fabric",
        MODERN_FABRIC_PERF_MODS,
        true,
        true,
        progress,
    )
    .await
}

/// Provisions the modern NeoForge open-source performance stack (`sodium`, `sodium-extra`,
/// `lithium`, `immediatelyfast`, `entityculling`, `ferrite-core`) from Modrinth for `mc_version`,
/// skipping any mod without a build for that exact Minecraft version.
pub async fn ensure_modern_neoforge_performance_mods(
    instance_dir: &Path,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    ensure_modrinth_mods_for_loader(
        instance_dir,
        mc_version,
        "neoforge",
        MODERN_NEOFORGE_PERF_MODS,
        true,
        true,
        progress,
    )
    .await
}

/// Provisions the modern Quilt open-source performance stack (`qsl`, `sodium`, `lithium`,
/// `immediatelyfast`, `entityculling`, `ferrite-core`) from Modrinth for `mc_version`,
/// skipping any mod without a build for that exact Minecraft version.
pub async fn ensure_modern_quilt_performance_mods(
    instance_dir: &Path,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<(usize, usize)> {
    ensure_modrinth_mods_for_loader(
        instance_dir,
        mc_version,
        "quilt",
        MODERN_QUILT_PERF_MODS,
        true,
        true,
        progress,
    )
    .await
}
