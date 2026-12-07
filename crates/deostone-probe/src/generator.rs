use std::collections::BTreeMap;

use crate::model::{
    DisplaySession, GcKind, GpuInfo, GpuVendor, HardwareProfile, JvmProfile, MinecraftOptions,
    PerformanceProfile, ProfileConfig, TargetOs,
};

const HEAP_FLOOR_MB: i64 = 1536;
const HEAP_CAP_MB: i64 = 4096;
const HEAP_STEP_MB: i64 = 256;
const BG_MARGIN_MB: u64 = 400;
const OFF_HEAP_BASE_MB: u64 = 650;
const HEADROOM_THRESHOLD_MB: i64 = 1024;
const LOW_HEADROOM_XMS_MB: u64 = 1024;
const LOW_HEADROOM_XMX_MB: u64 = 2048;
const ZGC_MIN_CORES: usize = 6;
// Real 16 GB systems typically expose ~15.5-15.9 GiB usable RAM after firmware/kernel reservation.
const ZGC_MIN_RAM_MB: u64 = 15 * 1024;

const RESCUE_RAM_CEILING_MB: u64 = 4608;
const INTEL_GEN4_GM45_G45: &[u32] = &[
    0x2A42, 0x2E02, 0x2E12, 0x2E22, 0x2E32, 0x2E42, 0x2E92,
];
const INTEL_GEN5_IRONLAKE: &[u32] = &[0x0042, 0x0046];
const INTEL_GEN6_SANDY_BRIDGE: &[u32] = &[
    0x0102, 0x010A, 0x0112, 0x0122, 0x0106, 0x0116, 0x0126,
];

/// Returns `Some(reason)` when the probed hardware requires Potato / OpenGL 2.1 Rescue Mode.
pub fn detect_rescue_mode(hw: &HardwareProfile) -> Option<String> {
    if let Some(gpu) = &hw.primary_gpu {
        let is_intel = gpu.vendor == GpuVendor::Intel || gpu.vendor_id == GpuVendor::PCI_INTEL;
        if is_intel {
            if INTEL_GEN4_GM45_G45.contains(&gpu.device_id) {
                return Some(format!(
                    "Legacy Intel Gen4 GPU (0x{:04X}, OpenGL 2.1)",
                    gpu.device_id
                ));
            }
            if INTEL_GEN5_IRONLAKE.contains(&gpu.device_id) {
                return Some(format!(
                    "Legacy Intel Gen5 Ironlake GPU (0x{:04X}, OpenGL 2.1)",
                    gpu.device_id
                ));
            }
            if hw.os == TargetOs::Windows && INTEL_GEN6_SANDY_BRIDGE.contains(&gpu.device_id) {
                return Some(format!(
                    "Intel Gen6 Sandy Bridge on Windows (0x{:04X}, OpenGL 3.1)",
                    gpu.device_id
                ));
            }
        }
    }

    if hw.usable_ram_mb <= RESCUE_RAM_CEILING_MB && hw.physical_cores <= 2 {
        return Some(format!(
            "Low-spec hardware ({} MB RAM, {} physical cores)",
            hw.usable_ram_mb, hw.physical_cores
        ));
    }

    None
}

/// Generates a full deterministic performance profile from probed hardware.
pub fn generate_profile(hw: HardwareProfile, config: ProfileConfig) -> PerformanceProfile {
    generate_profile_with_rescue(hw, config, false)
}

/// Generates a deterministic performance profile, activating Rescue Mode automatically
/// from hardware rules or when `force_rescue` is `true`.
pub fn generate_profile_with_rescue(
    hw: HardwareProfile,
    config: ProfileConfig,
    force_rescue: bool,
) -> PerformanceProfile {
    let auto_reason = detect_rescue_mode(&hw);
    let rescue_mode = force_rescue || auto_reason.is_some();
    let rescue_reason = if auto_reason.is_some() {
        auto_reason
    } else if force_rescue {
        Some("Forced via --rescue".to_string())
    } else {
        None
    };

    let (jvm, optional_zgc) = if rescue_mode {
        (generate_rescue_jvm_profile(&hw, config.jdk_major), None)
    } else {
        let primary = generate_jvm_profile(&hw, GcKind::G1GC, config.jdk_major);
        let zgc = is_genzgc_eligible(&hw, config.jdk_major)
            .then(|| generate_jvm_profile(&hw, GcKind::GenZGC, config.jdk_major));
        (primary, zgc)
    };

    let env_vars = generate_env_vars(&hw);
    let options = generate_options_with_rescue(&hw, rescue_mode);

    PerformanceProfile {
        hardware: hw,
        rescue_mode,
        rescue_reason,
        jvm,
        optional_zgc,
        env_vars,
        options,
    }
}

/// Returns `true` when the hardware and JDK support the optional GenZGC profile.
pub fn is_genzgc_eligible(hw: &HardwareProfile, jdk_major: u32) -> bool {
    detect_rescue_mode(hw).is_none()
        && hw.physical_cores >= ZGC_MIN_CORES
        && hw.usable_ram_mb >= ZGC_MIN_RAM_MB
        && jdk_major >= 21
}

/// Generates a low-footprint JVM heap and flag profile for Potato / OpenGL 2.1 Rescue Mode.
pub fn generate_rescue_jvm_profile(hw: &HardwareProfile, jdk_major: u32) -> JvmProfile {
    let use_linux_parallel = hw.os == TargetOs::Linux && hw.logical_threads >= 4;

    let (gc, xms_mb, xmx_mb, mut flags) = if use_linux_parallel {
        (
            GcKind::ParallelGC,
            512,
            1536,
            vec![
                "-Xms512M".to_string(),
                "-Xmx1536M".to_string(),
                "-XX:+UseParallelGC".to_string(),
                "-XX:ParallelGCThreads=2".to_string(),
                "-XX:MaxGCPauseMillis=50".to_string(),
                "-XX:ReservedCodeCacheSize=128m".to_string(),
            ],
        )
    } else {
        (
            GcKind::SerialGC,
            512,
            1024,
            vec![
                "-Xms512M".to_string(),
                "-Xmx1024M".to_string(),
                "-XX:+UseSerialGC".to_string(),
                "-XX:ReservedCodeCacheSize=96m".to_string(),
            ],
        )
    };

    flags.push("-XX:+UseCodeCacheFlushing".to_string());
    flags.push("-XX:MaxMetaspaceSize=192m".to_string());
    flags.push("-XX:CICompilerCount=2".to_string());
    flags.push("-Xss512k".to_string());
    flags.push("-Dlegacy_lwjgl3.scale_framebuffer=false".to_string());
    if jdk_major >= 25 {
        flags.push("-XX:+UseCompactObjectHeaders".to_string());
    }

    JvmProfile {
        gc,
        jdk_major,
        safe_heap_mb: xmx_mb,
        xms_mb,
        xmx_mb,
        physical_headroom_mb: hw.usable_ram_mb as i64 - xmx_mb as i64,
        always_pre_touch: false,
        flags,
    }
}

/// Generates a deterministic JVM heap and flag profile for a specific GC and JDK.
pub fn generate_jvm_profile(hw: &HardwareProfile, gc: GcKind, jdk_major: u32) -> JvmProfile {
    if matches!(gc, GcKind::SerialGC | GcKind::ParallelGC) {
        return generate_rescue_jvm_profile(hw, jdk_major);
    }

    let ram_os = hw.os.baseline_ram_mb(hw.uses_igpu_uma());
    let non_heap_mb = ram_os + BG_MARGIN_MB + OFF_HEAP_BASE_MB;
    let available = hw.usable_ram_mb as f64 - non_heap_mb as f64;
    let alpha = gc.alpha_gc();

    let raw_safe = if available > 0.0 {
        (available / (1.0 + alpha)).floor() as i64
    } else {
        0
    };
    let rounded_safe = (raw_safe / HEAP_STEP_MB) * HEAP_STEP_MB;
    let safe_heap_mb = rounded_safe.clamp(HEAP_FLOOR_MB, HEAP_CAP_MB) as u64;

    // Physical headroom remaining above OS + BG + off-heap + a 2 GB heap with GC overhead.
    let physical_headroom_mb = (available - (2048.0 * (1.0 + alpha))).floor() as i64;
    let low_headroom = physical_headroom_mb < HEADROOM_THRESHOLD_MB;

    let (xms_mb, xmx_mb, always_pre_touch) = if low_headroom {
        (LOW_HEADROOM_XMS_MB, LOW_HEADROOM_XMX_MB, false)
    } else {
        (safe_heap_mb, safe_heap_mb, true)
    };

    let mut flags = vec![
        format!("-Xms{}", format_heap_arg(xms_mb)),
        format!("-Xmx{}", format_heap_arg(xmx_mb)),
    ];

    if always_pre_touch {
        flags.push("-XX:+AlwaysPreTouch".to_string());
    }

    if jdk_major >= 25 {
        flags.push("-XX:+UseCompactObjectHeaders".to_string());
    }

    match gc {
        GcKind::G1GC => {
            flags.push("-XX:+UseG1GC".to_string());
            flags.push("-XX:MaxGCPauseMillis=37".to_string());
            let region_size = if xmx_mb >= 4096 { "8M" } else { "4M" };
            flags.push(format!("-XX:G1HeapRegionSize={region_size}"));
        }
        GcKind::GenZGC => {
            flags.push("-XX:+UseZGC".to_string());
            if jdk_major == 21 {
                flags.push("-XX:+ZGenerational".to_string());
            }
            flags.push("-XX:-ZUncommit".to_string());
        }
        GcKind::SerialGC | GcKind::ParallelGC => unreachable!(),
    }

    flags.push("-XX:+DisableExplicitGC".to_string());
    flags.push("-XX:+PerfDisableSharedMem".to_string());

    JvmProfile {
        gc,
        jdk_major,
        safe_heap_mb,
        xms_mb,
        xmx_mb,
        physical_headroom_mb,
        always_pre_touch,
        flags,
    }
}

fn format_heap_arg(mb: u64) -> String {
    if mb.is_multiple_of(1024) {
        format!("{}G", mb / 1024)
    } else {
        format!("{mb}M")
    }
}

/// Generates OS- and GPU-specific driver environment variables.
pub fn generate_env_vars(hw: &HardwareProfile) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if hw.os != TargetOs::Linux {
        return env;
    }

    if let Some(gpu) = &hw.primary_gpu {
        match gpu.vendor {
            GpuVendor::Amd | GpuVendor::Intel => {
                // Multi-threaded Mesa GL dispatch hurts dual-core CPUs.
                let glthread = if hw.physical_cores <= 2 { "false" } else { "true" };
                env.insert("mesa_glthread".to_string(), glthread.to_string());
            }
            GpuVendor::Nvidia => {
                env.insert("__GL_SHADER_DISK_CACHE".to_string(), "1".to_string());
                env.insert("__GL_SYNC_TO_VBLANK".to_string(), "0".to_string());
                let threaded = if hw.display_session == DisplaySession::Wayland {
                    "0"
                } else {
                    "1"
                };
                env.insert("__GL_THREADED_OPTIMIZATIONS".to_string(), threaded.to_string());
            }
            _ => {}
        }
    }

    env
}

/// Generates managed `options.txt` and `optionsof.txt` key-value pairs for 1.8.9.
pub fn generate_options(hw: &HardwareProfile) -> MinecraftOptions {
    generate_options_with_rescue(hw, false)
}

/// Generates managed `options.txt` and `optionsof.txt` key-value pairs with Rescue Mode tuning.
pub fn generate_options_with_rescue(hw: &HardwareProfile, rescue_mode: bool) -> MinecraftOptions {
    let mut options_txt = BTreeMap::new();
    options_txt.insert("useVbo".to_string(), "true".to_string());
    options_txt.insert("fboEnable".to_string(), "true".to_string());
    options_txt.insert("enableVsync".to_string(), "false".to_string());
    options_txt.insert("fancyGraphics".to_string(), "false".to_string());
    options_txt.insert("entityShadows".to_string(), "false".to_string());
    options_txt.insert("particles".to_string(), "2".to_string());
    options_txt.insert("ao".to_string(), "0".to_string());

    if rescue_mode {
        options_txt.insert("renderDistance".to_string(), "6".to_string());
        options_txt.insert("maxFps".to_string(), "60".to_string());
        options_txt.insert("mipmapLevels".to_string(), "0".to_string());
        options_txt.insert("renderClouds".to_string(), "false".to_string());
    } else {
        options_txt.insert("maxFps".to_string(), "260".to_string());
        options_txt.insert("clouds".to_string(), "false".to_string());
        let render_distance = if hw.physical_cores <= 2 || hw.usable_ram_mb <= 4096 {
            "8"
        } else {
            "12"
        };
        options_txt.insert("renderDistance".to_string(), render_distance.to_string());
    }

    let mut optionsof_txt = BTreeMap::new();
    optionsof_txt.insert("ofSmoothFps".to_string(), "false".to_string());
    optionsof_txt.insert("ofFastMath".to_string(), "false".to_string());
    optionsof_txt.insert("ofChunkUpdates".to_string(), "1".to_string());
    optionsof_txt.insert("ofLazyChunkLoading".to_string(), "true".to_string());

    let render_regions = !rescue_mode
        && hw
            .primary_gpu
            .as_ref()
            .is_some_and(|gpu| gpu.is_discrete_nvidia_or_amd());
    optionsof_txt.insert(
        "ofRenderRegions".to_string(),
        if render_regions { "true" } else { "false" }.to_string(),
    );

    MinecraftOptions {
        options_txt,
        optionsof_txt,
    }
}

/// Graphics API backend written to `preferredGraphicsBackend` in `options.txt` for 26.2+.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphicsBackend {
    Vulkan,
    Opengl,
}

impl GraphicsBackend {
    pub fn as_option_str(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Opengl => "opengl",
        }
    }
}

use serde::{Deserialize, Serialize};

/// Extracts the minor release number from Minecraft `26.<minor>[.<patch>]` versions.
pub fn parse_mc_26_minor(mc_version: &str) -> Option<u32> {
    let trimmed = mc_version.trim();
    let rest = trimmed.strip_prefix("26.")?;
    let minor_part = rest.split(['.', '-', '+']).next()?;
    minor_part.parse::<u32>().ok()
}

/// Returns `true` when `gpu` is an NVIDIA Turing (RTX 20 / GTX 16) or newer architecture.
pub fn is_nvidia_turing_plus(gpu: &GpuInfo) -> bool {
    if gpu.vendor != GpuVendor::Nvidia && gpu.vendor_id != GpuVendor::PCI_NVIDIA {
        return false;
    }
    let lower = gpu.name.to_ascii_lowercase();
    for old in ["gtx 10", "gtx 9", "gtx 8", "gtx 7", "gtx 6", "gt 1030", "gt 7", "mx1", "mx2", "mx3"] {
        if lower.contains(old) {
            return false;
        }
    }
    for modern in [
        "rtx ", "rtx\t", "gtx 16", "quadro rtx", "t1000", "t2000", "t600", "t400",
        "mx450", "mx550", "mx570", "blackwell", "ada",
    ] {
        if lower.contains(modern) {
            return true;
        }
    }
    // PCI device IDs for Turing (0x1E00+) and newer (Ampere/Ada/Blackwell).
    gpu.device_id >= 0x1E00
}

/// Returns `true` when `gpu` is AMD GCN4 (Polaris RX 4xx/5xx), Vega, or RDNA1+.
pub fn is_amd_rdna_or_gcn4_plus(gpu: &GpuInfo) -> bool {
    if gpu.vendor != GpuVendor::Amd && gpu.vendor_id != GpuVendor::PCI_AMD {
        return false;
    }
    let lower = gpu.name.to_ascii_lowercase();
    for legacy in ["hd 7", "hd 8", "hd 6", "hd 5", "r5 ", "r7 ", "r9 2", "r9 3"] {
        if lower.contains(legacy) {
            return false;
        }
    }
    for modern in [
        "rx 4", "rx 5", "rx 6", "rx 7", "rx 8", "rx 9", "vega", "radeon vii",
        "radeon 6", "radeon 7", "radeon 8",
    ] {
        if lower.contains(modern) {
            return true;
        }
    }
    // Known Polaris/Vega/RDNA PCI ranges
    matches!(gpu.device_id, 0x67DF | 0x67EF | 0x67FF | 0x6860..=0x687F | 0x15D8 | 0x15DD | 0x7310..=0x75FF | 0x164D..=0x168F | 0x15BF..=0x15FF)
}

/// Returns `true` when `gpu` is Intel Arc or Skylake (Gen9) and newer.
pub fn is_intel_arc_or_skylake_plus(gpu: &GpuInfo) -> bool {
    if gpu.vendor != GpuVendor::Intel && gpu.vendor_id != GpuVendor::PCI_INTEL {
        return false;
    }
    if gpu.is_intel_arc {
        return true;
    }
    let lower = gpu.name.to_ascii_lowercase();
    for modern in [
        "arc", "iris", "uhd", "xe", "510", "515", "520", "530", "540", "550", "580",
        "610", "615", "620", "630",
    ] {
        if lower.contains(modern) {
            return true;
        }
    }
    // Skylake (0x19xx) and newer PCI IDs, excluding legacy GM45 (0x2A42 / 0x2Exx).
    gpu.device_id >= 0x1900 && !INTEL_GEN4_GM45_G45.contains(&gpu.device_id)
}

/// Returns `true` on Intel Gen6-11 iGPUs (Sandy Bridge through Ice Lake) running integrated UMA
/// graphics, where ImmediatelyFast's `fast_buffer_upload` can cause OpenGL skybox flickering.
pub fn is_intel_gen6_to_11_igpu(hw: &HardwareProfile) -> bool {
    let Some(gpu) = &hw.primary_gpu else {
        return false;
    };
    if (gpu.vendor != GpuVendor::Intel && gpu.vendor_id != GpuVendor::PCI_INTEL)
        || !gpu.is_igpu_uma
        || gpu.is_intel_arc
    {
        return false;
    }
    let lower = gpu.name.to_ascii_lowercase();
    if lower.contains("xe") {
        return false;
    }
    if lower.contains("uhd graphics 6")
        || lower.contains("uhd 6")
        || lower.contains("iris plus")
        || lower.contains("hd graphics 2000")
        || lower.contains("hd graphics 3000")
        || lower.contains("hd graphics 4000")
        || lower.contains("hd graphics 4200")
        || lower.contains("hd graphics 4400")
        || lower.contains("hd graphics 4600")
        || lower.contains("hd graphics 5000")
        || lower.contains("hd graphics 5500")
        || lower.contains("hd graphics 510")
        || lower.contains("hd graphics 520")
        || lower.contains("hd graphics 530")
        || lower.contains("hd graphics 610")
        || lower.contains("hd graphics 620")
        || lower.contains("hd graphics 630")
    {
        return true;
    }
    let hi = gpu.device_id & 0xFF00;
    matches!(
        hi,
        0x0100 | 0x0400 | 0x0A00 | 0x0D00 | 0x1600 | 0x1900 | 0x5900 | 0x3E00 | 0x9B00 | 0x8A00
    )
}

/// Hardware + version routing rule for Minecraft `26.2`-`26.4+` `preferredGraphicsBackend`:
/// - `26.2`: `"vulkan"` on NVIDIA Turing+ and Apple Silicon; `"opengl"` on AMD and Intel
///   (avoids 26.2 AMD/Intel Vulkan regression).
/// - `26.3` / `26.4+`: `"vulkan"` on NVIDIA Turing+, AMD RDNA/GCN4+, Intel Arc/Skylake+, and
///   Apple Silicon; `"opengl"` on older/unsupported GPUs or when OpenGL/shaders pin is set.
pub fn select_graphics_backend(
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
) -> Option<GraphicsBackend> {
    let minor = parse_mc_26_minor(mc_version)?;
    if minor < 2 {
        return None;
    }
    if shaders_pinned_opengl || detect_rescue_mode(hw).is_some() {
        return Some(GraphicsBackend::Opengl);
    }
    let Some(gpu) = &hw.primary_gpu else {
        return Some(GraphicsBackend::Opengl);
    };
    if gpu.is_apple_silicon {
        return Some(GraphicsBackend::Vulkan);
    }
    if minor == 2 {
        return Some(if is_nvidia_turing_plus(gpu) {
            GraphicsBackend::Vulkan
        } else {
            GraphicsBackend::Opengl
        });
    }
    // 26.3 / 26.4+
    let supports_vulkan = is_nvidia_turing_plus(gpu)
        || is_amd_rdna_or_gcn4_plus(gpu)
        || is_intel_arc_or_skylake_plus(gpu);
    Some(if supports_vulkan {
        GraphicsBackend::Vulkan
    } else {
        GraphicsBackend::Opengl
    })
}

/// Like [`select_graphics_backend`], but also gates `"vulkan"` on `vulkan_1_2_supported`
/// from the crash-isolated `--gl-probe` when known (`Some(false)` downgrades to `"opengl"`).
pub fn select_graphics_backend_with_probe(
    hw: &HardwareProfile,
    mc_version: &str,
    shaders_pinned_opengl: bool,
    vulkan_1_2_supported: Option<bool>,
) -> Option<GraphicsBackend> {
    let selected = select_graphics_backend(hw, mc_version, shaders_pinned_opengl)?;
    if selected == GraphicsBackend::Vulkan && vulkan_1_2_supported == Some(false) {
        Some(GraphicsBackend::Opengl)
    } else {
        Some(selected)
    }
}
