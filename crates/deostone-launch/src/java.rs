use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::downloader::DataLayout;
use crate::error::{LaunchError, Result};

/// Detected Java executable and parsed JDK major version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRuntime {
    pub executable: PathBuf,
    pub major_version: u32,
}

/// Resolves a Java executable (from `--java`, `JAVA_HOME`, or `PATH`) and its major version.
pub fn resolve_java(override_path: Option<&Path>) -> Result<JavaRuntime> {
    if let Some(path) = override_path {
        let major_version = probe_java_major_version(path)?;
        return Ok(JavaRuntime {
            executable: path.to_path_buf(),
            major_version,
        });
    }

    for candidate in discover_java_candidates() {
        if let Ok(major_version) = probe_java_major_version(&candidate) {
            return Ok(JavaRuntime {
                executable: candidate,
                major_version,
            });
        }
    }

    Err(LaunchError::JavaNotFound(
        "could not find a working java/javaw binary in JAVA_HOME or PATH (pass --java <path>)"
            .to_string(),
    ))
}

fn discover_java_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let names: &[&str] = if cfg!(windows) {
        &["java.exe", "javaw.exe"]
    } else {
        &["java", "javaw"]
    };

    if let Some(java_home) = env::var_os("JAVA_HOME") {
        let bin = PathBuf::from(java_home).join("bin");
        for name in names {
            let p = bin.join(name);
            if p.is_file() {
                candidates.push(p);
            }
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for name in names {
                let p = dir.join(name);
                if p.is_file() && !candidates.contains(&p) {
                    candidates.push(p);
                }
            }
        }
    }

    candidates
}

fn resolve_console_java_bin(executable: &Path) -> PathBuf {
    // On Windows, `javaw.exe -version` does not write to stderr; use sibling `java.exe` if present.
    if cfg!(windows)
        && executable
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("javaw"))
    {
        let sibling = executable.with_file_name("java.exe");
        if sibling.is_file() {
            return sibling;
        }
    }
    executable.to_path_buf()
}

pub fn probe_java_major_version(executable: &Path) -> Result<u32> {
    let probe_bin = resolve_console_java_bin(executable);

    let output = Command::new(&probe_bin)
        .arg("-version")
        .output()
        .map_err(|e| {
            LaunchError::JavaNotFound(format!("failed to execute {}: {e}", probe_bin.display()))
        })?;

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    parse_java_major_version(&combined).ok_or_else(|| {
        LaunchError::JavaNotFound(format!(
            "unable to parse JDK major version from `{} -version` output",
            probe_bin.display()
        ))
    })
}

/// Parses the JDK major version from `java -version` output.
///
/// Handles both legacy `1.8.0_401` (`8`) and modern `17.0.10`, `21.0.5`, `25`, `25-ea`.
pub fn parse_java_major_version(version_output: &str) -> Option<u32> {
    for line in version_output.lines() {
        let Some(start) = line.find('"') else {
            continue;
        };
        let rest = &line[start + 1..];
        let Some(end) = rest.find('"') else {
            continue;
        };
        let ver_str = &rest[..end];
        if let Some(major) = parse_version_token(ver_str) {
            return Some(major);
        }
    }
    None
}

fn parse_version_token(token: &str) -> Option<u32> {
    let trimmed = token.trim();
    if let Some(after_one_dot) = trimmed.strip_prefix("1.") {
        let digits: String = after_one_dot
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        return digits.parse::<u32>().ok();
    }

    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// Persisted JVM flag compatibility cache stored at `<data_dir>/runtimes/flag_cache.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvmFlagCache {
    #[serde(default)]
    pub entries: BTreeMap<String, bool>,
}

/// Returns `<data_dir>/runtimes/flag_cache.json`.
pub fn flag_cache_path(layout: &DataLayout) -> PathBuf {
    layout.runtimes_dir().join("flag_cache.json")
}

/// Extracts `-XX:+UseCompactObjectHeaders` alongside `-XX:+UseZGC` or
/// `-XX:+UseShenandoahGC -XX:ShenandoahGCMode=generational` when present in `flags`.
pub fn extract_probed_gc_header_flags(flags: &[String]) -> Option<Vec<String>> {
    let has_compact = flags.iter().any(|f| f == "-XX:+UseCompactObjectHeaders");
    if !has_compact {
        return None;
    }
    if flags.iter().any(|f| f == "-XX:+UseZGC") {
        return Some(vec![
            "-XX:+UseCompactObjectHeaders".to_string(),
            "-XX:+UseZGC".to_string(),
        ]);
    }
    if flags.iter().any(|f| f == "-XX:+UseShenandoahGC")
        && flags
            .iter()
            .any(|f| f == "-XX:ShenandoahGCMode=generational")
    {
        return Some(vec![
            "-XX:+UseCompactObjectHeaders".to_string(),
            "-XX:+UseShenandoahGC".to_string(),
            "-XX:ShenandoahGCMode=generational".to_string(),
        ]);
    }
    None
}

/// Returns `true` only if `java <flags> -version` exited 0 and emitted no
/// unsupported/warning diagnostics on stderr or stdout.
pub fn is_jvm_flag_output_supported(exit_success: bool, stdout: &str, stderr: &str) -> bool {
    if !exit_success {
        return false;
    }
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    let bad_markers = [
        "unrecognized vm option",
        "did you mean",
        "error:",
        "warning:",
        "not supported",
        "cannot be used",
        "incompatible",
        "improperly specified",
        "unknown option",
    ];
    !bad_markers.iter().any(|m| combined.contains(m))
}

/// Strips `-XX:+UseCompactObjectHeaders` when `supported` is `false`.
pub fn strip_compact_object_headers_if_unsupported(
    flags: Vec<String>,
    supported: bool,
) -> Vec<String> {
    if supported {
        return flags;
    }
    flags
        .into_iter()
        .filter(|f| f != "-XX:+UseCompactObjectHeaders")
        .collect()
}

pub fn load_jvm_flag_cache(layout: &DataLayout) -> JvmFlagCache {
    let path = flag_cache_path(layout);
    let Ok(bytes) = fs::read(&path) else {
        return JvmFlagCache::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_jvm_flag_cache(layout: &DataLayout, cache: &JvmFlagCache) {
    let path = flag_cache_path(layout);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(cache) {
        let tmp = path.with_extension("json.part");
        if fs::write(&tmp, bytes).is_ok() {
            if path.exists() {
                let _ = fs::remove_file(&path);
            }
            let _ = fs::rename(&tmp, &path);
        }
    }
}

/// Runs a one-time cached `java <flags> -version` check per installed runtime
/// before emitting `-XX:+UseCompactObjectHeaders` alongside ZGC or Generational
/// Shenandoah, stripping `-XX:+UseCompactObjectHeaders` if unsupported.
pub fn filter_supported_jvm_flags_cached(
    layout: &DataLayout,
    java_bin: &Path,
    flags: Vec<String>,
) -> Vec<String> {
    let Some(probe_flags) = extract_probed_gc_header_flags(&flags) else {
        return flags;
    };

    let console_bin = resolve_console_java_bin(java_bin);
    let cache_key = format!("{}::{}", console_bin.display(), probe_flags.join(" "));

    let mut cache = load_jvm_flag_cache(layout);
    if let Some(&supported) = cache.entries.get(&cache_key) {
        return strip_compact_object_headers_if_unsupported(flags, supported);
    }

    let supported = match Command::new(&console_bin)
        .args(&probe_flags)
        .arg("-version")
        .output()
    {
        Ok(out) => is_jvm_flag_output_supported(
            out.status.success(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        ),
        Err(_) => false,
    };

    cache.entries.insert(cache_key, supported);
    save_jvm_flag_cache(layout, &cache);

    strip_compact_object_headers_if_unsupported(flags, supported)
}
