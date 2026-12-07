pub mod generator;
pub mod gl_probe;
pub mod model;
pub mod probe;

pub use generator::{
    GraphicsBackend, detect_rescue_mode, generate_env_vars, generate_jvm_profile, generate_options,
    generate_options_with_rescue, generate_profile, generate_profile_with_rescue,
    generate_rescue_jvm_profile, is_amd_rdna_or_gcn4_plus, is_genzgc_eligible,
    is_intel_arc_or_skylake_plus, is_intel_gen6_to_11_igpu, is_nvidia_turing_plus,
    parse_mc_26_minor, select_graphics_backend, select_graphics_backend_with_probe,
};
pub use gl_probe::{
    GlProbeResult, is_software_gl_renderer, parse_gl_probe_json,
    remediation_message_for_gl_probe, run_gl_vulkan_probe,
};
pub use model::{
    DisplaySession, GcKind, GpuInfo, GpuVendor, HardwareProfile, JvmProfile, MinecraftOptions,
    PerformanceProfile, ProfileConfig, TargetOs,
};
pub use probe::probe_system;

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
