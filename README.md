<div align="center">
  <img src="crates/deostone-gui/assets/deostone.png" width="112" height="112" alt="Deostone Logo" />
  <h1>Deostone</h1>
  <p><strong>Native Rust Multi-Version Minecraft Launcher &amp; Dual-Era Performance Client</strong></p>
  <p>
    <a href="https://github.com/x7ssss/deostone/releases/latest"><img src="https://img.shields.io/github/v/release/x7ssss/deostone?style=flat-square&label=Release" alt="Latest Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-blue?style=flat-square" alt="License: GPL-3.0" /></a>
    <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20(x64)-lightgrey?style=flat-square" alt="Platform: Windows | Linux (x64)" />
    <img src="https://img.shields.io/badge/Rust-1.80%2B-orange?style=flat-square" alt="Rust: 1.80+" />
  </p>
  <p>
    Deostone is a split-process native Rust Minecraft launcher with zero ads or WebView bloat. It probes local hardware to apply automatic JVM, driver, and Vulkan tuning, and bundles built-in 1.8.9 Ornithe and 26.3 Fabric performance clients.
  </p>
</div>

## Installation

- **Windows (x64):** Download the `.zip` archive or `.exe` binary from [GitHub Releases](https://github.com/x7ssss/deostone/releases/latest), extract it, and run `deostone-gui.exe`.
- **Linux (x64):** Download the `.tar.gz` archive from [GitHub Releases](https://github.com/x7ssss/deostone/releases/latest), extract it, and run `./deostone-gui`.
- **Portable Mode:** By default, Deostone stores instances, runtimes, and configuration in `<local_data_dir>/deostone`. Create an empty `deostone.portable` file next to the executable, or pass `--portable`, to keep all data in the executable directory.
- **Standalone CLI:** Use the `deostone` binary (`deostone-cli`) for headless hardware probing (`deostone probe`) and launching (`deostone launch --version 1.8.9 --username Player --profile performance`).

## Key Capabilities

- **Split-Process Zero-VRAM Architecture:** Uses a software-rendered Slint 1.x UI (`backend-winit` + `renderer-software`) that prepares the launch, writes a launch spec, spawns `deostone-gui --supervise`, and exits immediately so the OS reclaims all launcher RAM and VRAM before Minecraft starts.
- **Multi-Era Loader Engine:** Supports 1.8.9 via Ornithe Gen2 (`fabric-loader` Meta v3 with OSL, Legacy LWJGL3, Argentum, Sarcio, and Legacy Dynamic FPS) alongside modern versions on Fabric, NeoForge, Forge, and Quilt with automated Eclipse Temurin 21/25 LTS provisioning.
- **Hardware Auto-Tuner & OpenGL 2.1 Rescue Mode:** Probes CPU, RAM, OS/session, and GPU hardware (DXGI on Windows, `/sys/class/drm` and `XDG_SESSION_TYPE` on Linux) to apply JDK-versioned GC guards, safe heap clamping, non-destructive `options.txt` / `optionsof.txt` merging, and automatic OpenGL 2.1 rescue tuning on constrained or legacy systems.
- **26.3+ Vulkan Routing & Crash Watchdog:** Routes hardware-aware Vulkan settings for modern 26.3+ targets and monitors the Java child process in the supervisor for non-zero exits and startup failures.
- **Built-In Modrinth Browser & `.mrpack` Updates:** Search and install Modrinth mods, modpacks, and shaderpacks directly from the UI, with `.mrpack` import/export and 3-way config-safe modpack updates.
- **Auth & Security:** Supports Microsoft OAuth2 Device Code login, Yggdrasil authentication, offline RFC 4122 v3 accounts, OS-level process sandboxing, and a `mclo.gs` crash uploader that redacts tokens, user paths, and sensitive identifiers before upload.

## Troubleshooting

- **OpenGL 2.1 / Missing ICD on Legacy Intel GPUs:** On older Intel iGPUs lacking modern OpenGL or Vulkan ICD drivers, Deostone engages OpenGL 2.1 Rescue Mode automatically. If a driver crash still occurs, verify that the latest vendor OpenGL driver is installed or switch the instance profile to compatibility defaults.
- **26.3 / 26.4 Vulkan Fallback:** If a GPU or headless environment fails to initialize Vulkan on 26.3+ targets, the crash watchdog captures the exit and re-opens the GUI. Disable Vulkan routing in instance settings or update your GPU Vulkan runtime before relaunching.
- **Microsoft OAuth Client ID Setup:** When building from source or using a custom Azure application registration, set your Microsoft OAuth Client ID in the launcher configuration or environment before starting Device Code login.
- **Crash Log Uploader:** When Java exits with a non-zero status, Deostone writes `<instance>/logs/deostone-latest.log` and re-opens the GUI with an option to upload a redacted log to `mclo.gs`.

## Build from Source

**Prerequisites:**
- Rust `1.80+` (2024 edition)
- MSVC build tools on Windows (Desktop development with C++)
- JDK 25 (only required when building the optional in-game client mods)

```powershell
# Run workspace tests
cargo test --workspace

# Build stripped, LTO-optimized release binaries
cargo build --release -p deostone-gui -p deostone-cli

# Build optional in-game client mods (1.8.9 Ornithe and 26.3 Fabric)
Push-Location mods\deostone-client; .\gradlew.bat build; Pop-Location
Push-Location mods\deostone-client-modern; .\gradlew.bat build; Pop-Location
```

Release binaries are written to `target/release/deostone-gui` and `target/release/deostone` (`.exe` on Windows).

## Credits & Upstream Projects

Deostone builds on open-source software from the following projects:

- **Ornithe** (`ornithemc.net`): Gen2 Fabric Loader metadata, Calamus intermediaries, Feather mappings, and Ornithe Standard Libraries (`osl`).
- **Fabric & NeoForge:** Modern Minecraft mod loaders, metadata APIs, and toolchain support.
- **Sodium, Argentum, & Sarcio:** Modern and 1.8.9 rendering and memory optimization mods.
- **Modrinth:** Mod, modpack, and shaderpack discovery and `.mrpack` format via the Modrinth v2 API.
- **Adoptium (Eclipse Temurin):** Portable LTS JDK 21 and JDK 25 runtimes.
- **Slint:** Software-rendered native Rust desktop UI toolkit.

## Disclaimer

Deostone is an independent open-source project and is not affiliated with, endorsed by, or associated with Mojang Studios or Microsoft Corporation. Distributed under the GNU General Public License v3.0.

## Contact & Support

- **Bug Reports & Feature Requests:** [GitHub Issues](https://github.com/x7ssss/deostone/issues)
- **Discord:** **x7sss**

## License

Copyright (C) 2026 x7sss. Distributed under the GNU General Public License v3.0. See [LICENSE](LICENSE) for the full text.
