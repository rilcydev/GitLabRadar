### Task 5: GitLab client base

**Files:**
- Create: `src/gitlab/mod.rs`, `tests/gitlab_base.rs`

**Reference:** `src/main/api/gitlab.ts:28-95` (constructor, 429 interceptor, validateToken).

**Interfaces:**
- Produces: `GitLabClient::new(instance_url: &str, token: &str, account_id: String) -> Self` (trailing slash stripped, base `{url}/api/v4`, 30 s timeout); `async fn get_json<T: DeserializeOwned>(&self, path, query) -> CoreResult<T>`; `async fn validate_token(&self) -> Option<GitLabUser>`; `fn current_user_id(&self) -> Option<i64>`; `async fn put_json(&self, path, body) -> CoreResult<()>`. Rate limit: on 429 read `Retry-After` header (default 60 s), sleep, retry once.
- Requires testability: methods take `&self` and the reqwest `Client` is built in `new` — wiremock works against real HTTP, no trait needed.

- [ ] **Step 1: Failing test** (wiremock): mock `GET /api/v4/user` 200 with a user JSON → `validate_token()` returns `Some` and caches id; mock 429 with `Retry-After: 0` then 200 → retry succeeds; mock 401 → `None`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): gitlab client base with 429 retry and token validation`

---

