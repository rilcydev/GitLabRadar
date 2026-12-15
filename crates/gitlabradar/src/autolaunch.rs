//! Launch-at-login: the port of `src/main/services/autolaunch.ts` —
//! Electron's `app.setLoginItemSettings({ openAtLogin, openAsHidden: true })`
//! replaced by the `auto-launch` crate in **AppleScript login-item mode**
//! (`use_launch_agent: false`, `--hidden` arg): a System Events login item,
//! visible in System Settings › General › Login Items, launching hidden —
//! the tray-only app's equivalent of `openAsHidden`.
//!
//! [`LoginItem`] wraps the OS-bound calls so the preferences page and tests
//! can run headlessly with a stub; [`OsLoginItem`] is the production
//! backend. Like the TS `setAutoLaunch`, the caller keeps the persisted
//! `launchAtStartup` config flag in sync — but only on success, and a
//! failure is surfaced (inline in prefs), never swallowed.

use auto_launch::AutoLaunch;

/// Login-item name (System Settings shows the executable's file name).
pub const APP_NAME: &str = "GitLabRadar";

/// Why a login-item write/read failed: the underlying `auto-launch` error
/// (AppleScript failure, missing path) or the exe path lookup. Displayed
/// verbatim in the preferences inline error.
#[derive(Debug)]
pub struct LoginItemError(pub String);

impl std::fmt::Display for LoginItemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn error(context: &str, err: impl std::fmt::Display) -> LoginItemError {
    LoginItemError(format!("{context}: {err}"))
}

/// The OS login-item backend. `Send + Sync` so the Arc can live in
/// [`crate::state::AppStores`].
pub trait LoginItem: Send + Sync {
    /// Enables/disables the login item (TS `app.setLoginItemSettings`).
    fn set_enabled(&self, enabled: bool) -> Result<(), LoginItemError>;
    /// Reads the current login-item state (TS `getLoginItemSettings`).
    fn is_enabled(&self) -> Result<bool, LoginItemError>;
}

/// Production backend: the `auto-launch` crate over this executable.
pub struct OsLoginItem;

impl OsLoginItem {
    fn launcher(&self) -> Result<AutoLaunch, LoginItemError> {
        // TS passes `app.getPath('exe')`: the running binary, not a bundle.
        let path = std::env::current_exe()
            .map_err(|err| error("cannot resolve the executable path", err))?;
        Ok(AutoLaunch::new(
            APP_NAME,
            &path.to_string_lossy(),
            // AppleScript login item (LaunchAgent plist instead = `true`).
            false,
            &["--hidden"], // `openAsHidden: true` (the only args AppleScript honors)
        ))
    }
}

impl LoginItem for OsLoginItem {
    fn set_enabled(&self, enabled: bool) -> Result<(), LoginItemError> {
        let launcher = self.launcher()?;
        // The crate's enable/disable are neither idempotent nor tolerant:
        // a repeated `enable` adds a second login item, a `disable` of a
        // missing item fails ("delete login item" exits 1). Skip the write
        // when the OS already matches (the boot-time `sync_from_config`
        // guard, applied to every write).
        if launcher
            .is_enabled()
            .map_err(|err| error("check failed", err))?
            == enabled
        {
            return Ok(());
        }
        if enabled {
            launcher.enable().map_err(|err| error("enable failed", err))
        } else {
            launcher
                .disable()
                .map_err(|err| error("disable failed", err))
        }
    }

    fn is_enabled(&self) -> Result<bool, LoginItemError> {
        let launcher = self.launcher()?;
        launcher
            .is_enabled()
            .map_err(|err| error("check failed", err))
    }
}

/// Boot-time sync (TS `setupAutoLaunch`): push the persisted flag onto the
/// login item, no-op when the OS already matches (the crate's
/// `enable`/`disable` are not idempotent — a repeated `enable` would add a
/// second login item).
pub fn sync_from_config(item: &dyn LoginItem, enabled: bool) -> Result<(), LoginItemError> {
    if item.is_enabled()? != enabled {
        item.set_enabled(enabled)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory backend recording `set_enabled` calls (the trait is
    /// `Send + Sync`, so the state rides a mutex).
    struct StubLoginItem {
        state: std::sync::Mutex<(bool, u32)>,
    }

    impl StubLoginItem {
        fn new() -> Self {
            Self {
                state: std::sync::Mutex::new((false, 0)),
            }
        }

        fn set_calls(&self) -> u32 {
            self.state.lock().unwrap().1
        }
    }

    impl LoginItem for StubLoginItem {
        fn set_enabled(&self, enabled: bool) -> Result<(), LoginItemError> {
            let mut state = self.state.lock().unwrap();
            state.1 += 1;
            state.0 = enabled;
            Ok(())
        }

        fn is_enabled(&self) -> Result<bool, LoginItemError> {
            Ok(self.state.lock().unwrap().0)
        }
    }

    /// The enabled flag round-trips through set/read.
    #[test]
    fn enabled_flag_round_trips() {
        let item = StubLoginItem::new();
        assert!(!item.is_enabled().unwrap());
        item.set_enabled(true).unwrap();
        assert!(item.is_enabled().unwrap());
        item.set_enabled(false).unwrap();
        assert!(!item.is_enabled().unwrap());
    }

    /// Boot sync is a no-op when the OS already matches (no `set_enabled`
    /// call → no duplicate login item) and flips when it differs.
    #[test]
    fn sync_from_config_skips_matching_state() {
        let item = StubLoginItem::new();
        sync_from_config(&item, false).unwrap();
        assert_eq!(item.set_calls(), 0, "already off: no write");

        sync_from_config(&item, true).unwrap();
        assert!(item.is_enabled().unwrap());
        assert_eq!(item.set_calls(), 1);

        // Boot again with the same flag: still exactly one write.
        sync_from_config(&item, true).unwrap();
        assert_eq!(item.set_calls(), 1);
    }
}
