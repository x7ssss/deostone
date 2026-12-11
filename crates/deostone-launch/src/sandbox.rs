use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "macos", test))]
use uuid::Uuid;

use crate::config::SharedPoolsConfig;
use crate::error::Result;
use crate::pools::{
    PoolKind, instance_shader_overlay_upper, instance_shader_overlay_work, pool_kind_dir,
    pool_screenshots_dir, validate_bwrap_pool_mount_paths,
};

/// Context required to construct an OS-level process sandbox around Minecraft.
#[derive(Debug, Clone)]
pub struct SandboxContext {
    pub instance_dir: PathBuf,
    pub data_root: PathBuf,
    pub home_dir: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
    pub wayland_display: Option<String>,
    pub display: Option<String>,
    pub pulse_server: Option<String>,
    pub shared_pools: SharedPoolsConfig,
}

impl SandboxContext {
    /// Captures sandbox paths and display/audio session variables from the current environment.
    pub fn from_env(instance_dir: &Path, data_root: &Path) -> Self {
        Self::from_env_with_pools(instance_dir, data_root, SharedPoolsConfig::default())
    }

    /// Captures sandbox paths and display/audio session variables with shared pool mount flags.
    pub fn from_env_with_pools(
        instance_dir: &Path,
        data_root: &Path,
        shared_pools: SharedPoolsConfig,
    ) -> Self {
        Self {
            instance_dir: instance_dir.to_path_buf(),
            data_root: data_root.to_path_buf(),
            home_dir: dirs::home_dir(),
            xdg_runtime_dir: env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            wayland_display: env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty()),
            display: env::var("DISPLAY").ok().filter(|s| !s.is_empty()),
            pulse_server: env::var("PULSE_SERVER").ok().filter(|s| !s.is_empty()),
            shared_pools,
        }
    }
}

/// Prepared command, arguments, environment overrides, and optional cleanup state
/// produced by [`prepare_sandbox_command`].
#[derive(Debug, Clone)]
pub struct PreparedSandboxCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env_overrides: BTreeMap<String, String>,
    pub log_note: Option<String>,
    pub seatbelt_profile_file: Option<PathBuf>,
}

impl PreparedSandboxCommand {
    /// Cleans up any temporary sandbox profile file created for this launch.
    pub fn cleanup(&self) {
        if let Some(ref path) = self.seatbelt_profile_file {
            let _ = fs::remove_file(path);
        }
    }
}

/// Searches `PATH` for the `bwrap` (bubblewrap) executable.
pub fn find_bwrap_binary() -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("bwrap");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Joins a path with a POSIX subpath using `/` regardless of host OS (for Linux/macOS
/// sandbox command/profile generation and cross-platform unit tests).
fn join_posix(base: &Path, sub: &str) -> String {
    let base_str = base.to_string_lossy().replace('\\', "/");
    let trimmed = base_str.trim_end_matches('/');
    let sub_trimmed = sub.trim_start_matches('/');
    format!("{trimmed}/{sub_trimmed}")
}

/// Builds `bwrap` (bubblewrap) arguments for Linux process isolation.
///
/// Read-only binds `/usr`, `/lib`, `/lib64`, `/bin`, `/etc`, and Deostone's shared
/// `assets/`, `libraries/`, `versions/`, `runtimes/` directories; read-write binds ONLY
/// the active `<instance>` directory and `/tmp`, while preserving Wayland/X11/PulseAudio/PipeWire sockets.
pub fn build_bwrap_args(
    ctx: &SandboxContext,
    java_bin: &Path,
    java_args: &[String],
) -> Vec<String> {
    let mut args = vec![
        "--die-with-parent".to_string(),
        "--dev".to_string(),
        "/dev".to_string(),
        "--proc".to_string(),
        "/proc".to_string(),
    ];

    for sys_ro in ["/usr", "/lib", "/bin", "/etc"] {
        args.push("--ro-bind".to_string());
        args.push(sys_ro.to_string());
        args.push(sys_ro.to_string());
    }
    for sys_ro_try in ["/lib64", "/sys/class/drm", "/sys/dev/char", "/sys/devices"] {
        args.push("--ro-bind-try".to_string());
        args.push(sys_ro_try.to_string());
        args.push(sys_ro_try.to_string());
    }

    // Shared Deostone read-only directories
    for shared_sub in ["assets", "libraries", "versions", "runtimes"] {
        let s = join_posix(&ctx.data_root, shared_sub);
        args.push("--ro-bind-try".to_string());
        args.push(s.clone());
        args.push(s);
    }

    // Read-write bind ONLY for the active instance directory and /tmp
    let inst_str = ctx.instance_dir.to_string_lossy().into_owned();
    args.push("--bind".to_string());
    args.push(inst_str.clone());
    args.push(inst_str);

    // Optional Linux shared pool mounts layered inside the active instance directory
    if ctx.shared_pools.share_resource_packs {
        let pool_rp = to_posix_string(&pool_kind_dir(&ctx.data_root, PoolKind::ResourcePacks));
        let inst_rp = join_posix(&ctx.instance_dir, "resourcepacks");
        args.push("--ro-bind".to_string());
        args.push(pool_rp);
        args.push(inst_rp);
    }
    if ctx.shared_pools.share_screenshots {
        let pool_shots = to_posix_string(&pool_screenshots_dir(&ctx.data_root));
        let inst_shots = join_posix(&ctx.instance_dir, "screenshots");
        args.push("--bind".to_string());
        args.push(pool_shots);
        args.push(inst_shots);
    }
    if ctx.shared_pools.share_shader_packs {
        let pool_sp = to_posix_string(&pool_kind_dir(&ctx.data_root, PoolKind::ShaderPacks));
        let upper = to_posix_string(&instance_shader_overlay_upper(&ctx.instance_dir));
        let work = to_posix_string(&instance_shader_overlay_work(&ctx.instance_dir));
        let inst_sp = join_posix(&ctx.instance_dir, "shaderpacks");
        args.push("--overlay-src".to_string());
        args.push(pool_sp);
        args.push("--overlay".to_string());
        args.push(upper);
        args.push(work);
        args.push(inst_sp);
    }

    args.push("--bind".to_string());
    args.push("/tmp".to_string());
    args.push("/tmp".to_string());

    // Preserve Wayland / PulseAudio / PipeWire sockets inside XDG_RUNTIME_DIR
    if let Some(ref xdg) = ctx.xdg_runtime_dir {
        let wayland_name = ctx.wayland_display.as_deref().unwrap_or("wayland-0");
        let wayland_str = join_posix(xdg, wayland_name);
        args.push("--ro-bind-try".to_string());
        args.push(wayland_str.clone());
        args.push(wayland_str);

        for audio_sub in ["pulse", "pipewire-0"] {
            let audio_str = join_posix(xdg, audio_sub);
            args.push("--bind-try".to_string());
            args.push(audio_str.clone());
            args.push(audio_str);
        }
    }

    if let Some(ref pulse) = ctx.pulse_server {
        if let Some(unix_path) = pulse.strip_prefix("unix:") {
            args.push("--bind-try".to_string());
            args.push(unix_path.to_string());
            args.push(unix_path.to_string());
        }
    }

    args.push("--".to_string());
    args.push(java_bin.to_string_lossy().into_owned());
    args.extend(java_args.iter().cloned());
    args
}

fn to_posix_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Validates every host mount path component with `symlink_metadata()` (CWE-61 / CVE-2026-90616
/// symlink-escape guard) before constructing `bwrap` arguments.
pub fn build_bwrap_args_checked(
    ctx: &SandboxContext,
    java_bin: &Path,
    java_args: &[String],
) -> Result<Vec<String>> {
    validate_bwrap_pool_mount_paths(&ctx.data_root, &ctx.instance_dir, ctx.shared_pools)?;
    Ok(build_bwrap_args(ctx, java_bin, java_args))
}

/// Escapes a path string for inclusion inside a macOS Seatbelt `(subpath "...")` directive.
fn escape_sbpl_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

/// Generates a minimal macOS Seatbelt (SBPL) profile allowing read-write to `<instance>`
/// and `/tmp` while explicitly denying reads to `~/.ssh`, browser user-data directories,
/// Discord storage, and other launchers' account stores.
pub fn build_seatbelt_profile(ctx: &SandboxContext) -> String {
    let instance_escaped = escape_sbpl_path(&ctx.instance_dir);
    let mut lines = vec![
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        "(allow file-read* file-write*".to_string(),
        format!("    (subpath \"{instance_escaped}\")"),
        "    (subpath \"/tmp\")".to_string(),
        "    (subpath \"/private/tmp\"))".to_string(),
    ];

    if let Some(ref home) = ctx.home_dir {
        let instance_posix = ctx.instance_dir.to_string_lossy().replace('\\', "/");
        let mut deny_paths = vec![
            join_posix(home, ".ssh"),
            join_posix(home, "Library/Safari"),
            join_posix(home, "Library/Application Support/Google/Chrome"),
            join_posix(home, "Library/Application Support/Chromium"),
            join_posix(home, "Library/Application Support/Firefox"),
            join_posix(home, "Library/Application Support/BraveSoftware"),
            join_posix(home, "Library/Application Support/Microsoft Edge"),
            join_posix(home, "Library/Application Support/Arc"),
            join_posix(home, "Library/Application Support/discord"),
            join_posix(home, "Library/Application Support/discordcanary"),
            join_posix(home, "Library/Application Support/discordptb"),
            join_posix(home, "Library/Application Support/PrismLauncher"),
            join_posix(home, "Library/Application Support/MultiMC"),
            join_posix(home, "Library/Application Support/ModrinthApp"),
            join_posix(home, "Library/Application Support/minecraft"),
        ];
        // Never deny if the active instance happens to reside inside one of the paths.
        deny_paths.retain(|p| !instance_posix.starts_with(p.as_str()));
        if !deny_paths.is_empty() {
            lines.push("(deny file-read*".to_string());
            for p in deny_paths {
                let escaped = p.replace('\\', "\\\\").replace('"', "\\\"");
                lines.push(format!("    (subpath \"{escaped}\")"));
            }
            lines.push(")".to_string());
        }
    }

    lines.join("\n")
}

/// Builds a restricted environment map for Windows launches: scopes `USERPROFILE`, `HOME`,
/// and `APPDATA` to the active instance directory while preserving `base_env` (including
/// GPU shader cache variables).
pub fn build_windows_sandbox_env(
    instance_dir: &Path,
    base_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env_map = base_env.clone();
    let inst_str = instance_dir.to_string_lossy().into_owned();
    let appdata_dir = instance_dir
        .join(".deostone-sandbox")
        .join("AppData")
        .join("Roaming");
    let _ = fs::create_dir_all(&appdata_dir);

    env_map.insert("USERPROFILE".to_string(), inst_str.clone());
    env_map.insert("HOME".to_string(), inst_str);
    env_map.insert(
        "APPDATA".to_string(),
        appdata_dir.to_string_lossy().into_owned(),
    );
    env_map
}

/// Pure helper for Linux `bwrap` command resolution given a detected binary path and
/// capability probe result (`bwrap --ro-bind / / true`).
pub fn prepare_linux_sandbox_command(
    ctx: &SandboxContext,
    bwrap_bin: Option<PathBuf>,
    bwrap_usable: bool,
    java_bin: &Path,
    java_args: &[String],
    base_env: &BTreeMap<String, String>,
) -> Result<PreparedSandboxCommand> {
    if let Some(bwrap) = bwrap_bin {
        if bwrap_usable {
            let args = build_bwrap_args_checked(ctx, java_bin, java_args)?;
            return Ok(PreparedSandboxCommand {
                program: bwrap,
                args,
                env_overrides: base_env.clone(),
                log_note: Some("[deostone] Process sandbox active (bubblewrap).".to_string()),
                seatbelt_profile_file: None,
            });
        }
        return Ok(PreparedSandboxCommand {
            program: java_bin.to_path_buf(),
            args: java_args.to_vec(),
            env_overrides: base_env.clone(),
            log_note: Some(
                "[deostone] bwrap capability probe failed (userns restricted or Flatpak); falling back to unsandboxed launch with hardlink/copy pools."
                    .to_string(),
            ),
            seatbelt_profile_file: None,
        });
    }
    Ok(PreparedSandboxCommand {
        program: java_bin.to_path_buf(),
        args: java_args.to_vec(),
        env_overrides: base_env.clone(),
        log_note: Some(
            "[deostone] bwrap not found on PATH; falling back to unsandboxed launch.".to_string(),
        ),
        seatbelt_profile_file: None,
    })
}

/// Wraps the Java launch command in the platform-native sandbox when `enable_sandbox` is `true`.
pub fn prepare_sandbox_command(
    ctx: &SandboxContext,
    enable_sandbox: bool,
    java_bin: &Path,
    java_args: &[String],
    base_env: &BTreeMap<String, String>,
) -> Result<PreparedSandboxCommand> {
    if !enable_sandbox {
        return Ok(PreparedSandboxCommand {
            program: java_bin.to_path_buf(),
            args: java_args.to_vec(),
            env_overrides: base_env.clone(),
            log_note: Some("[deostone] Process sandbox disabled in settings.".to_string()),
            seatbelt_profile_file: None,
        });
    }

    #[cfg(target_os = "linux")]
    {
        let bwrap = find_bwrap_binary();
        let usable = bwrap
            .as_ref()
            .is_some_and(|_| crate::linux_preflight::is_bwrap_usable());
        return prepare_linux_sandbox_command(ctx, bwrap, usable, java_bin, java_args, base_env);
    }

    #[cfg(target_os = "macos")]
    {
        let profile = build_seatbelt_profile(ctx);
        let profile_path =
            env::temp_dir().join(format!("deostone-sandbox-{}.sb", Uuid::new_v4()));
        if fs::write(&profile_path, profile).is_ok() {
            let mut args = vec![
                "-f".to_string(),
                profile_path.to_string_lossy().into_owned(),
                java_bin.to_string_lossy().into_owned(),
            ];
            args.extend(java_args.iter().cloned());
            return Ok(PreparedSandboxCommand {
                program: PathBuf::from("sandbox-exec"),
                args,
                env_overrides: base_env.clone(),
                log_note: Some("[deostone] Process sandbox active (macOS Seatbelt).".to_string()),
                seatbelt_profile_file: Some(profile_path),
            });
        }
        return Ok(PreparedSandboxCommand {
            program: java_bin.to_path_buf(),
            args: java_args.to_vec(),
            env_overrides: base_env.clone(),
            log_note: Some(
                "[deostone] Failed to write Seatbelt profile; falling back to unsandboxed launch."
                    .to_string(),
            ),
            seatbelt_profile_file: None,
        });
    }

    #[cfg(windows)]
    {
        let env_overrides = build_windows_sandbox_env(&ctx.instance_dir, base_env);
        return Ok(PreparedSandboxCommand {
            program: java_bin.to_path_buf(),
            args: java_args.to_vec(),
            env_overrides,
            log_note: Some(
                "[deostone] Process sandbox active (Windows Job Object + scoped profile env)."
                    .to_string(),
            ),
            seatbelt_profile_file: None,
        });
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (ctx, Uuid::new_v4());
        Ok(PreparedSandboxCommand {
            program: java_bin.to_path_buf(),
            args: java_args.to_vec(),
            env_overrides: base_env.clone(),
            log_note: Some(
                "[deostone] OS sandbox not supported on this platform; launching unsandboxed."
                    .to_string(),
            ),
            seatbelt_profile_file: None,
        })
    }
}

/// Windows Job Object wrapper configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
/// so all child/grandchild processes are terminated when the supervisor exits.
#[cfg(windows)]
pub struct WindowsJobGuard {
    handle: *mut std::ffi::c_void,
}

#[cfg(windows)]
impl WindowsJobGuard {
    pub fn create_kill_on_close() -> std::io::Result<Self> {
        use std::ptr;

        const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
        const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

        #[repr(C)]
        struct IoCounters {
            read_operation_count: u64,
            write_operation_count: u64,
            other_operation_count: u64,
            read_transfer_count: u64,
            write_transfer_count: u64,
            other_transfer_count: u64,
        }

        #[repr(C)]
        struct JobObjectBasicLimitInformation {
            per_process_user_time_limit: i64,
            per_job_user_time_limit: i64,
            limit_flags: u32,
            minimum_working_set_size: usize,
            maximum_working_set_size: usize,
            active_process_limit: u32,
            affinity: usize,
            priority_class: u32,
            scheduling_class: u32,
        }

        #[repr(C)]
        struct JobObjectExtendedLimitInformation {
            basic_limit_information: JobObjectBasicLimitInformation,
            io_info: IoCounters,
            process_memory_limit: usize,
            job_memory_limit: usize,
            peak_process_memory_used: usize,
            peak_job_memory_used: usize,
        }

        unsafe extern "system" {
            fn CreateJobObjectW(
                lp_job_attributes: *mut std::ffi::c_void,
                lp_name: *const u16,
            ) -> *mut std::ffi::c_void;
            fn SetInformationJobObject(
                h_job: *mut std::ffi::c_void,
                job_object_information_class: u32,
                lp_job_object_information: *const std::ffi::c_void,
                cb_job_object_information_length: u32,
            ) -> i32;
            fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
        }

        let handle = unsafe { CreateJobObjectW(ptr::null_mut(), ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }

        let mut info: JobObjectExtendedLimitInformation = unsafe { std::mem::zeroed() };
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&raw const info).cast(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            unsafe { CloseHandle(handle) };
            return Err(err);
        }

        Ok(Self { handle })
    }

    pub fn assign_child(&self, child: &std::process::Child) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;

        unsafe extern "system" {
            fn AssignProcessToJobObject(
                h_job: *mut std::ffi::c_void,
                h_process: *mut std::ffi::c_void,
            ) -> i32;
        }

        let ok = unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle()) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for WindowsJobGuard {
    fn drop(&mut self) {
        unsafe extern "system" {
            fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
        }
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_bwrap_args_isolate_instance_and_bind_shared_ro() {
        let ctx = SandboxContext {
            instance_dir: PathBuf::from("/home/alice/.local/share/deostone/instances/1.8.9"),
            data_root: PathBuf::from("/home/alice/.local/share/deostone"),
            home_dir: Some(PathBuf::from("/home/alice")),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1000")),
            wayland_display: Some("wayland-1".to_string()),
            display: Some(":0".to_string()),
            pulse_server: None,
            shared_pools: SharedPoolsConfig::default(),
        };
        let args = build_bwrap_args(
            &ctx,
            Path::new("/home/alice/.local/share/deostone/runtimes/java"),
            &["-Xmx2G".to_string(), "-version".to_string()],
        );

        let joined = args.join(" ");
        assert!(joined.contains("--ro-bind /usr /usr"));
        assert!(joined.contains("--ro-bind /lib /lib"));
        assert!(joined.contains("--ro-bind-try /lib64 /lib64"));
        assert!(joined.contains("--ro-bind /bin /bin"));
        assert!(joined.contains("--ro-bind /etc /etc"));
        assert!(joined.contains("--ro-bind-try /home/alice/.local/share/deostone/assets"));
        assert!(joined.contains("--ro-bind-try /home/alice/.local/share/deostone/libraries"));
        assert!(joined.contains("--ro-bind-try /home/alice/.local/share/deostone/versions"));
        assert!(joined.contains("--ro-bind-try /home/alice/.local/share/deostone/runtimes"));
        assert!(joined.contains(
            "--bind /home/alice/.local/share/deostone/instances/1.8.9 /home/alice/.local/share/deostone/instances/1.8.9"
        ));
        assert!(joined.contains("--bind /tmp /tmp"));
        assert!(joined.contains("--ro-bind-try /run/user/1000/wayland-1"));
        assert!(joined.contains("--bind-try /run/user/1000/pulse"));
        assert!(joined.contains("--bind-try /run/user/1000/pipewire-0"));
        assert!(!joined.contains("/home/alice/.ssh"));
        assert!(!joined.contains("discord"));
    }

    #[test]
    fn macos_seatbelt_profile_denies_ssh_browsers_and_discord() {
        let ctx = SandboxContext {
            instance_dir: PathBuf::from("/Users/alice/Library/Application Support/deostone/instances/1.8.9"),
            data_root: PathBuf::from("/Users/alice/Library/Application Support/deostone"),
            home_dir: Some(PathBuf::from("/Users/alice")),
            xdg_runtime_dir: None,
            wayland_display: None,
            display: None,
            pulse_server: None,
            shared_pools: SharedPoolsConfig::default(),
        };
        let profile = build_seatbelt_profile(&ctx);

        assert!(profile.contains("(version 1)"));
        assert!(profile.contains("(allow file-read* file-write*"));
        assert!(profile.contains("(subpath \"/Users/alice/Library/Application Support/deostone/instances/1.8.9\")"));
        assert!(profile.contains("(subpath \"/tmp\")"));
        assert!(profile.contains("(deny file-read*"));
        assert!(profile.contains("(subpath \"/Users/alice/.ssh\")"));
        assert!(profile.contains("(subpath \"/Users/alice/Library/Application Support/discord\")"));
        assert!(profile.contains("(subpath \"/Users/alice/Library/Application Support/Google/Chrome\")"));
        assert!(profile.contains("(subpath \"/Users/alice/Library/Application Support/Firefox\")"));
    }

    #[test]
    fn windows_sandbox_env_scopes_userprofile_and_preserves_shader_cache() {
        let temp = env::temp_dir().join(format!("deostone-sb-env-{}", Uuid::new_v4()));
        fs::create_dir_all(&temp).unwrap();
        let mut base = BTreeMap::new();
        base.insert(
            "__GL_SHADER_DISK_CACHE_PATH".to_string(),
            "C:\\ProgramData\\NVIDIA".to_string(),
        );

        let scoped = build_windows_sandbox_env(&temp, &base);
        assert_eq!(
            scoped.get("USERPROFILE").map(String::as_str),
            Some(temp.to_string_lossy().as_ref())
        );
        assert!(
            scoped
                .get("APPDATA")
                .is_some_and(|v| v.starts_with(temp.to_string_lossy().as_ref()))
        );
        assert_eq!(
            scoped.get("__GL_SHADER_DISK_CACHE_PATH").map(String::as_str),
            Some("C:\\ProgramData\\NVIDIA")
        );
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn linux_bwrap_args_mount_shared_pools_with_overlay_shaderpacks() {
        let ctx = SandboxContext {
            instance_dir: PathBuf::from("/home/alice/.local/share/deostone/instances/26.4"),
            data_root: PathBuf::from("/home/alice/.local/share/deostone"),
            home_dir: Some(PathBuf::from("/home/alice")),
            xdg_runtime_dir: None,
            wayland_display: None,
            display: None,
            pulse_server: None,
            shared_pools: SharedPoolsConfig {
                share_resource_packs: true,
                share_shader_packs: true,
                share_screenshots: true,
            },
        };
        let args = build_bwrap_args(
            &ctx,
            Path::new("/home/alice/.local/share/deostone/runtimes/java"),
            &["-version".to_string()],
        );
        let joined = args.join(" ");
        assert!(joined.contains(
            "--ro-bind /home/alice/.local/share/deostone/pool/resourcepacks /home/alice/.local/share/deostone/instances/26.4/resourcepacks"
        ));
        assert!(joined.contains(
            "--bind /home/alice/.local/share/deostone/pool/screenshots /home/alice/.local/share/deostone/instances/26.4/screenshots"
        ));
        assert!(joined.contains(
            "--overlay-src /home/alice/.local/share/deostone/pool/shaderpacks --overlay /home/alice/.local/share/deostone/instances/26.4/.deostone-overlay/shaderpacks-upper /home/alice/.local/share/deostone/instances/26.4/.deostone-overlay/shaderpacks-work /home/alice/.local/share/deostone/instances/26.4/shaderpacks"
        ));
    }

    #[test]
    fn bwrap_checked_rejects_symlink_escape_mount_point() {
        let root = env::temp_dir().join(format!("deostone-bwrap-cwe61-{}", Uuid::new_v4()));
        let inst = root.join("instances").join("test");
        let outside = env::temp_dir().join(format!("deostone-outside-{}", Uuid::new_v4()));
        fs::create_dir_all(&inst).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(root.join("pool").join("resourcepacks")).unwrap();

        let sneaky_rp = inst.join("resourcepacks");
        #[cfg(windows)]
        junction::create(&outside, &sneaky_rp).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &sneaky_rp).unwrap();

        let ctx = SandboxContext {
            instance_dir: inst.clone(),
            data_root: root.clone(),
            home_dir: None,
            xdg_runtime_dir: None,
            wayland_display: None,
            display: None,
            pulse_server: None,
            shared_pools: SharedPoolsConfig {
                share_resource_packs: true,
                share_shader_packs: false,
                share_screenshots: false,
            },
        };
        let err = build_bwrap_args_checked(&ctx, Path::new("/usr/bin/java"), &[]).unwrap_err();
        assert!(err.to_string().contains("CWE-61"));

        #[cfg(windows)]
        let _ = fs::remove_dir(&sneaky_rp);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
