<div align="center">
  <img src="crates/deostone-gui/assets/deostone.png" width="112" height="112" alt="Deostone Logo" />
  <h1>Deostone</h1>
  <p><strong>Native Rust Multi-Version Minecraft Launcher &amp; Dual-Era Performance Client</strong></p>
  <p>
    <a href="https://github.com/x7ssss/deostone/releases/latest"><img src="https://img.shields.io/github/v/release/x7ssss/deostone?style=flat-square&label=Release" alt="Latest Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-blue?style=flat-square" alt="License: GPL-3.0" /></a>
    <a href="PRIVACY.md"><img src="https://img.shields.io/badge/Privacy-Zero%20Telemetry-brightgreen?style=flat-square" alt="Privacy: Zero Telemetry" /></a>
    <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20(x64)-lightgrey?style=flat-square" alt="Platform: Windows | Linux (x64)" />
    <img src="https://img.shields.io/badge/Rust-1.80%2B-orange?style=flat-square" alt="Rust: 1.80+" />
  </p>
  <p>
    Deostone is a split-process native Rust Minecraft launcher with zero telemetry, zero ads, and zero WebView bloat. It probes local hardware to apply automatic JVM, driver, and Vulkan tuning, and bundles built-in 1.8.9 Ornithe and 26.4 Fabric performance clients.
  </p>
</div>

## Installation

All release artifacts are published on [GitHub Releases](https://github.com/x7ssss/deostone/releases/latest) alongside `SHA256SUMS.txt` for verification. Linux release binaries are built against glibc 2.35 for broad compatibility across Debian, Ubuntu LTS, Linux Mint, Fedora, and Arch-based distributions.

- **Windows (x64):** Download `deostone-windows-x64.zip`, verify its SHA-256 hash against `SHA256SUMS.txt`, extract it, and run `deostone-gui.exe`.
- **Linux Tarball (x64):** Download `deostone-linux-x64.tar.gz`, verify against `SHA256SUMS.txt`, extract it, and run `./deostone-gui`.
- **Debian / Ubuntu / Mint (`.deb`):** Download `deostone-linux-x64.deb` and install with `sudo apt install ./deostone-linux-x64.deb`.
- **Fedora / RHEL / openSUSE (`.rpm`):** Download `deostone-linux-x64.rpm` and install with `sudo dnf install ./deostone-linux-x64.rpm` (or `sudo zypper install ./deostone-linux-x64.rpm`).
- **Arch Linux / AUR (`deostone-bin`):** Build and install using `packaging/aur/PKGBUILD` (or an AUR helper once published: `paru -S deostone-bin`).
- **Flatpak:** Manifest and AppStream metadata for `io.github.x7ssss.Deostone` are provided in `packaging/flatpak/` (`flatpak-builder --user --install --force-clean build-dir packaging/flatpak/io.github.x7ssss.Deostone.yml`).
- **Portable Mode:** By default, Deostone stores instances, runtimes, and configuration in `<local_data_dir>/deostone`. Create an empty `deostone.portable` file next to the executable, or pass `--portable`, to keep all data in the executable directory.
- **Standalone CLI:** Use the `deostone` binary (`deostone-cli`) for headless hardware probing (`deostone probe`) and launching (`deostone launch --version 1.8.9 --username Player --profile performance`, with `--join <host[:port]>` and `--world <folder>` Quick Play flags).

## Key Capabilities

- **Split-Process Zero-VRAM Architecture:** Uses a software-rendered Slint 1.x UI (`backend-winit` + `renderer-software`, 0 MB VRAM) that prepares the launch, writes a launch spec, spawns `deostone-gui --supervise`, and exits immediately so the OS reclaims all launcher RAM and VRAM before Minecraft starts.
- **Multi-Era Loader Engine & 26.4 Fabric + Vulkan:** Supports 1.8.9 via Ornithe Gen2 (`fabric-loader` Meta v3 with OSL, Legacy LWJGL3, Argentum, Sarcio, and Legacy Dynamic FPS) alongside modern versions (`1.21.x` / `26.4` Fabric, NeoForge, Forge, and Quilt) with automated Eclipse Temurin 21/25 LTS provisioning, 3-tier Java 25 GC tuning, and a 15-second Vulkan crash watchdog with one-click OpenGL fallback.
- **Hardware Auto-Tuner & OpenGL 2.1 Rescue Mode:** Probes CPU, RAM, OS/session, and GPU hardware (DXGI on Windows, `/sys/class/drm` and `XDG_SESSION_TYPE` on Linux) to apply JDK-versioned GC guards, safe heap clamping, non-destructive `options.txt` / `optionsof.txt` merging, idempotent C2ME/Sodium config tuning, and automatic OpenGL 2.1 rescue tuning on constrained or legacy systems.
- **Dual-Ecosystem Modrinth + CurseForge Browser:** Search, install, and batch-update mods, resource packs, shader packs, and `.mrpack` modpacks from Modrinth v2 and CurseForge v1 (including a blocked-download `Downloads/` auto-importer and local `.jar` import), with per-mod update pinning (`.deostone/mods_lock.toml`), transitive library-mod grouping, and `Client`/`Server`/`Both` side badges.
- **Dependency-Aware Mod Bisect & Offline Crash Analyzer:** Built-in binary-search crash bisector that computes transitive `fabric.mod.json` `depends` closures to pinpoint crashing mods without false dependency crashes, paired with a 4-tier offline crash & `hs_err_pid` root-cause analyzer offering one-click fixes and redacted `mclo.gs` log upload.
- **Cross-Instance 3-Way Settings & `servers.dat` Sync:** Advisory-locked 3-way `options.txt` sync engine with cross-version adaptation (`fov`, `lang`, `menuBackgroundBlurriness`, LWJGL2/modern/SDL3 keybinds) and mass-reset protection, plus uncompressed big-endian NBT `servers.dat` synchronization.
- **Zero-Duplication Shared Asset Pools:** Opt-in content-addressed pools for `.zip` resource packs, shader packs (keeping `.zip.txt` shader configs isolated per instance), and screenshots via NTFS hardlinks/junctions on Windows and symlink-verified `bwrap` bind/overlay mounts on Linux.
- **Worlds, Quick Play & Backups:** Quick Play direct join into recent worlds and servers, pre-launch and on-demand `zstd` (`.tar.zst`) world backups with dirty-checking and retention pruning, safe cross-instance world copy importer with downgrade guards, and a native Rust GZip `level.dat` World Inspector (version badge, game mode, disk size, and one-click seed copy).
- **SMP Pack Delta-Sync & One-Click Server Export:** Single-link `deostone-pack.json` SHA-512 delta-sync separating `"pack"` mods from `"personal"`/`"managed"` mods with offline fallback, plus one-click SMP Server Export that strips `ClientOnly` JARs, copies `config/`, and generates Java-version-tuned `start.bat` / `start.sh` scripts and `README-SERVER.txt`.
- **Per-Instance Skin/Cape Switcher & Security:** Offline 2D RGBA pixel-art skin/cape switcher with delta-only Mojang profile sync, Microsoft OAuth2 Device Code login, Yggdrasil authentication, offline RFC 4122 v3 accounts, and OS-level process sandboxing. See [PRIVACY.md](PRIVACY.md) for the complete network transparency policy.

## Troubleshooting

- **OpenGL 2.1 / Missing ICD on Legacy Intel GPUs:** On older Intel iGPUs lacking modern OpenGL or Vulkan ICD drivers, Deostone engages OpenGL 2.1 Rescue Mode automatically. If a driver crash still occurs, verify that the latest vendor OpenGL driver is installed or switch the instance profile to compatibility defaults.
- **26.4 Vulkan Fallback:** If a GPU or headless environment fails to initialize Vulkan on 26.4 targets, the 15-second Vulkan crash watchdog captures the exit and re-opens the GUI with a one-click **Switch to OpenGL & Retry** button.
- **Microsoft OAuth Client ID Setup:** When building from source or using a custom Azure application registration, set your Microsoft OAuth Client ID in the launcher configuration or environment before starting Device Code login.
- **Crash Diagnosis & Log Uploader:** When Java exits abnormally, Deostone runs its offline 4-tier crash analyzer on `<instance>/logs/deostone-latest.log` and any fresh `hs_err_pid*.log`, offering one-click fixes or an opt-in redacted upload to `mclo.gs`.

## Build from Source

**Prerequisites:**
- Rust `1.80+` (2024 edition)
- MSVC build tools on Windows (Desktop development with C++)
- Linux system libraries (`pkg-config`, `libfontconfig1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libgtk-3-dev`)
- JDK 25 (only required when building the optional in-game client mods)

```powershell
# Run workspace tests
cargo test --workspace

# Build stripped, LTO-optimized release binaries
cargo build --release -p deostone-gui -p deostone-cli

# Build optional in-game client mods (1.8.9 Ornithe and 26.4 Fabric)
Push-Location mods\deostone-client; .\gradlew.bat build; Pop-Location
Push-Location mods\deostone-client-modern; .\gradlew.bat build; Pop-Location
```

Release binaries are written to `target/release/deostone-gui` and `target/release/deostone` (`.exe` on Windows).

## Credits & Upstream Projects

Deostone builds on open-source software from the following projects:

- **Ornithe** (`ornithemc.net`): Gen2 Fabric Loader metadata, Calamus intermediaries, Feather mappings, and Ornithe Standard Libraries (`osl`).
- **Fabric, NeoForge, Forge, & Quilt:** Modern Minecraft mod loaders, metadata APIs, and toolchain support.
- **Sodium, Iris, Lithium, Argentum, & Sarcio:** Modern and 1.8.9 rendering and memory optimization mods.
- **Modrinth & CurseForge:** Mod, modpack, resource pack, and shaderpack discovery and `.mrpack` format.
- **Adoptium (Eclipse Temurin):** Portable LTS JDK 21 and JDK 25 runtimes.
- **Slint:** Software-rendered native Rust desktop UI toolkit.

## Disclaimer & Privacy

Deostone is an independent open-source project with zero telemetry and is not affiliated with, endorsed by, or associated with Mojang Studios or Microsoft Corporation. See [PRIVACY.md](PRIVACY.md) for full network transparency details. Distributed under the GNU General Public License v3.0.

## Contact & Support

- **Bug Reports & Feature Requests:** [GitHub Issues](https://github.com/x7ssss/deostone/issues)
- **Discord:** **x7sss**

## License

Copyright (C) 2026 x7sss. Distributed under the GNU General Public License v3.0. See [LICENSE](LICENSE) for the full text.
