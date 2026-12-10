use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{LaunchError, Result};
use crate::instances::{GraphicsApiOverride, instance_meta_path, save_instance_metadata};
use crate::options::merge_options_file;

pub const LOG_HEAD_BYTES: u64 = 64 * 1024;
pub const LOG_TAIL_BYTES: u64 = 512 * 1024;
pub const HS_ERR_MAX_BYTES: u64 = 128 * 1024;
pub const FRESHNESS_SLACK: Duration = Duration::from_secs(2);
const MCLOGS_API_URL: &str = "https://api.mclo.gs/1/log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrashTier {
    Tier1Native = 1,
    Tier2Graphics = 2,
    Tier3OutOfMemory = 3,
    Tier4ModCulprit = 4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrashKind {
    NativeGpuDriverCrash { module: String },
    NativeOverlayCrash { overlay: String, module: String },
    NativeExitCode { exit_code: i32 },
    GraphicsDriverCrash,
    SdlFullscreenCrash,
    OutOfMemory,
    OffHeapOutOfMemory { subtype: String },
    MissingModDependency { mod_id: String },
    MixinConflict { mod_id: Option<String> },
    ModEntrypointCrash { mod_id: String },
    ModStackCrash { mod_id: String },
    WrongJavaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrashFix {
    SwitchGraphicsBackend { backend: String },
    ResetWindowedMode,
    RaiseHeap { target_mb: u32 },
    LowerHeap { target_mb: u32 },
    DisableMod { mod_id: String, jar_path: PathBuf },
    DisableOverlay { overlay_name: String },
    UpdateGpuDrivers,
}

impl CrashFix {
    /// Human-readable short button label for the GUI crash banner.
    pub fn button_label(&self) -> String {
        match self {
            CrashFix::SwitchGraphicsBackend { backend } => {
                if backend.eq_ignore_ascii_case("opengl") {
                    "Switch to OpenGL".to_string()
                } else {
                    format!("Switch to {backend}")
                }
            }
            CrashFix::ResetWindowedMode => "Reset to Windowed Mode".to_string(),
            CrashFix::RaiseHeap { target_mb } => {
                format!("Adjust Heap ({:.1} GB)", *target_mb as f64 / 1024.0)
            }
            CrashFix::LowerHeap { target_mb } => {
                format!("Lower Heap ({:.1} GB)", *target_mb as f64 / 1024.0)
            }
            CrashFix::DisableMod { mod_id, .. } => format!("Disable {mod_id}"),
            CrashFix::DisableOverlay { overlay_name } => format!("Disable {overlay_name}"),
            CrashFix::UpdateGpuDrivers => "Update GPU Drivers".to_string(),
        }
    }

    /// Whether clicking this fix performs an automatic local file/config mutation.
    pub fn is_actionable(&self) -> bool {
        matches!(
            self,
            CrashFix::SwitchGraphicsBackend { .. }
                | CrashFix::ResetWindowedMode
                | CrashFix::RaiseHeap { .. }
                | CrashFix::LowerHeap { .. }
                | CrashFix::DisableMod { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashDiagnosis {
    pub tier: CrashTier,
    pub kind: CrashKind,
    pub headline: String,
    pub evidence_line: String,
    pub primary_fix: Option<CrashFix>,
    pub secondary_fix: Option<CrashFix>,
}

impl CrashDiagnosis {
    /// Formats a concise 1-line plain-English diagnosis for the GUI crash banner.
    pub fn one_line(&self) -> String {
        self.headline.clone()
    }
}

/// O(1) lookup index parsed from `fabric.mod.json` inside `<instance>/mods/*.jar`.
#[derive(Debug, Clone, Default)]
pub struct ModIndex {
    pub by_mod_id: HashMap<String, PathBuf>,
    pub by_mixin_config: HashMap<String, (String, PathBuf)>,
    pub by_package_prefix: HashMap<String, (String, PathBuf)>,
}

impl ModIndex {
    /// Scans `<mods_dir>/*.jar` and indexes `fabric.mod.json` mod IDs, mixin configs,
    /// and entrypoint package prefixes.
    pub fn from_mods_dir(mods_dir: &Path) -> Self {
        let mut index = Self::default();
        let Ok(entries) = fs::read_dir(mods_dir) else {
            return index;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_jar = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
            if !is_jar {
                continue;
            }
            index.index_jar(&path);
        }
        index
    }

    pub fn index_jar(&mut self, jar_path: &Path) {
        let Ok(file) = File::open(jar_path) else {
            return;
        };
        let Ok(mut archive) = zip::ZipArchive::new(file) else {
            return;
        };
        let Ok(mut fmj) = archive.by_name("fabric.mod.json") else {
            return;
        };
        let mut raw = String::new();
        if fmj.read_to_string(&mut raw).is_err() {
            return;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let Some(mod_id) = val.get("id").and_then(|v| v.as_str()).map(str::trim) else {
            return;
        };
        if mod_id.is_empty() {
            return;
        }
        let mod_id_lower = mod_id.to_ascii_lowercase();
        self.by_mod_id
            .insert(mod_id_lower.clone(), jar_path.to_path_buf());

        if let Some(mixins) = val.get("mixins").and_then(|v| v.as_array()) {
            for item in mixins {
                let cfg_opt = item
                    .as_str()
                    .or_else(|| item.get("config").and_then(|c| c.as_str()));
                if let Some(cfg) = cfg_opt {
                    let key = cfg.trim().to_ascii_lowercase();
                    if !key.is_empty() {
                        self.by_mixin_config
                            .insert(key.clone(), (mod_id.to_string(), jar_path.to_path_buf()));
                        if let Some(base) = key.rsplit('/').next() {
                            if base != key {
                                self.by_mixin_config.insert(
                                    base.to_string(),
                                    (mod_id.to_string(), jar_path.to_path_buf()),
                                );
                            }
                        }
                    }
                }
            }
        }

        if let Some(entrypoints) = val.get("entrypoints").and_then(|v| v.as_object()) {
            for list in entrypoints.values() {
                let Some(arr) = list.as_array() else {
                    continue;
                };
                for ep in arr {
                    let cls_opt = ep
                        .as_str()
                        .or_else(|| ep.get("value").and_then(|v| v.as_str()));
                    if let Some(cls) = cls_opt {
                        let class_only = cls.split("::").next().unwrap_or(cls).trim();
                        if let Some(pkg) = package_prefix_from_class(class_only) {
                            if !is_generic_java_package(&pkg) {
                                self.by_package_prefix.insert(
                                    pkg,
                                    (mod_id.to_string(), jar_path.to_path_buf()),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn lookup_mod(&self, mod_id: &str) -> Option<PathBuf> {
        self.by_mod_id.get(&mod_id.to_ascii_lowercase()).cloned()
    }

    pub fn lookup_mixin_config(&self, config: &str) -> Option<(String, PathBuf)> {
        let key = config.trim().to_ascii_lowercase();
        self.by_mixin_config.get(&key).cloned().or_else(|| {
            key.rsplit('/')
                .next()
                .and_then(|b| self.by_mixin_config.get(b).cloned())
        })
    }

    pub fn lookup_stack_class(&self, class_name: &str) -> Option<(String, PathBuf)> {
        let lower = class_name.trim().to_ascii_lowercase();
        if is_generic_java_package(&lower) {
            return None;
        }
        // Try progressively shorter package prefixes for O(1) lookups.
        let mut cursor = lower.as_str();
        while let Some(dot) = cursor.rfind('.') {
            cursor = &cursor[..dot];
            if is_generic_java_package(cursor) {
                break;
            }
            if let Some(hit) = self.by_package_prefix.get(cursor) {
                return Some(hit.clone());
            }
        }
        None
    }
}

fn package_prefix_from_class(class_name: &str) -> Option<String> {
    let dot = class_name.rfind('.')?;
    let pkg = class_name[..dot].trim().to_ascii_lowercase();
    if pkg.is_empty() || !pkg.contains('.') {
        None
    } else {
        Some(pkg)
    }
}

fn is_generic_java_package(pkg: &str) -> bool {
    pkg.starts_with("java.")
        || pkg.starts_with("javax.")
        || pkg.starts_with("sun.")
        || pkg.starts_with("jdk.")
        || pkg.starts_with("net.minecraft.")
        || pkg == "net.minecraft"
        || pkg.starts_with("com.mojang.")
        || pkg == "com.mojang"
        || pkg.starts_with("org.lwjgl.")
        || pkg.starts_with("org.spongepowered.")
        || pkg.starts_with("net.fabricmc.loader.")
        || pkg == "net.fabricmc.loader"
        || pkg.starts_with("io.netty.")
        || pkg.starts_with("com.google.")
        || pkg.starts_with("org.apache.")
        || pkg.starts_with("it.unimi.")
}

/// Returns `true` if `path`'s modification time is `>= launch_instant - 2s`.
pub fn is_file_fresh(path: &Path, launch_instant: SystemTime) -> bool {
    let cutoff = launch_instant
        .checked_sub(FRESHNESS_SLACK)
        .unwrap_or(UNIX_EPOCH);
    fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|mtime| mtime >= cutoff)
}

/// Returns `true` if `<instance>/options.txt` contains `startedCleanly:false`.
pub fn options_started_cleanly_is_false(instance_dir: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(instance_dir.join("options.txt")) else {
        return false;
    };
    raw.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.eq_ignore_ascii_case("startedCleanly:false")
    })
}

/// Returns `true` if a fresh `hs_err_pid*.log` exists in `<instance>/logs/` or `<instance>/`.
pub fn has_fresh_hs_err_log(instance_dir: &Path, launch_instant: SystemTime) -> bool {
    newest_fresh_hs_err(instance_dir, launch_instant).is_some()
}

/// Returns `true` when the child process exited abnormally:
/// - Any non-zero exit code, OR
/// - Exit code `0` paired with `startedCleanly:false` in `options.txt`, OR
/// - Exit code `0` paired with a fresh `hs_err_pid*.log`.
pub fn is_abnormal_exit(exit_code: i32, instance_dir: &Path, launch_instant: SystemTime) -> bool {
    exit_code != 0
        || options_started_cleanly_is_false(instance_dir)
        || has_fresh_hs_err_log(instance_dir, launch_instant)
}

/// Reads up to the first `head_bytes` + last `tail_bytes` of a file, preventing OOM on huge logs.
pub fn read_bounded_head_tail(path: &Path, head_bytes: u64, tail_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len <= head_bytes.saturating_add(tail_bytes) {
        let mut buf = Vec::with_capacity(len as usize);
        file.read_to_end(&mut buf).ok()?;
        return Some(String::from_utf8_lossy(&buf).into_owned());
    }

    let mut head = vec![0u8; head_bytes as usize];
    file.read_exact(&mut head).ok()?;

    file.seek(SeekFrom::Start(len - tail_bytes)).ok()?;
    let mut tail = vec![0u8; tail_bytes as usize];
    file.read_exact(&mut tail).ok()?;

    let mut out = String::with_capacity((head_bytes + tail_bytes + 32) as usize);
    out.push_str(&String::from_utf8_lossy(&head));
    out.push_str("\n...[deostone truncated]...\n");
    out.push_str(&String::from_utf8_lossy(&tail));
    Some(out)
}

/// Reads at most the first `max_bytes` of a file (used for `hs_err_pid*.log`).
pub fn read_bounded_head(path: &Path, max_bytes: u64) -> Option<String> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let to_read = len.min(max_bytes) as usize;
    let mut buf = Vec::with_capacity(to_read);
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn newest_fresh_hs_err(instance_dir: &Path, launch_instant: SystemTime) -> Option<PathBuf> {
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for dir in [instance_dir.join("logs"), instance_dir.to_path_buf()] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !(name.starts_with("hs_err_pid") && name.ends_with(".log")) {
                continue;
            }
            if !is_file_fresh(&path, launch_instant) {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            match &newest {
                Some((best, _)) if mtime <= *best => {}
                _ => newest = Some((mtime, path)),
            }
        }
    }
    newest.map(|(_, p)| p)
}

fn newest_fresh_crash_report(crash_dir: &Path, launch_instant: SystemTime) -> Option<PathBuf> {
    let entries = fs::read_dir(crash_dir).ok()?;
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !(name.starts_with("crash-") && name.ends_with(".txt")) {
            continue;
        }
        if !is_file_fresh(&path, launch_instant) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        match &newest {
            Some((best_time, _)) if modified <= *best_time => {}
            _ => newest = Some((modified, path)),
        }
    }
    newest.map(|(_, path)| path)
}

/// Full timestamp-correlated 4-tier offline crash analyzer invoked on abnormal process exit.
pub fn analyze_crash_session(
    instance_dir: &Path,
    log_file: Option<&Path>,
    exit_code: i32,
    launch_instant: SystemTime,
    host_ram_mb: u64,
    current_xmx_mb: u32,
) -> Option<CrashDiagnosis> {
    let hs_err_text = newest_fresh_hs_err(instance_dir, launch_instant)
        .and_then(|p| read_bounded_head(&p, HS_ERR_MAX_BYTES));

    let crash_report_text =
        newest_fresh_crash_report(&instance_dir.join("crash-reports"), launch_instant)
            .and_then(|p| read_bounded_head_tail(&p, LOG_HEAD_BYTES, LOG_TAIL_BYTES));

    let latest_log_path = instance_dir.join("logs").join("latest.log");
    let latest_log_text = if is_file_fresh(&latest_log_path, launch_instant) {
        read_bounded_head_tail(&latest_log_path, LOG_HEAD_BYTES, LOG_TAIL_BYTES)
    } else {
        None
    };

    let deostone_log_text = log_file
        .filter(|p| is_file_fresh(p, launch_instant))
        .and_then(|p| read_bounded_head_tail(p, LOG_HEAD_BYTES, LOG_TAIL_BYTES));

    let mod_index = ModIndex::from_mods_dir(&instance_dir.join("mods"));

    analyze_crash_inputs(
        hs_err_text.as_deref(),
        crash_report_text.as_deref(),
        latest_log_text.as_deref(),
        deostone_log_text.as_deref(),
        exit_code,
        &mod_index,
        host_ram_mb,
        current_xmx_mb,
    )
}

/// Backwards-compatible wrapper that analyzes existing crash logs without a launch timestamp.
pub fn analyze_crash_logs(
    log_file: Option<&Path>,
    instance_dir: Option<&Path>,
) -> Option<CrashDiagnosis> {
    let mod_index = instance_dir
        .map(|d| ModIndex::from_mods_dir(&d.join("mods")))
        .unwrap_or_default();

    let hs_err = instance_dir
        .and_then(|d| newest_fresh_hs_err(d, UNIX_EPOCH))
        .and_then(|p| read_bounded_head(&p, HS_ERR_MAX_BYTES));
    let crash_report = instance_dir
        .and_then(|d| newest_fresh_crash_report(&d.join("crash-reports"), UNIX_EPOCH))
        .and_then(|p| read_bounded_head_tail(&p, LOG_HEAD_BYTES, LOG_TAIL_BYTES));
    let latest_log = instance_dir
        .map(|d| d.join("logs").join("latest.log"))
        .and_then(|p| read_bounded_head_tail(&p, LOG_HEAD_BYTES, LOG_TAIL_BYTES));
    let deostone_log =
        log_file.and_then(|p| read_bounded_head_tail(p, LOG_HEAD_BYTES, LOG_TAIL_BYTES));

    analyze_crash_inputs(
        hs_err.as_deref(),
        crash_report.as_deref(),
        latest_log.as_deref(),
        deostone_log.as_deref(),
        1,
        &mod_index,
        16384,
        4096,
    )
}

/// Analyzes raw log or crash-report text using the 4-tier cascade with an empty ModIndex.
pub fn analyze_crash_text(text: &str) -> Option<CrashDiagnosis> {
    let empty = ModIndex::default();
    analyze_crash_inputs(None, Some(text), None, None, 1, &empty, 16384, 4096)
}

/// Core 4-tier priority cascade over bounded crash artifacts.
#[allow(clippy::too_many_arguments)]
pub fn analyze_crash_inputs(
    hs_err_text: Option<&str>,
    crash_report_text: Option<&str>,
    latest_log_text: Option<&str>,
    deostone_log_text: Option<&str>,
    exit_code: i32,
    mod_index: &ModIndex,
    host_ram_mb: u64,
    current_xmx_mb: u32,
) -> Option<CrashDiagnosis> {
    // Tier 1: Native hs_err_pid problematic frame & OS exit codes
    if let Some(hs) = hs_err_text {
        if let Some(diag) = diagnose_tier1_hs_err(hs) {
            return Some(diag);
        }
    }
    if let Some(diag) = diagnose_tier1_exit_code(exit_code) {
        return Some(diag);
    }

    let text_sources: Vec<&str> = [
        crash_report_text,
        latest_log_text,
        deostone_log_text,
        hs_err_text,
    ]
    .into_iter()
    .flatten()
    .collect();

    // Tier 2: 26.3/26.4 Vulkan & SDL3 recovery
    for text in &text_sources {
        if let Some(diag) = diagnose_tier2_graphics(text) {
            return Some(diag);
        }
    }

    // Tier 3: OutOfMemoryError subtypes (off-heap vs Java heap)
    for text in &text_sources {
        if let Some(diag) = diagnose_tier3_oom(text, host_ram_mb, current_xmx_mb) {
            return Some(diag);
        }
    }

    // Tier 4: Fabric & 1.8.9 Ornithe mod culprits (and Java version mismatch)
    for text in &text_sources {
        if let Some(diag) = diagnose_tier4_mods(text, mod_index) {
            return Some(diag);
        }
    }

    None
}

// ============================================================================
// Tier 1: Native hs_err_pid & OS Exit Codes
// ============================================================================

fn diagnose_tier1_hs_err(hs_err: &str) -> Option<CrashDiagnosis> {
    let (module, evidence_line) = extract_hs_err_problematic_module(hs_err)?;
    let lower = module.to_ascii_lowercase();

    // Overlay hooks
    let overlay_name = if lower.starts_with("discordhook") {
        Some("Discord Overlay")
    } else if lower.starts_with("rtsshooks") {
        Some("RivaTuner (RTSS) Overlay")
    } else if lower.starts_with("gameoverlayrenderer") {
        Some("Steam Overlay")
    } else {
        None
    };

    if let Some(overlay) = overlay_name {
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeOverlayCrash {
                overlay: overlay.to_string(),
                module: module.clone(),
            },
            headline: format!(
                "{overlay} ({module}) crashed the native JVM process. Disable the overlay for Minecraft."
            ),
            evidence_line,
            primary_fix: Some(CrashFix::DisableOverlay {
                overlay_name: overlay.to_string(),
            }),
            secondary_fix: None,
        });
    }

    // GPU drivers
    let is_vulkan_driver = lower.starts_with("amdvlk")
        || lower.starts_with("igvk64")
        || lower.starts_with("libvulkan_")
        || lower.starts_with("nvwgf2um");
    let is_gl_driver = lower.starts_with("nvoglv")
        || lower.starts_with("nvlddmkm")
        || lower.starts_with("atio6axx");

    if is_vulkan_driver || is_gl_driver {
        let (primary_fix, secondary_fix) = if is_vulkan_driver {
            (
                Some(CrashFix::SwitchGraphicsBackend {
                    backend: "opengl".to_string(),
                }),
                Some(CrashFix::UpdateGpuDrivers),
            )
        } else {
            (
                Some(CrashFix::UpdateGpuDrivers),
                Some(CrashFix::SwitchGraphicsBackend {
                    backend: "opengl".to_string(),
                }),
            )
        };
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeGpuDriverCrash {
                module: module.clone(),
            },
            headline: format!(
                "Graphics driver crash inside native module '{module}'."
            ),
            evidence_line,
            primary_fix,
            secondary_fix,
        });
    }

    None
}

fn extract_hs_err_problematic_module(hs_err: &str) -> Option<(String, String)> {
    let mut lines = hs_err.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.contains("Problematic frame:") {
            // Check same line first (synthetic or compact format)
            if let Some(module) = parse_bracketed_native_module(trimmed) {
                return Some((module, trimmed.to_string()));
            }
            // Standard HotSpot format puts `# C  [module+0x...]` on the very next line
            if let Some(next_line) = lines.next() {
                let next_trimmed = next_line.trim();
                if let Some(module) = parse_bracketed_native_module(next_trimmed) {
                    return Some((module, next_trimmed.to_string()));
                }
            }
        }
    }
    None
}

fn parse_bracketed_native_module(line: &str) -> Option<String> {
    // Match `C [module+0x...]` or `C  [module+0x...]`
    let open = line.find('[')?;
    let before = &line[..open];
    if !(before.contains(" C ") || before.trim_end().ends_with(" C") || before.contains("# C")) {
        return None;
    }
    let rest = &line[open + 1..];
    let close = rest.find(']')?;
    let inside = &rest[..close];
    let module = inside.split('+').next()?.trim();
    if module.is_empty() {
        None
    } else {
        Some(module.to_string())
    }
}

fn diagnose_tier1_exit_code(exit_code: i32) -> Option<CrashDiagnosis> {
    let unsigned = exit_code as u32;
    match (exit_code, unsigned) {
        (_, 0xC000_0005) => Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeExitCode { exit_code },
            headline: "Native access violation (0xC0000005) — typically caused by a GPU driver, overlay hook, or corrupt native library.".to_string(),
            evidence_line: format!("Exit code {exit_code} (0x{unsigned:08X} STATUS_ACCESS_VIOLATION)"),
            primary_fix: Some(CrashFix::SwitchGraphicsBackend {
                backend: "opengl".to_string(),
            }),
            secondary_fix: Some(CrashFix::UpdateGpuDrivers),
        }),
        (_, 0xC000_0409) => Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeExitCode { exit_code },
            headline: "Native stack buffer overrun (0xC0000409) — usually triggered by a graphics driver or injected overlay.".to_string(),
            evidence_line: format!("Exit code {exit_code} (0x{unsigned:08X} STATUS_STACK_BUFFER_OVERRUN)"),
            primary_fix: Some(CrashFix::UpdateGpuDrivers),
            secondary_fix: None,
        }),
        (_, 0xC000_0374) => Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeExitCode { exit_code },
            headline: "Native heap corruption (0xC0000374) — caused by a native library, GPU driver, or overlay conflict.".to_string(),
            evidence_line: format!("Exit code {exit_code} (0x{unsigned:08X} STATUS_HEAP_CORRUPTION)"),
            primary_fix: Some(CrashFix::UpdateGpuDrivers),
            secondary_fix: None,
        }),
        (-805_306_369, _) => Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeExitCode { exit_code },
            headline: "Minecraft stopped responding and was terminated by Windows (-805306369 / 0xCFFFFFFF).".to_string(),
            evidence_line: "Exit code -805306369 (0xCFFFFFFF Windows Application Hang)".to_string(),
            primary_fix: Some(CrashFix::SwitchGraphicsBackend {
                backend: "opengl".to_string(),
            }),
            secondary_fix: None,
        }),
        (137, _) => Some(CrashDiagnosis {
            tier: CrashTier::Tier1Native,
            kind: CrashKind::NativeExitCode { exit_code },
            headline: "Process was killed by the Linux OOM killer (exit 137 / SIGKILL) due to system memory exhaustion.".to_string(),
            evidence_line: "Exit code 137 (SIGKILL / Linux OOM Killer)".to_string(),
            primary_fix: Some(CrashFix::LowerHeap { target_mb: 2048 }),
            secondary_fix: None,
        }),
        _ => None,
    }
}

// ============================================================================
// Tier 2: 26.3/26.4 Vulkan & SDL3 Recovery
// ============================================================================

fn diagnose_tier2_graphics(text: &str) -> Option<CrashDiagnosis> {
    let lower = text.to_ascii_lowercase();

    // Vulkan & graphics backend failure
    let vulkan_needles = [
        "vk_error_device_lost",
        "failed to load vulkan loader",
        "vulkan-1.dll",
        "backendcreationexception",
        "pixel format not accelerated",
    ];
    for needle in vulkan_needles {
        if let Some(evidence) = find_matching_line(text, needle) {
            return Some(CrashDiagnosis {
                tier: CrashTier::Tier2Graphics,
                kind: CrashKind::GraphicsDriverCrash,
                headline: "Vulkan / graphics backend initialization failed. Switch this instance to OpenGL.".to_string(),
                evidence_line: evidence,
                primary_fix: Some(CrashFix::SwitchGraphicsBackend {
                    backend: "opengl".to_string(),
                }),
                secondary_fix: Some(CrashFix::UpdateGpuDrivers),
            });
        }
    }

    // Iris crashing under Vulkan
    if (lower.contains("iris") || lower.contains("net.irisshaders"))
        && (lower.contains("vulkan") || lower.contains("vk_error") || lower.contains("vkresult"))
    {
        let evidence = find_matching_line(text, "iris")
            .or_else(|| find_matching_line(text, "vulkan"))
            .unwrap_or_else(|| "Iris shaders crashed under Vulkan backend".to_string());
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier2Graphics,
            kind: CrashKind::GraphicsDriverCrash,
            headline: "Iris shaders crashed under the Vulkan backend. Switch this instance to OpenGL.".to_string(),
            evidence_line: evidence,
            primary_fix: Some(CrashFix::SwitchGraphicsBackend {
                backend: "opengl".to_string(),
            }),
            secondary_fix: None,
        });
    }

    // SDL3 fullscreen crash
    let sdl_fullscreen = lower.contains("sdl_setwindowfullscreen")
        || ((lower.contains("sdl3") || lower.contains("libsdl3") || lower.contains("org.lwjgl.sdl"))
            && lower.contains("fullscreen"))
        || (lower.contains("glfwsetwindowmonitor") && lower.contains("error"));
    if sdl_fullscreen {
        let evidence = find_matching_line(text, "sdl_setwindowfullscreen")
            .or_else(|| find_matching_line(text, "fullscreen"))
            .or_else(|| find_matching_line(text, "sdl3"))
            .unwrap_or_else(|| "SDL3 fullscreen initialization crash".to_string());
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier2Graphics,
            kind: CrashKind::SdlFullscreenCrash,
            headline: "SDL3 crashed while entering fullscreen mode. Reset this instance to windowed mode.".to_string(),
            evidence_line: evidence,
            primary_fix: Some(CrashFix::ResetWindowedMode),
            secondary_fix: None,
        });
    }

    None
}

// ============================================================================
// Tier 3: OutOfMemoryError Subtypes (Off-Heap vs Java Heap)
// ============================================================================

fn diagnose_tier3_oom(
    text: &str,
    host_ram_mb: u64,
    current_xmx_mb: u32,
) -> Option<CrashDiagnosis> {
    let lower = text.to_ascii_lowercase();

    // Off-heap OOMs MUST be checked first and MUST NOT suggest raising -Xmx.
    let off_heap_patterns = [
        ("direct buffer memory", "Direct buffer memory"),
        ("metaspace", "Metaspace"),
        (
            "unable to create new native thread",
            "Native thread exhaustion",
        ),
        (
            "insufficientmemory",
            "Insufficient native memory",
        ),
        (
            "there is insufficient memory for the java runtime environment",
            "Insufficient native memory",
        ),
    ];

    for (needle, label) in off_heap_patterns {
        if lower.contains(needle)
            && (lower.contains("outofmemoryerror")
                || needle == "insufficientmemory"
                || needle.starts_with("there is insufficient memory"))
        {
            let evidence = find_matching_line(text, needle)
                .unwrap_or_else(|| format!("Off-heap OutOfMemoryError: {label}"));
            let lower_target = if current_xmx_mb >= 3072 {
                Some(CrashFix::LowerHeap {
                    target_mb: (current_xmx_mb - 1024).max(2048),
                })
            } else {
                None
            };
            return Some(CrashDiagnosis {
                tier: CrashTier::Tier3OutOfMemory,
                kind: CrashKind::OffHeapOutOfMemory {
                    subtype: label.to_string(),
                },
                headline: format!(
                    "Off-heap memory exhausted ({label}) — do not raise -Xmx; lower heap allocation or close background apps."
                ),
                evidence_line: evidence,
                primary_fix: lower_target,
                secondary_fix: None,
            });
        }
    }

    // Java heap OOM
    let is_heap_oom = lower.contains("java heap space")
        || lower.contains("gc overhead limit exceeded")
        || lower.contains("outofmemoryerror");
    if is_heap_oom {
        let evidence = find_matching_line(text, "java heap space")
            .or_else(|| find_matching_line(text, "gc overhead limit exceeded"))
            .or_else(|| find_matching_line(text, "outofmemoryerror"))
            .unwrap_or_else(|| "java.lang.OutOfMemoryError: Java heap space".to_string());

        // Safe cap strictly below 75% of host RAM (use 70%, max 12 GB).
        let max_safe_mb = ((host_ram_mb.saturating_mul(70)) / 100).min(12288) as u32;
        let base_mb = current_xmx_mb.max(2048);
        let proposed_mb = (base_mb + 1024).min(max_safe_mb);
        let primary_fix = if proposed_mb > current_xmx_mb && proposed_mb >= 2048 {
            Some(CrashFix::RaiseHeap {
                target_mb: proposed_mb,
            })
        } else {
            None
        };

        let headline = match &primary_fix {
            Some(CrashFix::RaiseHeap { target_mb }) => format!(
                "Minecraft ran out of Java heap memory. Raise heap limit to {:.1} GB or switch to G1GC.",
                *target_mb as f64 / 1024.0
            ),
            _ => "Minecraft ran out of Java heap memory. Switch to G1GC or reduce render distance / mod count.".to_string(),
        };

        return Some(CrashDiagnosis {
            tier: CrashTier::Tier3OutOfMemory,
            kind: CrashKind::OutOfMemory,
            headline,
            evidence_line: evidence,
            primary_fix,
            secondary_fix: None,
        });
    }

    None
}

// ============================================================================
// Tier 4: Fabric & 1.8.9 Ornithe Mod Culprits
// ============================================================================

fn diagnose_tier4_mods(text: &str, mod_index: &ModIndex) -> Option<CrashDiagnosis> {
    if let Some(evidence) = find_matching_line(text, "unsupported class file major version") {
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier4ModCulprit,
            kind: CrashKind::WrongJavaVersion,
            headline: "Incompatible Java version for this Minecraft version or mod.".to_string(),
            evidence_line: evidence,
            primary_fix: None,
            secondary_fix: None,
        });
    }

    // 1. ModResolutionException (missing dependency or conflict)
    if text.contains("ModResolutionException")
        || text.to_ascii_lowercase().contains("requires any version of ")
        || text.to_ascii_lowercase().contains("requires version ")
    {
        if let Some((mod_id, evidence)) = extract_missing_dependency_mod(text) {
            let primary_fix = mod_index.lookup_mod(&mod_id).map(|jar_path| {
                CrashFix::DisableMod {
                    mod_id: mod_id.clone(),
                    jar_path,
                }
            });
            return Some(CrashDiagnosis {
                tier: CrashTier::Tier4ModCulprit,
                kind: CrashKind::MissingModDependency {
                    mod_id: mod_id.clone(),
                },
                headline: format!(
                    "Mod resolution failed: missing or incompatible dependency '{mod_id}'."
                ),
                evidence_line: evidence,
                primary_fix,
                secondary_fix: None,
            });
        }
    }

    // 2. MixinApplyError / InvalidInjectionException
    if text.contains("MixinApplyError") || text.contains("InvalidInjectionException") {
        let (mod_id, cfg_name, evidence) = extract_mixin_culprit(text);
        let resolved = mod_id
            .as_deref()
            .and_then(|id| {
                mod_index
                    .lookup_mod(id)
                    .map(|jar| (id.to_string(), jar))
            })
            .or_else(|| {
                cfg_name
                    .as_deref()
                    .and_then(|cfg| mod_index.lookup_mixin_config(cfg))
            });

        let effective_mod_id = resolved
            .as_ref()
            .map(|(id, _)| id.clone())
            .or(mod_id);
        let primary_fix = resolved.map(|(id, jar_path)| CrashFix::DisableMod {
            mod_id: id,
            jar_path,
        });

        let headline = match &effective_mod_id {
            Some(id) => format!("Mixin conflict caused by mod '{id}'."),
            None => "Mixin conflict detected while loading mods.".to_string(),
        };
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier4ModCulprit,
            kind: CrashKind::MixinConflict {
                mod_id: effective_mod_id,
            },
            headline,
            evidence_line: evidence,
            primary_fix,
            secondary_fix: None,
        });
    }

    // 3. Fabric/Ornithe entrypoint crash:
    //    `Could not execute entrypoint stage '...' due to errors, provided by '<mod_id>'`
    if let Some((mod_id, evidence)) = extract_entrypoint_culprit(text) {
        let primary_fix = mod_index
            .lookup_mod(&mod_id)
            .map(|jar_path| CrashFix::DisableMod {
                mod_id: mod_id.clone(),
                jar_path,
            });
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier4ModCulprit,
            kind: CrashKind::ModEntrypointCrash {
                mod_id: mod_id.clone(),
            },
            headline: format!("Mod '{mod_id}' crashed during startup entrypoint initialization."),
            evidence_line: evidence,
            primary_fix,
            secondary_fix: None,
        });
    }

    // 4. Deepest `Caused by:` stack frame mapped through ModIndex
    if let Some((mod_id, jar_path, evidence)) = extract_deepest_caused_by_mod(text, mod_index) {
        return Some(CrashDiagnosis {
            tier: CrashTier::Tier4ModCulprit,
            kind: CrashKind::ModStackCrash {
                mod_id: mod_id.clone(),
            },
            headline: format!("Crash originated in mod '{mod_id}'."),
            evidence_line: evidence,
            primary_fix: Some(CrashFix::DisableMod { mod_id, jar_path }),
            secondary_fix: None,
        });
    }

    None
}

fn find_matching_line(text: &str, needle_lower: &str) -> Option<String> {
    for line in text.lines() {
        if line.to_ascii_lowercase().contains(needle_lower) {
            return Some(truncate_evidence(line.trim()));
        }
    }
    None
}

fn truncate_evidence(s: &str) -> String {
    const MAX_LEN: usize = 240;
    if s.len() <= MAX_LEN {
        s.to_string()
    } else {
        let mut end = MAX_LEN;
        while !s.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...", &s[..end])
    }
}

fn extract_missing_dependency_mod(text: &str) -> Option<(String, String)> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("requires any version of ") {
            let rest = &line[idx + "requires any version of ".len()..];
            if let Some(mod_id) = clean_mod_token(rest) {
                return Some((mod_id, truncate_evidence(line.trim())));
            }
        }
        if let Some(idx) = lower.find("requires version ") {
            let after = &lower[idx..];
            if let Some(of_idx) = after.find(" of ") {
                let rest = &line[idx + of_idx + " of ".len()..];
                if let Some(mod_id) = clean_mod_token(rest) {
                    return Some((mod_id, truncate_evidence(line.trim())));
                }
            }
        }
        if let Some(idx) = lower.find("install ") {
            if lower.contains("missing") || lower.contains("requires") {
                let rest = &line[idx + "install ".len()..];
                if let Some(mod_id) = clean_mod_token(rest) {
                    return Some((mod_id, truncate_evidence(line.trim())));
                }
            }
        }
    }
    None
}

fn extract_mixin_culprit(text: &str) -> (Option<String>, Option<String>, String) {
    let mut best_mod_id: Option<String> = None;
    let mut best_cfg: Option<String> = None;
    let mut evidence: Option<String> = None;

    for line in text.lines() {
        if !(line.contains("MixinApplyError")
            || line.contains("InvalidInjectionException")
            || line.contains("mixins.json")
            || line.contains("from mod "))
        {
            continue;
        }
        if evidence.is_none()
            && (line.contains("MixinApplyError") || line.contains("InvalidInjectionException"))
        {
            evidence = Some(truncate_evidence(line.trim()));
        }

        // Pattern: `Mixin [<cfg>:<Class> from mod <mod_id>]` or `Mixin [<cfg>:<Class>]`
        if let Some(idx) = line.find("Mixin [") {
            let rest = &line[idx + "Mixin [".len()..];
            if let Some(end) = rest.find(']') {
                let inside = &rest[..end];
                if let Some(colon) = inside.find(':') {
                    let cfg = inside[..colon].trim();
                    if !cfg.is_empty() && best_cfg.is_none() {
                        best_cfg = Some(cfg.to_string());
                    }
                }
                let inside_lower = inside.to_ascii_lowercase();
                if let Some(fm) = inside_lower.find("from mod ") {
                    let after = &inside[fm + "from mod ".len()..];
                    if let Some(id) = clean_mod_token(after) {
                        best_mod_id = Some(id);
                    }
                }
            }
        }

        let lower = line.to_ascii_lowercase();
        if best_mod_id.is_none() {
            if let Some(idx) = lower.find("from mod ") {
                let rest = &line[idx + "from mod ".len()..];
                if let Some(id) = clean_mod_token(rest) {
                    best_mod_id = Some(id);
                }
            }
        }

        if best_cfg.is_none() {
            if let Some(idx) = lower.find("in config [") {
                let rest = &line[idx + "in config [".len()..];
                if let Some(end) = rest.find(']') {
                    let cfg = rest[..end].trim();
                    if !cfg.is_empty() {
                        best_cfg = Some(cfg.to_string());
                    }
                }
            } else if let Some(idx) = lower.find(".mixins.json") {
                let prefix = &line[..idx];
                let start = prefix
                    .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.')
                    .map(|i| i + 1)
                    .unwrap_or(0);
                let candidate = format!("{}.mixins.json", prefix[start..].trim());
                if !candidate.is_empty() {
                    best_cfg = Some(candidate);
                }
            }
        }
    }

    if best_mod_id.is_none() {
        if let Some(ref cfg) = best_cfg {
            best_mod_id = mod_id_from_mixin_config(cfg);
        }
    }

    let ev = evidence.unwrap_or_else(|| "MixinApplyError".to_string());
    (best_mod_id, best_cfg, ev)
}

fn extract_entrypoint_culprit(text: &str) -> Option<(String, String)> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("could not execute entrypoint stage") && lower.contains("provided by '") {
            let marker = "provided by '";
            if let Some(idx) = lower.find(marker) {
                let rest = &line[idx + marker.len()..];
                let end = rest.find('\'').unwrap_or(rest.len());
                if let Some(mod_id) = clean_mod_token(&rest[..end]) {
                    return Some((mod_id, truncate_evidence(line.trim())));
                }
            }
        }
    }
    None
}

fn extract_deepest_caused_by_mod(
    text: &str,
    mod_index: &ModIndex,
) -> Option<(String, PathBuf, String)> {
    if mod_index.by_package_prefix.is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let last_caused_idx = lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("Caused by:"))?;

    let caused_line = lines[last_caused_idx].trim();
    for line in lines.iter().skip(last_caused_idx + 1).take(40) {
        let trimmed = line.trim();
        let Some(after_at) = trimmed.strip_prefix("at ") else {
            if !trimmed.is_empty() && !trimmed.starts_with("...") {
                break;
            }
            continue;
        };
        let method_part = after_at.split('(').next().unwrap_or(after_at);
        // Strip method name after last '.' to get full class name
        let Some(last_dot) = method_part.rfind('.') else {
            continue;
        };
        let class_name = &method_part[..last_dot];
        if let Some((mod_id, jar_path)) = mod_index.lookup_stack_class(class_name) {
            return Some((
                mod_id,
                jar_path,
                truncate_evidence(&format!("{caused_line} ({trimmed})")),
            ));
        }
    }
    None
}

fn mod_id_from_mixin_config(config_name: &str) -> Option<String> {
    let trimmed = config_name.trim();
    let stripped = trimmed
        .strip_suffix(".mixins.json")
        .or_else(|| trimmed.strip_suffix("-mixins.json"))
        .or_else(|| trimmed.strip_suffix(".mixin.json"))
        .or_else(|| trimmed.strip_suffix(".json"))
        .unwrap_or(trimmed);
    let stripped = stripped.strip_prefix("mixins.").unwrap_or(stripped);
    clean_mod_token(stripped)
}

fn clean_mod_token(raw: &str) -> Option<String> {
    let token = raw
        .split_whitespace()
        .next()?
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// Atomically applies an actionable [`CrashFix`] to `instance_dir` and returns a status summary.
pub fn apply_crash_fix(instance_dir: &Path, fix: &CrashFix) -> Result<String> {
    match fix {
        CrashFix::SwitchGraphicsBackend { backend } => {
            let options_path = instance_dir.join("options.txt");
            let existing = fs::read_to_string(&options_path).unwrap_or_default();
            let mut managed = BTreeMap::new();
            managed.insert("preferredGraphicsBackend".to_string(), backend.clone());
            if existing.contains("graphicsApiPreference:") || backend.eq_ignore_ascii_case("opengl")
            {
                let pref = if backend.eq_ignore_ascii_case("opengl") {
                    GraphicsApiOverride::OpenGL.to_options_preference()
                } else {
                    GraphicsApiOverride::Auto.to_options_preference()
                };
                managed.insert("graphicsApiPreference".to_string(), pref.to_string());
            }
            merge_options_file(&options_path, &managed)?;

            let meta_path = instance_meta_path(instance_dir);
            if meta_path.is_file() {
                if let Ok(bytes) = fs::read(&meta_path) {
                    if let Ok(mut meta) =
                        serde_json::from_slice::<crate::instances::InstanceMetadata>(&bytes)
                    {
                        if backend.eq_ignore_ascii_case("opengl") {
                            meta.force_opengl = true;
                            meta.graphics_api_override = GraphicsApiOverride::OpenGL;
                        }
                        let _ = save_instance_metadata(instance_dir, &meta);
                    }
                }
            }
            Ok(format!("Switched graphics backend to {backend}."))
        }
        CrashFix::ResetWindowedMode => {
            let mut managed = BTreeMap::new();
            managed.insert("fullscreen".to_string(), "false".to_string());
            merge_options_file(&instance_dir.join("options.txt"), &managed)?;
            Ok("Reset instance to windowed mode (fullscreen:false).".to_string())
        }
        CrashFix::RaiseHeap { target_mb } | CrashFix::LowerHeap { target_mb } => {
            let meta_path = instance_meta_path(instance_dir);
            if meta_path.is_file() {
                let bytes = fs::read(&meta_path).map_err(|e| {
                    LaunchError::io(format!("failed to read {}", meta_path.display()), e)
                })?;
                let mut meta: crate::instances::InstanceMetadata = serde_json::from_slice(&bytes)
                    .map_err(|e| {
                    LaunchError::json(format!("failed to parse {}", meta_path.display()), e)
                })?;
                meta.heap_override_mb = Some(*target_mb);
                save_instance_metadata(instance_dir, &meta)?;
            }
            Ok(format!(
                "Set instance heap limit to {:.1} GB ({target_mb} MB).",
                *target_mb as f64 / 1024.0
            ))
        }
        CrashFix::DisableMod { mod_id, jar_path } => {
            if !jar_path.exists() {
                return Err(LaunchError::Other(format!(
                    "mod jar {} not found",
                    jar_path.display()
                )));
            }
            let disabled_name = format!(
                "{}.disabled",
                jar_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("mod.jar")
            );
            let dest = jar_path.with_file_name(disabled_name);
            fs::rename(jar_path, &dest).map_err(|e| {
                LaunchError::io(
                    format!(
                        "failed to disable mod '{}' ({})",
                        mod_id,
                        jar_path.display()
                    ),
                    e,
                )
            })?;
            Ok(format!("Disabled mod '{mod_id}'."))
        }
        CrashFix::DisableOverlay { overlay_name } => Ok(format!(
            "Disable {overlay_name} in its application settings, then relaunch."
        )),
        CrashFix::UpdateGpuDrivers => {
            Ok("Update your GPU drivers from NVIDIA / AMD / Intel, then relaunch.".to_string())
        }
    }
}

#[derive(Debug, Deserialize)]
struct MclogsResponse {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Redacts local OS user paths, session/access tokens, and IPv4 addresses from `raw_log`
/// and prepends a compact `hardware_header` for safe sharing on `mclo.gs`.
pub fn redact_log_for_sharing(raw_log: &str, hardware_header: &str) -> String {
    let mut out = String::with_capacity(hardware_header.len() + raw_log.len() + 32);
    let header = hardware_header.trim();
    if !header.is_empty() {
        out.push_str(header);
        out.push_str("\n\n");
    }

    for (idx, line) in raw_log.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let s1 = redact_user_paths(line);
        let s2 = redact_tokens(&s1);
        let s3 = redact_ipv4(&s2);
        out.push_str(&s3);
    }
    if raw_log.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Uploads redacted log content to `https://api.mclo.gs/1/log` and returns the shareable URL.
pub async fn upload_to_mclogs(content: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("deostone/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| LaunchError::Other(format!("failed to build HTTP client: {e}")))?;

    let resp = client
        .post(MCLOGS_API_URL)
        .form(&[("content", content)])
        .send()
        .await
        .map_err(|e| LaunchError::Other(format!("mclo.gs request failed: {e}")))?;

    let status = resp.status();
    let parsed: MclogsResponse = resp
        .json()
        .await
        .map_err(|e| LaunchError::Other(format!("invalid mclo.gs response ({status}): {e}")))?;

    if parsed.success {
        parsed
            .url
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| LaunchError::Other("mclo.gs returned success without URL".to_string()))
    } else {
        Err(LaunchError::Other(format!(
            "mclo.gs upload rejected ({status}): {}",
            parsed.error.unwrap_or_else(|| "unknown error".to_string())
        )))
    }
}

fn redact_user_paths(input: &str) -> String {
    let mut s = redact_path_prefix(input, ":\\users\\", true);
    s = redact_path_prefix(&s, ":/users/", true);
    s = redact_path_prefix(&s, "/home/", false);
    redact_path_prefix(&s, "/users/", false)
}

fn redact_path_prefix(input: &str, needle_lower: &str, has_drive_prefix: bool) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_idx) = lower[cursor..].find(needle_lower) {
        let match_start = cursor + rel_idx;
        if has_drive_prefix {
            let valid_drive = match_start >= 1
                && input.as_bytes()[match_start - 1].is_ascii_alphabetic()
                && (match_start == 1
                    || !input.as_bytes()[match_start - 2].is_ascii_alphanumeric());
            if !valid_drive {
                let advance = match_start + needle_lower.len();
                out.push_str(&input[cursor..advance]);
                cursor = advance;
                continue;
            }
        } else if match_start > 0 {
            let prev = input.as_bytes()[match_start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                let advance = match_start + needle_lower.len();
                out.push_str(&input[cursor..advance]);
                cursor = advance;
                continue;
            }
        }

        let after_prefix = match_start + needle_lower.len();
        let rest = &input[after_prefix..];
        let user_end_rel = rest
            .find(|c: char| c == '\\' || c == '/' || c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(rest.len());

        out.push_str(&input[cursor..after_prefix]);
        if user_end_rel > 0 {
            out.push_str("<REDACTED>");
            cursor = after_prefix + user_end_rel;
        } else {
            cursor = after_prefix;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn redact_tokens(input: &str) -> String {
    let mut current = input.to_string();
    for marker in [
        "--accessToken ",
        "--accessToken=",
        "accessToken=",
        "access_token=",
        "\"accessToken\":\"",
        "\"access_token\":\"",
        "Session ID is token:",
        "Session ID is ",
        "Bearer ",
    ] {
        current = redact_after_marker(&current, marker);
    }
    current
}

fn redact_after_marker(input: &str, marker: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let marker_lower = marker.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_idx) = lower[cursor..].find(&marker_lower) {
        let start = cursor + rel_idx;
        let after = start + marker.len();
        out.push_str(&input[cursor..after]);

        let rest = &input[after..];
        let tok_end = rest
            .find(|c: char| {
                c.is_whitespace() || c == '"' || c == '\'' || c == ')' || c == ',' || c == '&'
            })
            .unwrap_or(rest.len());

        if tok_end > 0 {
            out.push_str("<REDACTED>");
            cursor = after + tok_end;
        } else {
            cursor = after;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn redact_ipv4(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'.');
            if prev_ok {
                if let Some(end) = match_ipv4_at(input, i) {
                    out.push_str("<REDACTED_IP>");
                    i = end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_ipv4_at(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut pos = start;
    for octet_idx in 0..4 {
        let dig_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let len = pos - dig_start;
        if len == 0 || len > 3 {
            return None;
        }
        let val: u16 = s[dig_start..pos].parse().ok()?;
        if val > 255 {
            return None;
        }
        if octet_idx < 3 {
            if pos >= bytes.len() || bytes[pos] != b'.' {
                return None;
            }
            pos += 1;
        }
    }
    if pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'.') {
        return None;
    }
    Some(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "deostone-crash-test-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_test_mod_jar(path: &Path, fabric_mod_json: &str) {
        let file = File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(fabric_mod_json.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn bounded_log_reading_caps_head_tail_and_hs_err() {
        let dir = temp_test_dir("bounded");
        let big_log = dir.join("latest.log");
        let mut data = Vec::with_capacity(800 * 1024);
        data.extend_from_slice(b"HEAD_MARKER\n");
        data.resize(700 * 1024, b'A');
        data.extend_from_slice(b"\nTAIL_MARKER\n");
        fs::write(&big_log, &data).unwrap();

        let bounded = read_bounded_head_tail(&big_log, LOG_HEAD_BYTES, LOG_TAIL_BYTES).unwrap();
        assert!(bounded.starts_with("HEAD_MARKER"));
        assert!(bounded.ends_with("TAIL_MARKER\n"));
        assert!(bounded.contains("...[deostone truncated]..."));
        assert!(bounded.len() <= (LOG_HEAD_BYTES + LOG_TAIL_BYTES + 64) as usize);

        let big_hs = dir.join("hs_err_pid1234.log");
        let hs_data = vec![b'B'; 200 * 1024];
        fs::write(&big_hs, &hs_data).unwrap();
        let hs_read = read_bounded_head(&big_hs, HS_ERR_MAX_BYTES).unwrap();
        assert_eq!(hs_read.len(), HS_ERR_MAX_BYTES as usize);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tier1_classifies_hs_err_drivers_overlays_and_os_exit_codes() {
        let empty = ModIndex::default();

        let nv_hs = "# A fatal error has been detected by the Java Runtime Environment:\n\
                     # Problematic frame:\n\
                     # C  [nvoglv64.dll+0x123456]\n";
        let d_nv = analyze_crash_inputs(Some(nv_hs), None, None, None, 1, &empty, 16384, 4096)
            .expect("should classify nvoglv64");
        assert_eq!(d_nv.tier, CrashTier::Tier1Native);
        assert!(matches!(
            d_nv.kind,
            CrashKind::NativeGpuDriverCrash { ref module } if module == "nvoglv64.dll"
        ));

        let amd_vk_hs = "# Problematic frame:\n# C  [amdvlk64.dll+0x99ab]\n";
        let d_amd =
            analyze_crash_inputs(Some(amd_vk_hs), None, None, None, 1, &empty, 16384, 4096)
                .expect("should classify amdvlk64");
        assert_eq!(d_amd.tier, CrashTier::Tier1Native);
        assert_eq!(
            d_amd.primary_fix,
            Some(CrashFix::SwitchGraphicsBackend {
                backend: "opengl".to_string()
            })
        );

        let discord_hs = "# Problematic frame:\n# C  [DiscordHook64.dll+0x4420]\n";
        let d_ov =
            analyze_crash_inputs(Some(discord_hs), None, None, None, 1, &empty, 16384, 4096)
                .expect("should classify DiscordHook64");
        assert_eq!(d_ov.tier, CrashTier::Tier1Native);
        assert!(matches!(
            d_ov.primary_fix,
            Some(CrashFix::DisableOverlay { .. })
        ));

        // Windows unsigned hex exit codes & Linux OOM killer 137
        let access_viol = 0xC000_0005u32 as i32;
        let d_av = analyze_crash_inputs(None, None, None, None, access_viol, &empty, 16384, 4096)
            .expect("should classify 0xC0000005");
        assert_eq!(d_av.tier, CrashTier::Tier1Native);
        assert!(d_av.evidence_line.contains("0xC0000005"));

        let d_hang = analyze_crash_inputs(None, None, None, None, -805_306_369, &empty, 16384, 4096)
            .expect("should classify -805306369");
        assert_eq!(d_hang.tier, CrashTier::Tier1Native);

        let d_137 = analyze_crash_inputs(None, None, None, None, 137, &empty, 16384, 4096)
            .expect("should classify Linux exit 137");
        assert_eq!(d_137.tier, CrashTier::Tier1Native);
        assert!(matches!(d_137.primary_fix, Some(CrashFix::LowerHeap { .. })));
    }

    #[test]
    fn tier2_vulkan_and_sdl3_fixes_apply_atomically() {
        let dir = temp_test_dir("tier2");
        let options_path = dir.join("options.txt");
        fs::write(
            &options_path,
            "fov:0.5\ngraphicsApiPreference:prefer_vulkan\nfullscreen:true\n",
        )
        .unwrap();

        let vk_log = "ERROR: VK_ERROR_DEVICE_LOST during swapchain present";
        let diag = analyze_crash_text(vk_log).expect("should diagnose Vulkan crash");
        assert_eq!(diag.tier, CrashTier::Tier2Graphics);
        assert_eq!(
            diag.primary_fix,
            Some(CrashFix::SwitchGraphicsBackend {
                backend: "opengl".to_string()
            })
        );

        apply_crash_fix(&dir, diag.primary_fix.as_ref().unwrap()).unwrap();
        let updated = fs::read_to_string(&options_path).unwrap();
        assert!(updated.contains("preferredGraphicsBackend:opengl"));
        assert!(updated.contains("graphicsApiPreference:prefer_opengl"));
        assert!(updated.contains("fov:0.5"));

        let sdl_log = "FATAL: SDL_SetWindowFullscreen failed with SDL3 display mode error";
        let sdl_diag = analyze_crash_text(sdl_log).expect("should diagnose SDL3 fullscreen");
        assert_eq!(sdl_diag.tier, CrashTier::Tier2Graphics);
        assert_eq!(sdl_diag.primary_fix, Some(CrashFix::ResetWindowedMode));

        apply_crash_fix(&dir, &CrashFix::ResetWindowedMode).unwrap();
        let updated2 = fs::read_to_string(&options_path).unwrap();
        assert!(updated2.contains("fullscreen:false"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tier3_differentiates_heap_vs_off_heap_oom() {
        let empty = ModIndex::default();

        // Java heap OOM on 16 GB host with 4 GB current Xmx -> raises safely below 75% (< 12288 MB)
        let heap_log = "java.lang.OutOfMemoryError: Java heap space";
        let d_heap = analyze_crash_inputs(None, Some(heap_log), None, None, 1, &empty, 16384, 4096)
            .expect("should diagnose heap OOM");
        assert_eq!(d_heap.tier, CrashTier::Tier3OutOfMemory);
        assert_eq!(d_heap.kind, CrashKind::OutOfMemory);
        match d_heap.primary_fix {
            Some(CrashFix::RaiseHeap { target_mb }) => {
                assert!(target_mb > 4096);
                assert!((target_mb as u64) * 100 < 16384 * 75);
            }
            other => panic!("expected RaiseHeap, got {other:?}"),
        }

        // Off-heap OOMs MUST NOT suggest RaiseHeap
        for off_heap_log in [
            "java.lang.OutOfMemoryError: Direct buffer memory",
            "java.lang.OutOfMemoryError: Metaspace",
            "java.lang.OutOfMemoryError: unable to create new native thread",
            "There is insufficient memory for the Java Runtime Environment to continue.",
        ] {
            let d_off = analyze_crash_inputs(
                None,
                Some(off_heap_log),
                None,
                None,
                1,
                &empty,
                16384,
                4096,
            )
            .expect("should diagnose off-heap OOM");
            assert_eq!(d_off.tier, CrashTier::Tier3OutOfMemory);
            assert!(matches!(d_off.kind, CrashKind::OffHeapOutOfMemory { .. }));
            assert!(!matches!(d_off.primary_fix, Some(CrashFix::RaiseHeap { .. })));
        }
    }

    #[test]
    fn tier4_resolves_mixin_entrypoint_and_deepest_stack_via_mod_index() {
        let dir = temp_test_dir("tier4");
        let mods_dir = dir.join("mods");
        fs::create_dir_all(&mods_dir).unwrap();

        let bad_jar = mods_dir.join("brokenmod-1.0.jar");
        write_test_mod_jar(
            &bad_jar,
            r#"{
                "id": "brokenmod",
                "mixins": ["broken.mixins.json"],
                "entrypoints": {
                    "client": ["com.example.brokenmod.BrokenClientInit"]
                }
            }"#,
        );

        let index = ModIndex::from_mods_dir(&mods_dir);
        assert_eq!(index.lookup_mod("brokenmod"), Some(bad_jar.clone()));
        assert_eq!(
            index.lookup_mixin_config("broken.mixins.json"),
            Some(("brokenmod".to_string(), bad_jar.clone()))
        );

        // 1. MixinApplyError
        let mixin_log = "org.spongepowered.asm.mixin.transformer.throwables.MixinApplyError: \
                         Mixin [broken.mixins.json:ClientMixin from mod brokenmod] failed";
        let d_mix = analyze_crash_inputs(None, Some(mixin_log), None, None, 1, &index, 16384, 4096)
            .expect("should diagnose MixinApplyError");
        assert_eq!(d_mix.tier, CrashTier::Tier4ModCulprit);
        assert_eq!(
            d_mix.primary_fix,
            Some(CrashFix::DisableMod {
                mod_id: "brokenmod".to_string(),
                jar_path: bad_jar.clone()
            })
        );

        // 2. Entrypoint crash
        let ep_log = "java.lang.RuntimeException: Could not execute entrypoint stage 'client' due to errors, provided by 'brokenmod'!";
        let d_ep = analyze_crash_inputs(None, Some(ep_log), None, None, 1, &index, 16384, 4096)
            .expect("should diagnose entrypoint crash");
        assert_eq!(d_ep.tier, CrashTier::Tier4ModCulprit);
        assert_eq!(
            d_ep.kind,
            CrashKind::ModEntrypointCrash {
                mod_id: "brokenmod".to_string()
            }
        );
        assert_eq!(
            d_ep.primary_fix,
            Some(CrashFix::DisableMod {
                mod_id: "brokenmod".to_string(),
                jar_path: bad_jar.clone()
            })
        );

        // 3. Deepest Caused by: stack frame
        let stack_log = "java.lang.RuntimeException: Failed to tick\n\
                         \tat net.minecraft.client.Minecraft.tick(Minecraft.java:100)\n\
                         Caused by: java.lang.NullPointerException: boom\n\
                         \tat com.example.brokenmod.RenderHelper.draw(RenderHelper.java:42)\n";
        let d_stack =
            analyze_crash_inputs(None, Some(stack_log), None, None, 1, &index, 16384, 4096)
                .expect("should diagnose deepest Caused by stack frame");
        assert_eq!(d_stack.tier, CrashTier::Tier4ModCulprit);
        assert_eq!(
            d_stack.primary_fix,
            Some(CrashFix::DisableMod {
                mod_id: "brokenmod".to_string(),
                jar_path: bad_jar.clone()
            })
        );

        // 4. DisableMod renames .jar -> .jar.disabled
        apply_crash_fix(&dir, d_mix.primary_fix.as_ref().unwrap()).unwrap();
        assert!(!bad_jar.exists());
        assert!(mods_dir.join("brokenmod-1.0.jar.disabled").is_file());

        // 5. Abnormal exit detection with exit_code == 0 + startedCleanly:false
        fs::write(dir.join("options.txt"), "startedCleanly:false\n").unwrap();
        assert!(is_abnormal_exit(0, &dir, SystemTime::now()));

        let _ = fs::remove_dir_all(&dir);
    }
}
