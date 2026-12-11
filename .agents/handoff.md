# Milestone 55: Multi-Distro Linux Packaging for v1.2.0

## Completed Files
- `crates/deostone-gui/Cargo.toml`: Added `[package.metadata.deb]` (`cargo-deb`) and `[package.metadata.generate-rpm]` (`cargo-generate-rpm`) metadata installing binaries, `.desktop`, 256x256 icon, `LICENSE`, and `PRIVACY.md` with minimal runtime deps.
- `packaging/linux/deostone-gui.desktop`: Added canonical native Linux desktop entry used by `.tar.gz`, `.deb`, `.rpm`, and AUR packaging.
- `.github/workflows/release.yml`: Split Windows/Linux packaging; Linux builds on `ubuntu-24.04` inside `container: ubuntu:22.04` (glibc 2.35) producing `.tar.gz`, `.deb`, and `.rpm` (no UPX), all hashed in `SHA256SUMS.txt`.
- `packaging/aur/PKGBUILD`: Added `deostone-bin` AUR recipe pulling `deostone-linux-x64.tar.gz` from GitHub Releases.
- `packaging/flatpak/io.github.x7ssss.Deostone.{yml,desktop,metainfo.xml}`: Added Flathub manifest with tight gaming permissions, desktop entry, and AppStream metainfo.
- `crates/deostone-gui/src/main.rs`: Switched `slint::set_xdg_app_id` to `io.github.x7ssss.Deostone` when `/.flatpak-info` exists (`deostone-gui` otherwise), skipped host `~/.local/share` desktop writes in Flatpak, and added unit test.
- `CHANGELOG.md`, `README.md`: Added `## [1.2.0] - 2026-12-11` notes (Milestones 53–55) and multi-distro install instructions.

## Build & Test Status
- `cargo test --workspace`: PASS (0 failed, 0 warnings).
- `cargo build --release -p deostone-gui -p deostone-cli`: PASS (0 errors, 0 warnings).

## Remaining TODOs & Next Action
- Released `v1.2.0` (`Cargo.toml` bumped to `1.2.0`); next action: update `packaging/aur/PKGBUILD` `sha256sums` from the published `SHA256SUMS.txt` once GitHub Actions finishes.
