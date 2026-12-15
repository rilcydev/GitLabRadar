# Task 4 Report: Accounts store + Keychain tokens

**Status:** DONE — commit `5eb406b` `feat(core): accounts store and Keychain-backed tokens` on `rust` (parent `3260a79`, task 3 HEAD).

## Files

- `crates/gitlabradar-core/src/store/accounts.rs` — `AccountsStore`
- `crates/gitlabradar-core/src/store/keychain.rs` — `keychain::{save_token, get_token, delete_token}`, `TOKEN_SERVICE = "com.tourniercy.gitlabradar.tokens"`
- `crates/gitlabradar-core/src/store/mod.rs` — wiring (`pub mod keychain`, `pub use accounts::AccountsStore`)
- `crates/gitlabradar-core/tests/accounts_keychain.rs` — 7 tests
- `crates/gitlabradar-core/Cargo.toml` (+`Cargo.lock`) — `uuid = { workspace = true }`, `security-framework = { workspace = true }`

## TDD evidence

### RED (test written first)

```
$ cargo test -p gitlabradar-core --test accounts_keychain
error[E0432]: unresolved imports
  --> crates/gitlabradar-core/tests/accounts_keychain.rs:7:32
   | use gitlabradar_core::store::{keychain, AccountsStore};
   |                               ^^^^^^^^  ^^^^^^^^^^^^^ no `AccountsStore` in `store`
   |                               no `keychain` in `store`
error[E0432]: unresolved import `uuid`
   = help: ... use `cargo add uuid` ...
error: could not compile `gitlabradar-core` (test "accounts_keychain") due to 2 previous errors
```

### GREEN

```
$ cargo test -p gitlabradar-core --test accounts_keychain
running 7 tests
test keychain_round_trip ... ignored, touches the real login Keychain and may prompt
test missing_file_yields_empty_store ... ok
test loads_existing_accounts_file ... ok
test add_generates_uuid_id_and_persists_camel_case ... ok
test token_of_unknown_account_is_none ... ok
test update_mutates_and_persists ... ok
test remove_deletes_account_and_persists ... ok
test result: ok. 6 passed; 0 failed; 1 ignored
```

Full crate suite (`cargo test -p gitlabradar-core`): 13 passed, 0 failed (5 config_store + 2 models + 6 accounts_keychain), 1 ignored.

### Ignored macOS round-trip run manually once (this machine, no prompt, item deleted at end)

```
$ cargo test -p gitlabradar-core --test accounts_keychain -- --ignored
test keychain_round_trip ... ok
test result: ok. 1 passed
```

### Hygiene

- `cargo clippy -p gitlabradar-core --all-targets` — 0 warnings (fixed one `derivable_impls` on `AccountsFile`)
- `cargo fmt -- --check` — clean (cargo fmt applied once before commit)
- `cargo check --workspace` — ok

## Design notes

- **File format**: TS electron-store persists a keyed object `{"accounts":[…]}`, not a bare array — loader and writer both use the `{"accounts": [...]}` wrapper (camelCase, pretty-printed, same-dir `.tmp` + rename atomic write copied from `config.rs`). Verified byte-compat by loading the exact TS JSON shape in `loads_existing_accounts_file`.
- **Keychain API**: assignment mentioned `passwords::{set_password,…}` — those names are security-framework 2.x. Installed 3.7.0 exposes `set_generic_password`/`get_generic_password`/`delete_generic_password(service, account, …)` (bytes in/out). Used those.
- **Item miss**: `errSecItemNotFound` (-25300, stable Security-framework status) maps to `Ok(None)` in `get_token` and `Ok(())` in `delete_token`; every other security-framework error maps to `CoreError::Keychain(String)`. Compared via `err.code()` — the constant is inlined (`-25300`) to avoid adding a `security-framework-sys` dependency for one ABI-stable value.
- **`add(name, instance_url, token)`** follows the brief's signature (≡ `GitLabAccountInput` fields): uuid v4 id, Keychain write FIRST and `?` so a failed token write aborts the add (TS `add()` returns null), then push + persist. `username` starts empty and `avatar_url` `None` — filled via `update()` after the GitLab `/user` call (same lifecycle as TS); `is_active` starts `true`.
- **`remove`** order mirrors TS `accounts.ts`: account removed + persisted first, then best-effort `delete_token` (logged to stderr on failure, never fails the removal). `token()` mirrors TS `getToken()`: Keychain error → logged, returns `None`.
- `update(id, f: FnOnce(&mut GitLabAccount)) -> Option<GitLabAccount>` — Rust idiom for TS's `Partial<Omit<GitLabAccount,'id'>>` updates; also backs `setActive`.

## Concerns

- None blocking. The ignored round-trip test was exercised once on this Mac (same-process save/get/delete needs no Keychain prompt).
- CI must be macOS (or at least darwin) for the crate to compile: `security-framework` is an unconditional dependency, matching the workspace's forward-declared pin and the macOS-only product.
