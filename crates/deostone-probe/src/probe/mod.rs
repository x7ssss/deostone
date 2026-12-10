pub mod linux;
pub mod windows;

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

use crate::model::{DisplaySession, GpuInfo, GpuVendor, HardwareProfile, TargetOs};

const IGPU_VRAM_THRESHOLD_MB: u64 = 512;

/// Probes the currently available physical RAM in MiB without scanning CPU or GPUs.
pub fn probe_available_ram_mb() -> u64 {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    sys.refresh_memory();
    sys.available_memory() / (1024 * 1024)
}

/// Probes the local system's CPU, usable memory, OS/session, and GPUs without
/// creating a heavy graphics context.
pub fn probe_system() -> HardwareProfile {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing()),
    );
    sys.refresh_cpu_list(CpuRefreshKind::nothing());
    sys.refresh_memory();

    let logical_threads = sys.cpus().len().max(1);
    let physical_cores = sys.physical_core_count().unwrap_or(logical_threads).max(1);
    let cpu_brand = sys
        .cpus()
        .first()
        .map(|cpu| cpu.brand().trim().to_string())
        .filter(|brand| !brand.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());

    let usable_ram_mb = sys.total_memory() / (1024 * 1024);

    let os = detect_target_os();
    let display_session = detect_display_session(os);
    let gpus = detect_gpus(&cpu_brand);
    let primary_gpu = select_primary_gpu(&gpus);

    HardwareProfile {
        os,
        display_session,
        cpu_brand,
        physical_cores,
        logical_threads,
        usable_ram_mb,
        gpus,
        primary_gpu,
    }
}

fn detect_target_os() -> TargetOs {
    if cfg!(target_os = "windows") {
        TargetOs::Windows
    } else if cfg!(target_os = "linux") {
        TargetOs::Linux
    } else if cfg!(target_os = "macos") {
        TargetOs::MacOs
    } else {
        TargetOs::Other
    }
}

fn detect_display_session(os: TargetOs) -> DisplaySession {
    match os {
        TargetOs::Windows => DisplaySession::Windows,
        TargetOs::MacOs => DisplaySession::MacOs,
        TargetOs::Linux => {
            let val = std::env::var("XDG_SESSION_TYPE").ok();
            linux::parse_display_session(val.as_deref())
        }
        TargetOs::Other => DisplaySession::Unknown,
    }
}

fn detect_gpus(cpu_brand: &str) -> Vec<GpuInfo> {
    #[cfg(windows)]
    {
        let _ = cpu_brand;
        windows::probe_dxgi_gpus()
    }
    #[cfg(target_os = "linux")]
    {
        let _ = cpu_brand;
        linux::probe_drm_gpus()
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    {
        let lower = cpu_brand.to_ascii_lowercase();
        if cfg!(target_os = "macos") && lower.contains("apple") {
            return vec![classify_gpu_adapter(0, 0, cpu_brand, 0)];
        }
        Vec::new()
    }
}

/// Selects the best primary GPU, preferring discrete adapters with the largest
/// dedicated VRAM over integrated GPUs.
pub fn select_primary_gpu(gpus: &[GpuInfo]) -> Option<GpuInfo> {
    gpus.iter()
        .max_by_key(|gpu| (!gpu.is_igpu_uma, gpu.dedicated_vram_mb))
        .cloned()
}

/// Classifies a GPU adapter from PCI IDs, adapter name, and dedicated VRAM.
pub fn classify_gpu_adapter(
    vendor_id: u32,
    device_id: u32,
    name: &str,
    dedicated_vram_mb: u64,
) -> GpuInfo {
    let lower = name.to_ascii_lowercase();
    let is_apple_silicon = lower.contains("apple")
        && (lower.contains(" m1")
            || lower.contains(" m2")
            || lower.contains(" m3")
            || lower.contains(" m4")
            || lower.contains("apple gpu")
            || vendor_id == 0);

    let vendor = if is_apple_silicon {
        GpuVendor::Apple
    } else {
        GpuVendor::from_pci_vendor_id(vendor_id)
    };

    let is_intel_arc = vendor == GpuVendor::Intel && lower.contains("arc");
    let matches_igpu_family = matches_integrated_gpu_family(vendor, &lower);
    let is_igpu_uma =
        is_apple_silicon || dedicated_vram_mb <= IGPU_VRAM_THRESHOLD_MB || matches_igpu_family;

    GpuInfo {
        name: name.trim().to_string(),
        vendor,
        vendor_id,
        device_id,
        dedicated_vram_mb,
        is_igpu_uma,
        is_intel_arc,
        is_apple_silicon,
    }
}

fn matches_integrated_gpu_family(vendor: GpuVendor, lower_name: &str) -> bool {
    match vendor {
        GpuVendor::Apple => true,
        GpuVendor::Intel => {
            // Discrete Intel Arc A/B/Pro cards have > 512 MB VRAM and model suffixes;
            // integrated Intel GPUs include HD/UHD/Iris/Arc Graphics.
            let is_discrete_arc = lower_name.contains("arc a")
                || lower_name.contains("arc b")
                || lower_name.contains("arc pro");
            !is_discrete_arc
                && (lower_name.contains("uhd")
                    || lower_name.contains("hd graphics")
                    || lower_name.contains("iris")
                    || lower_name.contains("intel(r) graphics")
                    || lower_name.contains("arc(tm) graphics")
                    || lower_name.contains("arc graphics"))
        }
        GpuVendor::Amd => {
            // AMD APUs often appear as "AMD Radeon(TM) Graphics", "Radeon Vega ...",
            // or "Radeon 680M/780M/890M" even when BIOS carves out > 512 MB UMA.
            lower_name == "amd radeon(tm) graphics"
                || lower_name == "amd radeon graphics"
                || lower_name.contains("radeon(tm) vega")
                || lower_name.contains("radeon vega")
                || ["610m", "660m", "680m", "740m", "760m", "780m", "840m", "860m", "880m", "890m"]
                    .iter()
                    .any(|apu| lower_name.contains(apu))
        }
        _ => false,
    }
}
