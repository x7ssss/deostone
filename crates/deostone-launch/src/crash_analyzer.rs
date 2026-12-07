use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{LaunchError, Result};

const MAX_LOG_TAIL_BYTES: u64 = 64 * 1024;
const MCLOGS_API_URL: &str = "https://api.mclo.gs/1/log";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrashKind {
    MissingModDependency { mod_id: String },
    OutOfMemory,
    GraphicsDriverCrash,
    MixinConflict { mod_id: Option<String> },
    WrongJavaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashDiagnosis {
    pub kind: CrashKind,
    pub summary: String,
    pub suggestion: String,
}

impl CrashDiagnosis {
    /// Formats a concise 1-line plain-English diagnosis for the GUI crash banner.
    pub fn one_line(&self) -> String {
        format!("{} — {}", self.summary, self.suggestion)
    }
}

/// Scans `deostone-latest.log` (tail) and the newest file in `<instance>/crash-reports/`
/// for known failure patterns.
pub fn analyze_crash_logs(
    log_file: Option<&Path>,
    instance_dir: Option<&Path>,
) -> Option<CrashDiagnosis> {
    if let Some(inst_dir) = instance_dir {
        if let Some(crash_report) = newest_crash_report(&inst_dir.join("crash-reports")) {
            if let Some(tail) = read_tail_lossy(&crash_report, MAX_LOG_TAIL_BYTES) {
                if let Some(diag) = analyze_crash_text(&tail) {
                    return Some(diag);
                }
            }
        }
    }

    if let Some(log_path) = log_file {
        if let Some(tail) = read_tail_lossy(log_path, MAX_LOG_TAIL_BYTES) {
            if let Some(diag) = analyze_crash_text(&tail) {
                return Some(diag);
            }
        }
    }

    None
}

/// Analyzes raw log or crash-report text for common Minecraft / modloader failure patterns.
pub fn analyze_crash_text(text: &str) -> Option<CrashDiagnosis> {
    if text.contains("java.lang.OutOfMemoryError") || text.contains("OutOfMemoryError") {
        return Some(CrashDiagnosis {
            kind: CrashKind::OutOfMemory,
            summary: "Minecraft ran out of memory (OutOfMemoryError)".to_string(),
            suggestion: "Raise heap size or switch to G1GC in Settings.".to_string(),
        });
    }

    if text.contains("Unsupported class file major version") {
        return Some(CrashDiagnosis {
            kind: CrashKind::WrongJavaVersion,
            summary: "Incompatible Java version".to_string(),
            suggestion: "Let Deostone re-provision Temurin (clear custom Java path in Settings)."
                .to_string(),
        });
    }

    if let Some(mod_id) = extract_missing_dependency_mod(text) {
        return Some(CrashDiagnosis {
            kind: CrashKind::MissingModDependency {
                mod_id: mod_id.clone(),
            },
            summary: format!("Missing mod dependency '{mod_id}'"),
            suggestion: format!("Install '{mod_id}' in the Mods tab."),
        });
    }

    if text.contains("MixinApplyError") || text.contains("InvalidInjectionException") {
        let mod_id = extract_mixin_mod_id(text);
        let summary = match &mod_id {
            Some(id) => format!("Mixin conflict in mod '{id}'"),
            None => "Mixin conflict detected".to_string(),
        };
        let suggestion = match &mod_id {
            Some(id) => format!("Try updating or disabling '{id}' in the Mods tab."),
            None => "Disable recently added or conflicting mods in the Mods tab.".to_string(),
        };
        return Some(CrashDiagnosis {
            kind: CrashKind::MixinConflict { mod_id },
            summary,
            suggestion,
        });
    }

    if text.contains("VK_ERROR_DEVICE_LOST")
        || text.contains("BackendCreationException")
        || text.contains("Pixel format not accelerated")
    {
        return Some(CrashDiagnosis {
            kind: CrashKind::GraphicsDriverCrash,
            summary: "Graphics driver / Vulkan initialization failed".to_string(),
            suggestion: "Switch to OpenGL fallback in Manage Instance or update GPU drivers."
                .to_string(),
        });
    }

    None
}

fn extract_missing_dependency_mod(text: &str) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("requires any version of ") {
            let rest = &line[idx + "requires any version of ".len()..];
            if let Some(mod_id) = clean_mod_token(rest) {
                return Some(mod_id);
            }
        }
        if let Some(idx) = lower.find("requires version ") {
            let after = &lower[idx..];
            if let Some(of_idx) = after.find(" of ") {
                let rest = &line[idx + of_idx + " of ".len()..];
                if let Some(mod_id) = clean_mod_token(rest) {
                    return Some(mod_id);
                }
            }
        }
        if let Some(idx) = lower.find("install ") {
            if lower.contains("missing") || lower.contains("requires") {
                let rest = &line[idx + "install ".len()..];
                if let Some(mod_id) = clean_mod_token(rest) {
                    return Some(mod_id);
                }
            }
        }
    }
    None
}

fn extract_mixin_mod_id(text: &str) -> Option<String> {
    for line in text.lines() {
        if !(line.contains("MixinApplyError")
            || line.contains("InvalidInjectionException")
            || line.contains("mixins.json")
            || line.contains("from mod "))
        {
            continue;
        }

        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("from mod ") {
            let rest = &line[idx + "from mod ".len()..];
            if let Some(mod_id) = clean_mod_token(rest) {
                return Some(mod_id);
            }
        }

        if let Some(idx) = lower.find("in config [") {
            let rest = &line[idx + "in config [".len()..];
            if let Some(end) = rest.find(']') {
                if let Some(mod_id) = mod_id_from_mixin_config(&rest[..end]) {
                    return Some(mod_id);
                }
            }
        }

        if let Some(idx) = lower.find(".mixins.json") {
            let prefix = &line[..idx];
            let start = prefix
                .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                .map(|i| i + 1)
                .unwrap_or(0);
            let candidate = prefix[start..].trim();
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

fn mod_id_from_mixin_config(config_name: &str) -> Option<String> {
    let trimmed = config_name.trim();
    let stripped = trimmed
        .strip_suffix(".mixins.json")
        .or_else(|| trimmed.strip_suffix("-mixins.json"))
        .or_else(|| trimmed.strip_suffix(".mixin.json"))
        .or_else(|| trimmed.strip_suffix(".json"))
        .unwrap_or(trimmed);
    let stripped = stripped.strip_prefix("mixins.").unwrap_or(stripped);
    clean_mod_token(stripped)
}

fn clean_mod_token(raw: &str) -> Option<String> {
    let token = raw
        .split_whitespace()
        .next()?
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn newest_crash_report(crash_dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(crash_dir).ok()?;
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        match &newest {
            Some((best_time, _)) if modified <= *best_time => {}
            _ => newest = Some((modified, path)),
        }
    }
    newest.map(|(_, path)| path)
}

fn read_tail_lossy(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > max_bytes {
        file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[derive(Debug, Deserialize)]
struct MclogsResponse {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Redacts local OS user paths, session/access tokens, and IPv4 addresses from `raw_log`
/// and prepends a compact `hardware_header` for safe sharing on `mclo.gs`.
pub fn redact_log_for_sharing(raw_log: &str, hardware_header: &str) -> String {
    let mut out = String::with_capacity(hardware_header.len() + raw_log.len() + 32);
    let header = hardware_header.trim();
    if !header.is_empty() {
        out.push_str(header);
        out.push_str("\n\n");
    }

    for (idx, line) in raw_log.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let s1 = redact_user_paths(line);
        let s2 = redact_tokens(&s1);
        let s3 = redact_ipv4(&s2);
        out.push_str(&s3);
    }
    if raw_log.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Uploads redacted log content to `https://api.mclo.gs/1/log` and returns the shareable URL.
pub async fn upload_to_mclogs(content: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("deostone/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| LaunchError::Other(format!("failed to build HTTP client: {e}")))?;

    let resp = client
        .post(MCLOGS_API_URL)
        .form(&[("content", content)])
        .send()
        .await
        .map_err(|e| LaunchError::Other(format!("mclo.gs request failed: {e}")))?;

    let status = resp.status();
    let parsed: MclogsResponse = resp
        .json()
        .await
        .map_err(|e| LaunchError::Other(format!("invalid mclo.gs response ({status}): {e}")))?;

    if parsed.success {
        parsed
            .url
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| LaunchError::Other("mclo.gs returned success without URL".to_string()))
    } else {
        Err(LaunchError::Other(format!(
            "mclo.gs upload rejected ({status}): {}",
            parsed.error.unwrap_or_else(|| "unknown error".to_string())
        )))
    }
}

fn redact_user_paths(input: &str) -> String {
    let mut s = redact_path_prefix(input, ":\\users\\", true);
    s = redact_path_prefix(&s, ":/users/", true);
    s = redact_path_prefix(&s, "/home/", false);
    redact_path_prefix(&s, "/users/", false)
}

fn redact_path_prefix(input: &str, needle_lower: &str, has_drive_prefix: bool) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_idx) = lower[cursor..].find(needle_lower) {
        let match_start = cursor + rel_idx;
        if has_drive_prefix {
            let valid_drive = match_start >= 1
                && input.as_bytes()[match_start - 1].is_ascii_alphabetic()
                && (match_start == 1
                    || !input.as_bytes()[match_start - 2].is_ascii_alphanumeric());
            if !valid_drive {
                let advance = match_start + needle_lower.len();
                out.push_str(&input[cursor..advance]);
                cursor = advance;
                continue;
            }
        } else if match_start > 0 {
            let prev = input.as_bytes()[match_start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                let advance = match_start + needle_lower.len();
                out.push_str(&input[cursor..advance]);
                cursor = advance;
                continue;
            }
        }

        let after_prefix = match_start + needle_lower.len();
        let rest = &input[after_prefix..];
        let user_end_rel = rest
            .find(|c: char| c == '\\' || c == '/' || c.is_whitespace() || c == '"' || c == '\'')
            .unwrap_or(rest.len());

        out.push_str(&input[cursor..after_prefix]);
        if user_end_rel > 0 {
            out.push_str("<REDACTED>");
            cursor = after_prefix + user_end_rel;
        } else {
            cursor = after_prefix;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn redact_tokens(input: &str) -> String {
    let mut current = input.to_string();
    for marker in [
        "--accessToken ",
        "--accessToken=",
        "accessToken=",
        "access_token=",
        "\"accessToken\":\"",
        "\"access_token\":\"",
        "Session ID is token:",
        "Session ID is ",
        "Bearer ",
    ] {
        current = redact_after_marker(&current, marker);
    }
    current
}

fn redact_after_marker(input: &str, marker: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let marker_lower = marker.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_idx) = lower[cursor..].find(&marker_lower) {
        let start = cursor + rel_idx;
        let after = start + marker.len();
        out.push_str(&input[cursor..after]);

        let rest = &input[after..];
        let tok_end = rest
            .find(|c: char| {
                c.is_whitespace() || c == '"' || c == '\'' || c == ')' || c == ',' || c == '&'
            })
            .unwrap_or(rest.len());

        if tok_end > 0 {
            out.push_str("<REDACTED>");
            cursor = after + tok_end;
        } else {
            cursor = after;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn redact_ipv4(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'.');
            if prev_ok {
                if let Some(end) = match_ipv4_at(input, i) {
                    out.push_str("<REDACTED_IP>");
                    i = end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_ipv4_at(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut pos = start;
    for octet_idx in 0..4 {
        let dig_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let len = pos - dig_start;
        if len == 0 || len > 3 {
            return None;
        }
        let val: u16 = s[dig_start..pos].parse().ok()?;
        if val > 255 {
            return None;
        }
        if octet_idx < 3 {
            if pos >= bytes.len() || bytes[pos] != b'.' {
                return None;
            }
            pos += 1;
        }
    }
    if pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'.') {
        return None;
    }
    Some(pos)
}
