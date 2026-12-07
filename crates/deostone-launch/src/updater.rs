use std::time::Duration;

use serde::Deserialize;

pub const DEFAULT_GITHUB_REPO_SLUG: &str = "deostone/deostone";
pub const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseUpdateInfo {
    pub latest_version: String,
    pub tag_name: String,
    pub html_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubLatestRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Builds the GitHub REST API URL for the latest release of `repo_slug` (e.g. `owner/repo`).
pub fn github_latest_release_url(repo_slug: &str) -> String {
    let trimmed = repo_slug.trim().trim_matches('/');
    let slug = if trimmed.is_empty() {
        DEFAULT_GITHUB_REPO_SLUG
    } else {
        trimmed
    };
    format!("https://api.github.com/repos/{slug}/releases/latest")
}

/// Parses a version string like `v1.6.2` or `1.6.2-beta.1` into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, has_pre) = match trimmed.split_once(['-', '+']) {
        Some((c, suffix)) => (c, !suffix.is_empty() && !trimmed.contains('+')),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, has_pre))
}

/// Returns `true` if `latest_tag` represents a strictly newer version than `current_version`.
pub fn is_newer_version(latest_tag: &str, current_version: &str) -> bool {
    let Some((l_maj, l_min, l_pat, l_pre)) = parse_semver(latest_tag) else {
        return false;
    };
    let Some((c_maj, c_min, c_pat, c_pre)) = parse_semver(current_version) else {
        return false;
    };
    match (l_maj, l_min, l_pat).cmp(&(c_maj, c_min, c_pat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => c_pre && !l_pre,
    }
}

/// Queries GitHub Releases with a strict 3-second timeout and silently returns `None` on
/// offline/network/parse errors or when already up to date.
pub async fn check_github_release_update(
    repo_slug: &str,
    current_version: &str,
) -> Option<ReleaseUpdateInfo> {
    let client = reqwest::Client::builder()
        .timeout(UPDATE_CHECK_TIMEOUT)
        .user_agent(format!("deostone/{current_version}"))
        .build()
        .ok()?;

    let url = github_latest_release_url(repo_slug);
    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let release: GithubLatestRelease = resp.json().await.ok()?;
    if release.draft || release.prerelease {
        return None;
    }
    if !is_newer_version(&release.tag_name, current_version) {
        return None;
    }

    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    Some(ReleaseUpdateInfo {
        latest_version,
        tag_name: release.tag_name,
        html_url: release.html_url,
    })
}
