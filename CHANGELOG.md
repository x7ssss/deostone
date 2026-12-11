# Changelog

All notable changes to Deostone are documented in this file.

## [1.2.0] - 2026-12-11

### Added
- **Linux Multi-Era Pre-Flight (Wayland, SDL3 & PipeWire)**: Added `linux_preflight.rs` with Unix `SIGPIPE` `SIG_DFL` `pre_exec` hygiene, `MC-312230` Wayland env scrubbing (`WAYLAND_DISPLAY` + `XDG_SESSION_TYPE=x11`), `<1.13` Wayland `xrandr` guard, system `libopenal.so.1` + `ALSOFT_DRIVERS` PipeWire routing with `~/.alsoftrc` override warnings, and a cached `bwrap` capability probe with hardlink/copy pool fallback.
- **Scheduler Conflict Guard & API-Aware MangoHud**: Detects `/sys/kernel/sched_ext` and `ananicy-cpp` to suppress conflicting `gamemoderun` wrapping automatically, and applies API-aware MangoHud (`MANGOHUD=1` on Vulkan vs `mangohud --dlsym` on OpenGL).
- **Explicit PCI Hybrid GPU Selector**: Enumerates GPUs via Flatpak-safe `/sys/class/drm/card*/device/` sysfs entries, exposes a multi-GPU-only **Preferred GPU** selector in the Tuning tab, and injects vendor/API-specific NVIDIA PRIME/Vulkan/Flatpak and Mesa `DRI_PRIME`/`MESA_VK_DEVICE_SELECT` environment variables.
- **Btrfs/XFS `FICLONE` CoW Cloning**: Added probe-and-latch `copy_dir_cow` (`reflink-copy`) for zero-cost copy-on-write instance cloning and Shared Asset Pool fallbacks.
- **Kernel-Verified GenZGC, THP & `MALLOC_ARENA_MAX`**: Tightened JDK-version-gated ZGC flags (`-XX:+ZGenerational` on JDK `21..=22` only, stripped on `>=23`), added `/sys/kernel/mm/transparent_hugepage/` sysfs guardrails for `-XX:+UseLargePages -XX:+UseTransparentHugePages`, and defaulted `MALLOC_ARENA_MAX=4` on Linux.
- **Multi-Distro Linux Packaging**: Upgraded the Linux release pipeline to build glibc 2.35-compatible `.tar.gz`, `.deb` (`cargo-deb`), and `.rpm` (`cargo-generate-rpm`) packages inside `ubuntu:22.04` with `SHA256SUMS.txt` checksums, and added AUR (`deostone-bin`) and Flathub Flatpak (`io.github.x7ssss.Deostone`) packaging templates with Flatpak-aware `slint::set_xdg_app_id`.

## [1.1.0] - 2026-12-10

### Added
- **26.4 Fabric + Vulkan Support & 15s Crash Watchdog**: Full support for Minecraft `26.4` on Fabric with `deostone-client-modern` auto-bundling (and automatic `fabric-api` guard), bi-directional `graphicsApiPreference` sync, opt-out multi-tier VRAM guard, and a 15-second Vulkan crash watchdog with one-click **Switch to OpenGL & Retry**.
- **Dual-Ecosystem Modrinth + CurseForge Browser**: Unified Modrinth v2 + CurseForge v1 mod browser and batch updater, blocked-download `Downloads/` auto-importer for CurseForge mods that disallow third-party distribution, and drag/browse local `.jar` import.
- **Cross-Instance 3-Way Settings & `servers.dat` Sync**: Advisory-locked 3-way `options.txt` sync engine (`settings_sync.rs`) with cross-version adaptation (`fov`, `lang`, `menuBackgroundBlurriness`, LWJGL2/modern/SDL3 keybinds) and mass-reset protection, plus uncompressed big-endian NBT `servers.dat` sync (`servers_nbt.rs`).
- **Offline 4-Tier Crash Log & `hs_err_pid` Analyzer**: Bounded timestamp-correlated crash analyzer (`crash_analyzer.rs`) detecting abnormal exits and JVM native crashes (`hs_err_pid*.log`) with actionable root-cause summaries, one-click fixes, and opt-in redacted `mclo.gs` upload.
- **Zero-Duplication Shared Asset Pools**: Content-addressed pools (`pools.rs`) for `.zip` resource packs, shader packs (with per-instance `.zip.txt` config isolation), and screenshots using NTFS hardlinks/junctions on Windows and symlink-verified `bwrap` mounts on Linux, with safe junction-aware instance deletion.
- **Quick Play, `zstd` World Backups & `level.dat` World Inspector**:
  - Cross-version Quick Play enumerator and CLI `--join` / `--world` flags (`quick_play.rs`).
  - Pre-launch and on-demand single-world `.tar.zst` world backups with dirty-checking and retention pruning (`world_backups.rs`).
  - Safe cross-instance world copy importer with version upgrade/downgrade guards and a native Rust GZip `level.dat` NBT World Inspector (`worlds.rs`) showing version badges, game mode, disk size, and one-click **Copy Seed** + **Backup World**.
- **Dependency-Aware Mod Bisect, Per-Mod Pinning & Library Grouping**: Binary-search crash bisector (`bisect.rs`) respecting transitive `fabric.mod.json` `depends` closures, per-mod update pinning (`mods_lock.rs`, `.deostone/mods_lock.toml`), and collapsible library-mod grouping.
- **Per-Instance Skin & Cape Switcher**: Local skin/cape library (`skins.rs`) with 2D RGBA pixel-art preview compositor, delta-only Mojang profile sync, and concurrent-session collision guards.
- **SMP Pack Delta-Sync & One-Click SMP Server Export**:
  - Single-link `deostone-pack.json` SHA-512 delta-sync (`remote_pack.rs`) separating `"pack"` mods from `"personal"` and `"managed"` mods with offline fallback.
  - Client/Server mod classifier (`ModSide` via `fabric.mod.json` `environment` + Modrinth fallback) with `Client`/`Server`/`Both` row badges and one-click **Export SMP Server...** (`export_smp_server`) stripping `ClientOnly` JARs and generating Java-version-tuned `start.bat` / `start.sh` scripts + `README-SERVER.txt`.
- **Release & Privacy Transparency**: Added `PRIVACY.md`, GitHub Actions `ci.yml`, and reproducible `release.yml` publishing `SHA256SUMS.txt` without executable packers.

## [1.0.0] - 2026-12-06

### Added
- **Split-Process Zero-VRAM Launcher (`deostone-gui`, `deostone-cli`)**: Software-rendered Slint 1.x desktop UI (`backend-winit` + `renderer-software`) that exits into a headless `--supervise` process before Minecraft starts, freeing 100% of launcher RAM and VRAM.
- **Multi-Version & Multi-Loader Support**:
  - **1.8.9 Ornithe Gen2**: Automated provisioning of Ornithe Meta v3 Fabric Loader, OSL, Legacy LWJGL3, Argentum (Celeritas), Sarcio, and Legacy Dynamic FPS on Eclipse Temurin 25 LTS.
  - **Modern Minecraft (1.21.x / 26.x)**: Support for Fabric, NeoForge, Forge, and Quilt with automated Java 21/25 runtime provisioning and modern performance stacks.
- **Hardware Auto-Tuner & Rescue Modes**:
  - Native CPU, memory, OS/session, and GPU probing (DXGI on Windows, `/sys/class/drm` on Linux).
  - Strict JDK-version GC guards (Client G1GC default, optional GenZGC on 6+ cores / 15+ GB RAM, `-XX:+UseCompactObjectHeaders` on JDK 25+).
  - **OpenGL 2.1 / Constrained Rescue Mode**: Automatic fallback rendering and lightweight tuning for legacy GPUs and <= 4 GB RAM / dual-core systems.
  - **Vulkan Routing & 26.4 Crash Watchdog**: Driver-aware Vulkan routing and automated crash detection/recovery.
- **Modrinth Integration & `.mrpack` Support**:
  - Built-in Modrinth v2 browser and installer for mods, modpacks, and shaderpacks.
  - Full `.mrpack` modpack import and export.
- **Custom In-Game Clients**:
  - `deostone-client` (1.8.9 Ornithe) and `deostone-client-modern` (26.3 Fabric) with Right-Shift ClickGUI, HUD editor, and server compliance engine, auto-bundled in release builds.
- **Account Management & Portable Mode**:
  - Microsoft OAuth2 Device Code authentication (`accounts.json` with token redaction) alongside offline RFC 4122 v3 UUID support.
  - Portable mode (`--portable` or `deostone.portable` marker) storing all runtimes, instances, and configs alongside the executable.
