use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process;
use std::sync::{Arc, Mutex};

use deostone_launch::{
    LaunchProfileKind, LaunchProgress, LaunchRequest, LaunchTimings, ModSelection,
    ProgressCallback, launch_minecraft_blocking,
};
use deostone_probe::{
    GcKind, PerformanceProfile, ProfileConfig, probe_and_generate_with_rescue,
    run_gl_vulkan_probe,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Text,
    Json,
    Both,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        run_probe(&[]);
        return;
    }

    match args[0].as_str() {
        "probe" => run_probe(&args[1..]),
        "gl-probe" | "--gl-probe" => run_gl_probe(),
        "launch" => run_launch(&args[1..]),
        "-h" | "--help" => print_help(),
        first if first.starts_with("--") => run_probe(&args),
        other => {
            eprintln!("error: unknown subcommand '{other}'");
            print_help();
            process::exit(2);
        }
    }
}

fn run_gl_probe() {
    let result = run_gl_vulkan_probe();
    match serde_json::to_string(&result) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("error: failed to serialize gl-probe result: {err}");
            process::exit(1);
        }
    }
}

fn run_probe(args: &[String]) {
    let mut format = OutputFormat::Text;
    let mut jdk_major = ProfileConfig::default().jdk_major;
    let mut force_rescue = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => format = OutputFormat::Json,
            "--text" => format = OutputFormat::Text,
            "--both" => format = OutputFormat::Both,
            "--rescue" => force_rescue = true,
            "--jdk" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("error: --jdk requires an integer major version (e.g. 17, 21, 25)");
                    process::exit(2);
                };
                jdk_major = val.parse::<u32>().unwrap_or_else(|_| {
                    eprintln!("error: invalid --jdk value '{val}'");
                    process::exit(2);
                });
                i += 1;
            }
            "-h" | "--help" => {
                print_help();
                return;
            }
            other => {
                eprintln!("error: unknown probe argument '{other}'");
                print_help();
                process::exit(2);
            }
        }
        i += 1;
    }

    let profile = probe_and_generate_with_rescue(ProfileConfig { jdk_major }, force_rescue);

    match format {
        OutputFormat::Text => print_text(&profile),
        OutputFormat::Json => print_json(&profile),
        OutputFormat::Both => {
            print_text(&profile);
            println!("\n--- JSON ---");
            print_json(&profile);
        }
    }
}

fn run_launch(args: &[String]) {
    let mut version = "1.8.9".to_string();
    let mut username: Option<String> = None;
    let mut profile = LaunchProfileKind::Performance;
    let mut gc: Option<GcKind> = None;
    let mut mods = ModSelection::default();
    let mut java_path: Option<PathBuf> = None;
    let mut instance: Option<String> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut quick_play_server: Option<String> = None;
    let mut quick_play_world: Option<String> = None;
    let mut dry_run = false;
    let mut rescue = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--version" => {
                version = require_arg_value(args, i, "--version").to_string();
                i += 1;
            }
            "--username" => {
                username = Some(require_arg_value(args, i, "--username").to_string());
                i += 1;
            }
            "--profile" => {
                let val = require_arg_value(args, i, "--profile");
                profile = match val.to_ascii_lowercase().as_str() {
                    "performance" => LaunchProfileKind::Performance,
                    "vanilla" => LaunchProfileKind::Vanilla,
                    _ => {
                        eprintln!("error: invalid --profile '{val}' (expected 'performance' or 'vanilla')");
                        process::exit(2);
                    }
                };
                i += 1;
            }
            "--gc" => {
                let val = require_arg_value(args, i, "--gc");
                gc = Some(match val.to_ascii_lowercase().as_str() {
                    "g1" | "g1gc" => GcKind::G1GC,
                    "zgc" | "genzgc" => GcKind::GenZGC,
                    _ => {
                        eprintln!("error: invalid --gc '{val}' (expected 'g1' or 'zgc')");
                        process::exit(2);
                    }
                });
                i += 1;
            }
            "--mods" => {
                let val = require_arg_value(args, i, "--mods");
                mods = parse_mods_csv(val);
                i += 1;
            }
            "--sarcio" => mods.sarcio = true,
            "--no-sarcio" => mods.sarcio = false,
            "--dynamic-fps" => mods.dynamic_fps = true,
            "--no-dynamic-fps" => mods.dynamic_fps = false,
            "--spark" => mods.spark = true,
            "--no-spark" => mods.spark = false,
            "--rescue" => rescue = true,
            "--java" => {
                java_path = Some(PathBuf::from(require_arg_value(args, i, "--java")));
                i += 1;
            }
            "--instance" => {
                instance = Some(require_arg_value(args, i, "--instance").to_string());
                i += 1;
            }
            "--data-dir" => {
                data_dir = Some(PathBuf::from(require_arg_value(args, i, "--data-dir")));
                i += 1;
            }
            "--join" => {
                quick_play_server = Some(require_arg_value(args, i, "--join").to_string());
                i += 1;
            }
            "--world" => {
                quick_play_world = Some(require_arg_value(args, i, "--world").to_string());
                i += 1;
            }
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                print_help();
                return;
            }
            other => {
                eprintln!("error: unknown launch argument '{other}'");
                print_help();
                process::exit(2);
            }
        }
        i += 1;
    }

    let Some(username) = username else {
        eprintln!("error: --username <name> is required for `deostone launch`");
        print_help();
        process::exit(2);
    };

    if quick_play_server.is_some() && quick_play_world.is_some() {
        eprintln!("error: --join and --world cannot be used together");
        process::exit(2);
    }

    let req = LaunchRequest {
        version,
        username,
        uuid: None,
        access_token: None,
        user_type: None,
        profile,
        loader: None,
        loader_version: None,
        gc,
        mods,
        rescue,
        force_opengl: false,
        quick_play_server,
        quick_play_world,
        instance,
        data_dir,
        java_path,
        dry_run,
    };

    let progress_cb = make_stderr_progress_printer();

    match launch_minecraft_blocking(req, Some(progress_cb)) {
        Ok(outcome) => {
            println!("=== deostone Launch Summary ===");
            println!("Profile      : {:?}", outcome.profile);
            if outcome.rescue_mode {
                println!(
                    "Rescue Mode  : ON ({})",
                    outcome.rescue_reason.as_deref().unwrap_or("active")
                );
            }
            println!(
                "Java Binary  : {} (JDK {})",
                outcome.java_bin.display(),
                outcome.jdk_major
            );
            println!("Main Class   : {}", outcome.main_class);
            println!("Player       : {} ({})", outcome.username, outcome.uuid);
            println!("Instance Dir : {}", outcome.instance_dir.display());
            println!("Natives Dir  : {}", outcome.natives_dir.display());
            println!("Log File     : {}", outcome.log_file.display());
            println!(
                "Files        : {} downloaded, {} verified cached",
                outcome.downloaded_count, outcome.verified_cached_count
            );
            if outcome.profile == LaunchProfileKind::Performance {
                println!(
                    "Mods         : {} downloaded, {} verified cached",
                    outcome.mods_downloaded_count, outcome.mods_cached_count
                );
            }
            println!("Env Vars     :");
            if outcome.env_vars.is_empty() {
                println!("  (none)");
            } else {
                for (k, v) in &outcome.env_vars {
                    println!("  {k}={v}");
                }
            }
            println!("Args ({})    :", outcome.args.len());
            for (idx, arg) in outcome.args.iter().enumerate() {
                println!("  [{idx}] {arg}");
            }
            print_timings_table(&outcome.timings);
            if let Some(code) = outcome.exit_code {
                println!("Exit Code    : {code}");
                if code != 0 {
                    process::exit(code);
                }
            } else {
                println!("Mode         : dry-run (process not spawned)");
            }
        }
        Err(err) => {
            eprintln!("\nerror: {err}");
            process::exit(1);
        }
    }
}

fn print_timings_table(t: &LaunchTimings) {
    println!("\n=== Launch Stage Timings ===");
    println!("  {:<18} {:>8} ms", "Manifests", t.manifest_ms);
    println!("  {:<18} {:>8} ms", "Runtime", t.runtime_ms);
    println!("  {:<18} {:>8} ms", "Libraries", t.libraries_ms);
    println!("  {:<18} {:>8} ms", "Assets", t.assets_ms);
    println!("  {:<18} {:>8} ms", "Mods", t.mods_ms);
    println!("  {:<18} {:>8} ms", "Options Merge", t.options_ms);
    println!("  {:<18} {:>8} ms", "Natives Extract", t.natives_ms);
    println!("  {:<18} {:>8} ms", "Total Prepare", t.total_prepare_ms);
    println!("  {:<18} {:>8} ms", "Game Session", t.game_session_ms);
}

fn make_stderr_progress_printer() -> ProgressCallback {
    let inline_active = Arc::new(Mutex::new(false));
    Arc::new(move |event| {
        let mut active = inline_active.lock().unwrap_or_else(|e| e.into_inner());
        let mut err = io::stderr().lock();

        match event {
            LaunchProgress::ResolvingManifest { stage } => {
                if *active {
                    let _ = writeln!(err);
                    *active = false;
                }
                let _ = writeln!(err, "[manifest] Resolving {stage}...");
            }
            LaunchProgress::DownloadingRuntime { bytes, total } => {
                let mb = bytes as f64 / (1024.0 * 1024.0);
                match total {
                    Some(t) if t > 0 => {
                        let total_mb = t as f64 / (1024.0 * 1024.0);
                        let pct = (bytes * 100 / t).min(100);
                        let _ = write!(
                            err,
                            "\r[runtime] {mb:.1}/{total_mb:.1} MB ({pct}%) downloaded...   "
                        );
                        if bytes >= t {
                            let _ = writeln!(err);
                            *active = false;
                        } else {
                            *active = true;
                        }
                    }
                    _ => {
                        let _ = write!(err, "\r[runtime] {mb:.1} MB downloaded...   ");
                        *active = true;
                    }
                }
            }
            LaunchProgress::DownloadingFiles {
                stage,
                completed,
                total,
            } => {
                let _ = write!(err, "\r[{stage}] {completed}/{total} processed...   ");
                if completed >= total {
                    let _ = writeln!(err);
                    *active = false;
                } else {
                    *active = true;
                }
            }
            LaunchProgress::ExtractingNatives => {
                if *active {
                    let _ = writeln!(err);
                    *active = false;
                }
                let _ = writeln!(err, "[natives] Extracting ephemeral natives...");
            }
            LaunchProgress::MergingOptions => {
                if *active {
                    let _ = writeln!(err);
                    *active = false;
                }
                let _ = writeln!(err, "[options] Merging options.txt / optionsof.txt...");
            }
            LaunchProgress::Launching => {
                if *active {
                    let _ = writeln!(err);
                    *active = false;
                }
                let _ = writeln!(err, "[launch] Starting Minecraft...");
            }
        }
        let _ = err.flush();
    })
}

fn parse_mods_csv(csv: &str) -> ModSelection {
    let mut sel = ModSelection {
        sarcio: false,
        dynamic_fps: false,
        spark: false,
    };
    for raw in csv.split(',') {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "none" => {}
            "sarcio" => sel.sarcio = true,
            "legacydynamicfps" | "dynamicfps" | "dynamic-fps" => sel.dynamic_fps = true,
            "spark" => sel.spark = true,
            other => {
                eprintln!(
                    "error: unknown optional mod '{other}' in --mods (expected sarcio, legacydynamicfps, spark, or none)"
                );
                process::exit(2);
            }
        }
    }
    sel
}

fn require_arg_value<'a>(args: &'a [String], idx: usize, flag: &str) -> &'a str {
    args.get(idx + 1).map(String::as_str).unwrap_or_else(|| {
        eprintln!("error: {flag} requires a value");
        process::exit(2);
    })
}

fn print_help() {
    println!(
        "deostone - native hardware probe & Minecraft 1.8.9 performance launcher\n\n\
         USAGE:\n  \
           deostone probe [--text | --json | --both] [--jdk <major>]\n  \
           deostone --gl-probe\n  \
           deostone launch --version <ver> --username <name> [--profile <performance|vanilla>] [--java <path>] [--instance <name>] [--data-dir <path>] [--dry-run]\n\n\
         PROBE OPTIONS:\n  \
           --text                         Print human-readable profile summary (default)\n  \
           --json                         Print pretty-formatted JSON profile\n  \
           --both                         Print text summary followed by JSON\n  \
           --jdk <major>                  Target JDK major version (default: 21)\n  \
           --rescue                       Simulate/force Potato / OpenGL 2.1 Rescue Mode\n\n\
         LAUNCH OPTIONS:\n  \
           --version <ver>                Minecraft version ID (default: 1.8.9)\n  \
           --username <name>              Offline/LAN player username (required)\n  \
           --profile <performance|vanilla> Launch stack profile (default: performance)\n  \
           --gc <g1|zgc>                  Override GC selection (zgc requires 6+ cores & 16GB RAM)\n  \
           --mods <list>                  Optional modules CSV (sarcio,legacydynamicfps,spark,none)\n  \
           --no-sarcio / --no-dynamic-fps Disable default optional performance modules\n  \
           --spark                        Enable optional Spark profiler\n  \
           --rescue                       Force Potato / OpenGL 2.1 Rescue Mode (bypass Argentum)\n  \
           --java <path>                  Path to java/javaw executable override\n  \
           --instance <name>              Instance folder name under <data-dir>/instances/\n  \
           --data-dir <path>              Override base data directory\n  \
           --join <host[:port]>           Direct-connect / Quick Play multiplayer server\n  \
           --world <folder>               Quick Play singleplayer world folder (MC >=1.20)\n  \
           --dry-run                      Prepare files/options and print resolved command without launching\n  \
           -h, --help                     Show this help message"
    );
}

fn print_json(profile: &PerformanceProfile) {
    match serde_json::to_string_pretty(profile) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("error: failed to serialize profile to JSON: {err}");
            process::exit(1);
        }
    }
}

fn print_text(profile: &PerformanceProfile) {
    let hw = &profile.hardware;
    println!("=== deostone Hardware Probe ===");
    println!("OS / Session : {:?} / {:?}", hw.os, hw.display_session);
    #[cfg(target_os = "linux")]
    {
        let rt = deostone_launch::detect_linux_runtime_state();
        let summary = rt.summary_line();
        if !summary.is_empty() {
            println!("Linux Runtime: {summary}");
        }
    }
    println!(
        "CPU          : {} ({} physical cores / {} threads)",
        hw.cpu_brand, hw.physical_cores, hw.logical_threads
    );
    println!("Usable RAM   : {} MB", hw.usable_ram_mb);
    if profile.rescue_mode {
        println!(
            "Rescue Mode  : ON ({})",
            profile.rescue_reason.as_deref().unwrap_or("active")
        );
    } else {
        println!("Rescue Mode  : OFF");
    }

    if hw.gpus.is_empty() {
        println!("GPUs         : none detected");
    } else {
        for (idx, gpu) in hw.gpus.iter().enumerate() {
            let is_primary = hw.primary_gpu.as_ref() == Some(gpu);
            println!(
                "GPU [{}]      : {} (vendor=0x{:04X}, device=0x{:04X}, vram={} MB, igpu_uma={}){}",
                idx,
                gpu.name,
                gpu.vendor_id,
                gpu.device_id,
                gpu.dedicated_vram_mb,
                gpu.is_igpu_uma,
                if is_primary { " [primary]" } else { "" }
            );
        }
    }

    println!(
        "\n=== Primary JVM Profile ({:?}, JDK {}) ===",
        profile.jvm.gc, profile.jvm.jdk_major
    );
    println!(
        "Heap         : -Xms{}M -Xmx{}M (safe_heap={} MB, headroom={} MB, AlwaysPreTouch={})",
        profile.jvm.xms_mb,
        profile.jvm.xmx_mb,
        profile.jvm.safe_heap_mb,
        profile.jvm.physical_headroom_mb,
        profile.jvm.always_pre_touch
    );
    println!("Flags        : {}", profile.jvm.flags.join(" "));

    if let Some(zgc) = &profile.optional_zgc {
        println!("\n=== Optional GenZGC Profile (JDK {}) ===", zgc.jdk_major);
        println!(
            "Heap         : -Xms{}M -Xmx{}M (safe_heap={} MB, headroom={} MB, AlwaysPreTouch={})",
            zgc.xms_mb, zgc.xmx_mb, zgc.safe_heap_mb, zgc.physical_headroom_mb, zgc.always_pre_touch
        );
        println!("Flags        : {}", zgc.flags.join(" "));
    }

    println!("\n=== Driver Environment Variables ===");
    if profile.env_vars.is_empty() {
        println!("(none)");
    } else {
        for (k, v) in &profile.env_vars {
            println!("{k}={v}");
        }
    }

    println!("\n=== Managed options.txt ===");
    print!("{}", profile.options.format_options_txt());

    println!("\n=== Managed optionsof.txt ===");
    print!("{}", profile.options.format_optionsof_txt());
}
