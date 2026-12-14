//! Async GitLab API client base.
//!
//! Port of `src/main/api/gitlab.ts:28-95`: instance URL normalisation, the
//! `PRIVATE-TOKEN`-authenticated reqwest client, the 429 `Retry-After`
//! interceptor (retry once), and token validation with id caching.
//!
//! Endpoint modules (`mrs`, `projects`, …, Tasks 6-9) hang off this type and
//! go through [`GitLabClient::get_json`] / [`GitLabClient::put_json`], which
//! own auth, base URL, timeout and rate-limit handling.

use std::borrow::Cow;
use std::sync::Mutex;
use std::time::Duration;

use reqwest::header::HeaderValue;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::models::GitLabUser;
use crate::CoreResult;
/// Merge-request endpoints (Task 6): scopes, dedup, unassigned, commented.
pub mod mrs;

/// MR enrichment (Task 7): approvals, approver diff, mention detection.
pub mod enrich;

/// Pipeline endpoints (Task 8): batched project pipelines, the active sweep,
/// jobs/details enrichment, and the watched/age filters.
pub mod pipelines;

/// Project endpoints (Task 9): single project, search, groups, members.
pub mod projects;

/// Release endpoints (Task 9): releases with per-tag deployments and the
/// TS-compatible release id hash.
pub mod releases;

/// Untag endpoints (Task 9): latest tag, ref comparison, untag info.
pub mod untag;

/// Query parameters for [`GitLabClient::get_json`], borrowed at the call site:
/// `&[("scope".into(), "all".into())]`. Both key and value are `Cow<str>` so
/// literals (`"scope".into()`) and owned values (`per_page.to_string().into()`)
/// are accepted without allocation ceremony.
pub type Query<'a> = [(Cow<'a, str>, Cow<'a, str>)];

/// Default wait when a 429 carries no parsable `Retry-After` (TS: 60_000 ms).
const RATE_LIMIT_DEFAULT_SECS: u64 = 60;

/// The one GitLab instance one account talks to. Cheap to clone-free share:
/// all methods take `&self`, the reqwest client is built once in [`GitLabClient::new`].
pub struct GitLabClient {
    http: reqwest::Client,
    /// Normalised `{instance}/api/v4` prefix, without trailing slash.
    base_url: String,
    /// Radar-side account this client belongs to.
    account_id: String,
    /// `Some` once [`GitLabClient::validate_token`] succeeded.
    current_user_id: Mutex<Option<i64>>,
}

impl GitLabClient {
    /// Builds the client for `instance_url` (trailing `/` stripped) with a
    /// 30 s timeout and the token as `PRIVATE-TOKEN` default header.
    ///
    /// # Panics
    /// Only if `token` is not a valid HTTP header value (visible ASCII) or the
    /// reqwest client cannot be built with this static configuration — both
    /// are programmer errors, mirroring the TS constructor's throw.
    pub fn new(instance_url: &str, token: &str, account_id: String) -> Self {
        let instance_url = instance_url.strip_suffix('/').unwrap_or(instance_url);
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            "PRIVATE-TOKEN",
            HeaderValue::from_str(token).expect("token must be a valid header value"),
        );
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .default_headers(headers)
            .build()
            .expect("static reqwest client configuration");
        Self {
            base_url: format!("{instance_url}/api/v4"),
            http,
            account_id,
            current_user_id: Mutex::new(None),
        }
    }

    /// Radar-side account id passed to [`GitLabClient::new`].
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Cached GitLab user id from the last successful
    /// [`GitLabClient::validate_token`]; reads the cache, never the network.
    pub fn current_user_id(&self) -> Option<i64> {
        *self.current_user_id.lock().expect("user id mutex poisoned")
    }

    /// GET `{base}{path}?{query}` and deserialize the JSON body into `T`.
    ///
    /// `path` is sent verbatim after the base — interpolate ids at the call
    /// site, e.g. `format!("/projects/{id}/merge_requests")`. `query` is a
    /// [`Query`] slice — pass `&[]` for none. Non-2xx statuses (after the 429
    /// retry) resolve to [`CoreError::Http`].
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &Query<'_>,
    ) -> CoreResult<T> {
        let url = format!("{}{}", self.base_url, path);
        let response = self
            .send_with_retry(|| self.http.get(&url).query(query))
            .await?;
        Ok(response.json().await?)
    }

    /// PUT `{base}{path}` with a JSON body, ignoring the (2xx) response body.
    /// Non-2xx statuses (after the 429 retry) resolve to [`CoreError::Http`].
    pub async fn put_json(&self, path: &str, body: &impl Serialize) -> CoreResult<()> {
        let url = format!("{}{}", self.base_url, path);
        self.send_with_retry(|| self.http.put(&url).json(body))
            .await?;
        Ok(())
    }

    /// Sends a pre-built request, retrying it once on 429 after waiting
    /// `Retry-After` seconds (default [`RATE_LIMIT_DEFAULT_SECS`]) — the port
    /// of the TS response interceptor at `gitlab.ts:49-63`. Non-2xx responses
    /// resolve to [`CoreError::Http`].
    async fn send_with_retry(
        &self,
        build: impl Fn() -> reqwest::RequestBuilder,
    ) -> CoreResult<reqwest::Response> {
        let mut response = build().send().await?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            let wait = retry_after_secs(&response).unwrap_or(RATE_LIMIT_DEFAULT_SECS);
            tokio::time::sleep(Duration::from_secs(wait)).await;
            response = build().send().await?;
        }
        Ok(response.error_for_status()?)
    }

    /// `GET /user` (TS `validateToken`): returns the authenticated user and
    /// caches its id on success; any error yields `None` with the cache left
    /// untouched.
    pub async fn validate_token(&self) -> Option<GitLabUser> {
        match self.get_json::<GitLabUser>("/user", &[]).await {
            Ok(user) => {
                *self.current_user_id.lock().expect("user id mutex poisoned") = Some(user.id);
                Some(user)
            }
            Err(_) => None,
        }
    }
}

/// Parses the `Retry-After` header (whole seconds).
fn retry_after_secs(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get("Retry-After")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}
