use serde::Deserialize;

use crate::downloader::{
    DataLayout, LoaderOverlay, OverlayLibrary, build_http_client, fetch_json, load_json_file,
    maven_coord_identity, write_atomic,
};
use crate::error::{LaunchError, Result};
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

const ORNITHE_META_BASE: &str = "https://meta.ornithemc.net";

pub const BRIGADIER_COORD: &str = "com.mojang:brigadier:1.0.18";
pub const FASTUTIL_COORD: &str = "it.unimi.dsi:fastutil:8.5.12";

/// Curated Ornithe 1.8.9 runtime dependencies & upgrades (derived from
/// `https://meta.ornithemc.net/v3/versions/libraries/1.8.9`, using Log4j 2.22.1
/// and FastUtil 8.5.12 from Maven Central).
pub const ORNITHE_1_8_9_LIBS: &[(&str, &str, &str)] = &[
    (
        "org.slf4j:slf4j-api:2.0.17",
        "https://libraries.minecraft.net/",
        "d9e58ac9c7779ba3bf8142aff6c830617a7fe60f",
    ),
    (
        "org.apache.logging.log4j:log4j-slf4j2-impl:2.22.1",
        "https://repo1.maven.org/maven2/",
        "d7e6693c2606cb7e7335047d7bb96dec52db5665",
    ),
    (
        "org.apache.logging.log4j:log4j-api:2.22.1",
        "https://repo1.maven.org/maven2/",
        "bea6fede6328fabafd7e68363161a7ea6605abd1",
    ),
    (
        "org.apache.logging.log4j:log4j-core:2.22.1",
        "https://repo1.maven.org/maven2/",
        "7183a25510a02ad00cc6a95d3b3d2a7d3c5a8dc4",
    ),
    (
        FASTUTIL_COORD,
        "https://repo1.maven.org/maven2/",
        "c24946d46824bd528054bface3231d2ecb7e95e8",
    ),
    (
        "com.google.code.gson:gson:2.10",
        "https://libraries.minecraft.net/",
        "dd9b193aef96e973d5a11ab13cd17430c2e4306b",
    ),
    (
        "net.ornithemc:log4j-patch:1.0.0",
        "https://maven.ornithemc.net/releases/",
        "00bf01289838da1061d03a249cca149f3d98c0a0",
    ),
    (
        "net.sf.jopt-simple:jopt-simple:5.0.4",
        "https://libraries.minecraft.net/",
        "4fdac2fbe92dfad86aa6e9301736f6b4342a3f5c",
    ),
    (
        BRIGADIER_COORD,
        "https://libraries.minecraft.net/",
        "c1ef1234282716483c92183f49bef47b1a89bfa9",
    ),
];

#[derive(Debug, Clone, Deserialize)]
pub struct OrnitheLoaderListing {
    pub loader: OrnitheLoaderVersion,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrnitheLoaderVersion {
    pub version: String,
    #[serde(default)]
    pub stable: bool,
}

/// Builds the Ornithe Meta v3 Fabric Loader list URL for `mc_version`.
pub fn ornithe_v3_loader_list_url(mc_version: &str) -> String {
    format!("{ORNITHE_META_BASE}/v3/versions/fabric-loader/{mc_version}")
}

/// Builds the Ornithe Meta v3 Fabric Loader profile JSON URL.
pub fn ornithe_v3_profile_json_url(mc_version: &str, loader_version: &str) -> String {
    format!("{ORNITHE_META_BASE}/v3/versions/fabric-loader/{mc_version}/{loader_version}/profile/json")
}

/// Builds the Ornithe Meta v3 extra/upgraded libraries URL for `mc_version`.
pub fn ornithe_v3_libraries_url(mc_version: &str) -> String {
    format!("{ORNITHE_META_BASE}/v3/versions/libraries/{mc_version}")
}

/// Ensures all required Ornithe 1.8.9 runtime libraries (FastUtil, SLF4J, Log4j 2.22.1,
/// log4j-patch, Gson 2.10, JOpt-Simple 5.0.4, Brigadier) are present in `overlay.libraries`
/// if not already provided by `group:artifact`.
pub fn ensure_ornithe_required_libraries(overlay: &mut LoaderOverlay) {
    for &(coord, repo_url, sha1) in ORNITHE_1_8_9_LIBS {
        let target_id = maven_coord_identity(coord);
        let already_present = overlay
            .libraries
            .iter()
            .any(|l| maven_coord_identity(&l.name) == target_id);
        if !already_present {
            overlay.libraries.push(OverlayLibrary {
                name: coord.to_string(),
                url: Some(repo_url.to_string()),
                sha1: Some(sha1.to_string()),
                sha512: None,
                size: None,
            });
        }
    }
}

/// Backwards-compatible alias for [`ensure_ornithe_required_libraries`].
pub fn ensure_brigadier_in_overlay(overlay: &mut LoaderOverlay) {
    ensure_ornithe_required_libraries(overlay);
}

/// Selects the latest stable Ornithe loader version (or falls back to the first entry).
pub fn select_ornithe_loader_version(entries: &[OrnitheLoaderListing]) -> Option<&str> {
    entries
        .iter()
        .find(|e| e.loader.stable)
        .or_else(|| entries.first())
        .map(|e| e.loader.version.as_str())
}

/// Resolves the latest stable Ornithe Fabric Loader (Gen2) profile JSON for `mc_version` (e.g. `"1.8.9"`),
/// and merges Ornithe's Meta v3 extra/upgraded libraries (`fastutil`, `slf4j-api`, `log4j`, `gson`,
/// `jopt-simple`, `log4j-patch`, `brigadier`).
///
/// Strictly uses Ornithe's Meta v3 `fabric-loader` endpoints so legacy Gen1
/// `ornithe-loader/0.1.2` + `asm-9.3` (which breaks Java 25 / Argentum 1.1.0) is never selected.
pub async fn resolve_ornithe_overlay(
    layout: &DataLayout,
    mc_version: &str,
    progress: Option<&ProgressCallback>,
) -> Result<LoaderOverlay> {
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("ornithe-{mc_version}"),
        },
    );

    let client = build_http_client()?;
    let list_url = ornithe_v3_loader_list_url(mc_version);
    let entries: Vec<OrnitheLoaderListing> = fetch_json(&client, &list_url).await?;
    let loader_ver = select_ornithe_loader_version(&entries).ok_or_else(|| {
        LaunchError::VersionNotFound(format!("Ornithe Meta v3 fabric-loader for {mc_version}"))
    })?;

    let profile_url = ornithe_v3_profile_json_url(mc_version, loader_ver);
    let expected_id = format!("fabric-loader-{loader_ver}-{mc_version}-ornithe-gen2");
    let cache_path = layout.version_json_path(&expected_id);

    let mut overlay = if cache_path.exists() {
        if let Ok(cached) = load_json_file::<LoaderOverlay>(&cache_path).await {
            cached
        } else {
            fetch_and_cache_overlay(&client, layout, &profile_url).await?
        }
    } else {
        fetch_and_cache_overlay(&client, layout, &profile_url).await?
    };

    ensure_ornithe_required_libraries(&mut overlay);

    // Also pull any additional libraries listed by Meta v3 `/v3/versions/libraries/{mc_version}`
    // that are not already covered by our curated pins above.
    let libs_url = ornithe_v3_libraries_url(mc_version);
    if let Ok(extra_libs) = fetch_json::<Vec<OverlayLibrary>>(&client, &libs_url).await {
        for lib in extra_libs {
            let id = maven_coord_identity(&lib.name);
            if !overlay
                .libraries
                .iter()
                .any(|existing| maven_coord_identity(&existing.name) == id)
            {
                overlay.libraries.push(lib);
            }
        }
    }

    Ok(overlay)
}

async fn fetch_and_cache_overlay(
    client: &reqwest::Client,
    layout: &DataLayout,
    profile_url: &str,
) -> Result<LoaderOverlay> {
    let bytes = client
        .get(profile_url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {profile_url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {profile_url}"), e))?
        .bytes()
        .await
        .map_err(|e| LaunchError::http(format!("failed reading {profile_url}"), e))?;

    let overlay: LoaderOverlay = serde_json::from_slice(&bytes)
        .map_err(|e| LaunchError::json(format!("failed parsing Ornithe profile {profile_url}"), e))?;

    let actual_cache_path = layout.version_json_path(&overlay.id);
    let _ = write_atomic(&actual_cache_path, &bytes).await;
    Ok(overlay)
}
