# Task 5 Report: GitLab client base

**Commit:** `1fb04b98aa` — `feat(core): gitlab client base with 429 retry and token validation` (parent `5eb406b`, branch `rust`)
**Files:** `crates/gitlabradar-core/src/gitlab/mod.rs` (new), `tests/gitlab_base.rs` (new), `Cargo.toml` (+tokio dep, +tokio/wiremock dev-deps), `Cargo.lock`, `src/lib.rs` (`pub mod gitlab;`)

## Interface delivered (consumed by Tasks 6-9)

- `GitLabClient::new(instance_url: &str, token: &str, account_id: String) -> Self` — trailing `/` stripped, base `{url}/api/v4`, 30 s timeout, `PRIVATE-TOKEN` default header, rustls reqwest client built once.
- `pub type Query<'a> = [(Cow<'a, str>, Cow<'a, str>)]` — call sites: `get_json("/projects", &[("membership".into(), "true".into())])`, owned values via `n.to_string().into()`, none via `&[]`.
- `async fn get_json<T: DeserializeOwned>(&self, path: &str, query: &Query<'_>) -> CoreResult<T>` — non-2xx (after retry) → `CoreError::Http` via `error_for_status()`.
- `async fn put_json(&self, path: &str, body: &impl Serialize) -> CoreResult<()>`.
- `async fn validate_token(&self) -> Option<GitLabUser>` — caches id on success (`Mutex<Option<i64>>`), any error → `None`, cache untouched.
- `fn current_user_id(&self) -> Option<i64>` — cache read, no network.
- `fn account_id(&self) -> &str` — accessor so the stored id isn't dead code before Tasks 6+ read it.
- Private `send_with_retry(build: impl Fn() -> RequestBuilder)`: on 429 reads `Retry-After` seconds (default 60), sleeps, retries once — the port of the TS interceptor (`gitlab.ts:49-63`). Retry re-invokes the builder closure, so GET and PUT both get it.

## TDD evidence

**RED (Step 2)** — after writing `tests/gitlab_base.rs` (+ deps) with no implementation:

```
error[E0432]: unresolved import `gitlabradar_core::gitlab`
 --> crates/gitlabradar-core/tests/gitlab_base.rs:7:23
error: could not compile `gitlabradar-core` (test "gitlab_base") due to 1 previous error
```

**GREEN (Step 4)** — after implementing `src/gitlab/mod.rs`:

```
running 6 tests
test validate_token_returns_user_and_caches_id ... ok
test rate_limited_request_retries_once ... ok
test persistent_rate_limit_surfaces_error_after_single_retry ... ok
test unauthorized_token_returns_none ... ok
test trailing_slash_is_stripped_from_instance_url ... ok
test get_json_sends_query_and_put_json_sends_body ... ok
test result: ok. 6 passed; 0 failed; 0 ignored
```

## Verification

- `cargo test -p gitlabradar-core`: all targets green (gitlab_base 6/6; models 7, accounts_keychain 5, config_store 6, store 2 — pre-existing suites untouched and passing).
- `cargo clippy -p gitlabradar-core --all-targets -- -D warnings`: clean (run pre-fmt; fmt only reflowed whitespace).
- `cargo fmt -p gitlabradar-core --check`: clean after `cargo fmt` applied.

## Test coverage notes

- 429 retry-once asserted both directions: 429→200 succeeds with exactly 2 requests seen (`Retry-After: 0` keeps the test fast); persistent 429 surfaces the error after exactly 2 requests (no retry loop).
- Trailing-slash normalization asserted via `server.received_requests()` seen path `/api/v4/user` (an un-stripped slash yields `//api/v4/user`, misses the mock, 404 → None).
- 401 → `None` and no id cached.
- get_json/put_json plumbing: query param matcher + partial-JSON body matcher (Task 6's PUT shapes).
- TS `getCurrentUser` alias intentionally not ported — `validate_token` covers it (documented in brief? no; noted here: Task 6's `merge_requests_as_reviewer` "validates token if unset" uses `current_user_id()`/`validate_token()` directly).

## Concerns

- `new` panics on a non-header-safe token or impossible client config (mirrors TS constructor throw); documented as `# Panics`.
- Deviation from TS: no `console.warn/error` logging (no logging dep in core yet); errors surface via return values.

## Review fixes (commit on `rust` after `1fb04b98aa`)

**Finding 1 — doc promised `{placeholder}` interpolation that doesn't exist.**
`get_json` doc (the `put_json` wording never claimed it) now reads: "`path` is
sent verbatim after the base — interpolate ids at the call site, e.g.
`format!("/projects/{id}/merge_requests")`." Braces would have been
percent-encoded by reqwest, 404ing silently for Tasks 6-9.

**Finding 2 — no test asserted the auth header.**
First mock (`validate_token_returns_user_and_caches_id`) now includes
`.and(header("PRIVATE-TOKEN", "token"))` (`wiremock::matchers::header`, exact
value match). Regression property: dropping the `PRIVATE-TOKEN` default header
from the client makes the mock miss → 404 → `validate_token` returns `None` →
test fails.

**Covering test:** `validate_token_returns_user_and_caches_id` (header matcher added).

**Commands + output:**

```
$ cargo clippy -p gitlabradar-core --all-targets -- -D warnings
    Checking gitlabradar-core v0.2.9
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.35s

$ cargo test -p gitlabradar-core
test result: ok. 6 passed; 0 failed; ... (gitlab_base, incl. header-matched test)
test result: ok. 5 passed / 2 passed / 7 passed (pre-existing suites, unchanged)

$ cargo fmt -p gitlabradar-core --check
FMT_OK
```
