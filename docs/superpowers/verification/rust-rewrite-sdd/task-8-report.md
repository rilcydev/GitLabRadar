# Task 8 Report — Pipelines

## Status: COMPLETE

Commits on `rust` (both `feat(core): pipeline fetching with watched/age filters and jobs`):
- `576c659` — tracked-file edits: `crates/gitlabradar-core/Cargo.toml` (+jiff), `src/gitlab/mod.rs` (`pub mod pipelines;`), `src/gitlab/mrs.rs` (`get_project` → `pub(super)`, doc note)
- `2b4d0b4` — new files + `Cargo.lock`: `src/gitlab/pipelines.rs`, `tests/gitlab_pipelines.rs`
- Split into two commits by the selective-commit flow (fresh untracked files commit separately from edits); same subject/message, parent chain `00da3d0 → 576c659 → 2b4d0b4`.

## TDD evidence

**RED** — after stub module + `pub mod pipelines;` + jiff dep, tests written first:

```
error[E0432]: unresolved import gitlab::pipelines::{dedup_by_id, failed_within, ...}
error[E0599]: no method named `pipelines` found for struct `GitLabClient`
error[E0599]: no method named `user_active_pipelines` found for struct `GitLabClient`
error[E0599]: no method named `pipeline_jobs` / `pipeline_with_jobs` ...
error: could not compile `gitlabradar-core` (test "gitlab_pipelines") due to 11 previous errors
```

**GREEN** — implementation lands, then:

```
cargo test -p gitlabradar-core --test gitlab_pipelines
test result: ok. 16 passed; 0 failed

cargo test -p gitlabradar-core   # whole crate
  accounts_keychain 6 (1 ignored), config_store 5, gitlab_base 6, gitlab_enrich 8,
  gitlab_mrs 5, gitlab_pipelines 16, models 2 — all ok, 0 failed

cargo clippy -p gitlabradar-core --all-targets -- -D warnings   # clean
cargo fmt -p gitlabradar-core -- --check                        # clean
```

Mid-implementation fixes (before first green run): jiff `checked_sub` returns
`Result` (used `let Ok(cutoff) = ... else`); query-array temporaries inside
`tokio::join!` don't live long enough (bound to locals).

## Implemented (ports, 1:1 with TS)

- `pipelines(project_id, Option<&str>)` — `GET /projects/{p}/pipelines?per_page=20[&status=…]`,
  ONE `get_project` fills name/path for the whole batch (asserted via hit
  counter == 1); any error → empty vec (TS catch).
- `user_active_pipelines()` — `GET /projects?membership=true&order_by=last_activity_at&per_page=50`,
  then per project `tokio::join!` of running+pending `?per_page=10`;
  all-or-nothing per project (TS per-project catch around `Promise.all`);
  names from the listing, no extra fetch; project order + running-before-pending preserved.
- `pipeline_jobs(p, id)` — `GET /projects/{p}/pipelines/{id}/jobs?per_page=100`, error → `[]`.
- `pipeline_with_jobs(pipeline)` — jobs + details user concurrently
  (`tokio::join!`); jobs always `Some`, details failure leaves `user: None`.
- `filter_recent(&[Pipeline], &[i64], Duration)` — watched set + age cap,
  inclusive boundary (`age <= max` ⟺ `created >= now - max`).
- `failed_within(&[Pipeline], u32)` — failed only; `0` = no limit (kept before
  any parsing, so unparseable dates survive — TS `if (maxAgeHours === 0) return true`).
- `dedup_by_id(Vec<Pipeline>)` — JS Map semantics: last value wins, first position kept.
- AGE SUBTLETY: unparseable `created_at` counts as EXPIRED (filtered out),
  porting TS `NaN <= x` is false; documented in `age_filter` doc comment and
  asserted in both boundary tests.
- Added `filter_recent_at` / `failed_within_at` (explicit `now`) beyond the
  brief's signature list: the inclusive boundary (exactly-at-limit KEPT) is
  only deterministic with an injected clock — wall-clock tests drift past the
  boundary in nanoseconds. Engine (Task 10) can pass its captured tick time.

## Tests (16, wiremock)

- batch mapping + exactly-one `get_project` (counted mock); status param
  forwarded (matcher asserts `status=running` + `per_page=20`); error → empty.
- active sweep: running+pending queried per project (per-endpoint hit
  counters == 1 ⇒ both seen); failing side drops the project's contribution.
- composition: sweep → `filter_recent` keeps watched fresh only, 8-day-old
  running dropped.
- `filter_recent`: watched/fresh matrix; boundary exactly-at-limit kept,
  1 ns older dropped, unparseable dropped.
- `failed_within`: failed-only window; `0` = no limit incl. unparseable;
  boundary exactly-at-limit kept.
- `dedup_by_id`: duplicate id → one entry, last value at first position.
- jobs mapping incl. Option fields; jobs error → `[]`;
  `pipeline_with_jobs` fills jobs+user; details failure keeps jobs, user `None`.

## Deviations / notes for Task 10

- `dedup_by_id` added as a free fn in `pipelines.rs` (not in the brief's
  signature list but required by the brief's test list; polling.ts:195-200).
- `filter_recent_at`/`failed_within_at` are the deterministic cores; brief
  signatures delegate with `Timestamp::now()`.
- jiff adopted in gitlabradar-core (`jiff = { workspace = true }`), parsing via
  `str::parse::<jiff::Timestamp>()` (`FromStr`), cutoff via `checked_sub(Duration)`.
- `get_project` remains in `mrs.rs` (Task 9 moves it); visibility now `pub(super)`.
