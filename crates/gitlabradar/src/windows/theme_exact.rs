//! Exact design tokens from `src/renderer/styles/tokens.css` and the CSS
//! module literals used by the developer/PO surfaces.
//!
//! The GPUI rewrite originally approximated the Electron palette with
//! gpui-kit's Tailwind-derived theme tokens (orange → yellow, purple →
//! magenta, 4 text tiers → 2, missing border tints). This module ports the
//! real values as `gpui::Hsla` constants so each surface can use the exact
//! palette. Names mirror the TS custom properties; `TOKEN_SUCCESS`/
//! `TOKEN_DANGER`/`TOKEN_INFO`/`TOKEN_WARNING` are the semantic aliases
//! from `global.css` / `tokens.css`.
//!
//! Values are the dark-theme palette (`:root` in `tokens.css`); the light
//! media-query values are not switched at runtime (the GPUI theme mode is
//! not consulted by these surfaces — documented in the fidelity report).

use gpui_kit::{linear_color_stop, linear_gradient, Background, Hsla};

/// Hex + alpha → [`Hsla`], matching `gpui::Hsla::from(Rgba)`.
const fn hsla(hex: u32, alpha: f32) -> Hsla {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;

    let max = if r > g {
        if r > b {
            r
        } else {
            b
        }
    } else if g > b {
        g
    } else {
        b
    };
    let min = if r < g {
        if r < b {
            r
        } else {
            b
        }
    } else if g < b {
        g
    } else {
        b
    };
    let delta = max - min;
    let l = (max + min) / 2.0;
    let s = if l == 0.0 || l == 1.0 {
        0.0
    } else if l < 0.5 {
        delta / (2.0 * l)
    } else {
        delta / (2.0 - 2.0 * l)
    };
    let h = if delta == 0.0 {
        0.0
    } else if max == r {
        let mut x = (g - b) / delta;
        if x < 0.0 {
            x += 6.0;
        }
        x / 6.0
    } else if max == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    Hsla { h, s, l, a: alpha }
}

// ── Surfaces / backgrounds (tokens.css) ─────────────────────────────────
/// `--bg-base-menubar` `#0a0a0b`.
pub const TOKEN_BG_BASE: Hsla = hsla(0x0A0A0B, 1.0);
/// `--bg-elevated-menubar` `rgba(18, 18, 20, 0.85)`.
pub const TOKEN_BG_ELEVATED: Hsla = hsla(0x121214, 0.85);
/// `--bg-card-menubar` `rgba(28, 28, 32, 0.6)`.
pub const TOKEN_BG_CARD: Hsla = hsla(0x1C1C20, 0.6);
/// `--bg-card-hover-menubar` `rgba(38, 38, 45, 0.7)`.
pub const TOKEN_BG_CARD_HOVER: Hsla = hsla(0x26262D, 0.7);
/// `--bg-card-active` `rgba(48, 48, 58, 0.8)`.
pub const TOKEN_BG_CARD_ACTIVE: Hsla = hsla(0x30303A, 0.8);
/// `--bg-input` `rgba(20, 20, 24, 0.8)`.
pub const TOKEN_BG_INPUT: Hsla = hsla(0x141418, 0.8);
/// `--glass-border` `rgba(255, 255, 255, 0.08)`.
pub const TOKEN_GLASS_BORDER: Hsla = hsla(0xFFFFFF, 0.08);
/// `--glass-highlight` `rgba(255, 255, 255, 0.04)`.
pub const TOKEN_GLASS_HIGHLIGHT: Hsla = hsla(0xFFFFFF, 0.04);

// ── Text tiers (tokens.css) ─────────────────────────────────────────────
/// `--text-primary` `rgba(255, 255, 255, 0.95)`.
pub const TOKEN_TEXT_PRIMARY: Hsla = hsla(0xFFFFFF, 0.95);
/// `--text-secondary` `rgba(255, 255, 255, 0.55)`.
pub const TOKEN_TEXT_SECONDARY: Hsla = hsla(0xFFFFFF, 0.55);
/// `--text-tertiary` `rgba(255, 255, 255, 0.35)`.
pub const TOKEN_TEXT_TERTIARY: Hsla = hsla(0xFFFFFF, 0.35);
/// `--text-muted` `rgba(255, 255, 255, 0.2)`.
pub const TOKEN_TEXT_MUTED: Hsla = hsla(0xFFFFFF, 0.2);

// ── Accents (tokens.css) ────────────────────────────────────────────────
/// `--accent-purple` `#8B5CF6`.
pub const TOKEN_ACCENT_PURPLE: Hsla = hsla(0x8B5CF6, 1.0);
/// `--accent-purple-glow` `rgba(139, 92, 246, 0.4)`.
pub const TOKEN_ACCENT_PURPLE_GLOW: Hsla = hsla(0x8B5CF6, 0.4);
/// `--accent-blue` `#3B82F6`.
pub const TOKEN_ACCENT_BLUE: Hsla = hsla(0x3B82F6, 1.0);
/// `--accent-blue-glow` `rgba(59, 130, 246, 0.4)`.
pub const TOKEN_ACCENT_BLUE_GLOW: Hsla = hsla(0x3B82F6, 0.4);
/// `--accent-cyan` `#06B6D4`.
pub const TOKEN_ACCENT_CYAN: Hsla = hsla(0x06B6D4, 1.0);
/// `--accent-green` `#10B981`.
pub const TOKEN_ACCENT_GREEN: Hsla = hsla(0x10B981, 1.0);
/// `--accent-green-glow` `rgba(16, 185, 129, 0.4)`.
pub const TOKEN_ACCENT_GREEN_GLOW: Hsla = hsla(0x10B981, 0.4);
/// `--accent-orange` `#F59E0B`.
pub const TOKEN_ACCENT_ORANGE: Hsla = hsla(0xF59E0B, 1.0);
/// `--accent-orange-glow` `rgba(245, 158, 11, 0.4)`.
pub const TOKEN_ACCENT_ORANGE_GLOW: Hsla = hsla(0xF59E0B, 0.4);
/// `--accent-red` `#EF4444`.
pub const TOKEN_ACCENT_RED: Hsla = hsla(0xEF4444, 1.0);
/// `--accent-red-glow` `rgba(239, 68, 68, 0.4)`.
pub const TOKEN_ACCENT_RED_GLOW: Hsla = hsla(0xEF4444, 0.4);

/// Semantic alias (`global.css` / `tokens.css` success = accent-green).
pub const TOKEN_SUCCESS: Hsla = TOKEN_ACCENT_GREEN;
/// Semantic alias (danger/error = accent-red).
pub const TOKEN_DANGER: Hsla = TOKEN_ACCENT_RED;
/// Semantic alias (info = accent-blue).
pub const TOKEN_INFO: Hsla = TOKEN_ACCENT_BLUE;
/// Semantic alias (warning = accent-orange).
pub const TOKEN_WARNING: Hsla = TOKEN_ACCENT_ORANGE;

// ── CSS-module literals (not in tokens.css) ─────────────────────────────
/// `.item-time-badge.badgeAlert` / `.age-alert` `#f97316`.
pub const ALERT_ORANGE: Hsla = hsla(0xF97316, 1.0);
/// `.age-alert` gradient end `#ea580c`.
pub const ALERT_ORANGE_DARK: Hsla = hsla(0xEA580C, 1.0);
/// `.badgeCritical` text `#f87171`.
pub const CRITICAL_RED_LIGHT: Hsla = hsla(0xF87171, 1.0);
/// `.age-critical` gradient end `#b91c1c`.
pub const CRITICAL_RED_DARK: Hsla = hsla(0xB91C1C, 1.0);

/// `--gradient-purple` end `#6366F1`.
pub const GRADIENT_PURPLE_END: Hsla = hsla(0x6366F1, 1.0);
/// `--gradient-blue` end `#1D4ED8`.
pub const GRADIENT_BLUE_END: Hsla = hsla(0x1D4ED8, 1.0);
/// `--gradient-green` end `#059669`.
pub const GRADIENT_GREEN_END: Hsla = hsla(0x059669, 1.0);
/// `--gradient-orange` end `#D97706`.
pub const GRADIENT_ORANGE_END: Hsla = hsla(0xD97706, 1.0);
/// `--gradient-red` end `#DC2626`.
pub const GRADIENT_RED_END: Hsla = hsla(0xDC2626, 1.0);

// ── Radii (tokens.css) ──────────────────────────────────────────────────
/// `--radius-sm` `8px`.
pub const RADIUS_SM: f32 = 8.0;
/// `--radius-md` `12px`.
pub const RADIUS_MD: f32 = 12.0;
/// `--radius-lg` `16px`.
pub const RADIUS_LG: f32 = 16.0;
/// `--radius-xl` `20px`.
pub const RADIUS_XL: f32 = 20.0;

// ── Gradients (tokens.css) ──────────────────────────────────────────────
/// `linear-gradient(135deg, #8B5CF6 0%, #6366F1 100%)`.
pub fn gradient_purple() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(TOKEN_ACCENT_PURPLE, 0.0),
        linear_color_stop(GRADIENT_PURPLE_END, 1.0),
    )
}

/// `linear-gradient(135deg, #3B82F6 0%, #1D4ED8 100%)`.
pub fn gradient_blue() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(TOKEN_ACCENT_BLUE, 0.0),
        linear_color_stop(GRADIENT_BLUE_END, 1.0),
    )
}

/// `linear-gradient(135deg, #10B981 0%, #059669 100%)`.
pub fn gradient_green() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(TOKEN_ACCENT_GREEN, 0.0),
        linear_color_stop(GRADIENT_GREEN_END, 1.0),
    )
}

/// `linear-gradient(135deg, #F59E0B 0%, #D97706 100%)`.
pub fn gradient_orange() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(TOKEN_ACCENT_ORANGE, 0.0),
        linear_color_stop(GRADIENT_ORANGE_END, 1.0),
    )
}

/// `linear-gradient(135deg, #EF4444 0%, #DC2626 100%)`.
pub fn gradient_red() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(TOKEN_ACCENT_RED, 0.0),
        linear_color_stop(GRADIENT_RED_END, 1.0),
    )
}

/// Vertical two-stop gradient (`linear-gradient(180deg, from, to)`), used
/// by the MR age-indicator bar.
pub fn gradient_vertical(from: Hsla, to: Hsla) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
}
