### Task 21: Preferences — General + Accounts + Projects

**Files:**
- Create: `src/windows/prefs.rs`, `src/windows/prefs/general.rs`, `src/windows/prefs/accounts.rs`, `src/windows/prefs/projects.rs`
- Modify: `src/main.rs` (open from tray/menu), `src/state.rs` (command plumbing)

**Reference:** `src/renderer/features/preferences/GeneralPage.tsx` (347 l.), `AccountsPage.tsx`, `ProjectsPage.tsx`; IPC `handlers.ts:30-125` (accounts add/update/remove with token, config get/set) and `:294-348` (search/groups), `:388-400` (test notification, version, update info).

**Interfaces:**
- Produces: separate `WindowKind::Normal` window, sidebar with three pages (gpui-kit `Sidebar`), port of each TSX page's controls and copy:
  - General: view mode radio (Developer/Product Owner), refresh interval select (30 s/1/2/5/10 min — exact TS options), failed-pipeline age select (6/12/24/72 h, 0 = no limit), Launch at login switch, theme select (System/Light/Dark), notifications master + 6 toggles, "Send a test notification" button, "Check for updates" button + update notice line, app version label.
  - Accounts: list (avatar, name, instance, active switch), add form (name, instance URL, token) → core `accounts.add` which calls `validate_token` first and Keychains the token; error state on invalid token; remove button; for migrated accounts without a token show "Token required — edit to re-enter" and the edit form stores it (fulfils the spec's token re-entry).
  - Projects: per active account — search input (debounced 300 ms) over `search_projects`, optional group browse (`get_groups` → `group_projects`), watched list with remove; untag exclusions sub-list with per-project remove + "Clear all".
- Every control writes through `config.update` immediately (TS parity) and interval changes call `polling.restart_interval()`.

- [ ] **Step 1: Failing UI tests**: General toggles persist to config store (tempdir); Accounts add with mock `/user` 401 shows inline error and no account added; 200 adds account + writes token path (Keychain call stubbed behind a `TokenStore` trait — production impl wraps security-framework; test impl uses a map); Projects search hits wiremock and adds to watched.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement** (introduce `pub trait TokenStore` in core `store/keychain.rs`; `AccountsStore` becomes generic or boxed over it — keep production constructor `AccountsStore::with_keychain(dir)`). **Step 4: Run** — PASS.
- [ ] **Step 5: On-macOS verification**: open prefs from tray, flip every General control, add a real account, watch polling pick it up. Record.
- [ ] **Step 6: Commit** — `feat(app): preferences window with general, accounts, projects pages`

---

