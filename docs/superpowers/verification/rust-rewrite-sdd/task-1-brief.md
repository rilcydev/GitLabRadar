### Task 1: Workspace scaffold

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `crates/gitlabradar-core/Cargo.toml`, `crates/gitlabradar-core/src/lib.rs`, `crates/gitlabradar/Cargo.toml`, `crates/gitlabradar/src/main.rs`, `.gitignore`

**Interfaces:**
- Produces: workspace that builds; `gitlabradar-core::CoreError`; crate names used by every later task.

- [ ] **Step 1: Write workspace `Cargo.toml`**

```toml
[workspace]
resolver = "2"
members = ["crates/gitlabradar-core", "crates/gitlabradar"]

[workspace.dependencies]
gpui-kit = "=1.0.0"
tray-core = { git = "https://github.com/kkkqkx123/gui-tray", rev = "0095719731bf577b3d5846c166e2059d69e6e665" }
tray-host-gpui = { git = "https://github.com/kkkqkx123/gui-tray", rev = "0095719731bf577b3d5846c166e2059d69e6e665", default-features = false, features = ["gpui-kit"] }
reqwest = { version = "0.12", features = ["json", "rustls-tls"], default-features = false }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }
arc-swap = "1"
jiff = "1"
thiserror = "2"
uuid = { version = "1", features = ["v4"] }
security-framework = "3"
mac-notification-sys = "0.6"
auto-launch = "0.5"
wiremock = "0.6"
dirs = "6"

[profile.release]
strip = true
lto = "thin"
```

The `rev` above is `gui-tray` `main` as of 2026-12-14. If the dependency fails to compile against gpui-kit 1.0.0, advance `rev` to the newest commit that does and record the change + reason in the commit message.

- [ ] **Step 2: Write core `lib.rs` with the error type**

```rust
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("store: {0}")]
    Store(String),
}
pub type CoreResult<T> = Result<T, CoreError>;
```

- [ ] **Step 3: Write `crates/gitlabradar/src/main.rs` placeholder** that prints the crate version and exits 0 (replaced in Task 13).

- [ ] **Step 4: Verify**

Run: `cargo build --workspace && cargo test --workspace`
Expected: both crates compile, 0 tests run or pass, no warnings.

- [ ] **Step 5: Commit** — `chore: cargo workspace scaffold with pinned GPUI stack`

---

