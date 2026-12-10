# AGENTS.md

Operational guidelines and architectural invariants for AI coding agents working in the `deostone` Rust workspace.

## Workspace Crate Map

- `crates/deostone-probe`: Native CPU, memory, OS/session, and GPU hardware probing (`sysinfo` CPU+memory only, DXGI on Windows, `/sys/class/drm` on Linux) plus deterministic JVM, driver env var, and `options.txt`/`optionsof.txt` generation.
- `crates/deostone-launch`: Shared data layout (`<local_data_dir>/deostone`), Mojang `version_manifest_v2.json` and bounded-concurrency SHA-1 downloader, Eclipse Temurin 25 LTS provisioner, Ornithe Meta v3 (`fabric-loader` Gen2) profile resolver and library merger, Modrinth v2 performance pack provisioner (`osl`, `moehreag-legacy-lwjgl3`, `argentum`), CurseForge API v1 mod browser / blocked-download auto-importer (`curseforge.rs`) with unified Modrinth+CurseForge manifest/updates and local `.jar` import, dependency-aware binary-search mod bisect (`bisect.rs`, `.deostone/bisect.json`) with transitive `fabric.mod.json` `depends` closure, per-mod update pinning (`mods_lock.rs`, `.deostone/mods_lock.toml`) and library-mod grouping, `<data_dir>/instance-template/` seeding, pre-launch host free-RAM & offline-auth fallback guards, per-instance skin/cape library & delta-only Mojang profile sync with 2D RGBA pixel-art compositor and concurrent-session collision guard (`skins.rs`, `<data_dir>/skins/`), single-link private SMP delta-sync (`remote_pack.rs`, `deostone-pack.json` export & SHA-512 delta sync with `pack`/`personal`/`managed` mod ownership separation and offline fallback), Client/Server mod side classifier (`ModSide` via `fabric.mod.json` `environment` + Modrinth fallback) & one-click SMP server exporter (`export_smp_server` stripping `ClientOnly` JARs and generating Java-version-tuned `start.bat`/`start.sh` + `README-SERVER.txt`), offline RFC 4122 v3 UUID auth, ephemeral native extraction, non-destructive `options.txt` merging, cross-instance 3-way `options.txt` sync engine (`settings_sync.rs`) & uncompressed big-endian `servers.dat` NBT sync (`servers_nbt.rs`), cross-version Quick Play enumerator & arg builder (`quick_play.rs`), pre-launch & single-world `zstd` world backups with dirty-checking and retention pruning (`world_backups.rs`), safe instance version upgrader / SHA-512 Modrinth mod migrator (`migrator.rs`), native Rust GZip `level.dat` NBT world inspector (modern `WorldGenSettings.seed` + legacy `RandomSeed`, version, game mode, disk size) & safe cross-instance world copy importer with upgrade/downgrade guards (`worlds.rs`), content-addressed shared resource/shader pack and screenshot pools (`pools.rs`), stage timing profiler (`LaunchTimings`), and split-process supervision (`LaunchSpec` / `supervise_launch_spec`).
- `crates/deostone-cli`: Minimal `deostone` binary exposing `probe` and `launch` (with `--join <host[:port]>` and `--world <folder>` Quick Play flags) subcommands with stderr progress and stage timing output.
- `crates/deostone-gui`: Minimalist native desktop UI (`deostone-gui`) using Slint 1.x (`backend-winit` + `renderer-software`, 0 MB VRAM) with a `--supervise <spec-json-path>` headless supervisor mode.

## Architectural Invariants

1. **Split-Process Zero-VRAM Launch**:
   - In `deostone-gui`, clicking Launch prepares files, serializes `LaunchSpec` to a temporary JSON file, spawns `deostone-gui --supervise <spec-json-path>`, and immediately exits the GUI (`std::process::exit(0)`) so the OS reclaims all GUI RAM/VRAM before Minecraft starts.
   - The `--supervise` code path must run before initializing Slint or `winit`, extract ephemeral natives, always inject `-XX:ErrorFile=<instance>/logs/hs_err_pid%p.log`, spawn Java with `ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW` on Windows (and apply `SetPriorityClass(ABOVE_NORMAL_PRIORITY_CLASS)` + `SetProcessInformation(ProcessPowerThrottling, EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION, StateMask=0)` immediately after spawn), auto-wrap with `gamemoderun` on Linux when enabled and in `$PATH` (plus per-instance `Force X11` `SDL_VIDEO_DRIVER=x11` fallback), stream logs to `<instance>/logs/deostone-latest.log`, sync `graphicsApiPreference` back from `options.txt` on exit, run the bounded timestamp-correlated 4-tier offline crash analyzer (`crash_analyzer.rs`) on abnormal exit (non-zero exit code, or exit `0` + `startedCleanly:false` / fresh `hs_err_pid*.log`), delete ephemeral natives and the temp spec file, and reliably reopen `deostone-gui` (with `CREATE_NO_WINDOW` on Windows, passing `--reopen-instance` on normal exit or crash + `--crash-diagnosis` flags on abnormal exit).
2. **Strict JDK-Version GC Guards** (`crates/deostone-probe/src/generator.rs`):
   - Emit `-XX:+UseCompactObjectHeaders` only on JDK 25+ (gated by per-instance Tuning opt-out toggle, default ON).
   - Emit `-XX:+ZGenerational` only on JDK 21 ZGC (strip on JDK `>=23` and non-ZGC).
   - Inject `-XX:StackShadowPages=32` for MC `>=26.3` on JDK 25+ (never on Java 8/17/21), always inject `-XX:+DisableExplicitGC`, and strip `-XX:MaxTenuringThreshold=1` / `-XX:AOTMode=create` / `-XX:AOTCacheOutput=` whenever ZGC is active.
   - For MC `>=26.1` (Java 25), use the 3-tier GC + heap matrix (`LowEnd` G1GC `2G/3G` iGPU or `3G/4G` dGPU without `AlwaysPreTouch`; `MidRange` GenZGC `4G/4G` or `5G/6G` heavy; `HighEnd` GenZGC `6G/6G` or `6G/8G` heavy).
   - Never mix G1GC flags with ZGC/Shenandoah flags.
   - Never emit `-Xmn`, `-XX:+ParallelRefProcEnabled`, or `-XX:+UseNUMA`.
   - Omit `-XX:+AlwaysPreTouch` and cap to `-Xms1G -Xmx2G` when physical headroom is `< 1024 MB`.
   - Default to Client G1GC (`-XX:MaxGCPauseMillis=37`, `G1HeapRegionSize=4M` for `<=3GB` or `8M` for `>=4GB`). Offer optional GenZGC (`-XX:+UseZGC -XX:-ZUncommit`) only when `physical_cores >= 6`, `usable_ram_mb >= 15360`, and `jdk_major >= 21`.
3. **Hardware-Aware Non-Destructive Options Merging**:
   - Force `useVbo:true`, `fboEnable:true`, `enableVsync:false`, `maxFps:260`, `fancyGraphics:false`, `clouds:false`, `entityShadows:false`, `particles:2`, `ao:0`, `ofSmoothFps:false`, `ofFastMath:false`, `ofChunkUpdates:1`, `ofLazyChunkLoading:true`.
   - Set `ofRenderRegions:false` on all iGPUs, Intel Arc, and Apple Silicon; `true` only on discrete NVIDIA/AMD GPUs.
   - Cap `renderDistance` to `8` (`<= 2` cores or `<= 4 GB` RAM) or `12` (`3+` cores).
   - Merge managed keys into `options.txt` and `optionsof.txt` without overwriting or deleting unrelated user keys (keybinds, audio, language, etc.).
   - For MC `>=26.2`, bi-directionally sync per-instance `GraphicsApiOverride` with `options.txt` `graphicsApiPreference` (`default`, `prefer_vulkan`, `prefer_opengl`). Do not force-disable Iris `1.12+` on Vulkan; apply the opt-out multi-tier VRAM guard (`<= 2048 MB`: `8/6/1`; `<= 4096 MB`: `10/6/2`; `<= 6144 MB` on `>=26.3` Vulkan + shaders: `12/8/2`; `> 6144 MB`: none). On `>=26.4`, arm the 15s Vulkan crash guard for `default`/`prefer_vulkan` launches and offer one-click "Switch to OpenGL & Retry".
   - On first launch of a `Perf` instance (or via Tuning's "Re-tune for Hardware"), idempotently merge `config/c2me.toml` (when C2ME installed & `L >= 8`, skip+warn on `L <= 4`, never emit `[asyncIO]`) and `config/sodium-options.json` (when Sodium installed) without overwriting unrelated keys.
   - Cross-instance 3-way Settings Sync (`settings_sync.rs`, `servers_nbt.rs`) wraps Pre-Launch Pull and Post-Exit Push in an exclusive advisory lock (`sync_profiles/default.lock`), stores canonical preferences in `sync_profiles/default.toml` + per-instance `.deostone/sync_baseline.json`, strictly isolates Per-Instance Only / Ephemeral keys, adapts `fov` (degrees <-> normalized float, `70..=110` clamp for `1.8.9`), `menuBackgroundBlurriness`, `lang`, and `key_*` (LWJGL2 <-> modern, blocking raw numeric `key.keyboard.<N>` across `26.2`/`26.3` SDL3 boundary, never deleting absent modded keybinds), enforces Reset Protection (`exit_code != 0`, `startedCleanly:false`, or `>= 4` core keys reverting to vanilla defaults), and syncs opt-in `servers.dat` as uncompressed big-endian NBT with Java Modified UTF-8 and `servers.dat_old` backup.
4. **Ornithe Meta v3 & Native Hygiene**:
   - Use Ornithe Meta v3 Fabric Loader endpoints (`https://meta.ornithemc.net/v3/versions/fabric-loader/{mc_version}` and `/profile/json`) plus Ornithe's Meta v3 1.8.9 runtime libraries (`fastutil:8.5.12`, `log4j 2.22.1`, `slf4j-api`, `gson 2.10`, `jopt-simple 5.0.4`, `log4j-patch`, `brigadier`). Never fall back to legacy Gen1 `ornithe-loader 0.1.2`.
   - Required `performance` mods: `osl`, `moehreag-legacy-lwjgl3`, `argentum` (plus local `deostone-client` when built). Optional configurable modules persisted in `<data_dir>/config.json`: `sarcio` (default on), `legacydynamicfps` (default on), `spark` (default off); disabled modules (plus any legacy `axolotlclient` JARs) are renamed to `.jar.disabled` in `<instance>/mods/`.
   - Built-in Deostone Client bundling (`bundle_deostone_client` in `instance.json`, default `true` for supported combos): `1.8.9` + `Ornithe` (`deostone-client-*.jar`) and `>=26.4` + `Fabric` (`deostone-client-modern-*.jar`, with automatic `fabric-api` Modrinth guard). Never inject on unsupported versions/loaders. Discover packaged (`<exe_dir>/bundled-mods/`, `<exe_dir>/mods/`) before dev (`./mods/.../build/libs/`), always sweep and delete all older `deostone-client-*.jar` / `deostone-client-modern-*.jar` files (regardless of filename/MC version suffix) before copying, sync via SHA-256 with `.deostone-mod-manifest.json` updates, and remove managed JAR + manifest entry when toggled OFF.
   - Exclude native classifier JARs and libraries declaring `natives` from `-cp`.
   - Skip `META-INF/` and directory entries when extracting native JARs into `<instance>/natives/<timestamp>-<uuid>/`, and sweep orphaned native folders on launch and exit.
   - Shared Asset Pools (`pools.rs`, opt-in in global Settings with per-instance `use_shared_pools` toggle): store `.zip` resource/shader packs as immutable content-addressed blobs under `<data_dir>/pool/blobs/<sha256>.zip` + `<data_dir>/pool/index.json` (GC only when no active child session markers exist) and shared screenshots under `<data_dir>/pool/screenshots/`. On Windows, keep `<instance>/resourcepacks/` and `<instance>/shaderpacks/` as real directories so `.zip.txt` shader configs stay isolated, populate via 4-tier cascade (`hard_link` -> `junction` for folder packs -> opportunistic `symlink_file` silently catching `1314` -> verified copy), link `screenshots/` via unprivileged NTFS `junction`, and ALWAYS strip junctions (`fs::remove_dir` on reparse points, never recursing into pool) + unlink hardlinks before `remove_dir_all` with a 6-attempt 500 ms retry loop in `delete_instance`. On Linux `bwrap`, validate every host mount path component with `symlink_metadata()` (CWE-61 / CVE-2026-90616 guard) before mounting `resourcepacks/` (`--ro-bind`), `screenshots/` (`--bind`), and `shaderpacks/` (`--overlay-src` + `--overlay`).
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
