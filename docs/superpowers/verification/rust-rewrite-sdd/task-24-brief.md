### Task 24: Full-suite gate + cleanup

**Files:**
- Modify: any file with leftover TODOs/dead code found by the gate; remove `--smoke*` debug flags added in Tasks 13–14

**Interfaces:** none new.

- [ ] **Step 1: Run the whole gate**: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` — all green.
- [ ] **Step 2: Budgets check**: `scripts/bundle-macos.sh` then measure — binary size (`ls -l dist/GitLabRadar.app/Contents/MacOS/`), RSS idle after 5 min (`ps -o rss=` on the pid), cold start (`time` from open to first tray icon — approximate via log timestamps). Targets from spec: < 30 MB binary, < 100 MB RSS, < 200 ms start. Record numbers in the parity checklist preamble; misses are reported, not silently accepted.
- [ ] **Step 3: Dead-code sweep**: no `TODO`, no `#[allow(dead_code)]` without a naming comment, no debug flags, no console-style logging noise in release path (swap `println!` debug traces from TS ports for `log`/`env_logger` at `info`/`warn`).
- [ ] **Step 4: Commit** — `chore: full-suite gate, budgets, dead-code sweep`

---

## Out of scope (from spec §13)

Windows/Linux packaging, `gpui-shell`, code signing/notarization (beyond ad-hoc), any feature absent from v0.2.9.

## Execution notes

- Tasks 2–12 (core) are strictly sequential in dependencies but each is self-contained; Tasks 13–15 sequential; 16–20 sequential (each mounts into the shell); 21–23 mostly independent after 15.
- Every task names its TS reference; when the TS and this plan disagree, **the TS on `main` wins** — port it, note the divergence in the task report.
- Human verification steps (tray rendering, notifications, DMG install) are marked "on-macOS verification"; executors must run them and record results — only Cyril ticks the parity checklist.
