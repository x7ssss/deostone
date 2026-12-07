use std::fs;
use std::path::Path;

use crate::model::{DisplaySession, GpuInfo, GpuVendor};

/// Parses `XDG_SESSION_TYPE` into a [`DisplaySession`].
pub fn parse_display_session(xdg_session_type: Option<&str>) -> DisplaySession {
    match xdg_session_type.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("wayland") => DisplaySession::Wayland,
        Some("x11") => DisplaySession::X11,
        _ => DisplaySession::Unknown,
    }
}

/// Scans `/sys/class/drm` for display controller devices (`card[0-9]+/device`).
#[cfg(target_os = "linux")]
pub fn probe_drm_gpus() -> Vec<GpuInfo> {
    scan_drm_dir(Path::new("/sys/class/drm"))
}

/// Scans a DRM sysfs root directory for `card[0-9]+/device` entries with PCI class `0x03*`.
pub fn scan_drm_dir(drm_root: &Path) -> Vec<GpuInfo> {
    let entries = match fs::read_dir(drm_root) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut card_paths = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if is_drm_card_name(name_str) {
            card_paths.push(entry.path());
        }
    }
    card_paths.sort();

    let mut gpus = Vec::new();
    for card_path in card_paths {
        let device_dir = card_path.join("device");
        let Some(class_str) = read_trimmed(&device_dir.join("class")) else {
            continue;
        };
        if !class_str.to_ascii_lowercase().starts_with("0x03") {
            continue;
        }

        let Some(vendor_id) = read_trimmed(&device_dir.join("vendor")).and_then(|s| parse_hex_u32(&s))
        else {
            continue;
        };
        let device_id = read_trimmed(&device_dir.join("device"))
            .and_then(|s| parse_hex_u32(&s))
            .unwrap_or(0);

        let vram_bytes =
            read_trimmed(&device_dir.join("mem_info_vram_total")).and_then(|s| s.parse::<u64>().ok());
        let dedicated_vram_mb = vram_bytes.map(|b| b / (1024 * 1024)).unwrap_or(0);

        let driver = read_uevent_driver(&device_dir.join("uevent"));
        let vendor = GpuVendor::from_pci_vendor_id(vendor_id);

        let is_igpu_uma = match vendor {
            GpuVendor::Nvidia => false,
            GpuVendor::Amd => vram_bytes.is_some_and(|b| b <= 512 * 1024 * 1024),
            GpuVendor::Intel => vram_bytes.is_none_or(|b| b <= 512 * 1024 * 1024),
            _ => vram_bytes.is_some_and(|b| b <= 512 * 1024 * 1024),
        };
        let is_intel_arc = vendor == GpuVendor::Intel && !is_igpu_uma;

        let vendor_label = match vendor {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Amd => "AMD",
            GpuVendor::Intel => "Intel",
            GpuVendor::Apple => "Apple",
            GpuVendor::Other(_) | GpuVendor::Unknown => "Unknown",
        };
        let name = match driver {
            Some(drv) => format!("{vendor_label} ({drv}, 0x{vendor_id:04X}:0x{device_id:04X})"),
            None => format!("{vendor_label} (0x{vendor_id:04X}:0x{device_id:04X})"),
        };

        gpus.push(GpuInfo {
            name,
            vendor,
            vendor_id,
            device_id,
            dedicated_vram_mb,
            is_igpu_uma,
            is_intel_arc,
            is_apple_silicon: false,
        });
    }

    gpus
}

fn is_drm_card_name(name: &str) -> bool {
    let Some(suffix) = name.strip_prefix("card") else {
        return false;
    };
    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn parse_hex_u32(s: &str) -> Option<u32> {
    let stripped = s
        .trim()
        .strip_prefix("0x")
        .or_else(|| s.trim().strip_prefix("0X"))
        .unwrap_or(s.trim());
    u32::from_str_radix(stripped, 16).ok()
}

fn read_uevent_driver(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    for line in content.lines() {
        if let Some(driver) = line.strip_prefix("DRIVER=") {
            let trimmed = driver.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}
