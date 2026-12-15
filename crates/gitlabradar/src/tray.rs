//! Tray status item: the menu-bar icon fed by the radar state.
//!
//! Built on `tray-icon` (controller ruling, Task 14 fix round) with a
//! **menu-first** interaction: any click — left or right — pops the native
//! menu, whose first entry "Open GitLabRadar" fires the `open_popup`
//! callback (Task 15 toggles the popup on it). The remaining entries
//! (Refresh / Preferences… / Check for updates… / Quit) map to the other
//! callbacks.
//!
//! Why not the Electron split (left click → popup, right click → menu)?
//! Verified on macOS 26 across the whole tool chain: tray-icon's click view
//! never receives mouse events (it is framed in window-space inside the
//! button), the button's target/action does not fire for real clicks, and
//! an attached menu swallows clicks before any action — so a click
//! distinction is unreachable; the ruling chose the menu-first fallback.
//! Menu activations flow through `MenuEvent::set_event_handler` into a
//! GPUI main-thread pump (`AsyncApp` is `!Send`, the handler is not).
//!
//! `set_status` swaps the colored icon as the radar status changes. The
//! 32×32 `@2x` PNG is used directly: tray-icon re-encodes the icon to PNG
//! for `NSImage` and scales it to an 18 pt bar height, which stays crisp on
//! Retina.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use gitlabradar_core::models::UpdateInfo;
use gitlabradar_core::polling::TrayStatus;
use gpui_kit::{App, Entity, Global};
use tray_icon::menu::MenuEvent;
use tray_icon::{TrayIcon, TrayIconBuilder};

/// An app-supplied tray reaction, run on the main thread.
pub type TrayCallback = Arc<dyn Fn(&mut App) + Send + Sync>;

/// The six reactions the tray can trigger. `open_popup` fires from the
/// menu's "Open GitLabRadar" entry; the rest map to the other entries —
/// `open_update` from the conditional "Update available: v…" entry (Task 22,
/// present only while an update is detected).
#[derive(Clone)]
pub struct TrayCallbacks {
    pub open_popup: TrayCallback,
    pub open_prefs: TrayCallback,
    pub refresh: TrayCallback,
    pub check_updates: TrayCallback,
    pub open_update: TrayCallback,
    pub quit: TrayCallback,
}

/// The app-lifetime tray mount. The controller must outlive the GPUI run
/// closure (dropping it removes the native status item), so `main` parks it
/// in a [`TrayGlobal`].
pub struct TrayController {
    tray: Option<TrayIcon>,
    current: Cell<TrayStatus>,
    /// Detected update (Task 22): drives the conditional menu entry. Kept
    /// here so the menu can be rebuilt without re-reading the model.
    update: RefCell<Option<UpdateInfo>>,
}

/// Global slot keeping the tray alive for the whole application run.
///
/// The controller sits in an entity so callers clone the handle out of the
/// global and then update it (a `&G` borrow cannot also hand out the
/// `&mut App` the methods take).
pub struct TrayGlobal(pub Entity<TrayController>);

impl Global for TrayGlobal {}

/// A menu activation queued for the GPUI main-thread pump.
struct MenuActivation(String);

impl TrayController {
    /// Creates the status item with the native menu attached and installs
    /// the event bridge to the GPUI main thread.
    pub fn new(
        cx: &mut App,
        callbacks: TrayCallbacks,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let (activations, receiver) = async_channel::unbounded::<MenuActivation>();

        // Menu activations arrive on the main thread, but the handler bound
        // is `Send + Sync`; queue instead of touching GPUI from here.
        MenuEvent::set_event_handler(Some({
            let activations = activations.clone();
            move |event: MenuEvent| {
                let _ = activations.try_send(MenuActivation(event.id().0.clone()));
            }
        }));

        let tray = TrayIconBuilder::new()
            .with_id("com.tourniercy.gitlabradar.tray")
            .with_icon(icon_for(TrayStatus::Gray))
            .with_tooltip("GitLabRadar")
            .with_menu(Box::new(build_menu(None)?))
            .build()?;

        // Pump: one queued activation → one callback on the GPUI main thread.
        cx.spawn(async move |cx| {
            while let Some(id) = receiver.recv().await.ok().map(|a| a.0) {
                let callback = match id.as_str() {
                    "open" => callbacks.open_popup.clone(),
                    "refresh" => callbacks.refresh.clone(),
                    "preferences" => callbacks.open_prefs.clone(),
                    "check-updates" => callbacks.check_updates.clone(),
                    "update-available" => callbacks.open_update.clone(),
                    "quit" => callbacks.quit.clone(),
                    _ => continue,
                };
                cx.update(|cx| callback(cx));
            }
        })
        .detach();

        Ok(Self {
            tray: Some(tray),
            current: Cell::new(TrayStatus::Gray),
            update: RefCell::new(None),
        })
    }

    /// Tray-less controller for headless tests and platforms where the
    /// status item could not be created: [`Self::set_status`] only tracks
    /// the current icon id.
    pub fn detached() -> Self {
        Self {
            tray: None,
            current: Cell::new(TrayStatus::Gray),
            update: RefCell::new(None),
        }
    }

    /// Swaps the conditional "Update available" menu entry in (Task 22) or
    /// out, rebuilding the menu. A no-op while `update` is unchanged and on
    /// controllers without a native status item.
    pub fn set_update(&self, _cx: &mut App, update: Option<UpdateInfo>) {
        if *self.update.borrow() == update {
            return;
        }
        *self.update.borrow_mut() = update.clone();
        let Some(tray) = &self.tray else { return };
        let label = update.as_ref().map(|info| update_label(&info.version));
        let menu = match build_menu(label.as_deref()) {
            Ok(menu) => menu,
            Err(err) => {
                eprintln!("gitlabradar: tray menu rebuild failed: {err}");
                return;
            }
        };
        tray.set_menu(Some(Box::new(menu)));
    }

    /// The icon id currently shown (what `set_status` last applied).
    pub fn status(&self) -> TrayStatus {
        self.current.get()
    }

    /// Swaps the menu-bar icon when `status` changed; a no-op otherwise and
    /// on controllers without a native status item.
    pub fn set_status(&self, _cx: &mut App, status: TrayStatus) {
        // `_cx` keeps the task-14 interface (`set_status(&self, cx, status)`);
        // tray-icon swaps the icon without a GPUI context.
        if self.current.get() == status {
            return;
        }
        self.current.set(status);
        let Some(tray) = &self.tray else { return };
        if let Err(err) = tray.set_icon(Some(icon_for(status))) {
            eprintln!("gitlabradar: tray icon update failed: {err}");
        }
    }
}

/// The conditional update entry's label (Task 22): the released version,
/// `v`-prefixed like the git tag.
fn update_label(version: &str) -> String {
    format!("Update available: v{version}")
}

/// Open (→ `open_popup`, Task 15) / Refresh / Preferences… / [Update
/// available: vX — Task 22, while one is detected] / Check for updates… /
/// Quit GitLabRadar. The menu pops on any click (menu-first UX — see the
/// module docs); item ids are the dispatch keys in the event pump.
fn build_menu(
    update: Option<&str>,
) -> Result<tray_icon::menu::Menu, Box<dyn std::error::Error + Send + Sync>> {
    use tray_icon::menu::{MenuItem, PredefinedMenuItem};
    let menu = tray_icon::menu::Menu::with_id("gitlabradar-menu");
    menu.append(&MenuItem::with_id("open", "Open GitLabRadar", true, None))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id("refresh", "Refresh", true, None))?;
    menu.append(&MenuItem::with_id(
        "preferences",
        "Preferences…",
        true,
        None,
    ))?;
    menu.append(&PredefinedMenuItem::separator())?;
    if let Some(label) = update {
        menu.append(&MenuItem::with_id("update-available", label, true, None))?;
    }
    menu.append(&MenuItem::with_id(
        "check-updates",
        "Check for updates…",
        true,
        None,
    ))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id("quit", "Quit GitLabRadar", true, None))?;
    Ok(menu)
}

// The status placeholder icons, generated over the TS app palette. The @2x
// bitmap feeds the tray directly: tray-icon re-encodes it for `NSImage` and
// scales to an 18 pt bar height, staying crisp on Retina.
const ICON_GRAY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray/tray-gray@2x.png"
));
const ICON_RED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray/tray-red@2x.png"
));
const ICON_ORANGE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray/tray-orange@2x.png"
));
const ICON_GREEN: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray/tray-green@2x.png"
));

/// Decodes the status's PNG into a tray icon. Icon swaps are rare (status
/// changes only), so the decode is not cached.
pub fn icon_for(status: TrayStatus) -> tray_icon::Icon {
    let bytes = match status {
        TrayStatus::Gray => ICON_GRAY,
        TrayStatus::Red => ICON_RED,
        TrayStatus::Orange => ICON_ORANGE,
        TrayStatus::Green => ICON_GREEN,
    };
    let image = image::load_from_memory(bytes)
        .expect("tray icon PNG decodes")
        .to_rgba8();
    let (width, height) = image.dimensions();
    tray_icon::Icon::from_rgba(image.into_raw(), width, height).expect("decoded icon is valid RGBA")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    /// Every status has a real 32×32 sRGBA bitmap behind it (the committed
    /// PNG decodes) in its own color. Sampled point: the top-left head dot's
    /// center — opaque in the MR-glyph design (Task 23) where the bitmap
    /// middle is the gap between the heads.
    #[test]
    fn tray_icons_decode_as_distinct_32px_bitmaps() {
        let mut colors = Vec::new();
        for status in [
            TrayStatus::Red,
            TrayStatus::Orange,
            TrayStatus::Green,
            TrayStatus::Gray,
        ] {
            let image = image::load_from_memory(match status {
                TrayStatus::Red => ICON_RED,
                TrayStatus::Orange => ICON_ORANGE,
                TrayStatus::Green => ICON_GREEN,
                TrayStatus::Gray => ICON_GRAY,
            })
            .expect("PNG decodes")
            .to_rgba8();
            assert_eq!(image.dimensions(), (32, 32));
            let center = image.get_pixel(8, 8);
            assert_eq!(center.0[3], 255, "{status:?}: head pixel opaque");
            colors.push((status, center.0[0], center.0[1], center.0[2]));
        }
        let mut distinct: Vec<_> = colors.iter().map(|c| (c.1, c.2, c.3)).collect();
        distinct.sort();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            4,
            "each status must have its own color: {colors:?}"
        );
        // `icon_for` runs the same decode through tray-icon's validation.
        for status in [
            TrayStatus::Red,
            TrayStatus::Orange,
            TrayStatus::Green,
            TrayStatus::Gray,
        ] {
            let _ = icon_for(status);
        }
    }

    /// The conditional entry's label (Task 22): `v`-prefixed released
    /// version, as in the task brief's "Update available: vX".
    #[test]
    fn update_label_carries_the_version() {
        assert_eq!(update_label("0.3.0"), "Update available: v0.3.0");
    }

    /// `set_update` on a tray-less controller: stores the state, skips
    /// redundant swaps, never panics without a native status item. (The
    /// `build_menu` variants themselves cannot be constructed here — muda
    /// menus need the main thread — so the menu shape is verified live in
    /// the Task 22 on-macOS pass.)
    #[gpui_kit::test]
    fn set_update_tracks_state_without_tray(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let tray = TrayController::detached();
            let info = Some(UpdateInfo {
                version: "0.3.0".into(),
                url: "https://github.com/rilcydev/GitLabRadar/releases/tag/v0.3.0".into(),
            });
            tray.set_update(cx, info.clone());
            tray.set_update(cx, info.clone());
            tray.set_update(cx, None);
        });
    }
}
