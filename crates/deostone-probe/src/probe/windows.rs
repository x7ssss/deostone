#![cfg(windows)]

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};

use super::classify_gpu_adapter;
use crate::model::GpuInfo;

const MS_BASIC_RENDER_VENDOR: u32 = 0x1414;
const MS_BASIC_RENDER_DEVICE: u32 = 0x008C;

/// Enumerates hardware GPUs via DXGI without creating a D3D/OpenGL context.
pub fn probe_dxgi_gpus() -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
        Ok(f) => f,
        Err(_) => return gpus,
    };

    let mut index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let desc: DXGI_ADAPTER_DESC1 = match unsafe { adapter.GetDesc1() } {
            Ok(d) => d,
            Err(_) => continue,
        };

        let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
            || (desc.VendorId == MS_BASIC_RENDER_VENDOR && desc.DeviceId == MS_BASIC_RENDER_DEVICE);
        if is_software {
            continue;
        }

        let name = utf16_cstr_to_string(&desc.Description);
        let dedicated_vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);

        gpus.push(classify_gpu_adapter(
            desc.VendorId,
            desc.DeviceId,
            &name,
            dedicated_vram_mb,
        ));
    }

    gpus
}

fn utf16_cstr_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}
