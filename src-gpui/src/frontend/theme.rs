//! Loads `resources/theme.json` into the semantic [`Palette`] and resolves the
//! theme's font stacks. The only file allowed to contain `rgb(`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{
    App, Hsla,
    component::{Theme, ThemeMode},
    rgb,
};
use serde_json::Value;

/// Design tokens source of truth: `resources/theme.json` at the repository root.
pub fn theme_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("resources")
        .join("theme.json")
}

/// Reads the theme file, reporting only a summary on failure (never the path).
fn read_theme_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read theme.json: {}", error.kind()))
}

/// Resolves a `#rrggbb` token to a GPUI color.
pub fn color_from_hex(text: &str) -> Result<Hsla, String> {
    let digits = text
        .strip_prefix('#')
        .filter(|digits| digits.len() == 6 && digits.is_ascii())
        .ok_or_else(|| format!("`{text}` is not a `#rrggbb` color"))?;
    let value = u32::from_str_radix(digits, 16)
        .map_err(|error| format!("`{text}` is not a `#rrggbb` color: {error}"))?;
    Ok(Hsla::from(rgb(value)))
}

/// Scales a color's alpha by `factor` (0..=1), for tint overlays.
pub fn with_alpha_factor(color: Hsla, factor: f32) -> Hsla {
    let mut scaled = color;
    scaled.a *= factor.clamp(0.0, 1.0);
    scaled
}

/// The theme tokens the view layer consumes, resolved from the theme named by
/// `default` in `resources/theme.json`.
#[derive(Debug, Clone)]
pub struct Palette {
    /// Window canvas background.
    pub canvas: Hsla,
    /// First surface level, used by bars and panels.
    pub surface_1: Hsla,
    /// Second surface level, used by inset controls such as the address bar.
    pub surface_2: Hsla,
    /// Primary foreground text.
    pub fg: Hsla,
    /// Secondary foreground text.
    pub fg_muted: Hsla,
    /// Disabled or decorative foreground text.
    pub fg_faint: Hsla,
    /// Hairline borders and separators.
    pub line: Hsla,
    /// Accent color for selection and highlights.
    pub accent: Hsla,
    /// Selection tint in 0..=1 (the theme stores a percentage).
    pub selection_tint: f32,
    /// Font family preference lists, most preferred first.
    pub ui_fonts: Vec<String>,
    /// Monospace font family preference list, most preferred first.
    pub mono_fonts: Vec<String>,
    /// Small text size in logical pixels.
    pub fs_xs: f32,
    /// Small line height in logical pixels.
    pub lh_xs: f32,
    /// Body text size in logical pixels.
    pub fs_sm: f32,
    /// Body line height in logical pixels.
    pub lh_sm: f32,
    /// Control height in logical pixels.
    pub ctl_h: f32,
    /// List row height in logical pixels.
    pub row_h: f32,
    /// Status bar height in logical pixels.
    pub status_h: f32,
    /// Control horizontal padding in logical pixels.
    pub ctl_px: f32,
    /// Icon size in logical pixels.
    pub icon: f32,
    /// Control corner radius in logical pixels.
    pub radius_ctl: f32,
    /// Fast motion duration.
    pub motion_fast: Duration,
    /// Base motion duration.
    pub motion_base: Duration,
    /// Enter motion duration.
    pub motion_enter: Duration,
}

/// Parses the theme named by `default` into a [`Palette`].
pub fn parse_palette(text: &str) -> Result<Palette, String> {
    let root: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid theme json: {error}"))?;
    let name = root
        .get("default")
        .and_then(Value::as_str)
        .ok_or_else(|| "theme.json is missing a string `default` field".to_owned())?;
    let theme = root
        .get("themes")
        .and_then(|themes| themes.get(name))
        .ok_or_else(|| format!("theme.json has no theme named `{name}`"))?;

    let color = |key: &str| -> Result<Hsla, String> {
        let raw = theme
            .get("color")
            .and_then(|color| color.get(key))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("theme `{name}` is missing a string `color.{key}`"))?;
        color_from_hex(raw)
    };
    let number = |group: &str, key: &str| -> Result<f32, String> {
        theme
            .get(group)
            .and_then(|value| value.get(key))
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .ok_or_else(|| format!("theme `{name}` is missing a number `{group}.{key}`"))
    };
    let positive = |group: &str, key: &str| -> Result<f32, String> {
        let value = number(group, key)?;
        if value.is_finite() && value > 0.0 {
            Ok(value)
        } else {
            Err(format!(
                "theme `{name}` token `{group}.{key}` must be a positive number"
            ))
        }
    };
    let milliseconds = |key: &str| -> Result<Duration, String> {
        number("motion", key).map(|value| Duration::from_millis(value as u64))
    };
    let fonts = |key: &str| -> Result<Vec<String>, String> {
        theme
            .get("font")
            .and_then(|font| font.get(key))
            .and_then(Value::as_array)
            .ok_or_else(|| format!("theme `{name}` is missing a `font.{key}` array"))?
            .iter()
            .map(|family| {
                family
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("`font.{key}` holds a non-string entry"))
            })
            .collect()
    };

    Ok(Palette {
        canvas: color("canvas")?,
        surface_1: color("surface-1")?,
        surface_2: color("surface-2")?,
        fg: color("fg")?,
        fg_muted: color("fg-muted")?,
        fg_faint: color("fg-faint")?,
        line: color("line")?,
        accent: color("accent")?,
        selection_tint: {
            let value = number("tint", "selection")?;
            if !(0.0..=100.0).contains(&value) {
                return Err(format!(
                    "theme `{name}` token `tint.selection` must be within 0..=100"
                ));
            }
            value / 100.0
        },
        ui_fonts: fonts("ui")?,
        mono_fonts: fonts("mono")?,
        fs_xs: positive("type", "fs-xs")?,
        lh_xs: positive("type", "lh-xs")?,
        fs_sm: positive("type", "fs-sm")?,
        lh_sm: positive("type", "lh-sm")?,
        ctl_h: positive("size", "ctl-h")?,
        row_h: positive("size", "row-h")?,
        status_h: positive("size", "status-h")?,
        ctl_px: positive("size", "ctl-px")?,
        icon: positive("size", "icon")?,
        radius_ctl: number("radius", "ctl")?,
        motion_fast: milliseconds("fast")?,
        motion_base: milliseconds("base")?,
        motion_enter: milliseconds("enter")?,
    })
}

/// Reads the theme file and parses the default theme into a [`Palette`].
pub fn load_palette() -> Result<Palette, String> {
    load_palette_from(&theme_path())
}

/// Projects the Winds palette onto the component library's global theme.
///
/// `gpui-component`'s `Input` paints its text, caret and selection from
/// `cx.theme()` on every render, so binding those tokens here is what makes
/// the address bar's editing state use `resources/theme.json` instead of the
/// component library's light default.
pub fn install_component_theme(palette: &Palette, cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.colors.foreground = palette.fg;
        theme.colors.muted_foreground = palette.fg_muted;
        theme.colors.caret = palette.fg;
        theme.colors.selection = with_alpha_factor(palette.accent, palette.selection_tint);
    });
}

/// Parses the default theme from a theme file at `path`.
fn load_palette_from(path: &Path) -> Result<Palette, String> {
    parse_palette(&read_theme_text(path)?)
}

/// The first family from `preferred` that the system has, if any.
pub fn pick_font(available: &[String], preferred: &[String]) -> Option<String> {
    preferred.iter().find_map(|wanted| {
        available
            .iter()
            .find(|installed| {
                installed
                    .trim_start_matches('.')
                    .eq_ignore_ascii_case(wanted)
            })
            .cloned()
    })
}

/// The font families the view layer renders with, resolved once per window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fonts {
    /// Resolved UI font family, if any preferred family is installed.
    pub ui: Option<String>,
    /// Resolved monospace font family, if any preferred family is installed.
    pub mono: Option<String>,
}

impl Fonts {
    /// Picks the first installed family of each theme preference list.
    pub fn resolve(available: &[String], palette: &Palette) -> Self {
        Self {
            ui: pick_font(available, &palette.ui_fonts),
            mono: pick_font(available, &palette.mono_fonts),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Fonts, color_from_hex, load_palette, load_palette_from, parse_palette, pick_font,
        with_alpha_factor,
    };
    use gpui_kit::{Hsla, Rgba};

    fn assert_rgb(color: Hsla, r: u8, g: u8, b: u8) {
        let Rgba {
            r: actual_r,
            g: actual_g,
            b: actual_b,
            a,
        } = Rgba::from(color);
        assert!((actual_r - f32::from(r) / 255.0).abs() < 1e-4);
        assert!((actual_g - f32::from(g) / 255.0).abs() < 1e-4);
        assert!((actual_b - f32::from(b) / 255.0).abs() < 1e-4);
        assert!((a - 1.0).abs() < 1e-4);
    }

    #[test]
    fn resolves_hex_tokens_to_colors() {
        let canvas = color_from_hex("#010102").expect("hex triplet resolves");
        assert_rgb(canvas, 0x01, 0x01, 0x02);
        let accent = color_from_hex("#f2b84b").expect("hex triplet resolves");
        assert_rgb(accent, 0xf2, 0xb8, 0x4b);
        assert!(color_from_hex("010102").is_err());
        assert!(color_from_hex("#01010").is_err());
        assert!(color_from_hex("#zzzzzz").is_err());
    }

    #[test]
    fn scales_only_the_alpha_channel() {
        let base = color_from_hex("#f2b84b").expect("hex triplet resolves");
        let tinted = with_alpha_factor(base, 0.15);
        assert!((tinted.a - base.a * 0.15).abs() < 1e-6);
        assert_eq!((tinted.h, tinted.s, tinted.l), (base.h, base.s, base.l));
        assert_eq!(with_alpha_factor(base, 5.0).a, base.a);
    }

    #[test]
    fn loads_every_palette_token_from_theme_json() {
        use std::time::Duration;

        let palette = load_palette().expect("theme.json should be readable from the repo");
        assert_rgb(palette.canvas, 0x01, 0x01, 0x02);
        assert_rgb(palette.surface_1, 0x0f, 0x10, 0x11);
        assert_rgb(palette.surface_2, 0x14, 0x15, 0x16);
        assert_rgb(palette.fg, 0xec, 0xe8, 0xe2);
        assert_rgb(palette.fg_muted, 0xb5, 0xaf, 0xa6);
        assert_rgb(palette.fg_faint, 0x8b, 0x86, 0x7d);
        assert_rgb(palette.line, 0x21, 0x1f, 0x1d);
        assert_rgb(palette.accent, 0xf2, 0xb8, 0x4b);
        assert_eq!(palette.selection_tint, 0.15);
        assert_eq!(
            palette.ui_fonts,
            ["Noto Sans SC", "Microsoft YaHei UI", "PingFang SC"]
        );
        assert_eq!(
            palette.mono_fonts,
            [
                "JetBrains Mono",
                "Cascadia Mono",
                "Consolas",
                "Microsoft YaHei UI"
            ]
        );
        assert_eq!(palette.fs_xs, 12.0);
        assert_eq!(palette.lh_xs, 18.0);
        assert_eq!(palette.fs_sm, 14.0);
        assert_eq!(palette.lh_sm, 22.0);
        assert_eq!(palette.ctl_h, 32.0);
        assert_eq!(palette.row_h, 36.0);
        assert_eq!(palette.status_h, 28.0);
        assert_eq!(palette.ctl_px, 14.0);
        assert_eq!(palette.icon, 18.0);
        assert_eq!(palette.radius_ctl, 6.0);
        assert_eq!(palette.motion_fast, Duration::from_millis(120));
        assert_eq!(palette.motion_base, Duration::from_millis(200));
        assert_eq!(palette.motion_enter, Duration::from_millis(240));
    }

    #[test]
    fn parse_palette_rejects_missing_tokens() {
        assert!(parse_palette("not json").is_err());
        let error = parse_palette(r#"{"themes": {}}"#).unwrap_err();
        assert!(error.contains("missing a string `default`"));
        let error =
            parse_palette(r#"{"default": "t", "themes": {"t": {"color": {}}}}"#).unwrap_err();
        assert!(error.contains("missing a string `color.canvas`"));
    }

    #[test]
    fn parse_palette_rejects_non_positive_sizes_and_out_of_range_tint() {
        let text = include_str!("../../../resources/theme.json");
        let mut root: serde_json::Value = serde_json::from_str(text).expect("theme json");
        let name = root["default"].as_str().expect("default theme").to_owned();
        for (group, key) in [("size", "row-h"), ("type", "fs-sm")] {
            let mut broken = root.clone();
            broken["themes"][&name][group][key] = serde_json::json!(0.0);
            let error = parse_palette(&broken.to_string()).unwrap_err();
            assert!(
                error.contains(&format!("`{group}.{key}` must be a positive number")),
                "unexpected error: {error}"
            );
        }
        let mut broken = root.clone();
        broken["themes"][&name]["size"]["row-h"] = serde_json::json!(-36.0);
        assert!(parse_palette(&broken.to_string()).is_err());
        broken = root.clone();
        broken["themes"][&name]["tint"]["selection"] = serde_json::json!(120.0);
        assert!(
            parse_palette(&broken.to_string())
                .unwrap_err()
                .contains("`tint.selection` must be within 0..=100")
        );
        root["themes"][&name]["tint"]["selection"] = serde_json::json!(15);
        assert!(parse_palette(&root.to_string()).is_ok());
    }

    #[test]
    fn reports_palette_read_failures_without_the_path() {
        let missing = std::env::temp_dir().join(format!(
            "winds-wnd22-missing-palette-{}.json",
            std::process::id()
        ));
        let error = load_palette_from(&missing).unwrap_err();
        assert!(error.starts_with("cannot read theme.json: "));
        assert!(!error.contains("winds-wnd22-missing-palette"));
        assert!(!error.contains(&std::env::temp_dir().display().to_string()));
    }

    #[test]
    fn picks_the_first_installed_preferred_family() {
        let installed = [".Microsoft YaHei UI".to_owned(), "Consolas".to_owned()];
        let preferred = ["Noto Sans SC".to_owned(), "Microsoft YaHei UI".to_owned()];
        assert_eq!(
            pick_font(&installed, &preferred).as_deref(),
            Some(".Microsoft YaHei UI")
        );
        assert_eq!(pick_font(&installed, &["JetBrains Mono".to_owned()]), None);
        assert_eq!(pick_font(&[], &preferred), None);
    }

    #[test]
    fn resolves_ui_and_mono_fonts_from_the_palette() {
        let palette = load_palette().expect("theme.json should be readable from the repo");
        let available = vec![".Microsoft YaHei UI".to_owned(), "Consolas".to_owned()];
        let fonts = Fonts::resolve(&available, &palette);
        assert_eq!(fonts.ui.as_deref(), Some(".Microsoft YaHei UI"));
        assert_eq!(fonts.mono.as_deref(), Some("Consolas"));
    }

    #[gpui_kit::test]
    fn component_theme_binds_input_ink_to_palette(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let palette = load_palette().expect("theme.json should be readable from the repo");
        cx.update(|cx| super::install_component_theme(&palette, cx));
        let (foreground, muted, caret, selection, mode) = cx.update(|cx| {
            let theme = gpui_kit::component::Theme::global(cx);
            (
                theme.colors.foreground,
                theme.colors.muted_foreground,
                theme.colors.caret,
                theme.colors.selection,
                theme.mode,
            )
        });
        assert!(mode.is_dark());
        assert_rgb(foreground, 0xec, 0xe8, 0xe2);
        assert_rgb(muted, 0xb5, 0xaf, 0xa6);
        assert_rgb(caret, 0xec, 0xe8, 0xe2);
        assert_eq!(
            Rgba::from(selection),
            Rgba::from(with_alpha_factor(palette.accent, palette.selection_tint))
        );
    }
}
