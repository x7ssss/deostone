use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use deostone_probe::parse_mc_26_minor;
use serde::{Deserialize, Serialize};

use crate::config::SettingsSyncConfig;
use crate::error::{LaunchError, Result};
use crate::options::{merge_colon_kv_content, read_options_kv};
use crate::servers_nbt::{
    merge_server_lists, read_servers_dat, write_servers_dat_atomic,
};

/// Key sync category controlled by user toggles in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncCategory {
    Controls,
    Video,
    Audio,
    Accessibility,
}

/// Strict 4-tier classification for Minecraft `options.txt` keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncTier {
    SafeDirect(SyncCategory),
    VersionAdapted(SyncCategory),
    PerInstanceOnly,
    Ephemeral,
}

/// SDL3 input era boundary (`< 26.3` vs `>= 26.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputEra {
    PreSdl3,
    Sdl3,
}

impl InputEra {
    pub fn for_mc_version(mc_version: &str) -> Self {
        if is_mc_26_3_or_newer_sync(mc_version) {
            Self::Sdl3
        } else {
            Self::PreSdl3
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreSdl3 => "pre_sdl3",
            Self::Sdl3 => "sdl3",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pre_sdl3" => Some(Self::PreSdl3),
            "sdl3" => Some(Self::Sdl3),
            _ => None,
        }
    }
}

/// Returns true if `mc_version` is `26.3` or newer (the SDL3 input era).
pub fn is_mc_26_3_or_newer_sync(mc_version: &str) -> bool {
    if let Some(minor) = parse_mc_26_minor(mc_version) {
        return minor >= 3;
    }
    let parts: Vec<u32> = mc_version
        .trim()
        .split('.')
        .take(2)
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    parts.first().copied().unwrap_or(0) >= 27
}

fn parse_mc_semver(mc_version: &str) -> (u32, u32, u32) {
    let clean = mc_version
        .trim()
        .split(['-', '+', ' '])
        .next()
        .unwrap_or("");
    let mut iter = clean.split('.').filter_map(|p| p.parse::<u32>().ok());
    let major = iter.next().unwrap_or(0);
    let minor = iter.next().unwrap_or(0);
    let patch = iter.next().unwrap_or(0);
    (major, minor, patch)
}

/// Returns true for legacy versions `< 1.13` (e.g. `1.8.9`, `1.12.2`) that use LWJGL2 integer keycodes.
pub fn is_legacy_lwjgl2_version(mc_version: &str) -> bool {
    let (major, minor, _) = parse_mc_semver(mc_version);
    major == 1 && minor < 13
}

/// Returns true for versions `< 1.11` (e.g. `1.8.9`) that use `xx_YY` language casing.
pub fn is_legacy_lang_casing_version(mc_version: &str) -> bool {
    let (major, minor, _) = parse_mc_semver(mc_version);
    major == 1 && minor < 11
}

/// Classifies an `options.txt` key strictly into one of the 4 sync tiers.
pub fn classify_options_key(key: &str) -> SyncTier {
    // Tier 4: Never Sync (Ephemeral)
    match key {
        "version"
        | "startedCleanly"
        | "tutorialStep"
        | "lastServer"
        | "joinedFirstServer"
        | "resourcePacks"
        | "incompatibleResourcePacks" => return SyncTier::Ephemeral,
        _ => {}
    }

    // Tier 3: Per-Instance Only (NEVER auto-sync)
    match key {
        "preferredGraphicsBackend"
        | "graphicsApiPreference"
        | "graphicsApi"
        | "renderDistance"
        | "simulationDistance"
        | "entityDistanceScaling"
        | "maxFps"
        | "enableVsync"
        | "graphicsMode"
        | "fancyGraphics"
        | "improvedTransparency"
        | "mipmapLevels"
        | "particles"
        | "fullscreen"
        | "overrideWidth"
        | "overrideHeight"
        | "soundDevice"
        | "syncChunkWrites"
        | "rawMouseInput" => return SyncTier::PerInstanceOnly,
        _ => {}
    }

    // Tier 2: Version-Adapted Keys
    if key == "fov" {
        return SyncTier::VersionAdapted(SyncCategory::Video);
    }
    if key == "menuBackgroundBlurriness" {
        return SyncTier::VersionAdapted(SyncCategory::Video);
    }
    if key == "lang" {
        return SyncTier::VersionAdapted(SyncCategory::Accessibility);
    }
    if key.starts_with("key_") {
        return SyncTier::VersionAdapted(SyncCategory::Controls);
    }

    // Tier 1: Safe Direct Merge
    if key.starts_with("soundCategory_") {
        return SyncTier::SafeDirect(SyncCategory::Audio);
    }
    if key.starts_with("modelPart_") {
        return SyncTier::SafeDirect(SyncCategory::Video);
    }

    match key {
        // Controls
        "mouseSensitivity"
        | "invertYMouse"
        | "autoJump"
        | "toggleCrouch"
        | "toggleSprint"
        | "mouseWheelSensitivity"
        | "discrete_mouse_scroll"
        | "touchscreen"
        | "pauseOnLostFocus"
        | "mainHand"
        | "operatorItemsTab"
        | "allowServerListing" => SyncTier::SafeDirect(SyncCategory::Controls),

        // Video (safe non-hardware visual preferences)
        "fovEffectScale"
        | "screenEffectScale"
        | "gamma"
        | "guiScale"
        | "bobView"
        | "darknessEffectScale"
        | "glintSpeed"
        | "glintStrength"
        | "damageTiltStrength"
        | "attackIndicator"
        | "advancedItemTooltips"
        | "heldItemTooltips"
        | "reducedDebugInfo"
        | "showAutosaveIndicator" => SyncTier::SafeDirect(SyncCategory::Video),

        // Audio
        "showSubtitles" | "directionalAudio" => SyncTier::SafeDirect(SyncCategory::Audio),

        // Chat & Accessibility
        "chatVisibility"
        | "chatColors"
        | "chatLinks"
        | "chatLinksPrompt"
        | "chatOpacity"
        | "chatLineSpacing"
        | "chatDelay"
        | "chatHeightFocused"
        | "chatHeightUnfocused"
        | "chatScale"
        | "chatWidth"
        | "narrator"
        | "narratorHotkey"
        | "highContrast"
        | "highContrastBlockOutline"
        | "hideLightningFlash"
        | "monochromeLogo"
        | "backgroundForChatOnly"
        | "textBackgroundOpacity"
        | "notificationDisplayTime"
        | "autoSuggestions"
        | "hideMatchedNames"
        | "onlyShowSecureChat"
        | "forceUnicodeFont"
        | "japaneseGlyphVariants"
        | "rotateWithMinecart" => SyncTier::SafeDirect(SyncCategory::Accessibility),

        // Everything else defaults to Per-Instance Only for safety.
        _ => SyncTier::PerInstanceOnly,
    }
}

pub fn category_enabled(cfg: &SettingsSyncConfig, cat: SyncCategory) -> bool {
    match cat {
        SyncCategory::Controls => cfg.sync_controls,
        SyncCategory::Video => cfg.sync_video,
        SyncCategory::Audio => cfg.sync_audio,
        SyncCategory::Accessibility => cfg.sync_accessibility,
    }
}

// ============================================================================
// Version Adaptation Helpers
// ============================================================================

/// Parses `fov` from either Minecraft's normalized float (`40 * v + 70`, e.g. `0.0` -> `70.0`,
/// `0.5` -> `90.0`, `1.0` -> `110.0`, `-1.0` -> `30.0`) or raw degrees (`30..=110`),
/// returning canonical degrees clamped to `30.0..=110.0`.
pub fn parse_fov_to_canonical_degrees(raw: &str) -> Option<f64> {
    let v: f64 = raw.trim().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    let degrees = if v <= 2.0 {
        40.0 * v + 70.0
    } else {
        v
    };
    Some(degrees.clamp(30.0, 110.0))
}

/// Formats canonical FOV degrees cleanly for storage in the Global Profile.
pub fn format_canonical_fov(degrees: f64) -> String {
    let clamped = degrees.clamp(30.0, 110.0);
    let rounded = (clamped * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

/// Formats canonical FOV degrees for a target Minecraft version's `options.txt`:
/// clamps to `70.0..=110.0` for `1.8.9` (and `< 1.13`), and emits `(degrees - 70.0) / 40.0`.
pub fn format_fov_for_version(degrees: f64, mc_version: &str) -> String {
    let clamped = if is_legacy_lwjgl2_version(mc_version) {
        degrees.clamp(70.0, 110.0)
    } else {
        degrees.clamp(30.0, 110.0)
    };
    let normalized = (clamped - 70.0) / 40.0;
    let rounded = (normalized * 10000.0).round() / 10000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{:.1}", rounded)
    } else {
        format!("{rounded}")
    }
}

/// Parses `menuBackgroundBlurriness` from integer `0..=10` (`>=1.21.1`) or float `0.0..=1.0` (`1.20.6`)
/// into canonical integer `0..=10`.
pub fn parse_menu_blur_to_canonical(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if let Ok(int_val) = trimmed.parse::<i64>() {
        return Some(int_val.clamp(0, 10) as u32);
    }
    let f: f64 = trimmed.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let scaled = if f <= 1.0 && trimmed.contains('.') {
        (f * 10.0).round()
    } else {
        f.round()
    };
    Some(scaled.clamp(0.0, 10.0) as u32)
}

/// Formats canonical `menuBackgroundBlurriness` (`0..=10`) for a target Minecraft version:
/// - `>= 1.21.1` (and `26.x`): integer `"0"`..`"10"`
/// - `1.20.5` / `1.20.6` / `1.21`: float `v / 10.0` (e.g. `"0.5"`)
/// - `1.8.9` and `< 1.20.5`: `None` (omit)
pub fn format_menu_blur_for_version(val: u32, mc_version: &str) -> Option<String> {
    let clamped = val.min(10);
    let (major, minor, patch) = parse_mc_semver(mc_version);
    if major >= 26 || (major == 1 && (minor > 21 || (minor == 21 && patch >= 1))) {
        Some(clamped.to_string())
    } else if major == 1 && ((minor == 20 && patch >= 5) || (minor == 21 && patch == 0)) {
        let f = clamped as f64 / 10.0;
        Some(format!("{f:.1}"))
    } else {
        None
    }
}

/// Normalizes a Minecraft `lang` code to canonical lowercase (`en_us`).
pub fn normalize_lang_canonical(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Formats canonical `lang` (`xx_yy`) for a target Minecraft version:
/// `xx_YY` for `1.8.9` (`< 1.11`) and `xx_yy` for modern versions.
pub fn format_lang_for_version(canonical_lang: &str, mc_version: &str) -> String {
    let lower = normalize_lang_canonical(canonical_lang);
    if is_legacy_lang_casing_version(mc_version) {
        if let Some((lang, region)) = lower.split_once('_') {
            return format!("{}_{}", lang, region.to_ascii_uppercase());
        }
    }
    lower
}

/// Returns true if a modern keybind token is a raw numeric GLFW/SDL keycode or scancode
/// (e.g. `key.keyboard.161`, `key.keyboard.320`, `key.scancode.42`) that MUST NOT be
/// cross-synced across the `26.2`/`26.3` SDL3 boundary.
/// Note: single-digit `key.keyboard.0`..`key.keyboard.9` are standard named digit keys.
pub fn is_raw_numeric_key_token(token: &str) -> bool {
    let trimmed = token.trim();
    if trimmed.starts_with("key.scancode.") {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("key.keyboard.") {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = rest.parse::<u32>() {
                return n >= 10;
            }
            return true;
        }
    }
    false
}

/// Bidirectional LWJGL2 integer keycode <-> modern Minecraft named key token table.
const LWJGL2_KEY_MAP: &[(i32, &str)] = &[
    (0, "key.keyboard.unknown"),
    // Mouse buttons (LWJGL2 encodes mouse button `b` as `b - 100`)
    (-100, "key.mouse.left"),
    (-99, "key.mouse.right"),
    (-98, "key.mouse.middle"),
    (-97, "key.mouse.4"),
    (-96, "key.mouse.5"),
    (-95, "key.mouse.6"),
    (-94, "key.mouse.7"),
    (-93, "key.mouse.8"),
    // Top row & digits
    (1, "key.keyboard.escape"),
    (2, "key.keyboard.1"),
    (3, "key.keyboard.2"),
    (4, "key.keyboard.3"),
    (5, "key.keyboard.4"),
    (6, "key.keyboard.5"),
    (7, "key.keyboard.6"),
    (8, "key.keyboard.7"),
    (9, "key.keyboard.8"),
    (10, "key.keyboard.9"),
    (11, "key.keyboard.0"),
    (12, "key.keyboard.minus"),
    (13, "key.keyboard.equal"),
    (14, "key.keyboard.backspace"),
    (15, "key.keyboard.tab"),
    // Letters QWERTY
    (16, "key.keyboard.q"),
    (17, "key.keyboard.w"),
    (18, "key.keyboard.e"),
    (19, "key.keyboard.r"),
    (20, "key.keyboard.t"),
    (21, "key.keyboard.y"),
    (22, "key.keyboard.u"),
    (23, "key.keyboard.i"),
    (24, "key.keyboard.o"),
    (25, "key.keyboard.p"),
    (26, "key.keyboard.left.bracket"),
    (27, "key.keyboard.right.bracket"),
    (28, "key.keyboard.enter"),
    (29, "key.keyboard.left.control"),
    (30, "key.keyboard.a"),
    (31, "key.keyboard.s"),
    (32, "key.keyboard.d"),
    (33, "key.keyboard.f"),
    (34, "key.keyboard.g"),
    (35, "key.keyboard.h"),
    (36, "key.keyboard.j"),
    (37, "key.keyboard.k"),
    (38, "key.keyboard.l"),
    (39, "key.keyboard.semicolon"),
    (40, "key.keyboard.apostrophe"),
    (41, "key.keyboard.grave.accent"),
    (42, "key.keyboard.left.shift"),
    (43, "key.keyboard.backslash"),
    (44, "key.keyboard.z"),
    (45, "key.keyboard.x"),
    (46, "key.keyboard.c"),
    (47, "key.keyboard.v"),
    (48, "key.keyboard.b"),
    (49, "key.keyboard.n"),
    (50, "key.keyboard.m"),
    (51, "key.keyboard.comma"),
    (52, "key.keyboard.period"),
    (53, "key.keyboard.slash"),
    (54, "key.keyboard.right.shift"),
    (55, "key.keyboard.keypad.multiply"),
    (56, "key.keyboard.left.alt"),
    (57, "key.keyboard.space"),
    (58, "key.keyboard.caps.lock"),
    // Function keys
    (59, "key.keyboard.f1"),
    (60, "key.keyboard.f2"),
    (61, "key.keyboard.f3"),
    (62, "key.keyboard.f4"),
    (63, "key.keyboard.f5"),
    (64, "key.keyboard.f6"),
    (65, "key.keyboard.f7"),
    (66, "key.keyboard.f8"),
    (67, "key.keyboard.f9"),
    (68, "key.keyboard.f10"),
    (69, "key.keyboard.num.lock"),
    (70, "key.keyboard.scroll.lock"),
    // Keypad
    (71, "key.keyboard.keypad.7"),
    (72, "key.keyboard.keypad.8"),
    (73, "key.keyboard.keypad.9"),
    (74, "key.keyboard.keypad.subtract"),
    (75, "key.keyboard.keypad.4"),
    (76, "key.keyboard.keypad.5"),
    (77, "key.keyboard.keypad.6"),
    (78, "key.keyboard.keypad.add"),
    (79, "key.keyboard.keypad.1"),
    (80, "key.keyboard.keypad.2"),
    (81, "key.keyboard.keypad.3"),
    (82, "key.keyboard.keypad.0"),
    (83, "key.keyboard.keypad.decimal"),
    (87, "key.keyboard.f11"),
    (88, "key.keyboard.f12"),
    (156, "key.keyboard.keypad.enter"),
    (157, "key.keyboard.right.control"),
    (181, "key.keyboard.keypad.divide"),
    (184, "key.keyboard.right.alt"),
    (197, "key.keyboard.pause"),
    (199, "key.keyboard.home"),
    (200, "key.keyboard.up"),
    (201, "key.keyboard.page.up"),
    (203, "key.keyboard.left"),
    (205, "key.keyboard.right"),
    (207, "key.keyboard.end"),
    (208, "key.keyboard.down"),
    (209, "key.keyboard.page.down"),
    (210, "key.keyboard.insert"),
    (211, "key.keyboard.delete"),
];

/// Translates an LWJGL2 integer keycode (`1.8.9`) to a modern canonical key token.
pub fn lwjgl2_to_modern_key(code: i32) -> Option<&'static str> {
    LWJGL2_KEY_MAP
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
}

/// Translates a modern canonical key token (`key.keyboard.w`, `key.mouse.left`, etc.)
/// to an LWJGL2 integer keycode for `1.8.9`.
pub fn modern_key_to_lwjgl2(token: &str) -> Option<i32> {
    let trimmed = token.trim();
    LWJGL2_KEY_MAP
        .iter()
        .find(|(_, name)| *name == trimmed)
        .map(|(code, _)| *code)
}

/// Canonicalizes a raw `key_*` value from an instance's `options.txt`.
/// Returns `None` if the key cannot be safely represented canonically (e.g. unknown LWJGL2 code).
pub fn parse_keybind_to_canonical(raw: &str, mc_version: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_legacy_lwjgl2_version(mc_version) {
        if let Ok(code) = trimmed.parse::<i32>() {
            return lwjgl2_to_modern_key(code).map(str::to_string);
        }
        // Fallback if already a modern key token
        if trimmed.starts_with("key.") {
            return Some(trimmed.to_string());
        }
        return None;
    }
    Some(trimmed.to_string())
}

/// Formats a canonical `key_*` value for a target Minecraft version.
/// Enforces the `26.2`/`26.3` SDL3 boundary: raw numeric `key.keyboard.<N>` tokens are
/// NEVER emitted into a different SDL3 era or into `1.8.9`.
pub fn format_keybind_for_version(
    canonical: &str,
    source_era: Option<InputEra>,
    target_mc_version: &str,
) -> Option<String> {
    let target_era = InputEra::for_mc_version(target_mc_version);
    if is_raw_numeric_key_token(canonical) {
        if is_legacy_lwjgl2_version(target_mc_version) {
            return None;
        }
        match source_era {
            Some(era) if era == target_era => return Some(canonical.to_string()),
            _ => return None,
        }
    }
    if is_legacy_lwjgl2_version(target_mc_version) {
        return modern_key_to_lwjgl2(canonical).map(|code| code.to_string());
    }
    Some(canonical.to_string())
}

/// Converts a raw `options.txt` key/value pair into its canonical form if syncable.
pub fn canonicalize_option(key: &str, raw_val: &str, mc_version: &str) -> Option<String> {
    match classify_options_key(key) {
        SyncTier::SafeDirect(_) => Some(raw_val.trim().to_string()),
        SyncTier::VersionAdapted(_) => {
            if key == "fov" {
                parse_fov_to_canonical_degrees(raw_val).map(format_canonical_fov)
            } else if key == "menuBackgroundBlurriness" {
                parse_menu_blur_to_canonical(raw_val).map(|v| v.to_string())
            } else if key == "lang" {
                Some(normalize_lang_canonical(raw_val))
            } else if key.starts_with("key_") {
                parse_keybind_to_canonical(raw_val, mc_version)
            } else {
                None
            }
        }
        SyncTier::PerInstanceOnly | SyncTier::Ephemeral => None,
    }
}

/// Formats a canonical key/value pair for a target instance's `options.txt`.
pub fn format_option_for_version(
    key: &str,
    canonical_val: &str,
    source_era: Option<InputEra>,
    target_mc_version: &str,
) -> Option<String> {
    match classify_options_key(key) {
        SyncTier::SafeDirect(_) => Some(canonical_val.to_string()),
        SyncTier::VersionAdapted(_) => {
            if key == "fov" {
                let deg = parse_fov_to_canonical_degrees(canonical_val)?;
                Some(format_fov_for_version(deg, target_mc_version))
            } else if key == "menuBackgroundBlurriness" {
                let blur = parse_menu_blur_to_canonical(canonical_val)?;
                format_menu_blur_for_version(blur, target_mc_version)
            } else if key == "lang" {
                Some(format_lang_for_version(canonical_val, target_mc_version))
            } else if key.starts_with("key_") {
                format_keybind_for_version(canonical_val, source_era, target_mc_version)
            } else {
                None
            }
        }
        SyncTier::PerInstanceOnly | SyncTier::Ephemeral => None,
    }
}

// ============================================================================
// Global Profile (TOML), Baseline (JSON), and Exclusive Advisory File Lock
// ============================================================================

/// Version-neutral Global Sync Profile stored at `<data_dir>/sync_profiles/default.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalSyncProfile {
    pub schema_version: u32,
    pub values: BTreeMap<String, String>,
    pub keys: BTreeMap<String, String>,
    /// Tracks the input era (`pre_sdl3` vs `sdl3`) for raw numeric keybind tokens.
    pub key_eras: BTreeMap<String, InputEra>,
}

impl GlobalSyncProfile {
    pub fn new() -> Self {
        Self {
            schema_version: 1,
            values: BTreeMap::new(),
            keys: BTreeMap::new(),
            key_eras: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.keys.is_empty()
    }

    pub fn get_canonical(&self, key: &str) -> Option<&str> {
        if key.starts_with("key_") {
            self.keys.get(key).map(String::as_str)
        } else {
            self.values.get(key).map(String::as_str)
        }
    }

    pub fn set_canonical(&mut self, key: &str, value: String, era: InputEra) {
        if key.starts_with("key_") {
            if is_raw_numeric_key_token(&value) {
                self.key_eras.insert(key.to_string(), era);
            } else {
                self.key_eras.remove(key);
            }
            self.keys.insert(key.to_string(), value);
        } else {
            self.values.insert(key.to_string(), value);
        }
    }

    pub fn to_toml_string(&self) -> String {
        let mut out = String::new();
        out.push_str("# Deostone Cross-Instance Global Settings Sync Profile\n");
        out.push_str("[meta]\n");
        out.push_str(&format!("schema_version = {}\n\n", self.schema_version.max(1)));

        out.push_str("[options]\n");
        for (k, v) in &self.values {
            out.push_str(&format!("{} = {}\n", toml_quote(k), toml_quote(v)));
        }

        out.push_str("\n[keys]\n");
        for (k, v) in &self.keys {
            out.push_str(&format!("{} = {}\n", toml_quote(k), toml_quote(v)));
        }

        if !self.key_eras.is_empty() {
            out.push_str("\n[key_eras]\n");
            for (k, era) in &self.key_eras {
                out.push_str(&format!(
                    "{} = {}\n",
                    toml_quote(k),
                    toml_quote(era.as_str())
                ));
            }
        }
        out
    }

    pub fn from_toml_str(content: &str) -> Self {
        let mut profile = Self::new();
        let mut section = "";
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim();
                continue;
            }
            let Some((raw_k, raw_v)) = split_toml_kv(line) else {
                continue;
            };
            let k = toml_unquote(raw_k.trim());
            let v = toml_unquote(raw_v.trim());
            match section {
                "meta" => {
                    if k == "schema_version" {
                        if let Ok(ver) = v.parse::<u32>() {
                            profile.schema_version = ver;
                        }
                    }
                }
                "options" => {
                    profile.values.insert(k, v);
                }
                "keys" => {
                    profile.keys.insert(k, v);
                }
                "key_eras" => {
                    if let Some(era) = InputEra::parse(&v) {
                        profile.key_eras.insert(k, era);
                    }
                }
                _ => {}
            }
        }
        profile
    }
}

fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn toml_unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
}

fn split_toml_kv(line: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch == '=' && !in_quotes {
            return Some((&line[..idx], &line[idx + 1..]));
        }
    }
    None
}

/// Per-instance 3-way merge baseline stored at `<instance>/.deostone/sync_baseline.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceSyncBaseline {
    pub mc_version: String,
    pub pinned_keys: BTreeSet<String>,
    pub values: BTreeMap<String, String>,
    pub keys: BTreeMap<String, String>,
    pub updated_at: u64,
}

impl InstanceSyncBaseline {
    pub fn get_canonical(&self, key: &str) -> Option<&str> {
        if key.starts_with("key_") {
            self.keys.get(key).map(String::as_str)
        } else {
            self.values.get(key).map(String::as_str)
        }
    }

    pub fn set_canonical(&mut self, key: &str, value: String) {
        if key.starts_with("key_") {
            self.keys.insert(key.to_string(), value);
        } else {
            self.values.insert(key.to_string(), value);
        }
    }
}

pub fn sync_profiles_dir(data_root: &Path) -> PathBuf {
    data_root.join("sync_profiles")
}

pub fn global_profile_path(data_root: &Path) -> PathBuf {
    sync_profiles_dir(data_root).join("default.toml")
}

pub fn global_servers_path(data_root: &Path) -> PathBuf {
    sync_profiles_dir(data_root).join("servers.dat")
}

pub fn global_lock_path(data_root: &Path) -> PathBuf {
    sync_profiles_dir(data_root).join("default.lock")
}

pub fn instance_baseline_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(".deostone").join("sync_baseline.json")
}

/// Exclusive advisory file lock guard for `sync_profiles/default.lock`.
pub struct SyncLockGuard {
    _file: File,
}

impl SyncLockGuard {
    pub fn acquire(data_root: &Path) -> Result<Self> {
        let dir = sync_profiles_dir(data_root);
        fs::create_dir_all(&dir).map_err(|e| {
            LaunchError::io(format!("failed to create {}", dir.display()), e)
        })?;
        let lock_path = global_lock_path(data_root);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| {
                LaunchError::io(format!("failed to open lock {}", lock_path.display()), e)
            })?;
        lock_file_exclusive(&file)?;
        Ok(Self { _file: file })
    }
}

impl Drop for SyncLockGuard {
    fn drop(&mut self) {
        let _ = unlock_file(&self._file);
    }
}

#[cfg(windows)]
fn lock_file_exclusive(file: &File) -> Result<()> {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut std::ffi::c_void,
    }

    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;

    unsafe extern "system" {
        fn LockFileEx(
            h_file: *mut std::ffi::c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_number_of_bytes_to_lock_low: u32,
            n_number_of_bytes_to_lock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }

    let mut ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle().cast(),
            LOCKFILE_EXCLUSIVE_LOCK,
            0,
            u32::MAX,
            u32::MAX,
            &mut ov,
        )
    };
    if ok == 0 {
        return Err(LaunchError::io(
            "failed to acquire exclusive advisory sync lock",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn unlock_file(file: &File) -> Result<()> {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut std::ffi::c_void,
    }

    unsafe extern "system" {
        fn UnlockFileEx(
            h_file: *mut std::ffi::c_void,
            dw_reserved: u32,
            n_number_of_bytes_to_unlock_low: u32,
            n_number_of_bytes_to_unlock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }

    let mut ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    unsafe {
        UnlockFileEx(
            file.as_raw_handle().cast(),
            0,
            u32::MAX,
            u32::MAX,
            &mut ov,
        );
    }
    Ok(())
}

#[cfg(unix)]
fn lock_file_exclusive(file: &File) -> Result<()> {
    use std::os::unix::io::AsRawFd;
    const LOCK_EX: i32 = 2;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    if unsafe { flock(file.as_raw_fd(), LOCK_EX) } != 0 {
        return Err(LaunchError::io(
            "failed to acquire exclusive advisory sync lock",
            std::io::Error::last_os_error(),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn unlock_file(file: &File) -> Result<()> {
    use std::os::unix::io::AsRawFd;
    const LOCK_UN: i32 = 8;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    unsafe {
        flock(file.as_raw_fd(), LOCK_UN);
    }
    Ok(())
}

/// Writes a text file atomically via `.tmp`, backing up any existing file to `.bak` first.
pub fn write_text_atomic_with_bak(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create {}", parent.display()), e)
        })?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp"));
    let bak_path = path.with_file_name(format!("{file_name}.bak"));

    fs::write(&tmp_path, content)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp_path.display()), e))?;

    if path.exists() {
        let _ = fs::copy(path, &bak_path);
        let _ = fs::remove_file(path);
    }

    fs::rename(&tmp_path, path)
        .map_err(|e| LaunchError::io(format!("failed to replace {}", path.display()), e))?;
    Ok(())
}

pub fn load_global_profile(data_root: &Path) -> GlobalSyncProfile {
    let path = global_profile_path(data_root);
    let Ok(content) = fs::read_to_string(&path) else {
        return GlobalSyncProfile::new();
    };
    GlobalSyncProfile::from_toml_str(&content)
}

pub fn save_global_profile(data_root: &Path, profile: &GlobalSyncProfile) -> Result<()> {
    let path = global_profile_path(data_root);
    write_text_atomic_with_bak(&path, &profile.to_toml_string())
}

pub fn load_instance_baseline(instance_dir: &Path) -> InstanceSyncBaseline {
    let path = instance_baseline_path(instance_dir);
    let Ok(bytes) = fs::read(&path) else {
        return InstanceSyncBaseline::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_instance_baseline(
    instance_dir: &Path,
    baseline: &InstanceSyncBaseline,
) -> Result<()> {
    let path = instance_baseline_path(instance_dir);
    let json = serde_json::to_string_pretty(baseline)
        .map_err(|e| LaunchError::json("failed to serialize sync_baseline.json", e))?;
    write_text_atomic_with_bak(&path, &json)
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ============================================================================
// Reset Protection Core Vanilla Defaults
// ============================================================================

/// Returns the canonical vanilla default for core reset-detection keys.
fn vanilla_default_for_core_key(key: &str) -> Option<&'static str> {
    match key {
        "fov" => Some("70"),
        "mouseSensitivity" => Some("0.5"),
        "soundCategory_master" => Some("1.0"),
        "key_key.forward" => Some("key.keyboard.w"),
        "key_key.back" => Some("key.keyboard.s"),
        "key_key.left" => Some("key.keyboard.a"),
        "key_key.right" => Some("key.keyboard.d"),
        "key_key.jump" => Some("key.keyboard.space"),
        "key_key.sneak" => Some("key.keyboard.left.shift"),
        "key_key.sprint" => Some("key.keyboard.left.control"),
        "key_key.inventory" => Some("key.keyboard.e"),
        "key_key.drop" => Some("key.keyboard.q"),
        "key_key.attack" => Some("key.mouse.left"),
        "key_key.use" => Some("key.mouse.right"),
        "key_key.chat" => Some("key.keyboard.t"),
        "key_key.playerlist" => Some("key.keyboard.tab"),
        "key_key.togglePerspective" => Some("key.keyboard.f5"),
        _ => None,
    }
}

fn values_equal_canonical(key: &str, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    // Numeric equivalence (e.g. "0.5" vs "0.50000000", "1.0" vs "1")
    if matches!(key, "fov" | "mouseSensitivity" | "soundCategory_master") {
        if let (Ok(fa), Ok(fb)) = (a.parse::<f64>(), b.parse::<f64>()) {
            return (fa - fb).abs() < 1e-4;
        }
    }
    false
}

/// Detects whether `>= 4` previously customized core keys simultaneously reverted to vanilla defaults.
pub fn detect_mass_vanilla_reset(
    baseline: &InstanceSyncBaseline,
    local_canonical: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut reverted = Vec::new();
    for (key, local_val) in local_canonical {
        let Some(vanilla_def) = vanilla_default_for_core_key(key) else {
            continue;
        };
        let Some(base_val) = baseline.get_canonical(key) else {
            continue;
        };
        if !values_equal_canonical(key, base_val, vanilla_def)
            && values_equal_canonical(key, local_val, vanilla_def)
        {
            reverted.push(key.clone());
        }
    }
    reverted
}

// ============================================================================
// 3-Way Merge Transactions (Pre-Launch Pull, Post-Exit Push, Seed)
// ============================================================================

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncPullReport {
    pub pulled_keys: usize,
    pub conflicts_preserved: usize,
    pub servers_merged: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncPushOutcome {
    Pushed {
        pushed_keys: usize,
        servers_merged: usize,
    },
    SkippedDisabled,
    AbortedNonZeroExit(i32),
    AbortedUncleanStart,
    AbortedResetDetected {
        reverted_keys: Vec<String>,
    },
}

/// Reads an instance's `options.txt` into canonical syncable key->value map (filtered by category).
fn read_local_canonical_options(
    instance_dir: &Path,
    mc_version: &str,
    cfg: &SettingsSyncConfig,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let raw_kv = read_options_kv(instance_dir);
    let mut canonical = BTreeMap::new();
    for (k, v) in &raw_kv {
        let tier = classify_options_key(k);
        let cat = match tier {
            SyncTier::SafeDirect(c) | SyncTier::VersionAdapted(c) => c,
            SyncTier::PerInstanceOnly | SyncTier::Ephemeral => continue,
        };
        if !category_enabled(cfg, cat) {
            continue;
        }
        if let Some(canon) = canonicalize_option(k, v, mc_version) {
            canonical.insert(k.clone(), canon);
        }
    }
    (raw_kv, canonical)
}

/// **Pre-Launch Pull**: acquires `default.lock`, performs a 3-way merge of Global Profile
/// into `<instance>/options.txt` (preserving local edits & conflicts), updates baseline,
/// and optionally merges `servers.dat` if `cfg.sync_servers` is enabled.
pub fn pre_launch_pull_sync(
    data_root: &Path,
    instance_dir: &Path,
    mc_version: &str,
    cfg: &SettingsSyncConfig,
    instance_sync_opt_out: bool,
) -> Result<SyncPullReport> {
    if instance_sync_opt_out || (!cfg.any_options_enabled() && !cfg.sync_servers) {
        return Ok(SyncPullReport::default());
    }

    let _lock = SyncLockGuard::acquire(data_root)?;
    let mut report = SyncPullReport::default();

    if cfg.any_options_enabled() {
        let profile = load_global_profile(data_root);
        let mut baseline = load_instance_baseline(instance_dir);
        let (_raw_kv, local_canon) = read_local_canonical_options(instance_dir, mc_version, cfg);

        let mut all_keys: BTreeSet<String> = BTreeSet::new();
        for k in profile.values.keys().chain(profile.keys.keys()) {
            all_keys.insert(k.clone());
        }
        for k in local_canon.keys() {
            all_keys.insert(k.clone());
        }

        let mut updates_for_file: BTreeMap<String, String> = BTreeMap::new();

        for key in all_keys {
            if baseline.pinned_keys.contains(&key) {
                continue;
            }
            let tier = classify_options_key(&key);
            let cat = match tier {
                SyncTier::SafeDirect(c) | SyncTier::VersionAdapted(c) => c,
                SyncTier::PerInstanceOnly | SyncTier::Ephemeral => continue,
            };
            if !category_enabled(cfg, cat) {
                continue;
            }

            let base_val = baseline.get_canonical(&key).map(str::to_string);
            let local_val = local_canon.get(&key).cloned();
            let global_val = profile.get_canonical(&key).map(str::to_string);
            let source_era = profile.key_eras.get(&key).copied();

            match (base_val, local_val, global_val) {
                // Both have a baseline: true 3-way merge
                (Some(base), Some(local), Some(global)) => {
                    let local_changed = !values_equal_canonical(&key, &local, &base);
                    let global_changed = !values_equal_canonical(&key, &global, &base);
                    if global_changed && !local_changed {
                        if let Some(formatted) =
                            format_option_for_version(&key, &global, source_era, mc_version)
                        {
                            updates_for_file.insert(key.clone(), formatted);
                            baseline.set_canonical(&key, global);
                            report.pulled_keys += 1;
                        }
                    } else if global_changed && local_changed
                        && !values_equal_canonical(&key, &local, &global)
                    {
                        // Conflict: preserve local edit
                        report.conflicts_preserved += 1;
                    } else {
                        baseline.set_canonical(&key, local);
                    }
                }
                // Baseline exists, local missing, global exists -> pull global
                (Some(_), None, Some(global)) => {
                    if let Some(formatted) =
                        format_option_for_version(&key, &global, source_era, mc_version)
                    {
                        updates_for_file.insert(key.clone(), formatted);
                        baseline.set_canonical(&key, global);
                        report.pulled_keys += 1;
                    }
                }
                // No baseline yet (first sync for this instance):
                // If local is missing, pull global. If local exists, pull global only if global exists
                // and local wasn't already explicitly different? Wait: on fresh instance, local may
                // have vanilla defaults or no options.txt; if global exists & local missing -> pull.
                // If both exist on first sync -> preserve local & record baseline to avoid clobbering.
                (None, None, Some(global)) => {
                    if let Some(formatted) =
                        format_option_for_version(&key, &global, source_era, mc_version)
                    {
                        updates_for_file.insert(key.clone(), formatted);
                        baseline.set_canonical(&key, global);
                        report.pulled_keys += 1;
                    }
                }
                (None, Some(local), Some(global)) => {
                    if values_equal_canonical(&key, &local, &global) {
                        baseline.set_canonical(&key, local);
                    } else {
                        // First sync conflict: preserve local and record local as baseline
                        baseline.set_canonical(&key, local);
                        report.conflicts_preserved += 1;
                    }
                }
                (_, Some(local), None) => {
                    baseline.set_canonical(&key, local);
                }
                _ => {}
            }
        }

        if !updates_for_file.is_empty() {
            let options_path = instance_dir.join("options.txt");
            let existing = fs::read_to_string(&options_path).unwrap_or_default();
            let merged = merge_colon_kv_content(&existing, &updates_for_file);
            write_text_atomic_with_bak(&options_path, &merged)?;
        }

        baseline.mc_version = mc_version.to_string();
        baseline.updated_at = unix_now_secs();
        save_instance_baseline(instance_dir, &baseline)?;
    }

    // Optional servers.dat pull (only when enabled AND global servers.dat is non-empty)
    if cfg.sync_servers {
        let global_path = global_servers_path(data_root);
        let global_servers = read_servers_dat(&global_path)?;
        if !global_servers.is_empty() {
            let local_path = instance_dir.join("servers.dat");
            let local_servers = read_servers_dat(&local_path)?;
            let merged = merge_server_lists(&local_servers, &global_servers);
            if merged.len() != local_servers.len() || merged != local_servers {
                write_servers_dat_atomic(&local_path, &merged)?;
                report.servers_merged = merged.len();
            }
        }
    }

    Ok(report)
}

/// **Post-Exit Push**: acquires `default.lock`, enforces Reset Protection, pushes locally
/// changed canonical keys to `sync_profiles/default.toml` (never deleting absent modded
/// `key_*` entries), updates baseline, and optionally merges `servers.dat` back to global.
pub fn post_exit_push_sync(
    data_root: &Path,
    instance_dir: &Path,
    mc_version: &str,
    exit_code: i32,
    cfg: &SettingsSyncConfig,
    instance_sync_opt_out: bool,
) -> Result<SyncPushOutcome> {
    if instance_sync_opt_out || (!cfg.any_options_enabled() && !cfg.sync_servers) {
        return Ok(SyncPushOutcome::SkippedDisabled);
    }
    if exit_code != 0 {
        return Ok(SyncPushOutcome::AbortedNonZeroExit(exit_code));
    }

    let _lock = SyncLockGuard::acquire(data_root)?;
    let mut pushed_keys = 0usize;
    let mut servers_merged = 0usize;

    if cfg.any_options_enabled() {
        let (raw_kv, local_canon) = read_local_canonical_options(instance_dir, mc_version, cfg);

        // Reset Protection #1: abort if startedCleanly:false
        if raw_kv
            .get("startedCleanly")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("false"))
        {
            return Ok(SyncPushOutcome::AbortedUncleanStart);
        }

        let mut baseline = load_instance_baseline(instance_dir);

        // Reset Protection #2: abort if >= 4 customized core keys reverted to vanilla defaults
        let reverted = detect_mass_vanilla_reset(&baseline, &local_canon);
        if reverted.len() >= 4 {
            return Ok(SyncPushOutcome::AbortedResetDetected {
                reverted_keys: reverted,
            });
        }

        let mut profile = load_global_profile(data_root);
        let era = InputEra::for_mc_version(mc_version);

        for (key, local_val) in &local_canon {
            if baseline.pinned_keys.contains(key) {
                continue;
            }
            // Do not overwrite an existing cross-era raw numeric key token
            if key.starts_with("key_") && is_raw_numeric_key_token(local_val) {
                if let Some(existing_era) = profile.key_eras.get(key) {
                    if *existing_era != era {
                        continue;
                    }
                }
            }

            let base_val = baseline.get_canonical(key);
            let changed = match base_val {
                Some(b) => !values_equal_canonical(key, local_val, b),
                None => {
                    // First push: only push if global doesn't have it yet, or if global is empty
                    profile.get_canonical(key).is_none()
                }
            };

            if changed {
                profile.set_canonical(key, local_val.clone(), era);
                pushed_keys += 1;
            }
            baseline.set_canonical(key, local_val.clone());
        }

        // Note: absent modded `key_*` keys in `local_canon` are intentionally NEVER deleted
        // from `profile.keys`.

        if pushed_keys > 0 {
            save_global_profile(data_root, &profile)?;
        }
        baseline.mc_version = mc_version.to_string();
        baseline.updated_at = unix_now_secs();
        save_instance_baseline(instance_dir, &baseline)?;
    }

    // Optional servers.dat push (only if local servers.dat is non-empty so blank instances never wipe)
    if cfg.sync_servers {
        let local_path = instance_dir.join("servers.dat");
        let local_servers = read_servers_dat(&local_path)?;
        if !local_servers.is_empty() {
            let global_path = global_servers_path(data_root);
            let global_servers = read_servers_dat(&global_path)?;
            let merged = merge_server_lists(&local_servers, &global_servers);
            if merged != global_servers {
                write_servers_dat_atomic(&global_path, &merged)?;
                servers_merged = merged.len();
            }
        }
    }

    Ok(SyncPushOutcome::Pushed {
        pushed_keys,
        servers_merged,
    })
}

/// Summary returned when seeding the Global Sync Profile from a chosen instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedSyncSummary {
    pub options_seeded: usize,
    pub keys_seeded: usize,
    pub servers_seeded: usize,
}

/// Seeds `sync_profiles/default.toml` (and `sync_profiles/servers.dat` when `include_servers`
/// is true and the instance has a non-empty `servers.dat`) from a user-selected instance.
pub fn seed_sync_from_instance(
    data_root: &Path,
    instance_dir: &Path,
    mc_version: &str,
    cfg: &SettingsSyncConfig,
    include_servers: bool,
) -> Result<SeedSyncSummary> {
    let _lock = SyncLockGuard::acquire(data_root)?;
    let mut summary = SeedSyncSummary::default();
    let (_raw_kv, local_canon) = read_local_canonical_options(instance_dir, mc_version, cfg);

    let mut profile = load_global_profile(data_root);
    let mut baseline = load_instance_baseline(instance_dir);
    let era = InputEra::for_mc_version(mc_version);

    for (key, val) in &local_canon {
        profile.set_canonical(key, val.clone(), era);
        baseline.set_canonical(key, val.clone());
        if key.starts_with("key_") {
            summary.keys_seeded += 1;
        } else {
            summary.options_seeded += 1;
        }
    }

    save_global_profile(data_root, &profile)?;
    baseline.mc_version = mc_version.to_string();
    baseline.updated_at = unix_now_secs();
    save_instance_baseline(instance_dir, &baseline)?;

    if include_servers {
        let local_servers = read_servers_dat(&instance_dir.join("servers.dat"))?;
        if !local_servers.is_empty() {
            let global_path = global_servers_path(data_root);
            let existing_global = read_servers_dat(&global_path)?;
            let merged = merge_server_lists(&local_servers, &existing_global);
            write_servers_dat_atomic(&global_path, &merged)?;
            summary.servers_seeded = merged.len();
        }
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "deostone-sync-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fov_float_and_degree_normalization_and_1_8_9_clamp() {
        // Normalized float inputs (40 * v + 70)
        assert!((parse_fov_to_canonical_degrees("0.0").unwrap() - 70.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("0.5").unwrap() - 90.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("1.0").unwrap() - 110.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("-1.0").unwrap() - 30.0).abs() < 1e-6);

        // Raw degree inputs
        assert!((parse_fov_to_canonical_degrees("90").unwrap() - 90.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("50.0").unwrap() - 50.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("140").unwrap() - 110.0).abs() < 1e-6);
        assert!((parse_fov_to_canonical_degrees("10").unwrap() - 30.0).abs() < 1e-6);

        // Emission: 1.8.9 clamps to 70..=110 and emits (deg - 70) / 40
        assert_eq!(format_fov_for_version(50.0, "1.8.9"), "0.0");
        assert_eq!(format_fov_for_version(90.0, "1.8.9"), "0.5");
        assert_eq!(format_fov_for_version(110.0, "1.8.9"), "1.0");

        // Modern allows 30..=110
        assert_eq!(format_fov_for_version(50.0, "26.4"), "-0.5");
        assert_eq!(format_fov_for_version(90.0, "26.4"), "0.5");
    }

    #[test]
    fn menu_blur_and_lang_version_adaptation() {
        assert_eq!(parse_menu_blur_to_canonical("0.5"), Some(5));
        assert_eq!(parse_menu_blur_to_canonical("7"), Some(7));

        assert_eq!(format_menu_blur_for_version(5, "1.8.9"), None);
        assert_eq!(
            format_menu_blur_for_version(5, "1.20.6").as_deref(),
            Some("0.5")
        );
        assert_eq!(
            format_menu_blur_for_version(5, "1.21.1").as_deref(),
            Some("5")
        );
        assert_eq!(
            format_menu_blur_for_version(5, "26.4").as_deref(),
            Some("5")
        );

        assert_eq!(normalize_lang_canonical("en_US"), "en_us");
        assert_eq!(format_lang_for_version("en_us", "1.8.9"), "en_US");
        assert_eq!(format_lang_for_version("en_us", "26.4"), "en_us");
    }

    #[test]
    fn lwjgl2_modern_key_translation_round_trip() {
        assert_eq!(
            parse_keybind_to_canonical("17", "1.8.9").as_deref(),
            Some("key.keyboard.w")
        );
        assert_eq!(
            parse_keybind_to_canonical("-100", "1.8.9").as_deref(),
            Some("key.mouse.left")
        );
        assert_eq!(
            parse_keybind_to_canonical("42", "1.8.9").as_deref(),
            Some("key.keyboard.left.shift")
        );
        assert_eq!(
            format_keybind_for_version("key.keyboard.w", None, "1.8.9").as_deref(),
            Some("17")
        );
        assert_eq!(
            format_keybind_for_version("key.mouse.left", None, "1.8.9").as_deref(),
            Some("-100")
        );
        assert_eq!(
            format_keybind_for_version("key.keyboard.w", None, "26.4").as_deref(),
            Some("key.keyboard.w")
        );
    }

    #[test]
    fn blocks_raw_numeric_key_tokens_across_26_3_sdl3_boundary() {
        assert!(!is_raw_numeric_key_token("key.keyboard.w"));
        assert!(!is_raw_numeric_key_token("key.keyboard.5"));
        assert!(is_raw_numeric_key_token("key.keyboard.161"));
        assert!(is_raw_numeric_key_token("key.keyboard.320"));
        assert!(is_raw_numeric_key_token("key.scancode.42"));

        // Same era allowed (26.2 -> 1.21.11, both PreSdl3; 26.3 -> 26.4, both Sdl3)
        assert_eq!(
            format_keybind_for_version("key.keyboard.161", Some(InputEra::PreSdl3), "26.2")
                .as_deref(),
            Some("key.keyboard.161")
        );
        assert_eq!(
            format_keybind_for_version("key.keyboard.161", Some(InputEra::Sdl3), "26.4")
                .as_deref(),
            Some("key.keyboard.161")
        );

        // Cross-era blocked (26.2 PreSdl3 -> 26.3 Sdl3, and 26.3 Sdl3 -> 26.2 PreSdl3)
        assert_eq!(
            format_keybind_for_version("key.keyboard.161", Some(InputEra::PreSdl3), "26.3"),
            None
        );
        assert_eq!(
            format_keybind_for_version("key.keyboard.161", Some(InputEra::Sdl3), "26.2"),
            None
        );
        // Never emitted into 1.8.9
        assert_eq!(
            format_keybind_for_version("key.keyboard.161", Some(InputEra::PreSdl3), "1.8.9"),
            None
        );
    }

    #[test]
    fn per_instance_and_ephemeral_keys_are_never_synced() {
        for key in [
            "preferredGraphicsBackend",
            "graphicsApiPreference",
            "graphicsApi",
            "renderDistance",
            "simulationDistance",
            "entityDistanceScaling",
            "maxFps",
            "enableVsync",
            "graphicsMode",
            "fancyGraphics",
            "improvedTransparency",
            "mipmapLevels",
            "particles",
            "fullscreen",
            "overrideWidth",
            "overrideHeight",
            "soundDevice",
            "syncChunkWrites",
            "rawMouseInput",
        ] {
            assert_eq!(
                classify_options_key(key),
                SyncTier::PerInstanceOnly,
                "{key} must be PerInstanceOnly"
            );
        }
        for key in [
            "version",
            "startedCleanly",
            "tutorialStep",
            "lastServer",
            "joinedFirstServer",
            "resourcePacks",
            "incompatibleResourcePacks",
        ] {
            assert_eq!(
                classify_options_key(key),
                SyncTier::Ephemeral,
                "{key} must be Ephemeral"
            );
        }
    }

    #[test]
    fn three_way_merge_preserves_conflicts_and_modded_keybinds() {
        let root = temp_dir("3way");
        let inst_a = root.join("inst-a");
        let inst_b = root.join("inst-b");
        fs::create_dir_all(&inst_a).unwrap();
        fs::create_dir_all(&inst_b).unwrap();

        let cfg = SettingsSyncConfig::default();

        // Instance A has custom FOV, sensitivity, and a modded keybind
        fs::write(
            inst_a.join("options.txt"),
            "fov:0.5\nmouseSensitivity:0.65\nkey_key.mod.zoom:key.keyboard.c\nrenderDistance:16\n",
        )
        .unwrap();

        // Seed global from Instance A
        seed_sync_from_instance(&root, &inst_a, "26.4", &cfg, false).unwrap();

        // Instance B starts empty -> pre-launch pull applies A's settings (and not renderDistance)
        let pull_b = pre_launch_pull_sync(&root, &inst_b, "26.4", &cfg, false).unwrap();
        assert!(pull_b.pulled_keys >= 3);
        let b_kv = read_options_kv(&inst_b);
        assert_eq!(b_kv.get("fov").map(String::as_str), Some("0.5"));
        assert_eq!(b_kv.get("mouseSensitivity").map(String::as_str), Some("0.65"));
        assert_eq!(
            b_kv.get("key_key.mod.zoom").map(String::as_str),
            Some("key.keyboard.c")
        );
        assert!(!b_kv.contains_key("renderDistance"));

        // Now BOTH A and B edit mouseSensitivity differently (conflict)
        // First A pushes mouseSensitivity:0.80 to global
        fs::write(
            inst_a.join("options.txt"),
            "fov:0.5\nmouseSensitivity:0.80\nkey_key.mod.zoom:key.keyboard.c\nstartedCleanly:true\n",
        )
        .unwrap();
        let push_a = post_exit_push_sync(&root, &inst_a, "26.4", 0, &cfg, false).unwrap();
        assert!(matches!(push_a, SyncPushOutcome::Pushed { pushed_keys: 1, .. }));

        // Meanwhile B locally edited mouseSensitivity to 0.40 and does NOT have the modded keybind
        fs::write(
            inst_b.join("options.txt"),
            "fov:0.5\nmouseSensitivity:0.40\nstartedCleanly:true\n",
        )
        .unwrap();

        // Pre-launch pull on B detects conflict and preserves B's local 0.40!
        let pull_conflict = pre_launch_pull_sync(&root, &inst_b, "26.4", &cfg, false).unwrap();
        assert_eq!(pull_conflict.conflicts_preserved, 1);
        let b_kv2 = read_options_kv(&inst_b);
        assert_eq!(b_kv2.get("mouseSensitivity").map(String::as_str), Some("0.40"));

        // Pushing from lighter instance B must NOT delete A's modded keybind from global profile
        let _ = post_exit_push_sync(&root, &inst_b, "26.4", 0, &cfg, false).unwrap();
        let profile = load_global_profile(&root);
        assert_eq!(
            profile.keys.get("key_key.mod.zoom").map(String::as_str),
            Some("key.keyboard.c")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_protection_aborts_on_unclean_start_nonzero_exit_and_mass_reset() {
        let root = temp_dir("reset-guard");
        let inst = root.join("inst");
        fs::create_dir_all(&inst).unwrap();
        let cfg = SettingsSyncConfig::default();

        // Seed customized core keys
        fs::write(
            inst.join("options.txt"),
            concat!(
                "fov:0.75\n",
                "mouseSensitivity:0.35\n",
                "soundCategory_master:0.4\n",
                "key_key.sprint:key.keyboard.r\n",
                "key_key.drop:key.keyboard.g\n",
                "startedCleanly:true\n",
            ),
        )
        .unwrap();
        seed_sync_from_instance(&root, &inst, "26.4", &cfg, false).unwrap();

        // 1) Non-zero exit aborts push
        let res_nz = post_exit_push_sync(&root, &inst, "26.4", 1, &cfg, false).unwrap();
        assert_eq!(res_nz, SyncPushOutcome::AbortedNonZeroExit(1));

        // 2) startedCleanly:false aborts push
        fs::write(
            inst.join("options.txt"),
            "fov:0.0\nstartedCleanly:false\n",
        )
        .unwrap();
        let res_unclean = post_exit_push_sync(&root, &inst, "26.4", 0, &cfg, false).unwrap();
        assert_eq!(res_unclean, SyncPushOutcome::AbortedUncleanStart);

        // 3) >= 4 previously customized core keys reverting to vanilla defaults aborts push
        fs::write(
            inst.join("options.txt"),
            concat!(
                "fov:0.0\n",
                "mouseSensitivity:0.5\n",
                "soundCategory_master:1.0\n",
                "key_key.sprint:key.keyboard.left.control\n",
                "key_key.drop:key.keyboard.q\n",
                "startedCleanly:true\n",
            ),
        )
        .unwrap();
        let res_reset = post_exit_push_sync(&root, &inst, "26.4", 0, &cfg, false).unwrap();
        match res_reset {
            SyncPushOutcome::AbortedResetDetected { reverted_keys } => {
                assert!(reverted_keys.len() >= 4);
            }
            other => panic!("expected AbortedResetDetected, got {other:?}"),
        }

        // Verify global profile still retains the user's customized values
        let profile = load_global_profile(&root);
        assert_eq!(profile.values.get("fov").map(String::as_str), Some("100"));
        assert_eq!(
            profile.values.get("mouseSensitivity").map(String::as_str),
            Some("0.35")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
