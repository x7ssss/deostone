# Milestone 33: Keystrokes, Previews, Themes, QoL & 26.4 Readiness

## Completed Files
- `mods/deostone-client-modern/src/main/java/io/deostone/modern/config/ProfileConfig.java`, `ui/Theme.java`: Persisted `theme` (`Crimson`, `Ice`, `Emerald`, `Violet`, `Mono`, `Chroma`), Keystrokes options, Telemetry `hideBackground`, `Screen Clarity`, and `Time & Weather` settings.
- `mods/deostone-client-modern/src/main/java/io/deostone/modern/hud/KeystrokesOverlay.java`, `HudRenderer.java`, `HudEditorScreen.java`: Dynamic key labels, modular Space/Sneak/Mouse/CPS rows, smooth fade (`0-300ms`), RGB chroma modes, `Hide Background` shadow-only Telemetry, `InputConstants.MOUSE_BUTTON_LEFT/RIGHT`, and theme-driven HUD guides.
- `mods/deostone-client-modern/src/main/java/io/deostone/modern/ui/ClickGuiScreen.java`: Top-bar `Theme` cycler, live preview panes for Telemetry and Keystrokes, settings views for Keystrokes/Screen Clarity/Time & Weather.
- `mods/deostone-client-modern/src/main/java/io/deostone/modern/module/ModuleRegistry.java`, `mixin/{ScreenClarityMixin,ClientClockTimeMixin,LevelWeatherMixin}.java`, `deostone-client-modern.mixins.json`, `fabric.mod.json`: Moved `Zoom`/`Fullbright`/`SnapLook` to `QoL`, added `screen_clarity` and `time_changer`, updated `minecraft` constraint to `>=26.3`.

## Build Status
- `mods/deostone-client-modern` (`.\gradlew.bat clean build`): passed (`BUILD SUCCESSFUL in 18s`).

## Next Action
- Launch MC 26.3 / 26.4 via `deostone-cli` or `deostone-gui` to verify Keystrokes, live settings previews, themes, Screen Clarity, and Time & Weather in-game.
