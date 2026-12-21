//! Loads `resources/theme.json` and caches the palette. The only file allowed to contain `rgb(`.

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

/// Design tokens source of truth: `resources/theme.json` at the repository root.
pub fn theme_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("resources")
        .join("theme.json")
}

/// Parsed theme essentials used by the host skeleton.
#[derive(Debug, PartialEq, Eq)]
pub struct Theme {
    pub canvas: String,
    pub mode: String,
}

/// Reads the theme file and resolves the default theme's canvas and mode.
pub fn load_theme() -> Result<Theme, String> {
    let path = theme_path();
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse_theme(&text)
}

/// Resolves the theme named by `default` and extracts its canvas and mode.
fn parse_theme(text: &str) -> Result<Theme, String> {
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
    let canvas = theme
        .get("color")
        .and_then(|color| color.get("canvas"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("theme `{name}` is missing a string `color.canvas`"))?
        .to_owned();
    let mode = theme
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("dark")
        .to_owned();
    Ok(Theme { canvas, mode })
}

#[cfg(test)]
mod tests {
    use super::{load_theme, parse_theme};

    #[test]
    fn loads_the_default_theme_from_theme_json() {
        let theme = load_theme().expect("theme.json should be readable from the repo");
        assert_eq!(theme.canvas, "#010102");
        assert_eq!(theme.mode, "dark");
    }

    #[test]
    fn rejects_a_default_that_names_no_theme() {
        let error = parse_theme(r#"{"default": "missing", "themes": {}}"#).unwrap_err();
        assert!(error.contains("no theme named `missing`"));
    }
}
