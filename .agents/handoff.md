# Milestone 52: FMHY-Ready `v1.1.0` Release Prep

## Completed Files
- `.github/workflows/ci.yml`: Added push/PR CI workflow running `cargo test --workspace` on `windows-latest` and `ubuntu-latest` with Linux Slint/winit/GTK3 system dependencies.
- `.github/workflows/release.yml`: Updated tag (`v*`) release workflow with Linux system deps, `deostone-client-modern` (26.4 Fabric) build, `PRIVACY.md` bundled into `deostone-windows-x64.zip` and `deostone-linux-x64.tar.gz` (no UPX/packers), and a `publish` job generating and attaching `SHA256SUMS.txt`.
- `PRIVACY.md`: Added transparent zero-telemetry/zero-ads/GPL-3.0 privacy policy enumerating all external domains contacted and explaining unsigned GitHub Actions builds + `SHA256SUMS.txt` verification.
- `README.md`, `CHANGELOG.md`, `AGENTS.md`: Updated `README.md` for `v1.1.0` (26.4 Fabric + Vulkan, CurseForge, 3-way sync, crash analyzer, shared pools, Quick Play, world backups/inspector, bisect, pinning, skins, SMP sync/export, `PRIVACY.md` link), added `## [1.1.0] - 2026-12-10` to `CHANGELOG.md`, and removed outdated "Planned Research Milestones" from `AGENTS.md`.

## Build & Test Status
- `cargo test --workspace`: PASS (all workspace tests passed, 0 failed, 0 warnings).
- `cargo build --release -p deostone-gui -p deostone-cli`: PASS (`release` profile finished in 0.90s, 0 errors/warnings).

## Remaining TODOs & Next Action
- `v1.1.0` release prep is complete; review `git status` / `git diff`, then commit, tag `v1.1.0`, and push to trigger `.github/workflows/release.yml` when ready.
