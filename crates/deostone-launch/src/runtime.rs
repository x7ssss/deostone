use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use reqwest::Client;
use tar::Archive;
use zip::ZipArchive;

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};
use crate::instances::ModLoader;
use crate::java::{JavaRuntime, probe_java_major_version, resolve_java};
use crate::progress::{LaunchProgress, ProgressCallback, emit_progress};

pub const TEMURIN_LTS_MAJOR: u32 = 25;

/// Determines the target JDK major version based on Mojang's `javaVersion.majorVersion`,
/// Minecraft version, and loader (`Temurin 25 LTS` for Ornithe 1.8.9 & 26.1+, `Temurin 21 LTS`
/// for 1.20.5-1.21.11, `Temurin 17 LTS` for 1.18-1.20.4, `Temurin 8` for legacy Vanilla).
pub fn select_required_java_major(
    mojang_java_major: Option<u32>,
    mc_version: &str,
    loader: ModLoader,
) -> u32 {
    if loader == ModLoader::Ornithe {
        return TEMURIN_LTS_MAJOR;
    }
    if loader == ModLoader::Forge {
        let core = mc_version.trim().split(['-', '+']).next().unwrap_or("");
        let mut parts = core.split('.');
        if let (Some(Ok(1)), Some(Ok(minor))) = (
            parts.next().map(str::parse::<u32>),
            parts.next().map(str::parse::<u32>),
        ) {
            if (7..=16).contains(&minor) {
                return 8;
            }
        }
    }
    if let Some(major) = mojang_java_major {
        return match major {
            0..=8 => 8,
            9..=17 => 17,
            18..=21 => 21,
            _ => TEMURIN_LTS_MAJOR,
        };
    }
    let trimmed = mc_version.trim();
    if trimmed.starts_with("26.") {
        TEMURIN_LTS_MAJOR
    } else if trimmed.starts_with("1.21") {
        21
    } else {
        8
    }
}

/// Maps Rust target OS/arch names to Adoptium v3 API `{os}/{arch}` path segments.
pub fn map_adoptium_target(
    target_os: &str,
    target_arch: &str,
) -> Option<(&'static str, &'static str)> {
    let os = match target_os {
        "windows" => "windows",
        "linux" => "linux",
        "macos" => "mac",
        _ => return None,
    };
    let arch = match target_arch {
        "x86_64" => "x64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    Some((os, arch))
}

/// Builds the Adoptium v3 latest GA binary download URL for the requested JDK major, OS, and arch.
pub fn adoptium_temurin_url(major: u32, os: &str, arch: &str) -> String {
    format!(
        "https://api.adoptium.net/v3/binary/latest/{major}/ga/{os}/{arch}/jdk/hotspot/normal/eclipse"
    )
}

/// Resolves an existing Java runtime or provisions portable Eclipse Temurin 25 LTS
/// under `<data_dir>/runtimes/temurin-25/`.
pub async fn ensure_java_runtime(
    layout: &DataLayout,
    java_override: Option<&Path>,
    require_jdk25: bool,
    progress: Option<&ProgressCallback>,
) -> Result<JavaRuntime> {
    if require_jdk25 {
        return ensure_java_runtime_for_major(layout, java_override, TEMURIN_LTS_MAJOR, progress)
            .await;
    }
    if let Some(path) = java_override {
        return resolve_java(Some(path));
    }
    if let Ok(local) = resolve_java(None) {
        return Ok(local);
    }
    ensure_java_runtime_for_major(layout, None, TEMURIN_LTS_MAJOR, progress).await
}

/// Resolves an existing Java runtime matching `target_major` or provisions Eclipse Temurin
/// `target_major` LTS under `<data_dir>/runtimes/temurin-{major}/`.
pub async fn ensure_java_runtime_for_major(
    layout: &DataLayout,
    java_override: Option<&Path>,
    target_major: u32,
    progress: Option<&ProgressCallback>,
) -> Result<JavaRuntime> {
    if let Some(path) = java_override {
        return resolve_java(Some(path));
    }

    let lts_major = match target_major {
        0..=8 => 8,
        9..=17 => 17,
        18..=21 => 21,
        _ => TEMURIN_LTS_MAJOR,
    };

    let matches_target = |detected: u32| -> bool {
        if lts_major >= TEMURIN_LTS_MAJOR {
            detected >= TEMURIN_LTS_MAJOR
        } else {
            detected == lts_major
        }
    };

    if let Ok(local) = resolve_java(None) {
        if matches_target(local.major_version) {
            return Ok(local);
        }
    }

    let runtime_dir = layout.root.join("runtimes").join(format!("temurin-{lts_major}"));
    if let Some(cached_bin) = find_runtime_java_bin(&runtime_dir) {
        if let Ok(major_version) = probe_java_major_version(&cached_bin) {
            if matches_target(major_version) {
                return Ok(JavaRuntime {
                    executable: cached_bin,
                    major_version,
                });
            }
        }
    }

    provision_temurin(&runtime_dir, lts_major, progress).await
}

async fn provision_temurin(
    runtime_dir: &Path,
    major: u32,
    progress: Option<&ProgressCallback>,
) -> Result<JavaRuntime> {
    let (os, arch) = map_adoptium_target(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| {
            LaunchError::JavaNotFound(format!(
                "unsupported platform for Temurin {major} provisioning: {}/{}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;

    let url = adoptium_temurin_url(major, os, arch);
    emit_progress(
        progress,
        LaunchProgress::ResolvingManifest {
            stage: format!("temurin-{major}"),
        },
    );

    let client = Client::builder()
        .user_agent(concat!("deostone/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| LaunchError::http("failed to build HTTP client", e))?;

    let mut resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| LaunchError::http(format!("GET {url} failed"), e))?
        .error_for_status()
        .map_err(|e| LaunchError::http(format!("HTTP error for {url}"), e))?;

    let total = resp.content_length();
    let runtimes_parent = runtime_dir
        .parent()
        .ok_or_else(|| LaunchError::Other("invalid runtime directory".to_string()))?;
    fs::create_dir_all(runtimes_parent).map_err(|e| {
        LaunchError::io(
            format!("failed to create directory {}", runtimes_parent.display()),
            e,
        )
    })?;

    let ext = if os == "windows" { "zip" } else { "tar.gz" };
    let archive_path = runtimes_parent.join(format!("temurin-{major}.{ext}.part"));
    let mut downloaded = 0u64;
    let mut last_reported = 0u64;

    {
        let mut out = File::create(&archive_path).map_err(|e| {
            LaunchError::io(format!("failed to create {}", archive_path.display()), e)
        })?;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| LaunchError::http(format!("failed reading Temurin archive from {url}"), e))?
        {
            out.write_all(&chunk).map_err(|e| {
                LaunchError::io(format!("failed writing {}", archive_path.display()), e)
            })?;
            downloaded += chunk.len() as u64;
            if downloaded - last_reported >= 256 * 1024 || total == Some(downloaded) {
                last_reported = downloaded;
                emit_progress(
                    progress,
                    LaunchProgress::DownloadingRuntime {
                        bytes: downloaded,
                        total,
                    },
                );
            }
        }
        out.flush().map_err(|e| {
            LaunchError::io(format!("failed flushing {}", archive_path.display()), e)
        })?;
    }

    emit_progress(
        progress,
        LaunchProgress::DownloadingRuntime {
            bytes: downloaded,
            total: total.or(Some(downloaded)),
        },
    );

    let staging_dir = runtimes_parent.join(format!("temurin-{major}.extracting"));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir).map_err(|e| {
        LaunchError::io(format!("failed to create {}", staging_dir.display()), e)
    })?;

    if os == "windows" {
        extract_zip_runtime(&archive_path, &staging_dir)?;
    } else {
        extract_targz_runtime(&archive_path, &staging_dir)?;
    }
    let _ = fs::remove_file(&archive_path);

    if runtime_dir.exists() {
        fs::remove_dir_all(runtime_dir).map_err(|e| {
            LaunchError::io(
                format!("failed to replace {}", runtime_dir.display()),
                e,
            )
        })?;
    }
    fs::rename(&staging_dir, runtime_dir).map_err(|e| {
        LaunchError::io(
            format!("failed to finalize {}", runtime_dir.display()),
            e,
        )
    })?;

    let java_bin = find_runtime_java_bin(runtime_dir).ok_or_else(|| {
        LaunchError::JavaNotFound(format!(
            "extracted Temurin {major} archive under {} did not contain bin/javaw.exe or bin/java",
            runtime_dir.display()
        ))
    })?;

    let major_version = probe_java_major_version(&java_bin).unwrap_or(major);
    Ok(JavaRuntime {
        executable: java_bin,
        major_version,
    })
}

/// Locates `bin/javaw.exe` (Windows) or `bin/java` (Unix) inside an extracted Temurin folder.
pub fn find_runtime_java_bin(runtime_dir: &Path) -> Option<PathBuf> {
    let rel_candidates: &[&str] = if cfg!(windows) {
        &["bin/javaw.exe", "bin/java.exe"]
    } else {
        &["bin/java"]
    };

    for rel in rel_candidates {
        let direct = runtime_dir.join(rel);
        if direct.is_file() {
            return Some(direct);
        }
    }

    let entries = fs::read_dir(runtime_dir).ok()?;
    for entry in entries.flatten() {
        let sub = entry.path();
        if !sub.is_dir() {
            continue;
        }
        for rel in rel_candidates {
            let direct_sub = sub.join(rel);
            if direct_sub.is_file() {
                return Some(direct_sub);
            }
            let mac_sub = sub.join("Contents").join("Home").join(rel);
            if mac_sub.is_file() {
                return Some(mac_sub);
            }
        }
    }

    None
}

fn extract_zip_runtime(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path).map_err(|e| {
        LaunchError::io(format!("failed to open {}", archive_path.display()), e)
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: archive_path.to_path_buf(),
        source: e,
    })?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| LaunchError::Zip {
            path: archive_path.to_path_buf(),
            source: e,
        })?;
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest_dir.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| {
                LaunchError::io(format!("failed to create {}", out_path.display()), e)
            })?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
        let mut out_file = File::create(&out_path).map_err(|e| {
            LaunchError::io(format!("failed to create {}", out_path.display()), e)
        })?;
        io::copy(&mut entry, &mut out_file).map_err(|e| {
            LaunchError::io(format!("failed to extract {}", out_path.display()), e)
        })?;
    }

    Ok(())
}

fn extract_targz_runtime(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(archive_path).map_err(|e| {
        LaunchError::io(format!("failed to open {}", archive_path.display()), e)
    })?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    let entries = archive.entries().map_err(|e| {
        LaunchError::io(format!("failed to read tar {}", archive_path.display()), e)
    })?;

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| {
            LaunchError::io(format!("corrupt tar entry in {}", archive_path.display()), e)
        })?;
        let rel = entry
            .path()
            .map_err(|e| LaunchError::io("invalid tar entry path", e))?
            .into_owned();
        if !is_safe_relative_path(&rel) {
            continue;
        }
        let out_path = dest_dir.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LaunchError::io(format!("failed to create {}", parent.display()), e)
            })?;
        }
        entry.unpack(&out_path).map_err(|e| {
            LaunchError::io(format!("failed to unpack {}", out_path.display()), e)
        })?;
    }

    Ok(())
}

fn is_safe_relative_path(path: &Path) -> bool {
    !path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
}
