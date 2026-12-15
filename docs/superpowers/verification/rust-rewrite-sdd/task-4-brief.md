### Task 4: Accounts store + Keychain tokens

**Files:**
- Create: `src/store/accounts.rs`, `src/store/keychain.rs`, `tests/accounts_keychain.rs`

**Reference:** `src/main/store/accounts.ts` (uuid ids, add/update/remove, getActive), `src/main/store/keychain.ts` (save/get/delete per account id).

**Interfaces:**
- Produces: `AccountsStore { load(dir), get_all() -> Vec<GitLabAccount>, get_active() -> Vec<...>, add(name, instance_url, token) -> CoreResult<GitLabAccount> (validates uuid id, stores token), update(...), remove(id) (deletes token too), token(id) -> Option<String> }`; `keychain::{save_token, get_token, delete_token}(account_id, ...) -> CoreResult<()>` using `security_framework::passwords` (service `com.tourniercy.gitlabradar.tokens`).
- Keychain ops that fail (no Keychain access in CI) must return `CoreError::Keychain`; `AccountsStore::add` takes the token write result and fails the add if it failed, exactly like TS `add()` returning null.

- [ ] **Step 1: Failing test** — accounts JSON `{"accounts":[{"id":"...uuid...","name":"Work","instanceUrl":"https://gitlab.com","username":"me","avatarUrl":null,"isActive":true}]}` loads; `token()` returns None when Keychain item absent (this call is safe in CI); save+get+delete round-trip marked `#[cfg(target_os = "macos")]` and `#[ignore]`d by default (Keychain prompt), run manually.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS (non-macos tests).
- [ ] **Step 5: Commit** — `feat(core): accounts store and Keychain-backed tokens`

---

