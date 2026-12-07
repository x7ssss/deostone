# AGENTS.md

Operational guidelines and architectural invariants for AI coding agents working in the `deostone` Rust workspace.

## Workspace Crate Map

- `crates/deostone-probe`: Native CPU, memory, OS/session, and GPU hardware probing (`sysinfo` CPU+memory only, DXGI on Windows, `/sys/class/drm` on Linux) plus deterministic JVM, driver env var, and `options.txt`/`optionsof.txt` generation.
- `crates/deostone-launch`: Shared data layout (`<local_data_dir>/deostone`), Mojang `version_manifest_v2.json` and bounded-concurrency SHA-1 downloader, Eclipse Temurin 25 LTS provisioner, Ornithe Meta v3 (`fabric-loader` Gen2) profile resolver and library merger, Modrinth v2 performance pack provisioner (`osl`, `moehreag-legacy-lwjgl3`, `argentum`), offline RFC 4122 v3 UUID auth, ephemeral native extraction, non-destructive `options.txt` merging, stage timing profiler (`LaunchTimings`), and split-process supervision (`LaunchSpec` / `supervise_launch_spec`).
- `crates/deostone-cli`: Minimal `deostone` binary exposing `probe` and `launch` subcommands with stderr progress and stage timing output.
- `crates/deostone-gui`: Minimalist native desktop UI (`deostone-gui`) using Slint 1.x (`backend-winit` + `renderer-software`, 0 MB VRAM) with a `--supervise <spec-json-path>` headless supervisor mode.

## Architectural Invariants

1. **Split-Process Zero-VRAM Launch**:
   - In `deostone-gui`, clicking Launch prepares files, serializes `LaunchSpec` to a temporary JSON file, spawns `deostone-gui --supervise <spec-json-path>`, and immediately exits the GUI (`std::process::exit(0)`) so the OS reclaims all GUI RAM/VRAM before Minecraft starts.
   - The `--supervise` code path must run before initializing Slint or `winit`, extract ephemeral natives, spawn Java with `ABOVE_NORMAL_PRIORITY_CLASS` (`0x00008000`) on Windows, stream logs to `<instance>/logs/deostone-latest.log`, delete ephemeral natives and the temp spec file, and re-open the GUI only if Java exits with a non-zero exit code.
2. **Strict JDK-Version GC Guards** (`crates/deostone-probe/src/generator.rs`):
   - Emit `-XX:+UseCompactObjectHeaders` only on JDK 25+.
   - Emit `-XX:+ZGenerational` only on JDK 21 (never JDK 17 or JDK 25+).
   - Never mix G1GC flags with ZGC/Shenandoah flags.
   - Never emit `-Xmn`, `-XX:+ParallelRefProcEnabled`, or `-XX:+UseNUMA`.
   - Omit `-XX:+AlwaysPreTouch` and cap to `-Xms1G -Xmx2G` when physical headroom is `< 1024 MB`.
   - Default to Client G1GC (`-XX:MaxGCPauseMillis=37`, `G1HeapRegionSize=4M` for `<=3GB` or `8M` for `>=4GB`). Offer optional GenZGC (`-XX:+UseZGC -XX:-ZUncommit`) only when `physical_cores >= 6`, `usable_ram_mb >= 15360`, and `jdk_major >= 21`.
3. **Hardware-Aware Non-Destructive Options Merging**:
   - Force `useVbo:true`, `fboEnable:true`, `enableVsync:false`, `maxFps:260`, `fancyGraphics:false`, `clouds:false`, `entityShadows:false`, `particles:2`, `ao:0`, `ofSmoothFps:false`, `ofFastMath:false`, `ofChunkUpdates:1`, `ofLazyChunkLoading:true`.
   - Set `ofRenderRegions:false` on all iGPUs, Intel Arc, and Apple Silicon; `true` only on discrete NVIDIA/AMD GPUs.
   - Cap `renderDistance` to `8` (`<= 2` cores or `<= 4 GB` RAM) or `12` (`3+` cores).
   - Merge managed keys into `options.txt` and `optionsof.txt` without overwriting or deleting unrelated user keys (keybinds, audio, language, etc.).
4. **Ornithe Meta v3 & Native Hygiene**:
   - Use Ornithe Meta v3 Fabric Loader endpoints (`https://meta.ornithemc.net/v3/versions/fabric-loader/{mc_version}` and `/profile/json`) plus Ornithe's Meta v3 1.8.9 runtime libraries (`fastutil:8.5.12`, `log4j 2.22.1`, `slf4j-api`, `gson 2.10`, `jopt-simple 5.0.4`, `log4j-patch`, `brigadier`). Never fall back to legacy Gen1 `ornithe-loader 0.1.2`.
   - Required `performance` mods: `osl`, `moehreag-legacy-lwjgl3`, `argentum` (plus local `deostone-client` when built). Optional configurable modules persisted in `<data_dir>/config.json`: `sarcio` (default on), `legacydynamicfps` (default on), `spark` (default off); disabled modules (plus any legacy `axolotlclient` JARs) are renamed to `.jar.disabled` in `<instance>/mods/`.
   - Exclude native classifier JARs and libraries declaring `natives` from `-cp`.
   - Skip `META-INF/` and directory entries when extracting native JARs into `<instance>/natives/<timestamp>-<uuid>/`, and sweep orphaned native folders on launch and exit.
5. **Minimalist Stack Discipline**:
   - No Electron, WebView, `wgpu`, external icon packs, or bloated CLI/UI dependencies.
   - Keep all work local and verify compilation and `cargo test` pass before any Git commit, tag, or push.

## Commands

```powershell
# Run all workspace unit/integration tests
cargo test

# Probe local hardware and print generated profile
cargo run -p deostone-cli -- probe
cargo run -p deostone-cli -- probe --json --jdk 25

# Dry-run launch preparation (downloads/verifies files, merges options, prints args + timings)
cargo run -p deostone-cli -- launch --version 1.8.9 --username Player --profile performance --dry-run

# Launch the Slint software-rendered GUI
cargo run -p deostone-gui
```

## Planned Research Milestones

1. **Before v1.6 — Potato / OpenGL 2.1 / 4 GB RAM / Dual-Core Rescue Mode (Windows & Linux):**
   Conduct deep research on fallback rendering, JVM/GC tuning, and lightweight Ornithe mod configurations for legacy GPUs and constrained systems where Argentum / modern OpenGL cannot boot.
2. **Before v2.0 — Modern Minecraft (1.21+ / 26.x) Performance Stack:**
   Conduct deep research on Sodium 0.9+ / Vulkan / Lithium / ImmediatelyFast mod stacks, loader integrations, and per-OS/GPU driver rules for modern Minecraft versions.
