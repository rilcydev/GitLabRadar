# Task 12 Report: Update check

**Commit:** `0b285b6e2d` `feat(core): release-based update check` (parent `8862bfb`, branch `rust`)
**Files:** `crates/gitlabradar-core/src/update.rs` (new, 82 lines), `crates/gitlabradar-core/src/lib.rs` (+1: `pub mod update;`), `crates/gitlabradar-core/tests/update.rs` (new, 11 tests)

## Interface decisions

- **Injected fetch shape:** native async closure `impl AsyncFnOnce() -> Option<GitHubRelease>`. `AsyncFnOnce` is stable since 1.85 and this toolchain is rustc 1.100.1, so no Future-returning-closure fallback was needed; it mirrors the TS `() => Promise<GitHubRelease>` shape directly. Choice documented on `check_for_update`'s doc comment.
- **`GitHubRelease`** is the internal snake_case wire struct (`tag_name`/`html_url`, both `Option<String>`, `Deserialize`, `Default`) defined in `update.rs` — not `models`.
- **`UpdateInfo`** reused from `models::UpdateInfo` (camelCase serde) as required; the test imports it from `gitlabradar_core::models`.
- **`fetch_latest_release(client: &reqwest::Client) -> Option<GitHubRelease>`** hits `https://api.github.com/repos/Tourniercy/GitLabRadar/releases/latest` with `User-Agent: GitLabRadar` + `Accept: application/vnd.github+json` (same headers as TS `fetchLatest` in updateChecker.ts; axios's 10 s timeout maps to client-level config, set by the caller). `error_for_status()` guards non-2xx; every failure path returns `None`. No test exercises it (no network); tests inject their own fetch.
- Port is exact vs `updateCheck.ts`: `parts` strips one leading `v`, splits on `.`, parses segments (`parse().unwrap_or(0)` = TS `parseInt || 0` at the non-numeric-segment contract level), pads with 0s, first differing segment decides, strictly greater wins. `check_for_update` maps: fetch failure → `None` (`?`), missing tag → `None`, not newer → `None`, missing `html_url` → `""` (`unwrap_or_default`). Never panics, never returns `Result`.

## TDD evidence

**RED (Step 2)** — module absent, test import unresolved:

```
$ cargo test -p gitlabradar-core --test update
error[E0432]: unresolved import `gitlabradar_core::update`
 --> crates/gitlabradar-core/tests/update.rs:5:23
5: use gitlabradar_core::update::{check_for_update, is_newer_version, GitHubRelease, UpdateInfo};
   |                       ^^^^^^ could not find `update` in `gitlabradar_core`
error: could not compile `gitlabradar-core` (test "update") due to 1 previous error
```

**Implementation (Step 3):** `src/update.rs` + `pub mod update;` in `lib.rs`.

**GREEN (Step 4)** — after two fixes surfaced by the run (test imported `UpdateInfo` from `update` instead of `models` → E0603; one line too long for rustfmt):

```
$ cargo test -p gitlabradar-core
... running 11 tests
test failed_fetch_yields_no_update ... ok
test result: ok. 11 passed; 0 failed; 0 ignored (tests/update.rs)
... every other test binary: ok (5+7+5+6+8+5+16+11+4+2+6+11+0 passed, 0 failed)

$ cargo clippy -p gitlabradar-core --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.16s   (no warnings)

$ cargo fmt -p gitlabradar-core --check   → clean
```

## Test coverage (tests/update.rs)

Version compare: `1.2.10 > 1.2.9`; `v0.3.0 > 0.2.9`; equal (`0.2.9` and `v0.2.9`) → false; older → false; padding (`1.2 vs 1.2.0` → false, `1.2.1 vs 1.2` → true); non-numeric segment = 0 (`1.x.1 > 1.0.0` true, `1.x vs 1.0.9` false).
`check_for_update` (injected async closures, zero network): older tag → `None`; newer tag → `Some{version "0.3.0", url}`; missing tag → `None`; fetch fails (`None`) → `None`; missing `html_url` → `Some{url ""}`.

## Commit notes

`commit.draft()` initially left `tests/update.rs` in Review because `cargo fmt` (a program I ran) rewrote it after my `write`; took the hunk and amended it into the same commit → final commit contains all three files.

## Concerns

None blocking. Notes: `parts` uses `u64` segments (TS numbers are floats — no behavioural difference at realistic version magnitudes); `fetch_latest_release` is exercised only in production wiring (UI shell task) since tests must not hit GitHub.
