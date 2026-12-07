# Changelog

All notable changes to Deostone are documented in this file.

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
