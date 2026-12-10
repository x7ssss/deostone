use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const MOJANG_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Offline fallback quick-pick versions for the New Instance modal when neither
/// Mojang's live manifest nor a cached copy is available.
pub const FALLBACK_QUICK_PICK_VERSIONS: [&str; 4] = ["26.4", "26.3", "1.21.11", "1.8.9"];

/// Extracts `(major, minor)` numeric segments from a Minecraft release ID (e.g. `"26.4"` -> `(26, 4)`,
/// `"1.21.11"` -> `(1, 21)`).
fn parse_major_minor(version: &str) -> Option<(u32, u32)> {
    let core = version.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

/// Computes the 4 smart evergreen quick-pick version pills from Mojang's `version_manifest_v2.json`:
/// `[<latest.release>, <previous major/minor or "26.3">, "1.21.11", "1.8.9"]` (deduplicated).
pub fn build_quick_pick_versions(manifest: &VersionManifestV2) -> Vec<String> {
    let mut picks: Vec<String> = Vec::with_capacity(4);
    let push_unique = |list: &mut Vec<String>, ver: &str| {
        let trimmed = ver.trim();
        if !trimmed.is_empty() && !list.iter().any(|existing| existing == trimmed) {
            list.push(trimmed.to_string());
        }
    };

    let latest = manifest.latest.release.trim();
    if !latest.is_empty() {
        push_unique(&mut picks, latest);
    }

    let latest_mm = parse_major_minor(latest);
    let prev_release = manifest
        .versions
        .iter()
        .filter(|v| v.kind == "release")
        .map(|v| v.id.trim())
        .find(|id| {
            !id.is_empty()
                && *id != latest
                && *id != "1.21.11"
                && *id != "1.8.9"
                && match (latest_mm, parse_major_minor(id)) {
                    (Some(lmm), Some(imm)) => imm != lmm,
                    _ => true,
                }
        });

    if let Some(prev) = prev_release {
        push_unique(&mut picks, prev);
    } else {
        push_unique(&mut picks, "26.3");
    }

    push_unique(&mut picks, "1.21.11");
    push_unique(&mut picks, "1.8.9");

    // Backfill from fallback list if any edge-case manifest yielded fewer than 4 unique entries.
    for fallback in FALLBACK_QUICK_PICK_VERSIONS {
        if picks.len() >= 4 {
            break;
        }
        push_unique(&mut picks, fallback);
    }
    picks.truncate(4);
    picks
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifestV2 {
    pub latest: LatestVersions,
    pub versions: Vec<ManifestVersionEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManifestVersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    pub id: String,
    pub main_class: String,
    pub minecraft_arguments: Option<String>,
    pub arguments: Option<ModernArguments>,
    #[serde(default)]
    pub java_version: Option<JavaVersionSpec>,
    pub asset_index: AssetIndexRef,
    pub assets: Option<String>,
    pub downloads: VersionDownloads,
    pub libraries: Vec<Library>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionSpec {
    pub component: Option<String>,
    pub major_version: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ModernArguments {
    #[serde(default)]
    pub game: Vec<serde_json::Value>,
    #[serde(default)]
    pub jvm: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: Option<u64>,
    pub total_size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionDownloads {
    pub client: DownloadArtifact,
    #[serde(default)]
    pub client_mappings: Option<DownloadArtifact>,
    #[serde(default)]
    pub server: Option<DownloadArtifact>,
    #[serde(default)]
    pub server_mappings: Option<DownloadArtifact>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DownloadArtifact {
    pub path: Option<String>,
    pub sha1: String,
    pub size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub url: Option<String>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<BTreeMap<String, String>>,
    pub extract: Option<ExtractSpec>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryDownloads {
    pub artifact: Option<DownloadArtifact>,
    #[serde(default)]
    pub classifiers: BTreeMap<String, DownloadArtifact>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<BTreeMap<String, bool>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ExtractSpec {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetIndexJson {
    pub objects: BTreeMap<String, AssetObject>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

/// Returns Mojang's OS identifier for the current compilation target.
pub fn current_mojang_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// Returns Mojang's `${arch}` placeholder value (`"64"` or `"32"`).
pub fn current_mojang_arch_bits() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    }
}

/// Returns Mojang's `os.arch` string for rules if present.
pub fn current_mojang_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "unknown"
    }
}

/// Evaluates Mojang `rules` against the given OS and arch.
pub fn rules_allow(rules: Option<&[Rule]>, os_name: &str, arch_name: &str) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    if rules.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in rules {
        // Feature-gated rules (e.g. is_demo_user, has_custom_resolution) do not apply here.
        if rule.features.as_ref().is_some_and(|f| !f.is_empty()) {
            continue;
        }
        let matches = match &rule.os {
            None => true,
            Some(os_rule) => {
                let os_ok = os_rule
                    .name
                    .as_deref()
                    .is_none_or(|n| os_matches(n, os_name));
                let arch_ok = os_rule
                    .arch
                    .as_deref()
                    .is_none_or(|a| a.eq_ignore_ascii_case(arch_name));
                os_ok && arch_ok
            }
        };
        if matches {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

fn os_matches(rule_os: &str, current_os: &str) -> bool {
    if rule_os.eq_ignore_ascii_case(current_os) {
        return true;
    }
    matches!(
        (rule_os.to_ascii_lowercase().as_str(), current_os),
        ("macos", "osx") | ("osx", "macos")
    )
}

/// Resolves the native classifier key for a library on the current OS, expanding `${arch}`.
pub fn resolve_native_classifier(lib: &Library, os_name: &str, arch_bits: &str) -> Option<String> {
    let natives = lib.natives.as_ref()?;
    let raw = natives.get(os_name).or_else(|| {
        if os_name == "osx" {
            natives.get("macos")
        } else if os_name == "macos" {
            natives.get("osx")
        } else {
            None
        }
    })?;
    Some(raw.replace("${arch}", arch_bits))
}

/// Converts a Maven coordinate (`group:artifact:version[:classifier]`) into a relative path.
pub fn maven_coord_to_path(coord: &str, classifier: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = coord.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let cls = classifier.or_else(|| parts.get(3).copied());
    let filename = match cls {
        Some(c) if !c.is_empty() => format!("{artifact}-{version}-{c}.jar"),
        _ => format!("{artifact}-{version}.jar"),
    };
    Some(format!("{group}/{artifact}/{version}/{filename}"))
}

/// Placeholder values for modern Mojang `arguments.jvm` entries.
#[derive(Debug, Clone)]
pub struct JvmArgContext<'a> {
    pub natives_directory: &'a Path,
    pub launcher_name: &'a str,
    pub launcher_version: &'a str,
    pub classpath: &'a str,
    pub classpath_separator: &'a str,
    pub library_directory: &'a Path,
    pub version_name: &'a str,
}

/// Placeholder values for Mojang `minecraftArguments` / `arguments.game` entries.
#[derive(Clone)]
pub struct GameArgContext<'a> {
    pub username: &'a str,
    pub version_name: &'a str,
    pub game_directory: &'a Path,
    pub assets_root: &'a Path,
    pub assets_index_name: &'a str,
    pub auth_uuid: &'a str,
    pub auth_access_token: &'a str,
    pub user_type: &'a str,
    pub version_type: &'a str,
}

impl std::fmt::Debug for GameArgContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameArgContext")
            .field("username", &self.username)
            .field("version_name", &self.version_name)
            .field("game_directory", &self.game_directory)
            .field("assets_root", &self.assets_root)
            .field("assets_index_name", &self.assets_index_name)
            .field("auth_uuid", &self.auth_uuid)
            .field("auth_access_token", &"[REDACTED]")
            .field("user_type", &self.user_type)
            .field("version_type", &self.version_type)
            .finish()
    }
}

/// Evaluates an array of Mojang argument items (strings or `{ rules, value }` objects)
/// against `os_name` and `arch_name`, flattening allowed values into strings.
pub fn evaluate_modern_arguments(
    items: &[serde_json::Value],
    os_name: &str,
    arch_name: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if let Some(s) = item.as_str() {
            out.push(s.to_string());
            continue;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let rules: Option<Vec<Rule>> = obj
            .get("rules")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if !rules_allow(rules.as_deref(), os_name, arch_name) {
            continue;
        }
        let Some(value) = obj.get("value") else {
            continue;
        };
        if let Some(s) = value.as_str() {
            out.push(s.to_string());
        } else if let Some(arr) = value.as_array() {
            for elem in arr {
                if let Some(s) = elem.as_str() {
                    out.push(s.to_string());
                }
            }
        }
    }
    out
}

/// Substitutes `${...}` placeholders inside a JVM argument token.
pub fn substitute_jvm_placeholders(token: &str, ctx: &JvmArgContext<'_>) -> String {
    token
        .replace("${natives_directory}", &ctx.natives_directory.to_string_lossy())
        .replace("${launcher_name}", ctx.launcher_name)
        .replace("${launcher_version}", ctx.launcher_version)
        .replace("${classpath}", ctx.classpath)
        .replace("${classpath_separator}", ctx.classpath_separator)
        .replace("${library_directory}", &ctx.library_directory.to_string_lossy())
        .replace("${version_name}", ctx.version_name)
}

/// Substitutes `${...}` placeholders inside a game argument token.
pub fn substitute_game_placeholders(token: &str, ctx: &GameArgContext<'_>) -> String {
    token
        .replace("${auth_player_name}", ctx.username)
        .replace("${version_name}", ctx.version_name)
        .replace("${game_directory}", &ctx.game_directory.to_string_lossy())
        .replace("${assets_root}", &ctx.assets_root.to_string_lossy())
        .replace("${assets_index_name}", ctx.assets_index_name)
        .replace("${auth_uuid}", ctx.auth_uuid)
        .replace("${auth_access_token}", ctx.auth_access_token)
        .replace("${user_properties}", "{}")
        .replace("${user_type}", ctx.user_type)
        .replace("${version_type}", ctx.version_type)
        .replace("${clientid}", "0")
        .replace("${auth_xuid}", "0")
}
