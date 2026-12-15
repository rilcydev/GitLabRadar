### Task 9: Releases, deployments, untag

**Files:**
- Create: `src/gitlab/releases.rs`, `src/gitlab/untag.rs`, `src/gitlab/projects.rs`, `tests/gitlab_releases_untag.rs`

**Reference:** `src/main/api/gitlab.ts:468-530` (releases: `per_page=limit&page&page?order_by=released_at&sort=desc`; JS hash `((acc<<5)-acc)+charCode` over `${projectId}-${tag_name}` → `Math.abs` as id), `:482-528` (deployments per_page=20 order created_at desc; keep `deployable.ref == tag && deployable.tag == true`; environment default `"production"`; webUrl empty), `:560-700` (untag: latest tag `repository/tags?order_by=updated&sort=desc&per_page=1`; compare `repository/compare?from=tag&to=default_branch`; top 20 commits; `commits_ahead = comparison.commits.length`; no tag or no commits → None), `src/main/services/untagPolling.ts` (5 min interval, batch 3, auto-exclude tagless projects, dedupe by projectId, clearExclusions).

**Interfaces:**
- Produces: `async fn get_project(&self, id) -> Option<GitLabProject>`; `search_projects(query)` (params `search, search_namespaces=true, membership=true, per_page=50, order_by=last_activity_at`); `get_groups()`, `group_projects(group_id)` (params `per_page=100, include_subgroups=true`); `project_members(project_id)`; `async fn releases_with_deployments(&self, project_id, limit, page) -> Vec<Release>`; `pub fn release_id(project_id: i64, tag: &str) -> i64` (the JS hash port — test pins known values, e.g. compute expected via the TS formula in the test comment); `async fn deployments_for_tag(&self, project_id, tag) -> Vec<Deployment>`; `async fn untag_info(&self, project_id) -> Option<UntagProject>`.

- [ ] **Step 1: Failing tests**: release fixture (with `_links.self`) maps with hashed id (assert against precomputed literal); deployment filter drops `deployable.tag == false` and non-matching refs; untag: project without tags → None; compare with empty commits → None; happy path fills top-20-capped commits and `last_tag_date`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** — `feat(core): releases with deployments, project lookups, untag info`

---

