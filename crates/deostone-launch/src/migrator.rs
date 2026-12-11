use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::backups::create_backup_in_layout;
use crate::downloader::{DataLayout, sha1_hex, write_atomic};
use crate::error::{LaunchError, Result};
use crate::fabric::{
    FabricLoaderListing, fabric_v2_loader_list_url, quilt_v3_loader_list_url,
    select_fabric_loader_version, select_quilt_loader_version,
};
use crate::forge::{
    forge_metadata_url, neoforge_metadata_url, parse_maven_metadata_versions,
    select_latest_forge_version, select_latest_neoforge_version,
};
use crate::instances::{
    InstanceMetadata, ModLoader, allocate_unique_instance_id, copy_dir_recursive,
    current_utc_iso8601, load_instance, save_instance_metadata,
};
use crate::mod_manager::{
    MODRINTH_USER_AGENT, ModManifestEntry, ModOrigin, ModrinthDependency, ModrinthDetailedVersion,
    build_modrinth_client, download_and_verify_hashes, fetch_version_project_id,
    install_mod_with_channel, load_mod_manifest, mod_manifest_key, save_mod_manifest,
};
use crate::mods::{
    ModrinthFile, ModrinthVersion, select_primary_modrinth_file, sha256_hex, sha512_hex,
    supports_bundled_deostone_client,
};
use crate::ornithe::{
    OrnitheLoaderListing, ornithe_v3_loader_list_url, select_ornithe_loader_version,
};

const MODRINTH_API_BASE: &str = "https://api.modrinth.com/v2";

/// Classification bucket for an installed mod during a cross-version migration dry-run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModMigrationBucket {
    /// Matching release build exists on Modrinth for the target Minecraft version.
    ReadyRelease,
    /// Matching beta or alpha build exists on Modrinth for the target Minecraft version.
    ReadyBetaAlpha,
    /// No compatible build exists on Modrinth for the target Minecraft version (or local/unknown JAR).
    NotUpdatedYet,
    /// Deostone's own bundled client mod (`deostone-client*.jar`), handled automatically on launch.
    Managed,
}

impl ModMigrationBucket {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadyRelease => "Ready (Release)",
            Self::ReadyBetaAlpha => "Ready (Beta/Alpha)",
            Self::NotUpdatedYet => "Not Updated Yet",
            Self::Managed => "Managed",
        }
    }
}

/// Strategy for executing an instance version upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MigrationMode {
    /// Safest default: copies `saves/`, `config/`, `resourcepacks/`, `shaderpacks/`,
    /// `options.txt` (and `optionsof.txt` if present) into `<name> (<target_version>)`.
    CloneToNew,
    /// Creates an automatic backup snapshot first, then upgrades the existing instance in place.
    UpgradeInPlace,
}

/// Scanned active `.jar` file from `<instance>/mods/` prior to Modrinth batch lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedMigrationMod {
    pub filename: String,
    pub path: PathBuf,
    pub sha512: Option<String>,
    pub is_managed: bool,
}

/// Per-mod entry in a migration dry-run plan.
#[derive(Debug, Clone)]
pub struct ModMigrationEntry {
    pub filename: String,
    pub path: PathBuf,
    pub sha512: Option<String>,
    pub bucket: ModMigrationBucket,
    pub target_version: Option<ModrinthVersion>,
    pub target_file: Option<ModrinthFile>,
    pub dependencies: Vec<ModrinthDependency>,
    pub note: String,
}

/// Full dry-run compatibility report for upgrading an instance to `target_mc_version`.
#[derive(Debug, Clone)]
pub struct MigrationPlan {
    pub source_instance_id: String,
    pub source_instance_name: String,
    pub source_mc_version: String,
    pub target_mc_version: String,
    pub loader: ModLoader,
    pub entries: Vec<ModMigrationEntry>,
}

impl MigrationPlan {
    pub fn ready_release_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.bucket == ModMigrationBucket::ReadyRelease)
            .count()
    }

    pub fn ready_beta_alpha_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.bucket == ModMigrationBucket::ReadyBetaAlpha)
            .count()
    }

    pub fn not_updated_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.bucket == ModMigrationBucket::NotUpdatedYet)
            .count()
    }

    pub fn managed_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.bucket == ModMigrationBucket::Managed)
            .count()
    }

    pub fn summary_text(&self) -> String {
        let ready = self.ready_release_count();
        let beta = self.ready_beta_alpha_count();
        let not_updated = self.not_updated_count();
        let managed = self.managed_count();
        if managed > 0 {
            format!(
                "{ready} ready, {beta} beta/alpha, {not_updated} not updated yet (will be disabled), {managed} managed"
            )
        } else {
            format!(
                "{ready} ready, {beta} beta/alpha, {not_updated} not updated yet (will be disabled)"
            )
        }
    }
}

/// Result returned after executing a migration plan.
#[derive(Debug, Clone)]
pub struct MigrationResult {
    pub target_instance: InstanceMetadata,
    pub mode: MigrationMode,
    pub backup_path: Option<PathBuf>,
    pub upgraded_count: usize,
    pub dependencies_installed: usize,
    pub disabled_count: usize,
    pub managed_count: usize,
    pub warnings: Vec<String>,
}

impl MigrationResult {
    pub fn summary_text(&self) -> String {
        let verb = match self.mode {
            MigrationMode::CloneToNew => format!("Cloned & upgraded '{}'", self.target_instance.name),
            MigrationMode::UpgradeInPlace => format!("Upgraded '{}'", self.target_instance.name),
        };
        let mut parts = vec![format!("{} upgraded", self.upgraded_count)];
        if self.dependencies_installed > 0 {
            parts.push(format!("+{} deps", self.dependencies_installed));
        }
        if self.disabled_count > 0 {
            parts.push(format!("{} disabled", self.disabled_count));
        }
        format!(
            "{verb} to MC {} ({})",
            self.target_instance.mc_version,
            parts.join(", ")
        )
    }
}

/// Returns `true` if `filename` is Deostone's own managed bundled client JAR
/// (`deostone-client-*.jar` or `deostone-client-modern-*.jar`, enabled or disabled).
pub fn is_deostone_managed_client_jar(filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    let base = lower.strip_suffix(".disabled").unwrap_or(&lower);
    base.starts_with("deostone-client") && base.ends_with(".jar")
}

/// Ensures a mod filename carries the `.disabled` suffix without double-appending it.
pub fn disabled_jar_filename(filename: &str) -> String {
    if filename.to_ascii_lowercase().ends_with(".disabled") {
        filename.to_string()
    } else {
        format!("{filename}.disabled")
    }
}

/// Scans `<mods_dir>/*.jar` (skipping `.jar.disabled`, directories, and non-JAR files),
/// classifying Deostone's managed client JARs without hashing them and computing SHA-512
/// hashes for all other active mod JARs.
pub fn scan_mods_for_migration(mods_dir: &Path) -> Result<Vec<ScannedMigrationMod>> {
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut scanned = Vec::new();
    let read_dir = fs::read_dir(mods_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to read mods directory {}", mods_dir.display()),
            e,
        )
    })?;

    for entry in read_dir {
        let entry = entry.map_err(|e| {
            LaunchError::io(
                format!("failed to read entry in {}", mods_dir.display()),
                e,
            )
        })?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        if !filename.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }

        if is_deostone_managed_client_jar(&filename) {
            scanned.push(ScannedMigrationMod {
                filename,
                path,
                sha512: None,
                is_managed: true,
            });
            continue;
        }

        let bytes = fs::read(&path)
            .map_err(|e| LaunchError::io(format!("failed to read {}", path.display()), e))?;
        let hash = sha512_hex(&bytes);
        scanned.push(ScannedMigrationMod {
            filename,
            path,
            sha512: Some(hash),
            is_managed: false,
        });
    }

    scanned.sort_by(|a, b| {
        a.filename
            .to_ascii_lowercase()
            .cmp(&b.filename.to_ascii_lowercase())
    });
    Ok(scanned)
}

/// Parses Modrinth's `POST /v2/version_files/update` (SHA-512) response JSON and classifies
/// every scanned mod into `ReadyRelease`, `ReadyBetaAlpha`, `NotUpdatedYet`, or `Managed`.
pub fn parse_migration_batch_response(
    scanned: &[ScannedMigrationMod],
    response_bytes: &[u8],
    target_mc_version: &str,
    loader: &str,
) -> Result<Vec<ModMigrationEntry>> {
    let raw_map: BTreeMap<String, ModrinthDetailedVersion> =
        serde_json::from_slice(response_bytes).map_err(|e| {
            LaunchError::json("failed to parse Modrinth migration batch update response", e)
        })?;

    let normalized_map: BTreeMap<String, ModrinthDetailedVersion> = raw_map
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .collect();

    let mut entries = Vec::with_capacity(scanned.len());
    for item in scanned {
        if item.is_managed {
            entries.push(ModMigrationEntry {
                filename: item.filename.clone(),
                path: item.path.clone(),
                sha512: None,
                bucket: ModMigrationBucket::Managed,
                target_version: None,
                target_file: None,
                dependencies: Vec::new(),
                note: "Managed by Deostone (auto-synced on launch)".to_string(),
            });
            continue;
        }

        let lower_hash = item
            .sha512
            .as_deref()
            .map(|h| h.to_ascii_lowercase())
            .unwrap_or_default();

        let matched = if !lower_hash.is_empty() && !loader.is_empty() {
            normalized_map.get(&lower_hash).and_then(|detail| {
                let version = &detail.base;
                let mc_ok = version
                    .game_versions
                    .iter()
                    .any(|v| v == target_mc_version);
                let loader_ok = version
                    .loaders
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(loader));
                if !mc_ok || !loader_ok {
                    return None;
                }
                let file = select_primary_modrinth_file(&version.files)?.clone();
                Some((detail, file))
            })
        } else {
            None
        };

        if let Some((detail, file)) = matched {
            let is_release = detail.base.version_type.eq_ignore_ascii_case("release");
            let bucket = if is_release {
                ModMigrationBucket::ReadyRelease
            } else {
                ModMigrationBucket::ReadyBetaAlpha
            };
            let note = if is_release {
                format!("-> {}", detail.base.version_number)
            } else {
                format!(
                    "-> {} ({})",
                    detail.base.version_number, detail.base.version_type
                )
            };
            entries.push(ModMigrationEntry {
                filename: item.filename.clone(),
                path: item.path.clone(),
                sha512: item.sha512.clone(),
                bucket,
                target_version: Some(detail.base.clone()),
                target_file: Some(file),
                dependencies: detail.dependencies.clone(),
                note,
            });
        } else {
            entries.push(ModMigrationEntry {
                filename: item.filename.clone(),
                path: item.path.clone(),
                sha512: item.sha512.clone(),
                bucket: ModMigrationBucket::NotUpdatedYet,
                target_version: None,
                target_file: None,
                dependencies: Vec::new(),
                note: format!("No {target_mc_version} build (will be disabled)"),
            });
        }
    }

    Ok(entries)
}

/// Runs a non-destructive batch Modrinth compatibility dry-run for upgrading `instance_id`
/// to `target_mc_version`.
pub async fn plan_instance_migration(
    layout: &DataLayout,
    instance_id: &str,
    target_mc_version: &str,
) -> Result<MigrationPlan> {
    let target_mc = target_mc_version.trim();
    if target_mc.is_empty() {
        return Err(LaunchError::Other(
            "target Minecraft version cannot be empty".to_string(),
        ));
    }

    let instance = load_instance(layout, instance_id)?;
    let mods_dir = instance.mods_dir(layout);
    let scanned = scan_mods_for_migration(&mods_dir)?;

    let Some(modrinth_loader) = instance.loader.modrinth_loader() else {
        // Vanilla instance: no Modrinth loader to query.
        let entries = parse_migration_batch_response(&scanned, b"{}", target_mc, "")?;
        return Ok(MigrationPlan {
            source_instance_id: instance.id,
            source_instance_name: instance.name,
            source_mc_version: instance.mc_version,
            target_mc_version: target_mc.to_string(),
            loader: instance.loader,
            entries,
        });
    };

    let hashes: Vec<&str> = scanned
        .iter()
        .filter(|m| !m.is_managed)
        .filter_map(|m| m.sha512.as_deref())
        .collect();

    let response_bytes = if hashes.is_empty() {
        b"{}".to_vec()
    } else {
        let url = format!("{MODRINTH_API_BASE}/version_files/update");
        #[derive(Serialize)]
        struct MigrationBatchRequest<'a> {
            hashes: Vec<&'a str>,
            algorithm: &'static str,
            loaders: [&'a str; 1],
            game_versions: [&'a str; 1],
        }
        let body = MigrationBatchRequest {
            hashes,
            algorithm: "sha512",
            loaders: [modrinth_loader],
            game_versions: [target_mc],
        };

        let client = build_modrinth_client()?;
        let resp = client
            .post(&url)
            .header(reqwest::header::USER_AGENT, MODRINTH_USER_AGENT)
            .json(&body)
            .send()
            .await
            .map_err(|e| LaunchError::http(format!("POST {url} failed"), e))?
            .error_for_status()
            .map_err(|e| {
                LaunchError::http(format!("Modrinth migration check failed for {url}"), e)
            })?;

        resp.bytes()
            .await
            .map_err(|e| LaunchError::http("failed to read Modrinth migration response", e))?
            .to_vec()
    };

    let entries =
        parse_migration_batch_response(&scanned, &response_bytes, target_mc, modrinth_loader)?;

    Ok(MigrationPlan {
        source_instance_id: instance.id,
        source_instance_name: instance.name,
        source_mc_version: instance.mc_version,
        target_mc_version: target_mc.to_string(),
        loader: instance.loader,
        entries,
    })
}

/// Resolves the latest compatible loader version string for `(loader, target_mc_version)`,
/// returning `None` for Vanilla or if the loader metadata lookup is unavailable.
async fn resolve_latest_loader_version(
    client: &Client,
    loader: ModLoader,
    target_mc_version: &str,
) -> Option<String> {
    match loader {
        ModLoader::Vanilla => None,
        ModLoader::Fabric => {
            let url = fabric_v2_loader_list_url(target_mc_version);
            let resp = client.get(&url).send().await.ok()?.error_for_status().ok()?;
            let entries = resp.json::<Vec<FabricLoaderListing>>().await.ok()?;
            select_fabric_loader_version(&entries).map(String::from)
        }
        ModLoader::Quilt => {
            let url = quilt_v3_loader_list_url(target_mc_version);
            let resp = client.get(&url).send().await.ok()?.error_for_status().ok()?;
            let entries = resp.json::<Vec<FabricLoaderListing>>().await.ok()?;
            select_quilt_loader_version(&entries).map(String::from)
        }
        ModLoader::Ornithe => {
            let url = ornithe_v3_loader_list_url(target_mc_version);
            let resp = client.get(&url).send().await.ok()?.error_for_status().ok()?;
            let entries = resp.json::<Vec<OrnitheLoaderListing>>().await.ok()?;
            select_ornithe_loader_version(&entries).map(String::from)
        }
        ModLoader::NeoForge => {
            let url = neoforge_metadata_url();
            let xml = client
                .get(&url)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?
                .text()
                .await
                .ok()?;
            let versions = parse_maven_metadata_versions(&xml);
            select_latest_neoforge_version(&versions, target_mc_version).map(String::from)
        }
        ModLoader::Forge => {
            let url = forge_metadata_url();
            let xml = client
                .get(&url)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?
                .text()
                .await
                .ok()?;
            let versions = parse_maven_metadata_versions(&xml);
            select_latest_forge_version(&versions, target_mc_version).map(String::from)
        }
    }
}

/// Copies an instance's user data (`saves/`, `config/`, `resourcepacks/`, `shaderpacks/`,
/// `options.txt`, `optionsof.txt`, and any pre-existing `.jar.disabled` mods) into `dest_dir`.
fn copy_instance_user_data_for_migration(source_dir: &Path, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir.join("mods"))
        .map_err(|e| LaunchError::io(format!("failed to create {}", dest_dir.display()), e))?;

    for opt_file in ["options.txt", "optionsof.txt"] {
        let src = source_dir.join(opt_file);
        if src.is_file() {
            let dst = dest_dir.join(opt_file);
            fs::copy(&src, &dst).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", src.display(), dst.display()),
                    e,
                )
            })?;
        }
    }

    for dir_name in ["saves", "config", "resourcepacks", "shaderpacks"] {
        let src = source_dir.join(dir_name);
        if src.is_dir() {
            copy_dir_recursive(&src, &dest_dir.join(dir_name), false)?;
        }
    }

    // Preserve any already-disabled mod JARs so nothing is lost when cloning.
    let src_mods = source_dir.join("mods");
    let dst_mods = dest_dir.join("mods");
    if src_mods.is_dir() {
        if let Ok(read_dir) = fs::read_dir(&src_mods) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.to_ascii_lowercase().ends_with(".jar.disabled")
                    && !is_deostone_managed_client_jar(name)
                {
                    let dst = dst_mods.join(name);
                    fs::copy(&path, &dst).map_err(|e| {
                        LaunchError::io(
                            format!("failed to copy {} -> {}", path.display(), dst.display()),
                            e,
                        )
                    })?;
                }
            }
        }
    }

    Ok(())
}

/// Applies the `.jar.disabled` handling for a `NotUpdatedYet` mod entry according to `mode`.
/// Returns the resulting disabled file path inside `dest_mods_dir`.
pub fn disable_unmigrated_mod(
    entry: &ModMigrationEntry,
    dest_mods_dir: &Path,
    mode: MigrationMode,
) -> Result<PathBuf> {
    let disabled_name = disabled_jar_filename(&entry.filename);
    let dest = dest_mods_dir.join(&disabled_name);

    match mode {
        MigrationMode::CloneToNew => {
            fs::copy(&entry.path, &dest).map_err(|e| {
                LaunchError::io(
                    format!("failed to copy {} -> {}", entry.path.display(), dest.display()),
                    e,
                )
            })?;
        }
        MigrationMode::UpgradeInPlace => {
            if entry.path != dest && entry.path.exists() {
                if dest.exists() {
                    let _ = fs::remove_file(&dest);
                }
                fs::rename(&entry.path, &dest).map_err(|e| {
                    LaunchError::io(
                        format!(
                            "failed to disable {} -> {}",
                            entry.path.display(),
                            dest.display()
                        ),
                        e,
                    )
                })?;
            }
        }
    }

    Ok(dest)
}

/// Executes a prepared [`MigrationPlan`] in either [`MigrationMode::CloneToNew`] (default, safest)
/// or [`MigrationMode::UpgradeInPlace`] (auto-backing up first).
pub async fn execute_instance_migration(
    layout: &DataLayout,
    plan: &MigrationPlan,
    mode: MigrationMode,
) -> Result<MigrationResult> {
    let target_mc = plan.target_mc_version.trim();
    if target_mc.is_empty() {
        return Err(LaunchError::Other(
            "target Minecraft version cannot be empty".to_string(),
        ));
    }

    let source = load_instance(layout, &plan.source_instance_id)?;
    let source_dir = source.instance_dir(layout);
    let source_mods_dir = source.mods_dir(layout);
    let source_manifest = load_mod_manifest(&source_mods_dir);

    let (dest_id, dest_name, dest_dir, backup_path) = match mode {
        MigrationMode::CloneToNew => {
            let new_name = format!("{} ({})", source.name, target_mc);
            let new_id = allocate_unique_instance_id(layout, &new_name);
            let new_dir = layout.instance_dir(&new_id);
            copy_instance_user_data_for_migration(&source_dir, &new_dir)?;
            (new_id, new_name, new_dir, None)
        }
        MigrationMode::UpgradeInPlace => {
            let backup = create_backup_in_layout(layout, &source.id, true)?;
            fs::create_dir_all(&source_mods_dir).map_err(|e| {
                LaunchError::io(
                    format!("failed to create {}", source_mods_dir.display()),
                    e,
                )
            })?;
            (
                source.id.clone(),
                source.name.clone(),
                source_dir.clone(),
                Some(backup),
            )
        }
    };

    let dest_mods_dir = dest_dir.join("mods");
    let client = build_modrinth_client()?;

    let mut dest_manifest = match mode {
        MigrationMode::CloneToNew => crate::mod_manager::ModManifest::default(),
        MigrationMode::UpgradeInPlace => source_manifest.clone(),
    };

    let mut upgraded_count = 0usize;
    let mut disabled_count = 0usize;
    let mut managed_count = 0usize;
    let mut warnings = Vec::new();
    let mut required_deps: Vec<ModrinthDependency> = Vec::new();

    for entry in &plan.entries {
        match entry.bucket {
            ModMigrationBucket::Managed => {
                managed_count += 1;
                if mode == MigrationMode::UpgradeInPlace {
                    if entry.path.exists() {
                        let _ = fs::remove_file(&entry.path);
                    }
                    dest_manifest.entries.remove(&mod_manifest_key(&entry.filename));
                }
            }
            ModMigrationBucket::ReadyRelease | ModMigrationBucket::ReadyBetaAlpha => {
                let Some(ref target_ver) = entry.target_version else {
                    continue;
                };
                let Some(ref target_file) = entry.target_file else {
                    continue;
                };

                let bytes =
                    download_and_verify_hashes(&client, target_file, &dest_mods_dir).await?;
                let dest_path = dest_mods_dir.join(&target_file.filename);
                write_atomic(&dest_path, &bytes).await?;

                if mode == MigrationMode::UpgradeInPlace
                    && entry.path != dest_path
                    && entry.path.exists()
                {
                    let _ = fs::remove_file(&entry.path);
                }

                let old_key = mod_manifest_key(&entry.filename);
                let prev_entry = source_manifest.entries.get(&old_key);
                if mode == MigrationMode::UpgradeInPlace {
                    dest_manifest.entries.remove(&old_key);
                }

                let resolved_project_id = if !target_ver.project_id.trim().is_empty() {
                    target_ver.project_id.clone()
                } else {
                    prev_entry
                        .map(|e| e.project_id.clone())
                        .unwrap_or_default()
                };

                let new_entry = ModManifestEntry {
                    filename: target_file.filename.clone(),
                    project_id: resolved_project_id,
                    slug: prev_entry.and_then(|e| e.slug.clone()),
                    version_id: target_ver.id.clone(),
                    version_number: target_ver.version_number.clone(),
                    version_type: target_ver.version_type.clone(),
                    sha512: Some(
                        target_file
                            .hashes
                            .get("sha512")
                            .cloned()
                            .unwrap_or_else(|| sha512_hex(&bytes)),
                    ),
                    sha256: sha256_hex(&bytes),
                    sha1: Some(
                        target_file
                            .hashes
                            .get("sha1")
                            .cloned()
                            .unwrap_or_else(|| sha1_hex(&bytes)),
                    ),
                    source: Some("modrinth".to_string()),
                    curseforge_mod_id: None,
                    curseforge_file_id: None,
                    origin: prev_entry.and_then(|e| e.origin).or(Some(ModOrigin::Personal)),
                    download_url: Some(target_file.url.clone()),
                    client_side: prev_entry.and_then(|e| e.client_side.clone()),
                    server_side: prev_entry.and_then(|e| e.server_side.clone()),
                };
                dest_manifest
                    .entries
                    .insert(mod_manifest_key(&target_file.filename), new_entry);

                for dep in &entry.dependencies {
                    if dep.dependency_type.eq_ignore_ascii_case("required") {
                        required_deps.push(dep.clone());
                    }
                }
                upgraded_count += 1;
            }
            ModMigrationBucket::NotUpdatedYet => {
                disable_unmigrated_mod(entry, &dest_mods_dir, mode)?;
                let old_key = mod_manifest_key(&entry.filename);
                if let Some(prev) = source_manifest.entries.get(&old_key) {
                    dest_manifest.entries.insert(old_key, prev.clone());
                }
                disabled_count += 1;
            }
        }
    }

    save_mod_manifest(&dest_mods_dir, &dest_manifest)?;

    // Resolve any newly required Modrinth dependencies via the Milestone 37 recursive resolver.
    let mut dependencies_installed = 0usize;
    if let Some(modrinth_loader) = source.loader.modrinth_loader() {
        let mut attempted_deps: HashSet<String> = HashSet::new();
        for dep in required_deps {
            let dep_pid = match (&dep.project_id, &dep.version_id) {
                (Some(pid), _) if !pid.trim().is_empty() => Some(pid.clone()),
                (_, Some(vid)) if !vid.trim().is_empty() => {
                    fetch_version_project_id(&client, vid).await.ok().flatten()
                }
                _ => None,
            };
            let Some(dep_pid) = dep_pid else {
                continue;
            };
            if !attempted_deps.insert(dep_pid.to_ascii_lowercase()) {
                continue;
            }

            let current_manifest = load_mod_manifest(&dest_mods_dir);
            let already_present = current_manifest.entries.values().any(|e| {
                e.project_id.eq_ignore_ascii_case(&dep_pid)
                    || e.slug
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&dep_pid))
            });
            if already_present {
                continue;
            }

            match install_mod_with_channel(
                &dest_mods_dir,
                &dep_pid,
                target_mc,
                modrinth_loader,
                source.update_channel,
            )
            .await
            {
                Ok(outcome) => {
                    dependencies_installed += outcome.installed_files.len();
                }
                Err(err) => {
                    warnings.push(format!(
                        "Could not auto-install required dependency '{dep_pid}': {err}"
                    ));
                }
            }
        }
    }

    // Resolve latest loader version for the target MC version (or None for Vanilla / fallback).
    let resolved_loader_version =
        resolve_latest_loader_version(&client, source.loader, target_mc).await;

    let updated_meta = InstanceMetadata {
        id: dest_id,
        name: dest_name,
        mc_version: target_mc.to_string(),
        loader: source.loader,
        loader_version: resolved_loader_version,
        profile_preset: source.profile_preset,
        force_opengl: source.force_opengl,
        graphics_api_override: source.graphics_api_override,
        quick_play_server: source.quick_play_server,
        playtime_secs: match mode {
            MigrationMode::CloneToNew => 0,
            MigrationMode::UpgradeInPlace => source.playtime_secs,
        },
        locked_mods: source.locked_mods,
        update_channel: source.update_channel,
        bundle_deostone_client: source.bundle_deostone_client
            && supports_bundled_deostone_client(target_mc, source.loader),
        compact_object_headers: source.compact_object_headers,
        force_x11: source.force_x11,
        alsoft_driver: source.alsoft_driver,
        gpu_preference: source.gpu_preference,
        hardware_tuned: false,
        sync_opt_out: source.sync_opt_out,
        use_shared_pools: source.use_shared_pools,
        heap_override_mb: source.heap_override_mb,
        auto_backup_worlds: source.auto_backup_worlds,
        max_backups_per_world: source.max_backups_per_world,
        max_backup_bytes: source.max_backup_bytes,
        skin_id: source.skin_id,
        cape_id: source.cape_id,
        remote_pack_url: source.remote_pack_url,
        last_synced_pack_version: source.last_synced_pack_version,
        created_at: match mode {
            MigrationMode::CloneToNew => current_utc_iso8601(),
            MigrationMode::UpgradeInPlace => source.created_at,
        },
    };
    save_instance_metadata(&dest_dir, &updated_meta)?;

    Ok(MigrationResult {
        target_instance: updated_meta,
        mode,
        backup_path,
        upgraded_count,
        dependencies_installed,
        disabled_count,
        managed_count,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instances::{create_instance, list_instances};
    use crate::launcher::LaunchProfileKind;

    fn temp_layout(label: &str) -> DataLayout {
        let root = std::env::temp_dir().join(format!(
            "deostone-migrator-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        DataLayout::resolve(Some(root)).unwrap()
    }

    #[test]
    fn detects_deostone_managed_client_jars() {
        assert!(is_deostone_managed_client_jar("deostone-client-0.1.0.jar"));
        assert!(is_deostone_managed_client_jar(
            "deostone-client-modern-0.1.0+mc26.4.jar"
        ));
        assert!(is_deostone_managed_client_jar(
            "deostone-client-modern-0.1.0.jar.disabled"
        ));
        assert!(!is_deostone_managed_client_jar("sodium-fabric-0.9.0.jar"));
        assert!(!is_deostone_managed_client_jar("fabric-api-0.169.3.jar"));
    }

    #[test]
    fn disabled_jar_filename_is_idempotent() {
        assert_eq!(
            disabled_jar_filename("lithium-0.15.jar"),
            "lithium-0.15.jar.disabled"
        );
        assert_eq!(
            disabled_jar_filename("lithium-0.15.jar.disabled"),
            "lithium-0.15.jar.disabled"
        );
    }

    #[test]
    fn parses_batch_update_response_into_buckets() {
        let scanned = vec![
            ScannedMigrationMod {
                filename: "deostone-client-modern-0.1.0+mc26.3.jar".into(),
                path: PathBuf::from("mods/deostone-client-modern-0.1.0+mc26.3.jar"),
                sha512: None,
                is_managed: true,
            },
            ScannedMigrationMod {
                filename: "sodium-0.9.0+mc26.3.jar".into(),
                path: PathBuf::from("mods/sodium-0.9.0+mc26.3.jar"),
                sha512: Some("aaaa1111".into()),
                is_managed: false,
            },
            ScannedMigrationMod {
                filename: "iris-1.12.0+mc26.3.jar".into(),
                path: PathBuf::from("mods/iris-1.12.0+mc26.3.jar"),
                sha512: Some("bbbb2222".into()),
                is_managed: false,
            },
            ScannedMigrationMod {
                filename: "old-local-mod.jar".into(),
                path: PathBuf::from("mods/old-local-mod.jar"),
                sha512: Some("cccc3333".into()),
                is_managed: false,
            },
            ScannedMigrationMod {
                filename: "wrong-loader-mod.jar".into(),
                path: PathBuf::from("mods/wrong-loader-mod.jar"),
                sha512: Some("dddd4444".into()),
                is_managed: false,
            },
        ];

        let response_json = br#"{
            "aaaa1111": {
                "id": "ver-sod-264",
                "project_id": "AANobbMI",
                "version_number": "0.9.1+mc26.4",
                "version_type": "release",
                "game_versions": ["26.4"],
                "loaders": ["fabric"],
                "dependencies": [
                    { "project_id": "P7dR8mSH", "dependency_type": "required" }
                ],
                "files": [
                    {
                        "url": "https://cdn.modrinth.com/sodium-0.9.1.jar",
                        "filename": "sodium-0.9.1+mc26.4.jar",
                        "primary": true,
                        "hashes": { "sha512": "deadbeef" }
                    }
                ]
            },
            "BBBB2222": {
                "id": "ver-iris-264-beta",
                "project_id": "YL57xq9U",
                "version_number": "1.12.1-beta.1+mc26.4",
                "version_type": "beta",
                "game_versions": ["26.4"],
                "loaders": ["fabric"],
                "dependencies": [],
                "files": [
                    {
                        "url": "https://cdn.modrinth.com/iris-1.12.1-beta.1.jar",
                        "filename": "iris-1.12.1-beta.1+mc26.4.jar",
                        "primary": true,
                        "hashes": { "sha512": "cafebabe" }
                    }
                ]
            },
            "dddd4444": {
                "id": "ver-wrong-loader",
                "project_id": "ZZZZZZZZ",
                "version_number": "1.0.0",
                "version_type": "release",
                "game_versions": ["26.4"],
                "loaders": ["neoforge"],
                "dependencies": [],
                "files": [
                    {
                        "url": "https://cdn.modrinth.com/wrong.jar",
                        "filename": "wrong-1.0.0.jar",
                        "primary": true,
                        "hashes": { "sha512": "12345678" }
                    }
                ]
            }
        }"#;

        let entries =
            parse_migration_batch_response(&scanned, response_json, "26.4", "fabric").unwrap();
        assert_eq!(entries.len(), 5);

        assert_eq!(entries[0].bucket, ModMigrationBucket::Managed);
        assert_eq!(entries[1].bucket, ModMigrationBucket::ReadyRelease);
        assert_eq!(entries[1].dependencies.len(), 1);
        assert_eq!(
            entries[1].target_file.as_ref().unwrap().filename,
            "sodium-0.9.1+mc26.4.jar"
        );
        assert_eq!(entries[2].bucket, ModMigrationBucket::ReadyBetaAlpha);
        assert_eq!(entries[3].bucket, ModMigrationBucket::NotUpdatedYet);
        assert_eq!(entries[4].bucket, ModMigrationBucket::NotUpdatedYet);

        let plan = MigrationPlan {
            source_instance_id: "mc-263".into(),
            source_instance_name: "MC 26.3".into(),
            source_mc_version: "26.3".into(),
            target_mc_version: "26.4".into(),
            loader: ModLoader::Fabric,
            entries,
        };
        assert_eq!(plan.ready_release_count(), 1);
        assert_eq!(plan.ready_beta_alpha_count(), 1);
        assert_eq!(plan.not_updated_count(), 2);
        assert_eq!(plan.managed_count(), 1);
        assert!(plan
            .summary_text()
            .contains("1 ready, 1 beta/alpha, 2 not updated yet (will be disabled)"));
    }

    #[test]
    fn disable_unmigrated_mod_handles_clone_and_in_place() {
        let layout = temp_layout("disable");
        let src_mods = layout.root.join("src-mods");
        let dst_mods = layout.root.join("dst-mods");
        fs::create_dir_all(&src_mods).unwrap();
        fs::create_dir_all(&dst_mods).unwrap();

        let src_jar = src_mods.join("custom-mod.jar");
        fs::write(&src_jar, b"jar-bytes").unwrap();

        let entry = ModMigrationEntry {
            filename: "custom-mod.jar".into(),
            path: src_jar.clone(),
            sha512: Some("abcd".into()),
            bucket: ModMigrationBucket::NotUpdatedYet,
            target_version: None,
            target_file: None,
            dependencies: Vec::new(),
            note: "No build".into(),
        };

        // Clone mode copies to .jar.disabled and leaves source intact.
        let cloned_disabled =
            disable_unmigrated_mod(&entry, &dst_mods, MigrationMode::CloneToNew).unwrap();
        assert_eq!(
            cloned_disabled.file_name().unwrap().to_str().unwrap(),
            "custom-mod.jar.disabled"
        );
        assert!(cloned_disabled.is_file());
        assert!(src_jar.is_file());

        // In-place mode renames source to .jar.disabled.
        let in_place_disabled =
            disable_unmigrated_mod(&entry, &src_mods, MigrationMode::UpgradeInPlace).unwrap();
        assert_eq!(
            in_place_disabled.file_name().unwrap().to_str().unwrap(),
            "custom-mod.jar.disabled"
        );
        assert!(in_place_disabled.is_file());
        assert!(!src_jar.exists());

        let _ = fs::remove_dir_all(&layout.root);
    }

    #[test]
    fn execute_clone_and_in_place_migration_without_network() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
        let layout = temp_layout("exec-offline");
        let src = create_instance(
            &layout,
            "Survival 26.3",
            "26.3",
            ModLoader::Vanilla,
            LaunchProfileKind::Performance,
        )
        .unwrap();
        let src_dir = src.instance_dir(&layout);
        fs::create_dir_all(src_dir.join("saves/MyWorld")).unwrap();
        fs::create_dir_all(src_dir.join("config")).unwrap();
        fs::create_dir_all(src_dir.join("resourcepacks")).unwrap();
        fs::create_dir_all(src_dir.join("shaderpacks")).unwrap();
        fs::write(src_dir.join("saves/MyWorld/level.dat"), b"world").unwrap();
        fs::write(src_dir.join("config/test.toml"), b"k = 1").unwrap();
        fs::write(src_dir.join("resourcepacks/pack.zip"), b"pack").unwrap();
        fs::write(src_dir.join("shaderpacks/shader.zip"), b"shader").unwrap();
        fs::write(src_dir.join("options.txt"), b"fov:0.5\n").unwrap();
        fs::write(src_dir.join("mods/unported.jar"), b"old-mod").unwrap();
        fs::write(
            src_dir.join("mods/deostone-client-modern-0.1.0+mc26.3.jar"),
            b"managed",
        )
        .unwrap();

        let plan = plan_instance_migration(&layout, &src.id, "26.4")
            .await
            .unwrap();
        assert_eq!(plan.managed_count(), 1);
        assert_eq!(plan.not_updated_count(), 1);

        // CloneToNew
        let cloned = execute_instance_migration(&layout, &plan, MigrationMode::CloneToNew)
            .await
            .unwrap();
        assert_eq!(cloned.target_instance.name, "Survival 26.3 (26.4)");
        assert_eq!(cloned.target_instance.mc_version, "26.4");
        assert_eq!(cloned.disabled_count, 1);
        assert_eq!(cloned.managed_count, 1);
        let cloned_dir = cloned.target_instance.instance_dir(&layout);
        assert!(cloned_dir.join("saves/MyWorld/level.dat").is_file());
        assert!(cloned_dir.join("config/test.toml").is_file());
        assert!(cloned_dir.join("resourcepacks/pack.zip").is_file());
        assert!(cloned_dir.join("shaderpacks/shader.zip").is_file());
        assert!(cloned_dir.join("options.txt").is_file());
        assert!(cloned_dir.join("mods/unported.jar.disabled").is_file());
        assert!(!cloned_dir
            .join("mods/deostone-client-modern-0.1.0+mc26.3.jar")
            .exists());
        let instances = list_instances(&layout).unwrap();
        assert!(instances.iter().any(|i| i.id == src.id));
        assert!(instances.iter().any(|i| i.id == cloned.target_instance.id));

        // UpgradeInPlace on source
        let in_place = execute_instance_migration(&layout, &plan, MigrationMode::UpgradeInPlace)
            .await
            .unwrap();
        assert!(in_place.backup_path.as_ref().is_some_and(|p| p.is_file()));
        assert_eq!(in_place.target_instance.id, src.id);
        assert_eq!(in_place.target_instance.mc_version, "26.4");
        assert!(src_dir.join("mods/unported.jar.disabled").is_file());
        assert!(!src_dir.join("mods/unported.jar").exists());
        assert!(!src_dir
            .join("mods/deostone-client-modern-0.1.0+mc26.3.jar")
            .exists());

        let _ = fs::remove_dir_all(&layout.root);
        });
    }
}
