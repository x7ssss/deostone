pub mod generator;
pub mod gl_probe;
pub mod model;
pub mod probe;

pub use generator::{
    GraphicsBackend, HardwareTier, LOW_VRAM_GUARD_THRESHOLD_MB, VRAM_GUARD_MAX_MIPMAP_LEVELS,
    VRAM_GUARD_MAX_RENDER_DISTANCE, VRAM_GUARD_MAX_SIMULATION_DISTANCE, VRAM_TIER_2GB_MAX_MB,
    VRAM_TIER_4GB_MAX_MB, VramGuardClamp, VramTier, classify_gpu_vram_tier, classify_hardware_tier,
    detect_rescue_mode, detect_vram_tier, generate_env_vars, generate_jvm_profile,
    generate_modern_java25_jvm_profile, generate_options, generate_options_with_rescue,
    generate_profile, generate_profile_with_rescue, generate_rescue_jvm_profile, has_low_vram_gpu,
    is_amd_rdna_or_gcn4_plus, is_genzgc_eligible, is_intel_arc_or_skylake_plus,
    is_intel_gen6_to_11_igpu, is_low_vram_gpu, is_mc_26_1_or_newer, is_nvidia_turing_plus,
    parse_mc_26_minor, sanitize_jvm_flags, select_graphics_backend,
    select_graphics_backend_with_probe,
};
pub use gl_probe::{
    GlProbeResult, is_software_gl_renderer, parse_gl_probe_json,
    remediation_message_for_gl_probe, run_gl_vulkan_probe,
};
pub use model::{
    DisplaySession, GcKind, GpuInfo, GpuVendor, HardwareProfile, JvmProfile, MinecraftOptions,
    PerformanceProfile, ProfileConfig, TargetOs,
};
pub use probe::{probe_available_ram_mb, probe_system};

/// Probes the local system and generates a deterministic performance profile.
pub fn probe_and_generate(config: ProfileConfig) -> PerformanceProfile {
    let hw = probe_system();
    generate_profile(hw, config)
}

/// Probes the local system and generates a deterministic profile with optional forced Rescue Mode.
pub fn probe_and_generate_with_rescue(
    config: ProfileConfig,
    force_rescue: bool,
) -> PerformanceProfile {
    let hw = probe_system();
    generate_profile_with_rescue(hw, config, force_rescue)
}
