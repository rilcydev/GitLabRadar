//! Tray status item: the menu-bar icon fed by the radar state.
//!
//! Built on `tray-host-gpui` (fork rev bf9bf7da): the status item owns a
//! native menu, the left click dispatches a GPUI action (`OpenTrayPopup`,
//! the Task 15 popup toggles on it), and [`TrayController::set_status`]
//! swaps the colored icon as the radar status changes.
//!
//! Fork constraints discovered from the vendored sources (see
//! `.superpowers/sdd/2026-12-14-rust-gpui-rewrite/task-14-report.md`):
//! - `LeftClick` is fixed at creation and mutually exclusive with an
//!   attached native menu per click on macOS (one `NSStatusItem` button);
//! - multi-scale icon bitmaps are broken at this revision (`TrayIconImage`
//!   validates byte length against `width * height` while backends treat
//!   the bytes as `pixel_width × pixel_height`), so only the 16×16 1x PNG
//!   is embedded; the `@2x` files stay in `assets/icons` for Task 23.

use std::cell::Cell;
use std::sync::Arc;

use gitlabradar_core::polling::TrayStatus;
use gpui_kit::{actions, App, Entity, Global};
use tray_core::{TrayError, TrayIcon, TrayIconBitmap, TrayIconImage};
use tray_host_gpui::{tray_menu, LeftClick, Tray, TrayMenu, TrayOptions};

actions!(gitlabradar, [OpenTrayPopup]);

/// An app-supplied tray reaction, run on the main thread.
pub type TrayCallback = Arc<dyn Fn(&mut App) + Send + Sync>;

/// The five reactions the tray can trigger. `open_popup` fires on the left
/// click; the rest map to the native menu entries.
#[derive(Clone)]
pub struct TrayCallbacks {
    pub open_popup: TrayCallback,
    pub open_prefs: TrayCallback,
    pub refresh: TrayCallback,
    pub check_updates: TrayCallback,
    pub quit: TrayCallback,
}

/// The app-lifetime tray mount. The controller must outlive the GPUI run
/// closure (dropping the last [`Tray`] handle cancels its driver tasks), so
/// `main` parks it in a [`TrayGlobal`].
pub struct TrayController {
    tray: Option<Tray>,
    current: Cell<TrayStatus>,
}

/// Global slot keeping the tray alive for the whole application run.
///
/// The controller sits in an entity so callers clone the handle out of the
/// global and then update it (a `&G` borrow cannot also hand out the
/// `&mut App` the methods take).
pub struct TrayGlobal(pub Entity<TrayController>);

impl Global for TrayGlobal {}

impl TrayController {
    /// Creates the status item (left click → [`OpenTrayPopup`]) and installs
    /// the native menu wired to `callbacks`.
    pub fn new(cx: &mut App, callbacks: TrayCallbacks) -> Result<Self, TrayError> {
        let tray = Tray::new(
            cx,
            TrayOptions::builder("com.tourniercy.gitlabradar.tray")
                .with_left_click(LeftClick::Action(Arc::new(OpenTrayPopup)))
                .with_tooltip("GitLabRadar")
                .build(),
        )?;
        tray.set_menu(cx, build_menu(&callbacks))?;
        cx.on_action(move |_: &OpenTrayPopup, cx| (callbacks.open_popup)(cx));
        Ok(Self {
            tray: Some(tray),
            current: Cell::new(TrayStatus::Gray),
        })
    }

    /// Tray-less controller for headless tests and platforms where the
    /// status item could not be created: [`Self::set_status`] only tracks
    /// the current icon id.
    pub fn detached() -> Self {
        Self {
            tray: None,
            current: Cell::new(TrayStatus::Gray),
        }
    }

    /// The icon id currently shown (what `set_status` last applied).
    pub fn status(&self) -> TrayStatus {
        self.current.get()
    }

    /// Swaps the menu-bar icon when `status` changed; a no-op otherwise and
    /// on controllers without a native status item.
    pub fn set_status(&self, cx: &mut App, status: TrayStatus) {
        if self.current.get() == status {
            return;
        }
        self.current.set(status);
        let Some(tray) = &self.tray else { return };
        if let Err(err) = tray.set_icon(cx, Some(icon_for(status))) {
            eprintln!("gitlabradar: tray icon update failed: {err}");
        }
    }
}

/// Refresh → Preferences… / Check for updates… / Quit, matching the
/// Electron menu (update entry becomes live in Task 22).
fn build_menu(callbacks: &TrayCallbacks) -> TrayMenu {
    tray_menu(|m| {
        m.callback("Refresh", boxed(Arc::clone(&callbacks.refresh)));
        m.callback("Preferences…", boxed(Arc::clone(&callbacks.open_prefs)));
        m.separator();
        m.callback(
            "Check for updates…",
            boxed(Arc::clone(&callbacks.check_updates)),
        );
        m.separator();
        m.callback("Quit GitLabRadar", boxed(Arc::clone(&callbacks.quit)));
    })
}

fn boxed(callback: TrayCallback) -> Box<dyn FnMut(&mut App) + Send> {
    Box::new(move |cx: &mut App| callback(cx))
}

// The status placeholder icons, generated over the TS app palette. Only the
// 1x PNG is embedded (see the module docs for the fork's scale-2 breakage).
const ICON_GRAY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray-gray.png"
));
const ICON_RED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray-red.png"
));
const ICON_ORANGE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray-orange.png"
));
const ICON_GREEN: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/icons/tray-green.png"
));

/// Decodes the status's PNG into a tray bitmap. Icon swaps are rare
/// (status changes only), so the decode is not cached.
pub fn icon_for(status: TrayStatus) -> TrayIcon {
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
    let rgba = image.into_raw();
    TrayIcon::Bitmap(
        TrayIconBitmap::builder()
            .with_image(TrayIconImage::new(width, height, 1, rgba).expect("decoded icon fits"))
            .build(),
    )
}
