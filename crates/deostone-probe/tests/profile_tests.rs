use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use deostone_probe::probe::{
    classify_gpu_adapter,
    linux::{parse_display_session, scan_drm_dir},
    select_primary_gpu,
};
use deostone_probe::{
    DisplaySession, GcKind, GpuInfo, GpuVendor, GraphicsBackend, HardwareProfile, ProfileConfig,
    TargetOs, generate_jvm_profile, generate_profile, is_intel_gen6_to_11_igpu,
    select_graphics_backend,
};

fn assert_no_forbidden_or_mixed_flags(flags: &[String], gc: GcKind) {
    for forbidden in ["-Xmn", "-XX:+ParallelRefProcEnabled", "-XX:+UseNUMA"] {
        assert!(
            !flags.iter().any(|f| f.starts_with(forbidden)),
            "forbidden flag {forbidden} found in {flags:?}"
        );
    }

    let has_g1 = flags
        .iter()
        .any(|f| f.contains("UseG1GC") || f.contains("MaxGCPauseMillis=37") || f.contains("G1HeapRegionSize"));
    let has_zgc = flags
        .iter()
        .any(|f| f.contains("UseZGC") || f.contains("ZGenerational") || f.contains("ZUncommit"));
    let has_shenandoah = flags.iter().any(|f| f.contains("Shenandoah"));

    assert!(!has_shenandoah, "unexpected Shenandoah flag in {flags:?}");
    match gc {
        GcKind::G1GC => {
            assert!(has_g1, "expected G1GC flags in {flags:?}");
            assert!(!has_zgc, "ZGC flags mixed into G1GC profile: {flags:?}");
        }
        GcKind::GenZGC => {
            assert!(has_zgc, "expected ZGC flags in {flags:?}");
            assert!(!has_g1, "G1GC flags mixed into ZGC profile: {flags:?}");
        }
        GcKind::SerialGC => {
            assert!(flags.contains(&"-XX:+UseSerialGC".to_string()));
            assert!(!has_g1 && !has_zgc, "unexpected G1/ZGC flags in SerialGC: {flags:?}");
        }
        GcKind::ParallelGC => {
            assert!(flags.contains(&"-XX:+UseParallelGC".to_string()));
            assert!(!has_g1 && !has_zgc, "unexpected G1/ZGC flags in ParallelGC: {flags:?}");
        }
    }
}

fn make_hw(
    os: TargetOs,
    display_session: DisplaySession,
    physical_cores: usize,
    usable_ram_mb: u64,
    primary_gpu: GpuInfo,
) -> HardwareProfile {
    HardwareProfile {
        os,
        display_session,
        cpu_brand: "Test CPU".to_string(),
        physical_cores,
        logical_threads: physical_cores * 2,
        usable_ram_mb,
        gpus: vec![primary_gpu.clone()],
        primary_gpu: Some(primary_gpu),
    }
}

#[test]
fn windows_8gb_igpu_omits_pretouch_caps_heap_2gb_and_disables_render_regions() {
    let igpu = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x46A6,
        "Intel(R) Iris(R) Xe Graphics",
        128,
    );
    assert!(igpu.is_igpu_uma);

    let hw = make_hw(TargetOs::Windows, DisplaySession::Windows, 4, 8192, igpu);
    let profile = generate_profile(hw, ProfileConfig { jdk_major: 21 });

    assert!(!profile.jvm.always_pre_touch);
    assert!(!profile.jvm.flags.iter().any(|f| f == "-XX:+AlwaysPreTouch"));
    assert_eq!(profile.jvm.xms_mb, 1024);
    assert_eq!(profile.jvm.xmx_mb, 2048);
    assert!(profile.jvm.flags.contains(&"-Xms1G".to_string()));
    assert!(profile.jvm.flags.contains(&"-Xmx2G".to_string()));
    assert!(profile.jvm.flags.contains(&"-XX:G1HeapRegionSize=4M".to_string()));
    assert!(profile.optional_zgc.is_none());
    assert_eq!(
        profile.options.optionsof_txt.get("ofRenderRegions").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.options_txt.get("renderDistance").map(String::as_str),
        Some("12")
    );
    assert_no_forbidden_or_mixed_flags(&profile.jvm.flags, GcKind::G1GC);
}

#[test]
fn linux_16gb_amd_dgpu_jdk25_enables_mesa_glthread_compact_headers_and_render_regions() {
    let dgpu = classify_gpu_adapter(
        GpuVendor::PCI_AMD,
        0x73DF,
        "AMD Radeon RX 6700 XT",
        12288,
    );
    assert!(!dgpu.is_igpu_uma);
    assert!(dgpu.is_discrete_nvidia_or_amd());

    let hw = make_hw(TargetOs::Linux, DisplaySession::Wayland, 8, 16384, dgpu);
    let profile = generate_profile(hw, ProfileConfig { jdk_major: 25 });

    assert_eq!(
        profile.env_vars.get("mesa_glthread").map(String::as_str),
        Some("true")
    );
    assert!(profile.env_vars.len() == 1);

    assert!(profile.jvm.always_pre_touch);
    assert_eq!(profile.jvm.xms_mb, 4096);
    assert_eq!(profile.jvm.xmx_mb, 4096);
    assert!(
        profile
            .jvm
            .flags
            .contains(&"-XX:+UseCompactObjectHeaders".to_string())
    );
    assert!(profile.jvm.flags.contains(&"-XX:G1HeapRegionSize=8M".to_string()));
    assert!(profile.jvm.flags.contains(&"-XX:+DisableExplicitGC".to_string()));
    assert!(profile.jvm.flags.contains(&"-XX:+PerfDisableSharedMem".to_string()));
    assert_eq!(
        profile.options.optionsof_txt.get("ofRenderRegions").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        profile.options.options_txt.get("renderDistance").map(String::as_str),
        Some("12")
    );
    assert_no_forbidden_or_mixed_flags(&profile.jvm.flags, GcKind::G1GC);
}

#[test]
fn windows_32gb_nvidia_dgpu_jdk21_vs_jdk25_zgenerational_guard() {
    let nvidia = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2786,
        "NVIDIA GeForce RTX 4070",
        12288,
    );
    assert!(!nvidia.is_igpu_uma);

    let hw = make_hw(TargetOs::Windows, DisplaySession::Windows, 8, 32768, nvidia);

    let profile_21 = generate_profile(hw.clone(), ProfileConfig { jdk_major: 21 });
    let zgc_21 = profile_21
        .optional_zgc
        .as_ref()
        .expect("GenZGC should be offered for >=6 cores and >=16GB RAM on JDK 21");
    assert!(zgc_21.flags.contains(&"-XX:+UseZGC".to_string()));
    assert!(zgc_21.flags.contains(&"-XX:+ZGenerational".to_string()));
    assert!(zgc_21.flags.contains(&"-XX:-ZUncommit".to_string()));
    assert!(zgc_21.flags.contains(&"-XX:+DisableExplicitGC".to_string()));
    assert!(zgc_21.flags.contains(&"-XX:+PerfDisableSharedMem".to_string()));
    assert!(!zgc_21.flags.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert_no_forbidden_or_mixed_flags(&zgc_21.flags, GcKind::GenZGC);
    assert_no_forbidden_or_mixed_flags(&profile_21.jvm.flags, GcKind::G1GC);

    let profile_25 = generate_profile(hw.clone(), ProfileConfig { jdk_major: 25 });
    let zgc_25 = profile_25
        .optional_zgc
        .as_ref()
        .expect("GenZGC should be offered for >=6 cores and >=16GB RAM on JDK 25");
    assert!(zgc_25.flags.contains(&"-XX:+UseZGC".to_string()));
    assert!(!zgc_25.flags.contains(&"-XX:+ZGenerational".to_string()));
    assert!(zgc_25.flags.contains(&"-XX:-ZUncommit".to_string()));
    assert!(zgc_25.flags.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert_no_forbidden_or_mixed_flags(&zgc_25.flags, GcKind::GenZGC);

    // JDK 17 must never emit -XX:+ZGenerational or -XX:+UseCompactObjectHeaders.
    let profile_17 = generate_profile(hw.clone(), ProfileConfig { jdk_major: 17 });
    assert!(profile_17.optional_zgc.is_none());
    let forced_zgc_17 = generate_jvm_profile(&hw, GcKind::GenZGC, 17);
    assert!(!forced_zgc_17.flags.contains(&"-XX:+ZGenerational".to_string()));
    assert!(!forced_zgc_17.flags.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert_no_forbidden_or_mixed_flags(&forced_zgc_17.flags, GcKind::GenZGC);
}

#[test]
fn intel_arc_and_apple_silicon_disable_of_render_regions() {
    let intel_arc = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x56A0,
        "Intel(R) Arc(TM) A770 Graphics",
        16384,
    );
    assert!(!intel_arc.is_igpu_uma);
    assert!(intel_arc.is_intel_arc);

    let hw_arc = make_hw(TargetOs::Windows, DisplaySession::Windows, 8, 16384, intel_arc);
    let profile_arc = generate_profile(hw_arc, ProfileConfig { jdk_major: 21 });
    assert_eq!(
        profile_arc.options.optionsof_txt.get("ofRenderRegions").map(String::as_str),
        Some("false")
    );

    let apple = classify_gpu_adapter(0, 0, "Apple M3 Pro", 0);
    assert!(apple.is_apple_silicon);
    assert!(apple.is_igpu_uma);

    let hw_apple = make_hw(TargetOs::MacOs, DisplaySession::MacOs, 12, 18432, apple);
    let profile_apple = generate_profile(hw_apple, ProfileConfig { jdk_major: 21 });
    assert_eq!(
        profile_apple.options.optionsof_txt.get("ofRenderRegions").map(String::as_str),
        Some("false")
    );
}

#[test]
fn linux_nvidia_env_vars_and_low_spec_render_distance() {
    let nvidia = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2204,
        "NVIDIA GeForce RTX 3090",
        24576,
    );
    let hw = make_hw(TargetOs::Linux, DisplaySession::X11, 2, 8192, nvidia);
    let profile = generate_profile(hw, ProfileConfig { jdk_major: 21 });
    assert!(!profile.rescue_mode);

    assert_eq!(
        profile.env_vars.get("__GL_SHADER_DISK_CACHE").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        profile.env_vars.get("__GL_SYNC_TO_VBLANK").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        profile.env_vars.get("__GL_THREADED_OPTIMIZATIONS").map(String::as_str),
        Some("1")
    );

    assert_eq!(
        profile.options.options_txt.get("renderDistance").map(String::as_str),
        Some("8")
    );
    assert_eq!(
        profile.options.options_txt.get("useVbo").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        profile.options.options_txt.get("fboEnable").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        profile.options.options_txt.get("enableVsync").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.options_txt.get("maxFps").map(String::as_str),
        Some("260")
    );
    assert_eq!(
        profile.options.options_txt.get("fancyGraphics").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.options_txt.get("clouds").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.options_txt.get("entityShadows").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.options_txt.get("particles").map(String::as_str),
        Some("2")
    );
    assert_eq!(
        profile.options.options_txt.get("ao").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        profile.options.optionsof_txt.get("ofSmoothFps").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.optionsof_txt.get("ofFastMath").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        profile.options.optionsof_txt.get("ofChunkUpdates").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        profile.options.optionsof_txt.get("ofLazyChunkLoading").map(String::as_str),
        Some("true")
    );
}

#[test]
fn linux_drm_scanner_and_session_parser() {
    assert_eq!(parse_display_session(Some("wayland")), DisplaySession::Wayland);
    assert_eq!(parse_display_session(Some("X11")), DisplaySession::X11);
    assert_eq!(parse_display_session(None), DisplaySession::Unknown);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf = std::env::temp_dir().join(format!("deostone_drm_test_{nanos}"));
    let card0_dev = root.join("card0").join("device");
    let card1_dev = root.join("card1").join("device");
    let connector = root.join("card0-DP-1").join("device");
    let non_gpu = root.join("card2").join("device");

    fs::create_dir_all(&card0_dev).unwrap();
    fs::create_dir_all(&card1_dev).unwrap();
    fs::create_dir_all(&connector).unwrap();
    fs::create_dir_all(&non_gpu).unwrap();

    // card0: Intel iGPU
    fs::write(card0_dev.join("class"), "0x030000\n").unwrap();
    fs::write(card0_dev.join("vendor"), "0x8086\n").unwrap();
    fs::write(card0_dev.join("device"), "0x46a6\n").unwrap();
    fs::write(card0_dev.join("uevent"), "DRIVER=i915\n").unwrap();

    // card1: AMD discrete GPU
    fs::write(card1_dev.join("class"), "0x030000\n").unwrap();
    fs::write(card1_dev.join("vendor"), "0x1002\n").unwrap();
    fs::write(card1_dev.join("device"), "0x744c\n").unwrap();
    fs::write(card1_dev.join("mem_info_vram_total"), "17179869184\n").unwrap();
    fs::write(card1_dev.join("uevent"), "DRIVER=amdgpu\n").unwrap();

    // connector should be ignored
    fs::write(connector.join("class"), "0x030000\n").unwrap();
    fs::write(connector.join("vendor"), "0x10de\n").unwrap();

    // non-0x03 class should be ignored
    fs::write(non_gpu.join("class"), "0x020000\n").unwrap();
    fs::write(non_gpu.join("vendor"), "0x10de\n").unwrap();

    let gpus = scan_drm_dir(&root);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].vendor, GpuVendor::Intel);
    assert!(gpus[0].is_igpu_uma);
    assert_eq!(gpus[1].vendor, GpuVendor::Amd);
    assert!(!gpus[1].is_igpu_uma);
    assert_eq!(gpus[1].dedicated_vram_mb, 16384);

    let primary = select_primary_gpu(&gpus).unwrap();
    assert_eq!(primary.vendor, GpuVendor::Amd);
}

#[test]
fn zgc_eligibility_guards_cores_and_ram() {
    let nvidia = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x21C4,
        "NVIDIA GeForce GTX 1660 SUPER",
        5966,
    );

    // 4 cores + 32 GB -> G1GC default, no GenZGC
    let quad_core = make_hw(TargetOs::Windows, DisplaySession::Windows, 4, 32768, nvidia.clone());
    assert!(generate_profile(quad_core, ProfileConfig { jdk_major: 21 }).optional_zgc.is_none());

    // 6 cores + 12 GB -> G1GC default, no GenZGC
    let twelve_gb = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 12288, nvidia.clone());
    assert!(generate_profile(twelve_gb, ProfileConfig { jdk_major: 21 }).optional_zgc.is_none());

    // 6 cores + real 16 GB (~16307 MB usable) -> optional GenZGC offered
    let sixteen_gb_real = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16307, nvidia);
    assert!(generate_profile(sixteen_gb_real, ProfileConfig { jdk_major: 21 }).optional_zgc.is_some());
}

#[test]
fn windows_ironlake_4gb_triggers_rescue_mode_serial_gc_and_options() {
    let ironlake = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x0046,
        "Intel(R) HD Graphics (Ironlake)",
        64,
    );
    let hw = make_hw(TargetOs::Windows, DisplaySession::Windows, 2, 4096, ironlake);
    let profile = generate_profile(hw, ProfileConfig { jdk_major: 25 });

    assert!(profile.rescue_mode);
    assert!(profile.rescue_reason.is_some());
    assert_eq!(profile.jvm.gc, GcKind::SerialGC);
    assert!(profile.optional_zgc.is_none());
    assert!(!profile.jvm.always_pre_touch);
    assert!(!profile.jvm.flags.iter().any(|f| f == "-XX:+AlwaysPreTouch"));
    assert_no_forbidden_or_mixed_flags(&profile.jvm.flags, GcKind::SerialGC);

    for expected in [
        "-Xms512M",
        "-Xmx1024M",
        "-XX:+UseSerialGC",
        "-XX:ReservedCodeCacheSize=96m",
        "-XX:+UseCodeCacheFlushing",
        "-XX:MaxMetaspaceSize=192m",
        "-XX:CICompilerCount=2",
        "-Xss512k",
        "-Dlegacy_lwjgl3.scale_framebuffer=false",
        "-XX:+UseCompactObjectHeaders",
    ] {
        assert!(
            profile.jvm.flags.contains(&expected.to_string()),
            "missing rescue flag {expected} in {:?}",
            profile.jvm.flags
        );
    }

    assert_eq!(profile.options.options_txt.get("renderDistance").map(String::as_str), Some("6"));
    assert_eq!(profile.options.options_txt.get("maxFps").map(String::as_str), Some("60"));
    assert_eq!(profile.options.options_txt.get("enableVsync").map(String::as_str), Some("false"));
    assert_eq!(profile.options.options_txt.get("useVbo").map(String::as_str), Some("true"));
    assert_eq!(profile.options.options_txt.get("fboEnable").map(String::as_str), Some("true"));
    assert_eq!(profile.options.options_txt.get("ao").map(String::as_str), Some("0"));
    assert_eq!(profile.options.options_txt.get("mipmapLevels").map(String::as_str), Some("0"));
    assert_eq!(profile.options.options_txt.get("entityShadows").map(String::as_str), Some("false"));
    assert_eq!(profile.options.options_txt.get("fancyGraphics").map(String::as_str), Some("false"));
    assert_eq!(profile.options.options_txt.get("particles").map(String::as_str), Some("2"));
    assert_eq!(profile.options.options_txt.get("renderClouds").map(String::as_str), Some("false"));
}

#[test]
fn linux_sandy_bridge_8gb_stays_eligible_with_mesa_glthread_disabled() {
    let sandy = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x0116,
        "Mesa Intel(R) HD Graphics 3000 (SNB GT2)",
        1536,
    );
    let hw = make_hw(TargetOs::Linux, DisplaySession::X11, 2, 8192, sandy);
    let profile = generate_profile(hw, ProfileConfig { jdk_major: 25 });

    assert!(!profile.rescue_mode, "Linux crocus Gen6 stays eligible for Argentum");
    assert!(profile.rescue_reason.is_none());
    assert_eq!(
        profile.env_vars.get("mesa_glthread").map(String::as_str),
        Some("false")
    );
    assert_eq!(profile.jvm.gc, GcKind::G1GC);
}

#[test]
fn rescue_mode_covers_windows_gen6_linux_parallel_gc_low_spec_ceiling_and_nvidia_wayland() {
    // Windows Gen6 Sandy Bridge triggers Rescue Mode even on 8 GB / 4 cores.
    let sandy_win = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x0116,
        "Intel(R) HD Graphics 3000",
        128,
    );
    let hw_win_snb = make_hw(TargetOs::Windows, DisplaySession::Windows, 4, 8192, sandy_win);
    assert!(generate_profile(hw_win_snb, ProfileConfig { jdk_major: 25 }).rescue_mode);

    // Linux 4 GB with >=4 logical threads + GM45 uses ParallelGC rescue flags.
    let gm45 = classify_gpu_adapter(GpuVendor::PCI_INTEL, 0x2A42, "Mobile Intel GM45", 64);
    let hw_linux_gm45 = make_hw(TargetOs::Linux, DisplaySession::X11, 2, 4096, gm45);
    let prof_gm45 = generate_profile(hw_linux_gm45, ProfileConfig { jdk_major: 25 });
    assert!(prof_gm45.rescue_mode);
    assert_eq!(prof_gm45.jvm.gc, GcKind::ParallelGC);
    assert_no_forbidden_or_mixed_flags(&prof_gm45.jvm.flags, GcKind::ParallelGC);
    assert!(prof_gm45.jvm.flags.contains(&"-Xms512M".to_string()));
    assert!(prof_gm45.jvm.flags.contains(&"-Xmx1536M".to_string()));
    assert!(prof_gm45.jvm.flags.contains(&"-XX:ParallelGCThreads=2".to_string()));
    assert!(prof_gm45.jvm.flags.contains(&"-XX:MaxGCPauseMillis=50".to_string()));
    assert!(prof_gm45.jvm.flags.contains(&"-XX:ReservedCodeCacheSize=128m".to_string()));
    assert_eq!(prof_gm45.env_vars.get("mesa_glthread").map(String::as_str), Some("false"));

    // Linux NVIDIA Wayland emits __GL_THREADED_OPTIMIZATIONS=0; 4608 MB + 2 cores triggers Rescue Mode.
    let nvidia = classify_gpu_adapter(GpuVendor::PCI_NVIDIA, 0x1C82, "NVIDIA GTX 1050 Ti", 4096);
    let hw_nvidia_wayland = make_hw(TargetOs::Linux, DisplaySession::Wayland, 2, 4608, nvidia);
    let prof_wl = generate_profile(hw_nvidia_wayland, ProfileConfig { jdk_major: 25 });
    assert!(prof_wl.rescue_mode);
    assert_eq!(
        prof_wl.env_vars.get("__GL_THREADED_OPTIMIZATIONS").map(String::as_str),
        Some("0")
    );
}

#[test]
fn graphics_backend_routing_and_intel_gen6_11_detection() {
    let rtx3060 = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2504,
        "NVIDIA GeForce RTX 3060",
        12288,
    );
    let rx6600 = classify_gpu_adapter(
        GpuVendor::PCI_AMD,
        0x73FF,
        "AMD Radeon RX 6600",
        8192,
    );
    let uhd620 = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x5917,
        "Intel(R) UHD Graphics 620",
        128,
    );
    let arc_a750 = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x56A1,
        "Intel(R) Arc(TM) A750 Graphics",
        8192,
    );

    let hw_nv = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, rtx3060);
    let hw_amd = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, rx6600);
    let hw_intel = make_hw(TargetOs::Windows, DisplaySession::Windows, 4, 8192, uhd620);
    let hw_arc = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, arc_a750);

    // Pre-26.2 -> None
    assert_eq!(select_graphics_backend(&hw_nv, "1.21.11", false), None);
    assert_eq!(select_graphics_backend(&hw_nv, "26.1", false), None);

    // 26.2 -> Vulkan on NVIDIA Turing+, OpenGL on AMD & Intel
    assert_eq!(
        select_graphics_backend(&hw_nv, "26.2", false),
        Some(GraphicsBackend::Vulkan)
    );
    assert_eq!(
        select_graphics_backend(&hw_amd, "26.2", false),
        Some(GraphicsBackend::Opengl)
    );
    assert_eq!(
        select_graphics_backend(&hw_intel, "26.2", false),
        Some(GraphicsBackend::Opengl)
    );

    // 26.3 / 26.4 -> Vulkan on NVIDIA Turing+, AMD RDNA/GCN4+, Intel Arc/Skylake+
    assert_eq!(
        select_graphics_backend(&hw_amd, "26.3", false),
        Some(GraphicsBackend::Vulkan)
    );
    assert_eq!(
        select_graphics_backend(&hw_arc, "26.4", false),
        Some(GraphicsBackend::Vulkan)
    );
    assert_eq!(
        select_graphics_backend(&hw_nv, "26.4", true),
        Some(GraphicsBackend::Opengl)
    );

    // Intel Gen6-11 iGPU detection
    assert!(is_intel_gen6_to_11_igpu(&hw_intel));
    assert!(!is_intel_gen6_to_11_igpu(&hw_arc));
    assert!(!is_intel_gen6_to_11_igpu(&hw_nv));
}

#[test]
fn detects_low_vram_6gb_gpus() {
    use deostone_probe::{has_low_vram_gpu, is_low_vram_gpu};

    let gtx1660_6gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x21C4,
        "NVIDIA GeForce GTX 1660 SUPER",
        6144,
    );
    let rtx3050_4gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x25A2,
        "NVIDIA GeForce RTX 3050 Laptop GPU",
        4096,
    );
    let rtx4060_8gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2882,
        "NVIDIA GeForce RTX 4060",
        8192,
    );
    let uhd620 = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x5917,
        "Intel(R) UHD Graphics 620",
        128,
    );
    let unknown_vram_dgpu = GpuInfo {
        name: "NVIDIA GeForce RTX 4070".to_string(),
        vendor: GpuVendor::Nvidia,
        vendor_id: GpuVendor::PCI_NVIDIA,
        device_id: 0x2786,
        dedicated_vram_mb: 0,
        is_igpu_uma: false,
        is_intel_arc: false,
        is_apple_silicon: false,
    };

    assert!(is_low_vram_gpu(&gtx1660_6gb));
    assert!(is_low_vram_gpu(&rtx3050_4gb));
    assert!(!is_low_vram_gpu(&rtx4060_8gb));
    assert!(is_low_vram_gpu(&uhd620));
    assert!(!is_low_vram_gpu(&unknown_vram_dgpu));

    let hw_6gb = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, gtx1660_6gb);
    let hw_8gb = make_hw(TargetOs::Windows, DisplaySession::Windows, 8, 16384, rtx4060_8gb);
    assert!(has_low_vram_gpu(&hw_6gb));
    assert!(!has_low_vram_gpu(&hw_8gb));
}

#[test]
fn classifies_multi_tier_vram_guard_buckets() {
    use deostone_probe::{VramTier, classify_gpu_vram_tier, detect_vram_tier};

    let gt1030_2gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x1D01,
        "NVIDIA GeForce GT 1030",
        2048,
    );
    let rtx3050_4gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x25A2,
        "NVIDIA GeForce RTX 3050 Laptop GPU",
        4096,
    );
    let gtx1660_6gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x21C4,
        "NVIDIA GeForce GTX 1660 SUPER",
        6144,
    );
    let rtx4060_8gb = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2882,
        "NVIDIA GeForce RTX 4060",
        8192,
    );
    let apple_m3 = GpuInfo {
        name: "Apple M3".to_string(),
        vendor: GpuVendor::Apple,
        vendor_id: 0,
        device_id: 0,
        dedicated_vram_mb: 0,
        is_igpu_uma: true,
        is_intel_arc: false,
        is_apple_silicon: true,
    };

    assert_eq!(classify_gpu_vram_tier(&gt1030_2gb), VramTier::UltraLow2Gb);
    assert_eq!(classify_gpu_vram_tier(&rtx3050_4gb), VramTier::Low4Gb);
    assert_eq!(classify_gpu_vram_tier(&gtx1660_6gb), VramTier::Mid6Gb);
    assert_eq!(classify_gpu_vram_tier(&rtx4060_8gb), VramTier::High8GbPlus);
    assert_eq!(classify_gpu_vram_tier(&apple_m3), VramTier::High8GbPlus);

    let c2 = VramTier::UltraLow2Gb.clamp().unwrap();
    assert_eq!((c2.max_render_distance, c2.max_simulation_distance, c2.max_mipmap_levels), (8, 6, 1));
    let c4 = VramTier::Low4Gb.clamp().unwrap();
    assert_eq!((c4.max_render_distance, c4.max_simulation_distance, c4.max_mipmap_levels), (10, 6, 2));
    let c6 = VramTier::Mid6Gb.clamp().unwrap();
    assert_eq!((c6.max_render_distance, c6.max_simulation_distance, c6.max_mipmap_levels), (12, 8, 2));
    assert!(VramTier::High8GbPlus.clamp().is_none());

    let hw_4gb = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, rtx3050_4gb);
    assert_eq!(detect_vram_tier(&hw_4gb), VramTier::Low4Gb);
}

#[test]
fn java25_three_tier_gc_matrix_low_mid_high_and_heavy_modded() {
    use deostone_probe::{
        HardwareTier, classify_hardware_tier, generate_modern_java25_jvm_profile,
    };

    let igpu = classify_gpu_adapter(
        GpuVendor::PCI_INTEL,
        0x46A6,
        "Intel(R) Iris(R) Xe Graphics",
        128,
    );
    let dgpu = classify_gpu_adapter(
        GpuVendor::PCI_NVIDIA,
        0x2786,
        "NVIDIA GeForce RTX 4070",
        12288,
    );

    // Tier 1: Low-End (RAM <= 10240 MB OR L <= 4)
    assert_eq!(classify_hardware_tier(8192, 8), HardwareTier::LowEnd);
    assert_eq!(classify_hardware_tier(10240, 12), HardwareTier::LowEnd);
    assert_eq!(classify_hardware_tier(16384, 4), HardwareTier::LowEnd);

    let hw_low_igpu = make_hw(TargetOs::Windows, DisplaySession::Windows, 4, 8192, igpu.clone());
    let low_igpu = generate_modern_java25_jvm_profile(&hw_low_igpu, 25, "26.3", false, true);
    assert_eq!(low_igpu.gc, GcKind::G1GC);
    assert_eq!((low_igpu.xms_mb, low_igpu.xmx_mb), (2048, 3072));
    assert!(!low_igpu.always_pre_touch);
    assert!(low_igpu.flags.contains(&"-Xms2G".to_string()));
    assert!(low_igpu.flags.contains(&"-Xmx3G".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:+UseG1GC".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:+UnlockExperimentalVMOptions".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:G1NewSizePercent=20".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:G1ReservePercent=20".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:MaxGCPauseMillis=50".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:G1HeapRegionSize=8M".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:CICompilerCount=2".to_string()));
    assert!(!low_igpu.flags.contains(&"-XX:+AlwaysPreTouch".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:StackShadowPages=32".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:+DisableExplicitGC".to_string()));
    assert!(low_igpu.flags.contains(&"-XX:+UseCompactObjectHeaders".to_string()));

    let hw_low_dgpu = make_hw(TargetOs::Windows, DisplaySession::Windows, 2, 16384, dgpu.clone());
    let low_dgpu = generate_modern_java25_jvm_profile(&hw_low_dgpu, 25, "26.3", false, true);
    assert_eq!(low_dgpu.gc, GcKind::G1GC);
    assert_eq!((low_dgpu.xms_mb, low_dgpu.xmx_mb), (3072, 4096));
    assert!(low_dgpu.flags.contains(&"-Xms3G".to_string()));
    assert!(low_dgpu.flags.contains(&"-Xmx4G".to_string()));
    assert!(!low_dgpu.flags.contains(&"-XX:+AlwaysPreTouch".to_string()));

    // Tier 2: Mid-Range (10240 < RAM <= 16384 AND L >= 6)
    assert_eq!(classify_hardware_tier(16384, 6), HardwareTier::MidRange);
    let mut hw_mid = make_hw(TargetOs::Windows, DisplaySession::Windows, 6, 16384, dgpu.clone());
    hw_mid.logical_threads = 12;
    let mid = generate_modern_java25_jvm_profile(&hw_mid, 25, "26.3", false, true);
    assert_eq!(mid.gc, GcKind::GenZGC);
    assert_eq!((mid.xms_mb, mid.xmx_mb), (4096, 4096));
    assert!(mid.always_pre_touch);
    assert!(mid.flags.contains(&"-XX:+UseZGC".to_string()));
    assert!(mid.flags.contains(&"-XX:+AlwaysPreTouch".to_string()));
    assert!(mid.flags.contains(&"-XX:CICompilerCount=4".to_string()));
    assert!(!mid.flags.contains(&"-XX:+ZGenerational".to_string()));
    assert!(mid.flags.contains(&"-XX:StackShadowPages=32".to_string()));

    let mid_heavy = generate_modern_java25_jvm_profile(&hw_mid, 25, "26.3", true, false);
    assert_eq!((mid_heavy.xms_mb, mid_heavy.xmx_mb), (5120, 6144));
    assert!(!mid_heavy.flags.contains(&"-XX:+UseCompactObjectHeaders".to_string()));

    // Tier 3: High-End (RAM > 16384 AND L >= 8)
    assert_eq!(classify_hardware_tier(32768, 16), HardwareTier::HighEnd);
    let hw_high = make_hw(TargetOs::Windows, DisplaySession::Windows, 8, 32768, dgpu);
    let high = generate_modern_java25_jvm_profile(&hw_high, 25, "26.3", false, true);
    assert_eq!(high.gc, GcKind::GenZGC);
    assert_eq!((high.xms_mb, high.xmx_mb), (6144, 6144));
    assert!(high.flags.contains(&"-XX:+UseZGC".to_string()));
    assert!(high.flags.contains(&"-XX:+AlwaysPreTouch".to_string()));
    assert!(high.flags.contains(&"-XX:CICompilerCount=6".to_string()));
    assert!(!high.flags.contains(&"-XX:+ZGenerational".to_string()));

    let high_heavy = generate_modern_java25_jvm_profile(&hw_high, 25, "26.3", true, true);
    assert_eq!((high_heavy.xms_mb, high_heavy.xmx_mb), (6144, 8192));
}

#[test]
fn jvm_flag_safety_guards_strip_incompatible_and_enforce_version_rules() {
    use deostone_probe::sanitize_jvm_flags;

    let dirty_zgc = vec![
        "-XX:+UseZGC".to_string(),
        "-XX:+ZGenerational".to_string(),
        "-XX:MaxTenuringThreshold=1".to_string(),
        "-XX:AOTMode=create".to_string(),
        "-XX:AOTCacheOutput=minecraft.aot".to_string(),
    ];

    // JDK 25 + MC 26.3 + compact headers ON
    let sanitized_25 = sanitize_jvm_flags(dirty_zgc.clone(), 25, "26.3", true);
    assert!(!sanitized_25.contains(&"-XX:+ZGenerational".to_string()));
    assert!(!sanitized_25.contains(&"-XX:MaxTenuringThreshold=1".to_string()));
    assert!(!sanitized_25.contains(&"-XX:AOTMode=create".to_string()));
    assert!(!sanitized_25.iter().any(|f| f.starts_with("-XX:AOTCacheOutput=")));
    assert!(sanitized_25.contains(&"-XX:+DisableExplicitGC".to_string()));
    assert!(sanitized_25.contains(&"-XX:StackShadowPages=32".to_string()));
    assert!(sanitized_25.contains(&"-XX:+UseCompactObjectHeaders".to_string()));

    // JDK 25 + compact headers opted OUT
    let sanitized_25_off = sanitize_jvm_flags(
        vec!["-XX:+UseCompactObjectHeaders".to_string(), "-XX:+UseG1GC".to_string()],
        25,
        "26.3",
        false,
    );
    assert!(!sanitized_25_off.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert!(sanitized_25_off.contains(&"-XX:StackShadowPages=32".to_string()));
    assert!(sanitized_25_off.contains(&"-XX:+DisableExplicitGC".to_string()));

    // JDK 21 + ZGC: keeps -XX:+ZGenerational, strips ZGC-incompatible flags, NEVER emits StackShadowPages or CompactObjectHeaders
    let sanitized_21 = sanitize_jvm_flags(dirty_zgc, 21, "26.3", true);
    assert!(sanitized_21.contains(&"-XX:+ZGenerational".to_string()));
    assert!(!sanitized_21.contains(&"-XX:MaxTenuringThreshold=1".to_string()));
    assert!(!sanitized_21.contains(&"-XX:AOTMode=create".to_string()));
    assert!(!sanitized_21.iter().any(|f| f.starts_with("-XX:AOTCacheOutput=")));
    assert!(!sanitized_21.iter().any(|f| f.starts_with("-XX:StackShadowPages=")));
    assert!(!sanitized_21.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert!(sanitized_21.contains(&"-XX:+DisableExplicitGC".to_string()));

    // JDK 8 and JDK 17: never emit StackShadowPages even if passed in
    let sanitized_17 = sanitize_jvm_flags(
        vec!["-XX:StackShadowPages=32".to_string(), "-XX:+UseG1GC".to_string()],
        17,
        "26.3",
        true,
    );
    assert!(!sanitized_17.iter().any(|f| f.starts_with("-XX:StackShadowPages=")));
    assert!(!sanitized_17.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    assert!(sanitized_17.contains(&"-XX:+DisableExplicitGC".to_string()));
}
