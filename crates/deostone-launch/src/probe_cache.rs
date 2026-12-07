use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use deostone_probe::{GlProbeResult, HardwareProfile, parse_gl_probe_json};
use serde::{Deserialize, Serialize};

use crate::downloader::DataLayout;

pub const GL_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Persisted graphics pre-flight probe cache stored at `<data_dir>/probe_cache.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeCache {
    #[serde(default)]
    pub entries: BTreeMap<String, GlProbeResult>,
}

/// Returns `<data_dir>/probe_cache.json`.
pub fn probe_cache_path(layout: &DataLayout) -> PathBuf {
    layout.root.join("probe_cache.json")
}

/// Computes a deterministic cache key from the primary GPU identity and OS driver fingerprint.
pub fn gpu_cache_key(hw: &HardwareProfile) -> String {
    let gpu_part = match &hw.primary_gpu {
        Some(gpu) => format!("0x{:04x}:0x{:04x}:{}", gpu.vendor_id, gpu.device_id, gpu.name),
        None => "no-gpu".to_string(),
    };
    let driver_part = platform_driver_fingerprint();
    format!("{:?}::{}::{}", hw.os, gpu_part, driver_part)
}

fn platform_driver_fingerprint() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(v) = fs::read_to_string("/sys/module/nvidia/version") {
            return format!("nv-{}", v.trim());
        }
        if let Ok(v) = fs::read_to_string("/proc/sys/kernel/osrelease") {
            return format!("linux-{}", v.trim());
        }
    }
    #[cfg(windows)]
    {
        if let Ok(out) = fs::metadata(r"C:\Windows\System32\opengl32.dll") {
            if let Ok(modified) = out.modified() {
                if let Ok(secs) = modified.duration_since(std::time::UNIX_EPOCH) {
                    return format!("win-gl-{}", secs.as_secs());
                }
            }
        }
    }
    "default".to_string()
}

pub fn load_probe_cache(layout: &DataLayout) -> ProbeCache {
    let path = probe_cache_path(layout);
    let Ok(bytes) = fs::read(&path) else {
        return ProbeCache::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_probe_cache(layout: &DataLayout, cache: &ProbeCache) {
    let path = probe_cache_path(layout);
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

/// Spawns `exe_path --gl-probe` as a crash-isolated child process with `timeout`
/// (3 seconds in production) so broken legacy GPU drivers cannot crash or hang
/// the main Slint UI.
pub fn run_gl_probe_isolated(exe_path: &Path, timeout: Duration) -> GlProbeResult {
    let mut cmd = Command::new(exe_path);
    cmd.arg("--gl-probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return GlProbeResult {
                accelerated: false,
                gl_version: None,
                vulkan_1_2_supported: false,
                renderer_name: format!("Failed to spawn graphics probe: {err}"),
            };
        }
    };

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout_str = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_string(&mut stdout_str);
                }
                if !status.success() {
                    return GlProbeResult {
                        accelerated: false,
                        gl_version: None,
                        vulkan_1_2_supported: false,
                        renderer_name: format!(
                            "Graphics probe exited with status {} (possible driver crash)",
                            status.code().unwrap_or(-1)
                        ),
                    };
                }
                return parse_gl_probe_json(&stdout_str).unwrap_or_else(|_| GlProbeResult {
                    accelerated: false,
                    gl_version: None,
                    vulkan_1_2_supported: false,
                    renderer_name: "Graphics probe returned invalid JSON".to_string(),
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return GlProbeResult {
                        accelerated: false,
                        gl_version: None,
                        vulkan_1_2_supported: false,
                        renderer_name: format!(
                            "Graphics probe timed out after {}s (hung GPU driver)",
                            timeout.as_secs()
                        ),
                    };
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return GlProbeResult {
                    accelerated: false,
                    gl_version: None,
                    vulkan_1_2_supported: false,
                    renderer_name: format!("Graphics probe wait failed: {err}"),
                };
            }
        }
    }
}

fn resolve_probe_executable(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    let exe = env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?.to_ascii_lowercase();
    if matches!(stem.as_str(), "deostone" | "deostone-cli" | "deostone-gui") {
        return Some(exe);
    }
    None
}

/// Returns the cached [`GlProbeResult`] for `hw` if present in `<data_dir>/probe_cache.json`,
/// or runs `--gl-probe` in an isolated child process (3s timeout) and caches the result.
///
/// Returns `None` only when no `--gl-probe`-capable executable is available (e.g. inside `cargo test`).
pub fn probe_graphics_cached(
    layout: &DataLayout,
    hw: &HardwareProfile,
    probe_exe: Option<&Path>,
) -> Option<GlProbeResult> {
    let key = gpu_cache_key(hw);
    let mut cache = load_probe_cache(layout);
    if let Some(hit) = cache.entries.get(&key) {
        return Some(hit.clone());
    }

    let exe = resolve_probe_executable(probe_exe)?;
    let result = run_gl_probe_isolated(&exe, GL_PROBE_TIMEOUT);
    cache.entries.insert(key, result.clone());
    save_probe_cache(layout, &cache);
    Some(result)
}
