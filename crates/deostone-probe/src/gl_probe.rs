use serde::{Deserialize, Serialize};

/// Structured output of the crash-isolated `--gl-probe` child process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlProbeResult {
    pub accelerated: bool,
    pub gl_version: Option<String>,
    pub vulkan_1_2_supported: bool,
    pub renderer_name: String,
}

/// Parses a [`GlProbeResult`] from JSON emitted by `--gl-probe`.
pub fn parse_gl_probe_json(raw: &str) -> std::result::Result<GlProbeResult, serde_json::Error> {
    serde_json::from_str(raw.trim())
}

/// Returns `true` when the reported OpenGL renderer or version indicates a
/// software-only fallback (e.g. Windows `GDI Generic` / OpenGL 1.1 or Linux
/// `llvmpipe` / `softpipe`).
pub fn is_software_gl_renderer(renderer_name: &str, gl_version: Option<&str>) -> bool {
    let r = renderer_name.trim().to_ascii_lowercase();
    if r.is_empty()
        || r.contains("gdi generic")
        || r.contains("microsoft basic render")
        || r.contains("llvmpipe")
        || r.contains("softpipe")
        || r.contains("swrast")
        || r.contains("swiftshader")
    {
        return true;
    }

    if let Some(ver) = gl_version {
        let v = ver.trim();
        if v == "1.1" || v.starts_with("1.1.") || v.starts_with("1.1 ") {
            return true;
        }
    }

    false
}

/// Formats a clear user-facing remediation message when hardware OpenGL
/// acceleration is unavailable.
pub fn remediation_message_for_gl_probe(probe: &GlProbeResult) -> String {
    let ver_note = probe
        .gl_version
        .as_deref()
        .map(|v| format!(" (OpenGL {v})"))
        .unwrap_or_default();
    if cfg!(windows) {
        format!(
            "Hardware OpenGL acceleration is unavailable: '{}'{} detected. \
             Install your GPU vendor's OpenGL ICD driver (NVIDIA, AMD, or Intel) instead of Microsoft GDI Generic.",
            probe.renderer_name, ver_note
        )
    } else if cfg!(target_os = "linux") {
        format!(
            "Hardware OpenGL acceleration is unavailable: '{}'{} detected. \
             Install Mesa/proprietary GPU OpenGL drivers (non-llvmpipe/softpipe) before launching.",
            probe.renderer_name, ver_note
        )
    } else {
        format!(
            "Hardware OpenGL acceleration is unavailable: '{}'{} detected.",
            probe.renderer_name, ver_note
        )
    }
}

/// Probes OpenGL acceleration and hardware Vulkan 1.2+ support in-process.
///
/// Intended to be called inside a short-lived `--gl-probe` child process so
/// broken legacy GPU drivers cannot crash the main GUI.
pub fn run_gl_vulkan_probe() -> GlProbeResult {
    #[cfg(windows)]
    {
        win_impl::probe_gl_and_vulkan()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::probe_gl_and_vulkan()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        GlProbeResult {
            accelerated: true,
            gl_version: None,
            vulkan_1_2_supported: cfg!(target_os = "macos"),
            renderer_name: if cfg!(target_os = "macos") {
                "Apple Metal / OpenGL".to_string()
            } else {
                "Unknown".to_string()
            },
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
mod vk_ffi {
    use std::ffi::{c_char, c_void};
    use std::ptr;

    pub type VkResult = i32;
    pub const VK_SUCCESS: VkResult = 0;
    pub const VK_INCOMPLETE: VkResult = 5;
    pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
    pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
    pub const VK_PHYSICAL_DEVICE_TYPE_CPU: u32 = 4;

    #[inline]
    pub const fn vk_make_api_version(variant: u32, major: u32, minor: u32, patch: u32) -> u32 {
        (variant << 29) | (major << 22) | (minor << 12) | patch
    }

    #[inline]
    pub const fn vk_api_version_major(version: u32) -> u32 {
        (version >> 22) & 0x7F
    }

    #[inline]
    pub const fn vk_api_version_minor(version: u32) -> u32 {
        (version >> 12) & 0x3FF
    }

    #[repr(C)]
    pub struct VkApplicationInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub p_application_name: *const c_char,
        pub application_version: u32,
        pub p_engine_name: *const c_char,
        pub engine_version: u32,
        pub api_version: u32,
    }

    #[repr(C)]
    pub struct VkInstanceCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: u32,
        pub p_application_info: *const VkApplicationInfo,
        pub enabled_layer_count: u32,
        pub pp_enabled_layer_names: *const *const c_char,
        pub enabled_extension_count: u32,
        pub pp_enabled_extension_names: *const *const c_char,
    }

    #[repr(C)]
    pub struct VkPhysicalDeviceProperties {
        pub api_version: u32,
        pub driver_version: u32,
        pub vendor_id: u32,
        pub device_id: u32,
        pub device_type: u32,
        pub device_name: [c_char; 256],
        pub pipeline_cache_uuid: [u8; 16],
        pub limits_padding: [u8; 512],
        pub sparse_padding: [u8; 32],
    }

    pub type PfnVkGetInstanceProcAddr =
        unsafe extern "system" fn(instance: *mut c_void, p_name: *const c_char) -> *const c_void;
    pub type PfnVkEnumerateInstanceVersion =
        unsafe extern "system" fn(p_api_version: *mut u32) -> VkResult;
    pub type PfnVkCreateInstance = unsafe extern "system" fn(
        p_create_info: *const VkInstanceCreateInfo,
        p_allocator: *const c_void,
        p_instance: *mut *mut c_void,
    ) -> VkResult;
    pub type PfnVkDestroyInstance =
        unsafe extern "system" fn(instance: *mut c_void, p_allocator: *const c_void);
    pub type PfnVkEnumeratePhysicalDevices = unsafe extern "system" fn(
        instance: *mut c_void,
        p_physical_device_count: *mut u32,
        p_physical_devices: *mut *mut c_void,
    ) -> VkResult;
    pub type PfnVkGetPhysicalDeviceProperties = unsafe extern "system" fn(
        physical_device: *mut c_void,
        p_properties: *mut VkPhysicalDeviceProperties,
    );

    pub unsafe fn check_hardware_vulkan_1_2(get_proc_addr: PfnVkGetInstanceProcAddr) -> bool {
        let enum_ver_ptr = unsafe {
            get_proc_addr(ptr::null_mut(), c"vkEnumerateInstanceVersion".as_ptr())
        };
        if enum_ver_ptr.is_null() {
            return false;
        }
        let enum_ver: PfnVkEnumerateInstanceVersion = unsafe { std::mem::transmute(enum_ver_ptr) };
        let mut instance_ver: u32 = 0;
        if unsafe { enum_ver(&mut instance_ver) } != VK_SUCCESS {
            return false;
        }
        if vk_api_version_major(instance_ver) < 1
            || (vk_api_version_major(instance_ver) == 1
                && vk_api_version_minor(instance_ver) < 2)
        {
            return false;
        }

        let create_inst_ptr =
            unsafe { get_proc_addr(ptr::null_mut(), c"vkCreateInstance".as_ptr()) };
        if create_inst_ptr.is_null() {
            return false;
        }
        let create_inst: PfnVkCreateInstance = unsafe { std::mem::transmute(create_inst_ptr) };

        let app_info = VkApplicationInfo {
            s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
            p_next: ptr::null(),
            p_application_name: c"deostone-gl-probe".as_ptr(),
            application_version: 1,
            p_engine_name: c"deostone".as_ptr(),
            engine_version: 1,
            api_version: vk_make_api_version(0, 1, 2, 0),
        };
        let create_info = VkInstanceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            p_application_info: &app_info,
            enabled_layer_count: 0,
            pp_enabled_layer_names: ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: ptr::null(),
        };

        let mut instance: *mut c_void = ptr::null_mut();
        if unsafe { create_inst(&create_info, ptr::null(), &mut instance) } != VK_SUCCESS
            || instance.is_null()
        {
            return false;
        }

        let destroy_inst_ptr =
            unsafe { get_proc_addr(instance, c"vkDestroyInstance".as_ptr()) };
        let enum_devs_ptr =
            unsafe { get_proc_addr(instance, c"vkEnumeratePhysicalDevices".as_ptr()) };
        let get_props_ptr =
            unsafe { get_proc_addr(instance, c"vkGetPhysicalDeviceProperties".as_ptr()) };

        let mut supported = false;
        if !enum_devs_ptr.is_null() && !get_props_ptr.is_null() {
            let enum_devs: PfnVkEnumeratePhysicalDevices =
                unsafe { std::mem::transmute(enum_devs_ptr) };
            let get_props: PfnVkGetPhysicalDeviceProperties =
                unsafe { std::mem::transmute(get_props_ptr) };

            let mut count: u32 = 0;
            let res = unsafe { enum_devs(instance, &mut count, ptr::null_mut()) };
            if (res == VK_SUCCESS || res == VK_INCOMPLETE) && count > 0 {
                let mut devs = vec![ptr::null_mut(); count as usize];
                let res2 = unsafe { enum_devs(instance, &mut count, devs.as_mut_ptr()) };
                if res2 == VK_SUCCESS || res2 == VK_INCOMPLETE {
                    for dev in devs.into_iter().take(count as usize) {
                        if dev.is_null() {
                            continue;
                        }
                        let mut props: VkPhysicalDeviceProperties = unsafe { std::mem::zeroed() };
                        unsafe { get_props(dev, &mut props) };
                        if props.device_type == VK_PHYSICAL_DEVICE_TYPE_CPU {
                            continue;
                        }
                        let major = vk_api_version_major(props.api_version);
                        let minor = vk_api_version_minor(props.api_version);
                        if major > 1 || (major == 1 && minor >= 2) {
                            supported = true;
                            break;
                        }
                    }
                }
            }
        }

        if !destroy_inst_ptr.is_null() {
            let destroy_inst: PfnVkDestroyInstance =
                unsafe { std::mem::transmute(destroy_inst_ptr) };
            unsafe { destroy_inst(instance, ptr::null()) };
        }

        supported
    }
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::CStr;

    use windows::Win32::Foundation::{FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, EndPaint, GetDC, PAINTSTRUCT, ReleaseDC,
    };
    use windows::Win32::Graphics::OpenGL::{
        ChoosePixelFormat, GL_RENDERER, GL_VERSION, HGLRC, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW,
        PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat,
        glGetString, wglCreateContext, wglDeleteContext, wglMakeCurrent,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE,
        WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::{PCWSTR, s, w};

    use super::{GlProbeResult, is_software_gl_renderer, vk_ffi};

    unsafe extern "system" fn dummy_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn probe_gl_and_vulkan() -> GlProbeResult {
        let (renderer_name, gl_version) = probe_wgl_context();
        let accelerated = !is_software_gl_renderer(&renderer_name, gl_version.as_deref());
        let vulkan_1_2_supported = probe_vulkan_1_2();
        GlProbeResult {
            accelerated,
            gl_version,
            vulkan_1_2_supported,
            renderer_name,
        }
    }

    fn probe_wgl_context() -> (String, Option<String>) {
        unsafe {
            let hmodule = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            let hinstance = HINSTANCE(hmodule.0);
            let class_name = w!("DeostoneGlProbeWindow");

            let wc = WNDCLASSW {
                lpfnWndProc: Some(dummy_wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("deostone-gl-probe"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinstance),
                None,
            ) {
                Ok(h) if !h.is_invalid() => h,
                _ => return ("Unavailable (failed to create probe window)".to_string(), None),
            };

            let hdc = GetDC(Some(hwnd));
            if hdc.is_invalid() {
                let _ = DestroyWindow(hwnd);
                return ("Unavailable (failed to acquire DC)".to_string(), None);
            }

            let pfd = PIXELFORMATDESCRIPTOR {
                nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
                nVersion: 1,
                dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
                iPixelType: PFD_TYPE_RGBA,
                cColorBits: 24,
                cDepthBits: 16,
                iLayerType: PFD_MAIN_PLANE.0 as u8,
                ..Default::default()
            };

            let fmt = ChoosePixelFormat(hdc, &pfd);
            if fmt == 0 || SetPixelFormat(hdc, fmt, &pfd).is_err() {
                let _ = ReleaseDC(Some(hwnd), hdc);
                let _ = DestroyWindow(hwnd);
                return ("Unavailable (SetPixelFormat failed)".to_string(), None);
            }

            let hglrc = match wglCreateContext(hdc) {
                Ok(ctx) if !ctx.is_invalid() => ctx,
                _ => {
                    let _ = ReleaseDC(Some(hwnd), hdc);
                    let _ = DestroyWindow(hwnd);
                    return ("Unavailable (wglCreateContext failed)".to_string(), None);
                }
            };

            let mut renderer = "Unknown".to_string();
            let mut version = None;

            if wglMakeCurrent(hdc, hglrc).is_ok() {
                let r_ptr = glGetString(GL_RENDERER);
                if !r_ptr.is_null() {
                    renderer = CStr::from_ptr(r_ptr.cast())
                        .to_string_lossy()
                        .trim()
                        .to_string();
                }
                let v_ptr = glGetString(GL_VERSION);
                if !v_ptr.is_null() {
                    let v = CStr::from_ptr(v_ptr.cast())
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if !v.is_empty() {
                        version = Some(v);
                    }
                }
                let _ = wglMakeCurrent(hdc, HGLRC::default());
            }

            let _ = wglDeleteContext(hglrc);
            let _ = ReleaseDC(Some(hwnd), hdc);
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            let _ = DestroyWindow(hwnd);

            (renderer, version)
        }
    }

    fn probe_vulkan_1_2() -> bool {
        unsafe {
            let Ok(lib) = LoadLibraryA(s!("vulkan-1.dll")) else {
                return false;
            };
            let proc = GetProcAddress(lib, s!("vkGetInstanceProcAddr"));
            let supported = if let Some(addr) = proc {
                let get_proc_addr: vk_ffi::PfnVkGetInstanceProcAddr = std::mem::transmute(addr);
                vk_ffi::check_hardware_vulkan_1_2(get_proc_addr)
            } else {
                false
            };
            let _ = FreeLibrary(lib);
            supported
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::process::Command;
    use std::ptr;

    use super::{GlProbeResult, is_software_gl_renderer, vk_ffi};

    const GL_RENDERER: u32 = 0x1F01;
    const GL_VERSION: u32 = 0x1F02;

    pub fn probe_gl_and_vulkan() -> GlProbeResult {
        let (renderer_name, gl_version) = probe_glx_or_glxinfo();
        let accelerated = !is_software_gl_renderer(&renderer_name, gl_version.as_deref());
        let vulkan_1_2_supported = probe_vulkan_1_2();
        GlProbeResult {
            accelerated,
            gl_version,
            vulkan_1_2_supported,
            renderer_name,
        }
    }

    fn probe_glx_or_glxinfo() -> (String, Option<String>) {
        if let Some(res) = probe_glx_dlopen() {
            return res;
        }
        if let Ok(out) = Command::new("glxinfo").arg("-B").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut renderer = None;
                let mut version = None;
                for line in text.lines() {
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed.strip_prefix("OpenGL renderer string:") {
                        renderer = Some(rest.trim().to_string());
                    } else if let Some(rest) = trimmed.strip_prefix("OpenGL version string:") {
                        version = Some(rest.trim().to_string());
                    }
                }
                if let Some(r) = renderer {
                    return (r, version);
                }
            }
        }
        ("Unavailable (no GLX context)".to_string(), None)
    }

    fn probe_glx_dlopen() -> Option<(String, Option<String>)> {
        unsafe {
            let x11 = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_LAZY);
            let gl = libc::dlopen(c"libGL.so.1".as_ptr(), libc::RTLD_LAZY);
            if x11.is_null() || gl.is_null() {
                if !x11.is_null() {
                    libc::dlclose(x11);
                }
                if !gl.is_null() {
                    libc::dlclose(gl);
                }
                return None;
            }

            type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
            type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
            type XDefaultScreenFn = unsafe extern "C" fn(*mut c_void) -> c_int;
            type XRootWindowFn = unsafe extern "C" fn(*mut c_void, c_int) -> usize;
            type GlxChooseVisualFn =
                unsafe extern "C" fn(*mut c_void, c_int, *mut c_int) -> *mut c_void;
            type GlxCreateContextFn =
                unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, c_int) -> *mut c_void;
            type GlxDestroyContextFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
            type GlxMakeCurrentFn =
                unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> c_int;
            type GlGetStringFn = unsafe extern "C" fn(u32) -> *const u8;

            let x_open: XOpenDisplayFn =
                std::mem::transmute(libc::dlsym(x11, c"XOpenDisplay".as_ptr()));
            let x_close: XCloseDisplayFn =
                std::mem::transmute(libc::dlsym(x11, c"XCloseDisplay".as_ptr()));
            let x_screen: XDefaultScreenFn =
                std::mem::transmute(libc::dlsym(x11, c"XDefaultScreen".as_ptr()));
            let x_root: XRootWindowFn =
                std::mem::transmute(libc::dlsym(x11, c"XRootWindow".as_ptr()));

            let glx_choose: GlxChooseVisualFn =
                std::mem::transmute(libc::dlsym(gl, c"glXChooseVisual".as_ptr()));
            let glx_create: GlxCreateContextFn =
                std::mem::transmute(libc::dlsym(gl, c"glXCreateContext".as_ptr()));
            let glx_destroy: GlxDestroyContextFn =
                std::mem::transmute(libc::dlsym(gl, c"glXDestroyContext".as_ptr()));
            let glx_make: GlxMakeCurrentFn =
                std::mem::transmute(libc::dlsym(gl, c"glXMakeCurrent".as_ptr()));
            let gl_get_str: GlGetStringFn =
                std::mem::transmute(libc::dlsym(gl, c"glGetString".as_ptr()));

            let dpy = x_open(ptr::null());
            if dpy.is_null() {
                libc::dlclose(gl);
                libc::dlclose(x11);
                return None;
            }

            let screen = x_screen(dpy);
            let root = x_root(dpy, screen);
            let mut attribs = [4, 5, 0]; // GLX_RGBA, GLX_DOUBLEBUFFER, None
            let vi = glx_choose(dpy, screen, attribs.as_mut_ptr());
            let mut result = None;
            if !vi.is_null() {
                let ctx = glx_create(dpy, vi, ptr::null_mut(), 1);
                if !ctx.is_null() {
                    if glx_make(dpy, root, ctx) != 0 {
                        let r_ptr = gl_get_str(GL_RENDERER);
                        let v_ptr = gl_get_str(GL_VERSION);
                        let renderer = if r_ptr.is_null() {
                            "Unknown".to_string()
                        } else {
                            CStr::from_ptr(r_ptr.cast())
                                .to_string_lossy()
                                .trim()
                                .to_string()
                        };
                        let version = if v_ptr.is_null() {
                            None
                        } else {
                            let s = CStr::from_ptr(v_ptr.cast())
                                .to_string_lossy()
                                .trim()
                                .to_string();
                            (!s.is_empty()).then_some(s)
                        };
                        result = Some((renderer, version));
                        let _ = glx_make(dpy, 0, ptr::null_mut());
                    }
                    glx_destroy(dpy, ctx);
                }
            }

            x_close(dpy);
            libc::dlclose(gl);
            libc::dlclose(x11);
            result
        }
    }

    fn probe_vulkan_1_2() -> bool {
        unsafe {
            let lib = libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_LAZY);
            if lib.is_null() {
                return false;
            }
            let sym = libc::dlsym(lib, c"vkGetInstanceProcAddr".as_ptr());
            let supported = if !sym.is_null() {
                let get_proc_addr: vk_ffi::PfnVkGetInstanceProcAddr = std::mem::transmute(sym);
                vk_ffi::check_hardware_vulkan_1_2(get_proc_addr)
            } else {
                false
            };
            libc::dlclose(lib);
            supported
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{GraphicsBackend, select_graphics_backend_with_probe};
    use crate::model::{DisplaySession, GpuInfo, GpuVendor, HardwareProfile, TargetOs};

    #[test]
    fn parse_gl_probe_json_and_software_renderer_detection() {
        let hw_json = r#"{"accelerated":true,"gl_version":"4.6.0 NVIDIA 560.94","vulkan_1_2_supported":true,"renderer_name":"NVIDIA GeForce RTX 4070/PCIe/SSE2"}"#;
        let hw_res = parse_gl_probe_json(hw_json).unwrap();
        assert!(hw_res.accelerated);
        assert!(hw_res.vulkan_1_2_supported);
        assert_eq!(hw_res.gl_version.as_deref(), Some("4.6.0 NVIDIA 560.94"));
        assert!(!is_software_gl_renderer(
            &hw_res.renderer_name,
            hw_res.gl_version.as_deref()
        ));

        let gdi_json = r#"{"accelerated":false,"gl_version":"1.1.0","vulkan_1_2_supported":false,"renderer_name":"GDI Generic"}"#;
        let gdi_res = parse_gl_probe_json(gdi_json).unwrap();
        assert!(!gdi_res.accelerated);
        assert!(is_software_gl_renderer(
            &gdi_res.renderer_name,
            gdi_res.gl_version.as_deref()
        ));
        assert!(is_software_gl_renderer("llvmpipe (LLVM 17.0.6, 256 bits)", Some("4.5")));
        assert!(is_software_gl_renderer("softpipe", Some("3.3")));
        assert!(is_software_gl_renderer("Unknown Vendor", Some("1.1.0")));

        let msg = remediation_message_for_gl_probe(&gdi_res);
        assert!(msg.contains("GDI Generic"));
        assert!(msg.contains("1.1.0"));
    }

    #[test]
    fn vulkan_1_2_probe_gates_26_2_plus_backend() {
        let hw = HardwareProfile {
            os: TargetOs::Windows,
            display_session: DisplaySession::Windows,
            cpu_brand: "Test CPU".to_string(),
            physical_cores: 8,
            logical_threads: 16,
            usable_ram_mb: 16384,
            gpus: vec![],
            primary_gpu: Some(GpuInfo {
                name: "NVIDIA GeForce RTX 4070".to_string(),
                vendor: GpuVendor::Nvidia,
                vendor_id: GpuVendor::PCI_NVIDIA,
                device_id: 0x2786,
                dedicated_vram_mb: 12288,
                is_igpu_uma: false,
                is_intel_arc: false,
                is_apple_silicon: false,
            }),
        };

        assert_eq!(
            select_graphics_backend_with_probe(&hw, "26.2", false, Some(true)),
            Some(GraphicsBackend::Vulkan)
        );
        assert_eq!(
            select_graphics_backend_with_probe(&hw, "26.2", false, Some(false)),
            Some(GraphicsBackend::Opengl)
        );
        assert_eq!(
            select_graphics_backend_with_probe(&hw, "26.3", false, Some(false)),
            Some(GraphicsBackend::Opengl)
        );
    }
}
