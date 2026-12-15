//! Window containers: the menubar popup, the preferences window and the
//! appearance helper shared by the boot path and the preferences' live
//! theme select.

pub mod menubar;
pub mod prefs;
pub mod theme_exact;

use gitlabradar_core::models::Theme as CoreTheme;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::App;

/// Applies the configured theme; `system` tracks the macOS appearance.
/// Shared by the boot path (`main`) and the preferences window's General
/// page, which re-applies it live when the theme select changes.
pub fn apply_theme(theme: CoreTheme, cx: &mut App) {
    match theme {
        CoreTheme::System => Theme::sync_system_appearance(None, cx),
        CoreTheme::Light => Theme::change(ThemeMode::Light, None, cx),
        CoreTheme::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
}
