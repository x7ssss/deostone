use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use deostone_probe::GraphicsBackend;
use serde::{Deserialize, Serialize};

use crate::error::{LaunchError, Result};

/// Per-instance OpenAL Soft audio backend preference (`ALSOFT_DRIVERS`) on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlsoftDriver {
    #[default]
    Auto,
    PipeWire,
    Pulse,
    Alsa,
}

impl AlsoftDriver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::PipeWire => "pipewire",
            Self::Pulse => "pulse",
            Self::Alsa => "alsa",
        }
    }

    pub fn env_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::PipeWire => Some("pipewire"),
            Self::Pulse => Some("pulse"),
            Self::Alsa => Some("alsa"),
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "pipewire" => Self::PipeWire,
            "pulse" | "pulseaudio" => Self::Pulse,
            "alsa" => Self::Alsa,
            _ => Self::Auto,
        }
    }
}

/// Detected Linux runtime environment (display session, `sched_ext` BPF scheduler, `ananicy-cpp`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinuxRuntimeState {
    pub display_session: String,
    pub sched_ext_state: Option<String>,
    pub sched_ext_ops: Option<String>,
    pub ananicy_cpp_active: bool,
}

impl LinuxRuntimeState {
    /// Formats a concise one-line status summary for `deostone probe` and GUI Tuning.
    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if !self.display_session.is_empty() {
            parts.push(self.display_session.clone());
        }
        if let Some(ops) = parse_sched_ext_info(
            self.sched_ext_state.as_deref(),
            self.sched_ext_ops.as_deref(),
        ) {
            parts.push(format!("sched_ext: {ops}"));
        }
        if self.ananicy_cpp_active {
            parts.push("ananicy-cpp: active".to_string());
        }
        parts.join(" · ")
    }
}

/// Resets `SIGPIPE` to `SIG_DFL` in child processes on Unix so Rust's default `SIG_IGN`
/// inheritance cannot hang or break piped child tools / JVMs.
#[cfg(unix)]
pub fn apply_unix_sigpipe_default(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;

    const SIGPIPE: i32 = 13;
    const SIG_DFL: usize = 0;

    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }

    // SAFETY: `signal(SIGPIPE, SIG_DFL)` is async-signal-safe per POSIX.1-2008.
    unsafe {
        cmd.pre_exec(|| {
            signal(SIGPIPE, SIG_DFL);
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn apply_unix_sigpipe_default(_cmd: &mut Command) {}

/// Searches `$PATH` for an executable file by name.
pub fn find_binary_on_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Returns `true` if the current process appears to be running under a Wayland session.
pub fn is_wayland_session_env() -> bool {
    let has_wayland_display = env::var("WAYLAND_DISPLAY")
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let session_wayland = env::var("XDG_SESSION_TYPE")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("wayland"));
    has_wayland_display || session_wayland
}

/// Applies Linux display environment rules, including the `MC-312230` guard:
/// when `force_x11` (`SDL_VIDEO_DRIVER=x11`) is active OR OpenGL is forced on a Wayland
/// session, removes `WAYLAND_DISPLAY` and sets `XDG_SESSION_TYPE=x11` so LWJGL/SDL3
/// does not fail OpenGL initialization and silently revert to Vulkan.
pub fn apply_linux_display_env(
    env_vars: &mut BTreeMap<String, String>,
    env_removals: &mut Vec<String>,
    force_x11: bool,
    force_opengl: bool,
    wayland_session: bool,
) {
    if force_x11 {
        env_vars.insert("SDL_VIDEO_DRIVER".to_string(), "x11".to_string());
    }
    if (force_x11 || force_opengl) && wayland_session {
        env_vars.remove("WAYLAND_DISPLAY");
        if !env_removals.iter().any(|k| k == "WAYLAND_DISPLAY") {
            env_removals.push("WAYLAND_DISPLAY".to_string());
        }
        env_vars.insert("XDG_SESSION_TYPE".to_string(), "x11".to_string());
    }
}

/// Returns `true` for legacy pre-1.13 Minecraft versions (e.g. `1.7.10`, `1.8.9`, `1.12.2`).
pub fn is_legacy_pre_1_13_mc_version(mc_version: &str) -> bool {
    let trimmed = mc_version.trim();
    let Some(rest) = trimmed.strip_prefix("1.") else {
        return false;
    };
    let minor_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    minor_str.parse::<u32>().is_ok_and(|minor| minor < 13)
}

/// Pre-flight check for MC `<1.13` under Wayland: LWJGL 2 shells out to `xrandr` to enumerate
/// display modes and crashes with `ArrayIndexOutOfBoundsException` if `xrandr` is missing.
pub fn check_legacy_wayland_xrandr(
    mc_version: &str,
    wayland_session: bool,
    has_xrandr: bool,
) -> Result<()> {
    if is_legacy_pre_1_13_mc_version(mc_version) && wayland_session && !has_xrandr {
        return Err(LaunchError::Other(
            "Minecraft <1.13 on Wayland requires `xrandr` on PATH to prevent LWJGL 2 ArrayIndexOutOfBoundsException crashes. Install `xorg-xrandr` (Arch/CachyOS/Fedora) or `x11-xserver-utils` (Debian/Ubuntu) and retry.".to_string(),
        ));
    }
    Ok(())
}

/// Standard Linux system paths for OpenAL Soft (`libopenal.so.1`).
pub const SYSTEM_OPENAL_PATHS: &[&str] = &[
    "/usr/lib/libopenal.so.1",
    "/usr/lib64/libopenal.so.1",
    "/usr/lib/x86_64-linux-gnu/libopenal.so.1",
];

/// Finds a system-installed `libopenal.so.1` on Linux, if present.
pub fn detect_system_openal_lib() -> Option<PathBuf> {
    SYSTEM_OPENAL_PATHS
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// Returns `true` if `~/.alsoftrc` exists.
pub fn user_alsoftrc_exists() -> bool {
    env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".alsoftrc"))
        .is_some_and(|p| p.is_file())
}

/// Applies PipeWire / OpenAL Soft JVM property and environment overrides on Linux.
/// Returns a non-blocking warning message if `~/.alsoftrc` is present.
pub fn apply_linux_openal_args_and_env(
    jvm_flags: &mut Vec<String>,
    env_vars: &mut BTreeMap<String, String>,
    system_openal: Option<&Path>,
    alsoft_driver: AlsoftDriver,
    alsoftrc_exists: bool,
) -> Option<String> {
    let already_overridden = jvm_flags
        .iter()
        .any(|f| f.starts_with("-Dorg.lwjgl.openal.libname="));
    if !already_overridden {
        if let Some(lib_path) = system_openal {
            jvm_flags.push(format!("-Dorg.lwjgl.openal.libname={}", lib_path.display()));
        }
    }
    if let Some(drv) = alsoft_driver.env_value() {
        env_vars.insert("ALSOFT_DRIVERS".to_string(), drv.to_string());
    }
    if alsoftrc_exists {
        Some(
            "[deostone] Warning: ~/.alsoftrc detected; custom OpenAL Soft config may override PipeWire/ALSOFT_DRIVERS defaults."
                .to_string(),
        )
    } else {
        None
    }
}

/// Runs a fast capability probe (`bwrap --ro-bind / / true`) to verify user namespaces
/// are permitted (catches Ubuntu AppArmor userns restrictions and Flatpak sandboxes).
pub fn probe_bwrap_capability(bwrap_bin: &Path) -> bool {
    let mut cmd = Command::new(bwrap_bin);
    cmd.args(["--ro-bind", "/", "/", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_unix_sigpipe_default(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

static BWRAP_USABLE_CACHE: OnceLock<bool> = OnceLock::new();

/// Cached once-per-session check for whether `bwrap` exists on `PATH` and can create a sandbox.
pub fn is_bwrap_usable() -> bool {
    *BWRAP_USABLE_CACHE.get_or_init(|| {
        let Some(bwrap) = find_binary_on_path("bwrap") else {
            return false;
        };
        probe_bwrap_capability(&bwrap)
    })
}

/// Parses `/sys/kernel/sched_ext/state` and `/sys/kernel/sched_ext/root/ops` into an active ops label.
pub fn parse_sched_ext_info(state: Option<&str>, ops: Option<&str>) -> Option<String> {
    let st = state?.trim();
    if !st.eq_ignore_ascii_case("enabled") {
        return None;
    }
    let ops_name = ops.map(str::trim).filter(|s| !s.is_empty())?;
    Some(ops_name.to_string())
}

/// Detects whether `ananicy-cpp` is currently active on Linux (checks `/proc/*/comm` with zero forks,
/// falling back to `systemctl is-active --quiet ananicy-cpp.service` if needed).
#[cfg(target_os = "linux")]
pub fn detect_ananicy_cpp_active() -> bool {
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid_str) = name.to_str() else {
                continue;
            };
            if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let comm_path = entry.path().join("comm");
            if let Ok(comm) = fs::read_to_string(comm_path) {
                if comm.trim() == "ananicy-cpp" {
                    return true;
                }
            }
        }
    }

    if let Some(systemctl) = find_binary_on_path("systemctl") {
        let mut cmd = Command::new(systemctl);
        cmd.args(["is-active", "--quiet", "ananicy-cpp.service"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_unix_sigpipe_default(&mut cmd);
        if cmd.status().map(|s| s.success()).unwrap_or(false) {
            return true;
        }
    }

    false
}

#[cfg(not(target_os = "linux"))]
pub fn detect_ananicy_cpp_active() -> bool {
    false
}

/// Probes Linux runtime state: Wayland/X11 session, `sched_ext` sysfs ops, and `ananicy-cpp`.
pub fn detect_linux_runtime_state() -> LinuxRuntimeState {
    let display_session = if is_wayland_session_env() {
        "Wayland".to_string()
    } else if env::var("DISPLAY")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        "X11".to_string()
    } else {
        "Unknown".to_string()
    };

    #[cfg(target_os = "linux")]
    let (sched_ext_state, sched_ext_ops) = (
        fs::read_to_string("/sys/kernel/sched_ext/state")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        fs::read_to_string("/sys/kernel/sched_ext/root/ops")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    );
    #[cfg(not(target_os = "linux"))]
    let (sched_ext_state, sched_ext_ops) = (None, None);

    LinuxRuntimeState {
        display_session,
        sched_ext_state,
        sched_ext_ops,
        ananicy_cpp_active: detect_ananicy_cpp_active(),
    }
}

/// Resolves whether to wrap the launch command with `gamemoderun`, automatically suppressing it
/// when `ananicy-cpp` is active to prevent priority/renice conflicts (e.g. on CachyOS).
pub fn resolve_gamemode_plan(
    enable_gamemode: bool,
    ananicy_cpp_active: bool,
    gamemoderun_bin: Option<&Path>,
) -> (Option<PathBuf>, Option<String>) {
    if !enable_gamemode {
        return (None, None);
    }
    if ananicy_cpp_active {
        return (
            None,
            Some(
                "[deostone] Skipping gamemoderun because ananicy-cpp is active (prevents renice conflicts)."
                    .to_string(),
            ),
        );
    }
    if let Some(bin) = gamemoderun_bin {
        return (
            Some(bin.to_path_buf()),
            Some("[deostone] GameMode active (gamemoderun).".to_string()),
        );
    }
    (None, None)
}

/// Returns `true` if the instance uses Vulkan (either MC 26.2+ Vulkan backend or VulkanMod JAR).
pub fn is_vulkan_instance(graphics_backend: Option<GraphicsBackend>, mods_dir: &Path) -> bool {
    if graphics_backend == Some(GraphicsBackend::Vulkan) {
        return true;
    }
    if let Ok(entries) = fs::read_dir(mods_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".jar") && name.contains("vulkanmod") {
                return true;
            }
        }
    }
    false
}

/// Applies API-aware MangoHud wrapping on Linux:
/// - Vulkan instances: injects `MANGOHUD=1` directly without the OpenGL `LD_PRELOAD` wrapper.
/// - OpenGL instances: sets `MANGOHUD_DLSYM=1` and wraps with `mangohud --dlsym <program> <args...>`.
pub fn apply_mangohud_plan(
    enable_mangohud: bool,
    is_vulkan: bool,
    mangohud_bin: Option<&Path>,
    program: PathBuf,
    args: Vec<String>,
    env_vars: &mut BTreeMap<String, String>,
) -> (PathBuf, Vec<String>, Option<String>) {
    if !enable_mangohud {
        return (program, args, None);
    }
    if is_vulkan {
        env_vars.insert("MANGOHUD".to_string(), "1".to_string());
        return (
            program,
            args,
            Some("[deostone] MangoHud active (Vulkan: MANGOHUD=1).".to_string()),
        );
    }
    env_vars.insert("MANGOHUD_DLSYM".to_string(), "1".to_string());
    if let Some(mh) = mangohud_bin {
        let mut wrapped = Vec::with_capacity(args.len() + 2);
        wrapped.push("--dlsym".to_string());
        wrapped.push(program.to_string_lossy().into_owned());
        wrapped.extend(args);
        (
            mh.to_path_buf(),
            wrapped,
            Some("[deostone] MangoHud active (OpenGL: mangohud --dlsym).".to_string()),
        )
    } else {
        (
            program,
            args,
            Some(
                "[deostone] MangoHud enabled for OpenGL, but `mangohud` was not found on PATH."
                    .to_string(),
            ),
        )
    }
}

/// Detected Linux DRM GPU enumerated from `/sys/class/drm/card*/device/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedLinuxGpu {
    /// PCI slot address, e.g. `0000:01:00.0`.
    pub pci_slot: String,
    /// Lowercase hex vendor ID without `0x` prefix (e.g. `10de`, `1002`, `8086`).
    pub vendor_id: String,
    /// Lowercase hex device ID without `0x` prefix (e.g. `2684`, `164e`).
    pub device_id: String,
    /// Kernel driver name from `device/driver` symlink (e.g. `nvidia`, `amdgpu`, `i915`, `xe`, `nouveau`).
    pub driver: String,
    /// Whether `boot_vga` is `1` (typically the primary/integrated GPU on hybrid systems).
    pub boot_vga: bool,
    /// Human-readable label for the GUI dropdown.
    pub label: String,
}

impl DetectedLinuxGpu {
    /// Returns `true` when this GPU uses the proprietary NVIDIA kernel driver.
    pub fn is_proprietary_nvidia(&self) -> bool {
        self.driver.eq_ignore_ascii_case("nvidia")
    }
}

fn normalize_pci_hex_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let lowered = stripped.trim().to_ascii_lowercase();
    if lowered.is_empty() || !lowered.chars().all(|c| c.is_ascii_hexdigit()) {
        None
    } else {
        Some(lowered)
    }
}

fn looks_like_pci_slot(s: &str) -> bool {
    s.contains(':') && s.contains('.') && s.len() >= 7
}

fn resolve_pci_slot_for_drm_device(device_dir: &Path) -> Option<String> {
    if let Ok(link) = fs::read_link(device_dir) {
        if let Some(name) = link.file_name().and_then(|n| n.to_str()) {
            if looks_like_pci_slot(name) {
                return Some(name.to_string());
            }
        }
    }
    if let Ok(uevent) = fs::read_to_string(device_dir.join("uevent")) {
        for line in uevent.lines() {
            if let Some(slot) = line.trim().strip_prefix("PCI_SLOT_NAME=") {
                let slot = slot.trim();
                if looks_like_pci_slot(slot) {
                    return Some(slot.to_string());
                }
            }
        }
    }
    if let Ok(canon) = fs::canonicalize(device_dir) {
        if let Some(name) = canon.file_name().and_then(|n| n.to_str()) {
            if looks_like_pci_slot(name) {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn gpu_vendor_display_name(vendor_id: &str) -> String {
    match vendor_id {
        "10de" => "NVIDIA".to_string(),
        "1002" => "AMD".to_string(),
        "8086" => "Intel".to_string(),
        other => format!("GPU 0x{other}"),
    }
}

/// Enumerates GPUs from a sysfs DRM directory (normally `/sys/class/drm`) Flatpak-safely
/// without invoking `lspci` or external tools.
pub fn enumerate_linux_gpus_from_drm_dir(drm_dir: &Path) -> Vec<DetectedLinuxGpu> {
    let Ok(entries) = fs::read_dir(drm_dir) else {
        return Vec::new();
    };
    let mut cards: Vec<(u32, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(rest) = name_str.strip_prefix("card") else {
            continue;
        };
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(idx) = rest.parse::<u32>() {
            cards.push((idx, entry.path()));
        }
    }
    cards.sort_by_key(|(idx, _)| *idx);

    let mut gpus: Vec<DetectedLinuxGpu> = Vec::new();
    for (_, card_path) in cards {
        let device_dir = card_path.join("device");
        if !device_dir.exists() {
            continue;
        }
        let Some(vendor_id) = fs::read_to_string(device_dir.join("vendor"))
            .ok()
            .and_then(|s| normalize_pci_hex_id(&s))
        else {
            continue;
        };
        let Some(device_id) = fs::read_to_string(device_dir.join("device"))
            .ok()
            .and_then(|s| normalize_pci_hex_id(&s))
        else {
            continue;
        };
        let Some(pci_slot) = resolve_pci_slot_for_drm_device(&device_dir) else {
            continue;
        };
        if gpus.iter().any(|g| g.pci_slot.eq_ignore_ascii_case(&pci_slot)) {
            continue;
        }
        let boot_vga = fs::read_to_string(device_dir.join("boot_vga"))
            .ok()
            .is_some_and(|s| s.trim() == "1");
        let driver = fs::read_link(device_dir.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_string());

        let vendor_name = gpu_vendor_display_name(&vendor_id);
        let role = if boot_vga { "iGPU/Primary" } else { "dGPU" };
        let label = format!("{vendor_name} ({driver} · {pci_slot} · {role})");

        gpus.push(DetectedLinuxGpu {
            pci_slot,
            vendor_id,
            device_id,
            driver,
            boot_vga,
            label,
        });
    }
    gpus
}

/// Enumerates all GPUs on Linux via `/sys/class/drm/card*/device/`. Returns empty on non-Linux.
pub fn enumerate_linux_gpus() -> Vec<DetectedLinuxGpu> {
    #[cfg(target_os = "linux")]
    {
        enumerate_linux_gpus_from_drm_dir(Path::new("/sys/class/drm"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Returns `true` when running inside a Flatpak sandbox (`/.flatpak-info` exists).
pub fn is_running_in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Applies explicit PCI-targeted hybrid GPU environment variables for Linux launches.
///
/// Never mixes `DRI_PRIME` with proprietary NVIDIA GLX.
pub fn apply_linux_gpu_preference_env(
    gpu_preference: Option<&str>,
    detected_gpus: &[DetectedLinuxGpu],
    is_vulkan: bool,
    in_flatpak: bool,
    env_vars: &mut BTreeMap<String, String>,
    env_removals: &mut Vec<String>,
) -> Option<String> {
    let pref = gpu_preference
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))?;

    let Some(gpu) = detected_gpus
        .iter()
        .find(|g| g.pci_slot.eq_ignore_ascii_case(pref))
    else {
        return Some(format!(
            "[deostone] Warning: configured GPU preference '{pref}' was not found; using system default."
        ));
    };

    if gpu.is_proprietary_nvidia() {
        env_vars.remove("DRI_PRIME");
        env_vars.remove("MESA_VK_DEVICE_SELECT");
        if !env_removals.iter().any(|k| k == "DRI_PRIME") {
            env_removals.push("DRI_PRIME".to_string());
        }
        env_vars.insert("__NV_PRIME_RENDER_OFFLOAD".to_string(), "1".to_string());
        if is_vulkan {
            env_vars.insert("__VK_LAYER_NV_optimus".to_string(), "NVIDIA_only".to_string());
            if in_flatpak {
                env_vars.insert(
                    "VK_LOADER_DRIVERS_SELECT".to_string(),
                    "nvidia_icd.json".to_string(),
                );
            }
        } else {
            env_vars.insert("__GLX_VENDOR_LIBRARY_NAME".to_string(), "nvidia".to_string());
        }
    } else {
        env_vars.remove("__NV_PRIME_RENDER_OFFLOAD");
        env_vars.remove("__GLX_VENDOR_LIBRARY_NAME");
        env_vars.remove("VK_LOADER_DRIVERS_SELECT");
        if is_vulkan {
            env_vars.insert(
                "MESA_VK_DEVICE_SELECT".to_string(),
                format!("{}:{}!", gpu.vendor_id, gpu.device_id),
            );
            if gpu.boot_vga && gpu.vendor_id != "10de" {
                env_vars.insert(
                    "__VK_LAYER_NV_optimus".to_string(),
                    "non_NVIDIA_only".to_string(),
                );
            }
        } else {
            let slot_underscores = gpu.pci_slot.replace([':', '.'], "_");
            env_vars.insert("DRI_PRIME".to_string(), format!("pci-{slot_underscores}"));
        }
    }

    let api = if is_vulkan { "Vulkan" } else { "OpenGL" };
    Some(format!("[deostone] GPU override: {} ({api})", gpu.label))
}

/// Applies strict JDK-version-gated ZGC flags:
/// - Java `21..=22`: ensures `-XX:+ZGenerational` is present when `-XX:+UseZGC` is active.
/// - Java `23..=25`: emits `-XX:+UseZGC` only (Generational ZGC is already default).
/// - Java `>=26`: strictly strips `-XX:+ZGenerational` (fatal `Unrecognized VM option`).
pub fn apply_version_gated_zgc_flags(jvm_flags: &mut Vec<String>, jdk_major: u32) {
    let zgc_active = jvm_flags.iter().any(|f| f == "-XX:+UseZGC");
    if !zgc_active || jdk_major >= 23 || !(21..=22).contains(&jdk_major) {
        jvm_flags.retain(|f| f != "-XX:+ZGenerational");
        return;
    }
    if !jvm_flags.iter().any(|f| f == "-XX:+ZGenerational") {
        if let Some(pos) = jvm_flags.iter().position(|f| f == "-XX:+UseZGC") {
            jvm_flags.insert(pos + 1, "-XX:+ZGenerational".to_string());
        } else {
            jvm_flags.push("-XX:+ZGenerational".to_string());
        }
    }
}

/// Snapshot of Linux `/sys/kernel/mm/transparent_hugepage/{enabled,shmem_enabled,defrag}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThpSysfsConfig {
    pub enabled: Option<String>,
    pub shmem_enabled: Option<String>,
    pub defrag: Option<String>,
}

/// Extracts the active `[value]` token from a Linux sysfs THP file (e.g. `always [madvise] never`).
pub fn parse_sysfs_bracketed_value(raw: &str) -> Option<&str> {
    let start = raw.find('[')?;
    let rest = &raw[start + 1..];
    let end = rest.find(']')?;
    let token = rest[..end].trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// Reads `/sys/kernel/mm/transparent_hugepage/{enabled,shmem_enabled,defrag}` on Linux.
pub fn read_linux_thp_config() -> ThpSysfsConfig {
    #[cfg(target_os = "linux")]
    {
        ThpSysfsConfig {
            enabled: fs::read_to_string("/sys/kernel/mm/transparent_hugepage/enabled").ok(),
            shmem_enabled: fs::read_to_string("/sys/kernel/mm/transparent_hugepage/shmem_enabled")
                .ok(),
            defrag: fs::read_to_string("/sys/kernel/mm/transparent_hugepage/defrag").ok(),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        ThpSysfsConfig::default()
    }
}

/// Returns `true` only when the Linux kernel THP sysfs configuration is safe for JVM large pages:
/// - `enabled` is `[madvise]` or `[always]`
/// - `defrag` is `[defer]` or `[never]` (rejects `[always]` to prevent `compact_stall` micro-freezes)
/// - when `zgc_active` is `true`, `shmem_enabled` is NOT `[never]` or `[deny]`.
pub fn should_enable_thp(cfg: &ThpSysfsConfig, zgc_active: bool) -> bool {
    let enabled_ok = cfg
        .enabled
        .as_deref()
        .and_then(parse_sysfs_bracketed_value)
        .is_some_and(|v| v == "madvise" || v == "always");
    if !enabled_ok {
        return false;
    }
    let defrag_ok = cfg
        .defrag
        .as_deref()
        .and_then(parse_sysfs_bracketed_value)
        .is_some_and(|v| v == "defer" || v == "never");
    if !defrag_ok {
        return false;
    }
    if zgc_active {
        let shmem_ok = cfg
            .shmem_enabled
            .as_deref()
            .and_then(parse_sysfs_bracketed_value)
            .is_some_and(|v| v != "never" && v != "deny");
        if !shmem_ok {
            return false;
        }
    }
    true
}

/// Injects `-XX:+UseLargePages` and `-XX:+UseTransparentHugePages` into `jvm_flags`
/// when `should_enable_thp(cfg, zgc_active)` returns `true`.
pub fn apply_linux_thp_flags(jvm_flags: &mut Vec<String>, cfg: &ThpSysfsConfig) -> bool {
    let zgc_active = jvm_flags.iter().any(|f| f == "-XX:+UseZGC");
    if !should_enable_thp(cfg, zgc_active) {
        return false;
    }
    if !jvm_flags.iter().any(|f| f == "-XX:+UseLargePages") {
        jvm_flags.push("-XX:+UseLargePages".to_string());
    }
    if !jvm_flags.iter().any(|f| f == "-XX:+UseTransparentHugePages") {
        jvm_flags.push("-XX:+UseTransparentHugePages".to_string());
    }
    true
}

/// Injects `MALLOC_ARENA_MAX=4` on Linux child JVM processes unless already set by the user
/// (either in `env_vars` or the inherited host environment).
pub fn apply_linux_malloc_arena_cap(
    env_vars: &mut BTreeMap<String, String>,
    host_already_set: bool,
) {
    if !host_already_set && !env_vars.contains_key("MALLOC_ARENA_MAX") {
        env_vars.insert("MALLOC_ARENA_MAX".to_string(), "4".to_string());
    }
}
