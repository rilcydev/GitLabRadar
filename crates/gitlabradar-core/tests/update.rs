//! Update check contract tests (Task 12).
//! Ports the behaviour of `src/main/services/updateCheck.ts`; the fetch is
//! always injected, so nothing here touches GitHub.

use gitlabradar_core::models::UpdateInfo;
use gitlabradar_core::update::{check_for_update, is_newer_version, GitHubRelease};

fn release(tag: Option<&str>, html_url: Option<&str>) -> Option<GitHubRelease> {
    Some(GitHubRelease {
        tag_name: tag.map(str::to_owned),
        html_url: html_url.map(str::to_owned),
    })
}

#[test]
fn newer_patch_is_detected() {
    assert!(is_newer_version("1.2.10", "1.2.9"));
}

#[test]
fn leading_v_is_stripped() {
    assert!(is_newer_version("v0.3.0", "0.2.9"));
}

#[test]
fn equal_version_is_not_newer() {
    assert!(!is_newer_version("0.2.9", "0.2.9"));
    assert!(!is_newer_version("v0.2.9", "0.2.9"));
}

#[test]
fn older_version_is_not_newer() {
    assert!(!is_newer_version("1.2.9", "1.2.10"));
}

#[test]
fn missing_segments_are_padded_with_zero() {
    assert!(!is_newer_version("1.2", "1.2.0"));
    assert!(is_newer_version("1.2.1", "1.2"));
}

#[test]
fn non_numeric_segment_counts_as_zero() {
    assert!(is_newer_version("1.x.1", "1.0.0"));
    assert!(!is_newer_version("1.x", "1.0.9"));
}

#[tokio::test]
async fn older_release_tag_yields_no_update() {
    let info = check_for_update("0.2.9", async || release(Some("v0.2.8"), Some("u"))).await;
    assert_eq!(info, None);
}

#[tokio::test]
async fn newer_release_tag_yields_update_info() {
    let info = check_for_update("0.2.9", async || {
        release(Some("v0.3.0"), Some("https://x/r"))
    })
    .await;
    assert_eq!(
        info,
        Some(UpdateInfo {
            version: "0.3.0".to_owned(),
            url: "https://x/r".to_owned(),
        })
    );
}

#[tokio::test]
async fn missing_tag_yields_no_update() {
    let info = check_for_update("0.2.9", async || release(None, Some("u"))).await;
    assert_eq!(info, None);
}

#[tokio::test]
async fn failed_fetch_yields_no_update() {
    let info = check_for_update("0.2.9", async || None::<GitHubRelease>).await;
    assert_eq!(info, None);
}

#[tokio::test]
async fn missing_html_url_defaults_to_empty_url() {
    let info = check_for_update("0.2.9", async || release(Some("v1.0.0"), None)).await;
    assert_eq!(
        info,
        Some(UpdateInfo {
            version: "1.0.0".to_owned(),
            url: String::new(),
        })
    );
}
