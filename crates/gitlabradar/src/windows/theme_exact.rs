//! Shared native artwork and the two palettes from `src/renderer/styles/tokens.css`.

use std::future::Future;
use std::io::Cursor;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use gpui_kit::component::Theme;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, linear_color_stop, linear_gradient, px, svg, white, App, Asset, Background,
    BoxShadow, Div, FontWeight, Hsla, ImageCacheError, ImageSource, IntoElement, ObjectFit,
    RenderImage, SharedString, StyledImage, Svg,
};
use image::{Frame, ImageReader, Rgba, RgbaImage};

use crate::state::GITLAB_RUNTIME;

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

pub struct Palette {
    pub base: Hsla,
    pub elevated: Hsla,
    pub card: Hsla,
    pub card_hover: Hsla,
    pub card_active: Hsla,
    pub input: Hsla,
    pub border: Hsla,
    pub highlight: Hsla,
    pub primary: Hsla,
    pub secondary: Hsla,
    pub tertiary: Hsla,
    pub muted: Hsla,
    pub prefs_base: Hsla,
    pub prefs_elevated: Hsla,
    pub prefs_card: Hsla,
    pub prefs_card_hover: Hsla,
    pub shadow_md: Hsla,
    pub shadow_lg: Hsla,
}

const DARK: Palette = Palette {
    base: hsla(0x0a0a0b, 1.0),
    elevated: hsla(0x121214, 0.85),
    card: hsla(0x1c1c20, 0.6),
    card_hover: hsla(0x26262d, 0.7),
    card_active: hsla(0x30303a, 0.8),
    input: hsla(0x141418, 0.8),
    border: hsla(0xffffff, 0.08),
    highlight: hsla(0xffffff, 0.04),
    primary: hsla(0xffffff, 0.95),
    secondary: hsla(0xffffff, 0.55),
    tertiary: hsla(0xffffff, 0.35),
    muted: hsla(0xffffff, 0.2),
    prefs_base: hsla(0x0a0a0b, 1.0),
    prefs_elevated: hsla(0x121214, 0.95),
    prefs_card: hsla(0x1c1c20, 0.6),
    prefs_card_hover: hsla(0x26262d, 0.7),
    shadow_md: hsla(0, 0.4),
    shadow_lg: hsla(0, 0.5),
};

const LIGHT: Palette = Palette {
    base: hsla(0xf8f9fa, 1.0),
    elevated: hsla(0xffffff, 0.9),
    card: hsla(0xffffff, 0.7),
    card_hover: hsla(0xf5f5fa, 0.9),
    card_active: hsla(0xebebf5, 1.0),
    input: hsla(0xf5f5fa, 0.9),
    border: hsla(0, 0.08),
    highlight: hsla(0xffffff, 0.5),
    primary: hsla(0, 0.9),
    secondary: hsla(0, 0.55),
    tertiary: hsla(0, 0.35),
    muted: hsla(0, 0.15),
    prefs_base: hsla(0xf5f5f7, 1.0),
    prefs_elevated: hsla(0xffffff, 0.95),
    prefs_card: hsla(0xffffff, 0.8),
    prefs_card_hover: hsla(0xfafaff, 0.9),
    shadow_md: hsla(0, 0.12),
    shadow_lg: hsla(0, 0.16),
};

pub fn palette(theme: &Theme) -> &'static Palette {
    if theme.is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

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

pub const LOGO: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M22.65 14.39L12 22.13 1.35 14.39a.84.84 0 0 1-.3-.94l1.22-3.78 2.44-7.51A.42.42 0 0 1 4.82 2a.43.43 0 0 1 .58 0 .42.42 0 0 1 .11.18l2.44 7.49h8.1l2.44-7.51A.42.42 0 0 1 18.6 2a.43.43 0 0 1 .58 0 .42.42 0 0 1 .11.18l2.44 7.51L23 13.45a.84.84 0 0 1-.35.94z"/></svg>"#;
pub const CLOSE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z"/></svg>"#;
pub const DOWNLOAD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z"/></svg>"#;

pub fn icon(data: &'static [u8], size: f32, color: Hsla) -> Svg {
    svg()
        .data(data)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

pub fn shadow(y: f32, blur: f32, color: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), color).blur_radius(px(blur))
}

pub fn glow(p: &Palette, blur: f32) -> Vec<BoxShadow> {
    vec![
        shadow(4., 16., p.shadow_md),
        shadow(0., blur, TOKEN_ACCENT_PURPLE_GLOW),
    ]
}

/// The CSS gradients use percentage centers, farthest-corner ellipses and a
/// transparent stop at 50%. Cache one normalized texture per window/theme;
/// resizing only stretches it, without a new allocation or rasterization.
pub fn mesh(theme: &Theme, preferences: bool) -> impl IntoElement {
    static MESHES: [OnceLock<Arc<RenderImage>>; 4] = [const { OnceLock::new() }; 4];
    let dark = theme.is_dark();
    let index = usize::from(dark) * 2 + usize::from(preferences);
    let texture = MESHES[index].get_or_init(|| {
        let p = palette(theme);
        let base = if preferences { p.prefs_base } else { p.base };
        let base = gpui_kit::Rgba::from(base);
        let (purple, blue, green) = if dark {
            (0.15, 0.1, 0.08)
        } else {
            (0.08, 0.05, 0.04)
        };
        let layers = if preferences {
            [
                (1., 1., blue, TOKEN_ACCENT_BLUE),
                (0., 0., purple, TOKEN_ACCENT_PURPLE),
                (0., 0., 0., TOKEN_ACCENT_GREEN),
            ]
        } else {
            [
                (0., 0.5, green, TOKEN_ACCENT_GREEN),
                (0.8, 0., blue, TOKEN_ACCENT_BLUE),
                (0.4, 0.2, purple, TOKEN_ACCENT_PURPLE),
            ]
        };
        let layers = layers.map(|(x, y, alpha, color): (f32, f32, f32, Hsla)| {
            (
                x,
                y,
                std::f32::consts::SQRT_2 / x.max(1. - x),
                std::f32::consts::SQRT_2 / y.max(1. - y),
                alpha,
                gpui_kit::Rgba::from(color),
            )
        });
        const SIDE: u32 = 160;
        let pixels = RgbaImage::from_fn(SIDE, SIDE, |x, y| {
            let x = (x as f32 + 0.5) / SIDE as f32;
            let y = (y as f32 + 0.5) / SIDE as f32;
            let mut out = base;
            for (cx, cy, sx, sy, opacity, mut color) in layers {
                let dx = (x - cx) * sx;
                let dy = (y - cy) * sy;
                let distance = dx * dx + dy * dy;
                if distance < 1. && opacity > 0. {
                    color.a = opacity * (1. - distance.sqrt());
                    out = out.blend(color);
                }
            }
            Rgba([
                (out.b * 255.).round() as u8,
                (out.g * 255.).round() as u8,
                (out.r * 255.).round() as u8,
                255,
            ])
        });
        Arc::new(RenderImage::new([Frame::new(pixels)]))
    });
    img(Arc::clone(texture))
        .absolute()
        .inset_0()
        .size_full()
        .object_fit(ObjectFit::Fill)
}

// GPUI's default HTTP client is inert. Use the existing Tokio runtime for
// public avatar URLs, never a GitLab client carrying the account token.
struct Avatar;

impl Asset for Avatar {
    type Source = SharedString;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(url: SharedString, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let download = GITLAB_RUNTIME.spawn(fetch_avatar(url));
        async move {
            let bytes = download
                .await
                .ok()
                .flatten()
                .ok_or_else(|| ImageCacheError::Asset("Avatar unavailable".into()))?;
            let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(4096);
            limits.max_image_height = Some(4096);
            limits.max_alloc = Some(32 * 1024 * 1024);
            reader.limits(limits);
            let mut pixels = reader.decode()?.thumbnail(96, 96).into_rgba8();
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Ok(Arc::new(RenderImage::new([Frame::new(pixels)])))
        }
    }
}

async fn fetch_avatar(url: SharedString) -> Option<Vec<u8>> {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut response = CLIENT
        .get(url.as_str())
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let length = response.content_length().unwrap_or_default();
    if length > LIMIT as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(length as usize);
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

pub fn avatar_image(url: &str) -> gpui_kit::Img {
    let url = SharedString::from(url.to_owned());
    let source = ImageSource::Custom(Arc::new(move |window, cx| {
        window.use_asset::<Avatar>(&url, cx)
    }));
    img(source).object_fit(ObjectFit::Cover)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AvatarKind {
    Author,
    Stack,
    Note,
    Member,
}

pub fn avatar(name: &str, url: &str, kind: AvatarKind, theme: &Theme) -> Div {
    let p = palette(theme);
    let (size, font_size) = match kind {
        AvatarKind::Author => (28., 11.),
        AvatarKind::Stack => (20., 8.),
        AvatarKind::Note => (20., 9.),
        AvatarKind::Member => (22., 10.),
    };
    let initial = name
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    let placeholder = move || {
        div()
            .size_full()
            .rounded_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(if kind == AvatarKind::Author {
                gradient_purple()
            } else {
                gradient_blue()
            })
            .text_size(px(font_size))
            .line_height(px(size * 0.6))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(white())
            .child(initial.clone())
            .into_any_element()
    };
    let frame = div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .overflow_hidden()
        .when(kind == AvatarKind::Stack, |el| {
            el.border_2().border_color(p.card)
        });
    if url.is_empty() {
        return frame.child(placeholder());
    }
    frame.child(
        avatar_image(url)
            .size_full()
            .rounded_full()
            .when(kind == AvatarKind::Author, |el| {
                el.border_2().border_color(p.border)
            })
            .with_loading(placeholder.clone())
            .with_fallback(placeholder),
    )
}
