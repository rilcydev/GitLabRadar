//! Release-based update check.
//!
//! Ported from `src/main/services/updateCheck.ts` (and the fetching part of
//! `updateChecker.ts`): best-effort, never errors — a failed fetch, a missing
//! tag, or an up-to-date app all resolve to `None`, so the caller never has
//! to guard.

use serde::Deserialize;

use crate::models::UpdateInfo;

/// GitHub `owner/repo` slug of the upstream project — the single source for
/// every production path that names the repo (`install.sh` keeps its own
/// `REPO` var, already this value). The original `Tourniercy` owner only
/// 301-redirects; polling the old slug would silently die if that name is
/// ever reclaimed.
pub const GITHUB_REPO: &str = "rilcydev/GitLabRadar";

/// Latest-release endpoint for [`GITHUB_REPO`].
fn releases_latest_url() -> String {
    format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest")
}

/// Minimal shape of the GitHub "latest release" API response we rely on.
/// Internal wire struct; the user-facing `UpdateInfo` lives in [`crate::models`].
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: Option<String>,
    pub html_url: Option<String>,
}

fn parts(version: &str) -> Vec<u64> {
    version
        .strip_prefix('v')
        .unwrap_or(version)
        .split('.')
        .map(|n| n.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Numeric semver-ish comparison: is `latest` strictly newer than `current`?
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let a = parts(latest);
    let b = parts(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Best-effort update check: resolves the injected fetch and returns
/// [`UpdateInfo`] only when the release tag is strictly newer than
/// `current`. Native async closures (`AsyncFnOnce`, stable since 1.85) are
/// used for the injected fetch — they compile on this toolchain (1.100) and
/// keep the `() -> Promise<GitHubRelease>` call shape of the TS original.
pub async fn check_for_update(
    current: &str,
    fetch: impl AsyncFnOnce() -> Option<GitHubRelease>,
) -> Option<UpdateInfo> {
    let release = fetch().await?;
    let tag = release.tag_name.as_deref()?;
    let version = tag.strip_prefix('v').unwrap_or(tag).to_owned();
    if !is_newer_version(&version, current) {
        return None;
    }
    Some(UpdateInfo {
        version,
        url: release.html_url.unwrap_or_default(),
    })
}

/// Production fetch of the latest GitHub release. Returns `None` on any
/// error (network, status, decode). Tests inject their own fetch instead.
pub async fn fetch_latest_release(client: &reqwest::Client) -> Option<GitHubRelease> {
    client
        .get(releases_latest_url())
        .header(reqwest::header::USER_AGENT, "GitLabRadar")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<GitHubRelease>()
        .await
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_latest_url_points_at_the_shared_repo_slug() {
        assert_eq!(
            releases_latest_url(),
            "https://api.github.com/repos/rilcydev/GitLabRadar/releases/latest"
        );
    }
}
