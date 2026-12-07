use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Target operating system detected or simulated for profile generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetOs {
    Windows,
    Linux,
    #[serde(rename = "macos")]
    MacOs,
    Other,
}

impl TargetOs {
    /// Returns the OS baseline RAM reservation in MB.
    pub fn baseline_ram_mb(self, is_igpu_uma: bool) -> u64 {
        match self {
            Self::Windows => {
                if is_igpu_uma {
                    3200 + 1000
                } else {
                    3200
                }
            }
            Self::Linux => 1100,
            Self::MacOs => 2400,
            Self::Other => 2000,
        }
    }
}

/// Active display session type (primarily relevant on Linux).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplaySession {
    Windows,
    Wayland,
    X11,
    #[serde(rename = "macos")]
    MacOs,
    Unknown,
}

/// Normalized GPU vendor identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Other(u32),
    Unknown,
}

impl GpuVendor {
    pub const PCI_NVIDIA: u32 = 0x10DE;
    pub const PCI_AMD: u32 = 0x1002;
    pub const PCI_INTEL: u32 = 0x8086;

    /// Maps a PCI vendor ID to [`GpuVendor`].
    pub fn from_pci_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            Self::PCI_NVIDIA => Self::Nvidia,
            Self::PCI_AMD => Self::Amd,
            Self::PCI_INTEL => Self::Intel,
            0 => Self::Unknown,
            other => Self::Other(other),
        }
    }
}

/// Hardware description for a detected display adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_vram_mb: u64,
    pub is_igpu_uma: bool,
    pub is_intel_arc: bool,
    pub is_apple_silicon: bool,
}

impl GpuInfo {
    /// Returns `true` only for discrete NVIDIA or AMD GPUs.
    pub fn is_discrete_nvidia_or_amd(&self) -> bool {
        !self.is_igpu_uma
            && !self.is_intel_arc
            && !self.is_apple_silicon
            && matches!(self.vendor, GpuVendor::Nvidia | GpuVendor::Amd)
    }
}

/// Probed CPU, memory, OS, and GPU hardware facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: TargetOs,
    pub display_session: DisplaySession,
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub logical_threads: usize,
    pub usable_ram_mb: u64,
    pub gpus: Vec<GpuInfo>,
    pub primary_gpu: Option<GpuInfo>,
}

impl HardwareProfile {
    /// Returns whether the selected primary GPU uses unified/integrated memory.
    pub fn uses_igpu_uma(&self) -> bool {
        self.primary_gpu.as_ref().is_some_and(|g| g.is_igpu_uma)
    }
}

/// Supported JVM garbage collectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcKind {
    #[serde(rename = "g1gc")]
    G1GC,
    #[serde(rename = "gen_zgc")]
    GenZGC,
    #[serde(rename = "serial_gc")]
    SerialGC,
    #[serde(rename = "parallel_gc")]
    ParallelGC,
}

impl GcKind {
    /// GC memory overhead ratio (`alpha_GC`) used in the safe heap formula.
    pub fn alpha_gc(self) -> f64 {
        match self {
            Self::G1GC => 0.12,
            Self::GenZGC => 0.16,
            Self::SerialGC | Self::ParallelGC => 0.10,
        }
    }
}

/// Configuration knobs for profile generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConfig {
    pub jdk_major: u32,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self { jdk_major: 21 }
    }
}

/// Deterministic JVM heap sizing and flag output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvmProfile {
    pub gc: GcKind,
    pub jdk_major: u32,
    pub safe_heap_mb: u64,
    pub xms_mb: u64,
    pub xmx_mb: u64,
    pub physical_headroom_mb: i64,
    pub always_pre_touch: bool,
    pub flags: Vec<String>,
}

/// Managed Minecraft 1.8.9 (`options.txt`) and OptiFine (`optionsof.txt`) settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinecraftOptions {
    pub options_txt: BTreeMap<String, String>,
    pub optionsof_txt: BTreeMap<String, String>,
}

impl MinecraftOptions {
    /// Formats `options_txt` entries as `key:value` lines.
    pub fn format_options_txt(&self) -> String {
        format_kv_colon(&self.options_txt)
    }

    /// Formats `optionsof_txt` entries as `key:value` lines.
    pub fn format_optionsof_txt(&self) -> String {
        format_kv_colon(&self.optionsof_txt)
    }
}

fn format_kv_colon(map: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (k, v) in map {
        out.push_str(k);
        out.push(':');
        out.push_str(v);
        out.push('\n');
    }
    out
}

/// Complete deterministic launch profile derived from a [`HardwareProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerformanceProfile {
    pub hardware: HardwareProfile,
    pub rescue_mode: bool,
    pub rescue_reason: Option<String>,
    pub jvm: JvmProfile,
    pub optional_zgc: Option<JvmProfile>,
    pub env_vars: BTreeMap<String, String>,
    pub options: MinecraftOptions,
}
