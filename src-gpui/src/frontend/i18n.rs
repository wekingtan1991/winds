//! Loads flat locale catalogs from `locales/<locale>/ui.json`, resolves keys
//! with the `zh-CN` source language as fallback, and formats named placeholders.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

/// Source language identifier and default locale.
pub const SOURCE_LOCALE: &str = "zh-CN";
/// Locales with catalogs in `locales/`.
pub const SUPPORTED_LOCALES: &[&str] = &[SOURCE_LOCALE, "en-US"];
const CATALOG_FILE: &str = "ui.json";

/// Root directory holding per-locale catalogs.
pub fn locales_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("locales")
}

/// Whether `key` is a dot-separated lowercase ASCII key with at least two segments.
pub fn is_valid_key(key: &str) -> bool {
    let valid_segment = |segment: &str| {
        let mut chars = segment.chars();
        matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
            && chars.all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_')
    };
    let mut segments = key.split('.');
    segments.next().is_some_and(valid_segment)
        && segments.next().is_some_and(valid_segment)
        && segments.all(valid_segment)
}

/// Whether `name` is a valid named placeholder identifier.
pub fn is_valid_placeholder(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
        && chars.all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_')
}

/// Validates a message template: no surrounding whitespace, no empty text, and
/// only `{{`, `}}` escapes or `{name}` placeholders.
pub fn validate_template(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("template must not be empty".to_owned());
    }
    if text != text.trim() {
        return Err("template must not have leading or trailing whitespace".to_owned());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' if matches!(chars.get(index + 1), Some('{')) => index += 2,
            '}' if matches!(chars.get(index + 1), Some('}')) => index += 2,
            '{' => {
                let start = index + 1;
                let mut cursor = start;
                while cursor < chars.len() && chars[cursor] != '}' && chars[cursor] != '{' {
                    cursor += 1;
                }
                if cursor >= chars.len() || chars[cursor] != '}' {
                    return Err("unclosed placeholder".to_owned());
                }
                let name: String = chars[start..cursor].iter().collect();
                if !is_valid_placeholder(&name) {
                    return Err(format!("invalid placeholder `{name}`"));
                }
                index = cursor + 1;
            }
            '}' => return Err("unmatched closing brace".to_owned()),
            _ => index += 1,
        }
    }
    Ok(())
}

/// Substitutes `{name}` placeholders once from `args`; unknown placeholders and
/// malformed braces are left verbatim so a bad catalog never panics the UI.
pub fn format_message(template: &str, args: &[(&str, &str)]) -> String {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len());
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' if matches!(chars.get(index + 1), Some('{')) => {
                out.push('{');
                index += 2;
            }
            '}' if matches!(chars.get(index + 1), Some('}')) => {
                out.push('}');
                index += 2;
            }
            '{' => {
                let start = index + 1;
                let mut cursor = start;
                while cursor < chars.len() && chars[cursor] != '}' && chars[cursor] != '{' {
                    cursor += 1;
                }
                if cursor < chars.len() && chars[cursor] == '}' {
                    let name: String = chars[start..cursor].iter().collect();
                    if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
                        out.push_str(value);
                    } else {
                        out.push('{');
                        out.push_str(&name);
                        out.push('}');
                    }
                    index = cursor + 1;
                } else {
                    out.push(chars[index]);
                    index += 1;
                }
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    out
}

/// A validated flat catalog of message keys and templates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    entries: BTreeMap<String, String>,
}

impl Catalog {
    /// Parses a catalog from JSON text, validating every key and template.
    pub fn parse(text: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|error| format!("invalid locale json: {error}"))?;
        let map = root.as_object().ok_or("locale json must be an object")?;
        let mut entries = BTreeMap::new();
        for (key, value) in map {
            if !is_valid_key(key) {
                return Err(format!("invalid locale key `{key}`"));
            }
            let template = value
                .as_str()
                .ok_or_else(|| format!("locale value `{key}` must be a string"))?;
            validate_template(template)
                .map_err(|error| format!("locale value `{key}`: {error}"))?;
            entries.insert(key.clone(), template.to_owned());
        }
        Ok(Self { entries })
    }

    /// Returns the raw template for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }
}

/// A primary locale with the `zh-CN` source catalog as fallback.
#[derive(Debug, Clone)]
pub struct Catalogs {
    primary: Catalog,
    fallback: Option<Catalog>,
}

impl Catalogs {
    /// Loads `locale` and, when it differs from the source language, the
    /// `zh-CN` fallback catalog.
    pub fn load(locale: &str) -> Result<Self, String> {
        if !SUPPORTED_LOCALES.contains(&locale) {
            return Err("unsupported locale".to_owned());
        }
        let primary = load_catalog(locale)?;
        let fallback = if locale == SOURCE_LOCALE {
            None
        } else {
            Some(load_catalog(SOURCE_LOCALE)?)
        };
        Ok(Self { primary, fallback })
    }

    /// Builds catalogs from parsed text for tests.
    #[cfg(test)]
    pub fn from_text(primary: &str, fallback: Option<&str>) -> Result<Self, String> {
        Ok(Self {
            primary: Catalog::parse(primary)?,
            fallback: fallback.map(Catalog::parse).transpose()?,
        })
    }

    /// Resolves `key` in the primary locale, then the source fallback, then
    /// returns `key` itself so the UI never panics or displays a file path.
    pub fn resolve(&self, key: &str, args: &[(&str, &str)]) -> String {
        let template = self
            .primary
            .get(key)
            .or_else(|| self.fallback.as_ref().and_then(|catalog| catalog.get(key)))
            .unwrap_or(key);
        format_message(template, args)
    }
}

fn load_catalog(locale: &str) -> Result<Catalog, String> {
    let path = locales_dir().join(locale).join(CATALOG_FILE);
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read locale catalog: {}", error.kind()))?;
    Catalog::parse(&text)
}

#[cfg(test)]
mod tests {
    use super::{
        Catalog, Catalogs, SOURCE_LOCALE, format_message, is_valid_key, is_valid_placeholder,
        validate_template,
    };

    #[test]
    fn validates_key_and_placeholder_identifiers() {
        assert!(is_valid_key("status.item_count"));
        assert!(is_valid_key("nav.quick_access"));
        assert!(is_valid_key("list.column2.name"));
        assert!(!is_valid_key("status"));
        assert!(!is_valid_key("Status.item"));
        assert!(!is_valid_key("status..item"));
        assert!(!is_valid_key("status.item-name"));
        assert!(is_valid_placeholder("item_count"));
        assert!(is_valid_placeholder("n2"));
        assert!(!is_valid_placeholder("2nd"));
        assert!(!is_valid_placeholder("item-count"));
    }

    #[test]
    fn validates_message_templates() {
        assert!(validate_template("项目总数：{count}").is_ok());
        assert!(validate_template("{{literal}} and {name}").is_ok());
        assert!(validate_template("").is_err());
        assert!(validate_template(" 前后有空格 ").is_err());
        assert!(validate_template("未闭合 {count").is_err());
        assert!(validate_template("多余 }").is_err());
        assert!(validate_template("{Count}").is_err());
    }

    #[test]
    fn parses_catalog_and_rejects_bad_entries() {
        let catalog = Catalog::parse(r#"{"status.item_count": "项目总数：{count}"}"#)
            .expect("valid flat catalog");
        assert_eq!(catalog.get("status.item_count"), Some("项目总数：{count}"));
        assert!(Catalog::parse("[]").is_err());
        assert!(Catalog::parse(r#"{"Bad.key": "x"}"#).is_err());
        assert!(Catalog::parse(r#"{"status.count": 3}"#).is_err());
        assert!(Catalog::parse(r#"{"status.count": "{Bad}"}"#).is_err());
    }

    #[test]
    fn formats_named_placeholders_without_second_pass() {
        let args = [("count", "12"), ("name", "报表")];
        assert_eq!(
            format_message("已选择 {count} 项：{name}", &args),
            "已选择 12 项：报表"
        );
        assert_eq!(
            format_message("{name} / {name} / {count}", &args),
            "报表 / 报表 / 12"
        );
        assert_eq!(
            format_message("{{literal}} {count} {missing}", &args),
            "{literal} 12 {missing}"
        );
        assert_eq!(format_message("{name}", &[("name", "{count}")]), "{count}");
    }

    #[test]
    fn falls_back_to_source_catalog_then_to_the_key() {
        let catalogs = Catalogs::from_text(
            r#"{"status.item_count": "Items: {count}"}"#,
            Some(r#"{"status.item_count": "项目总数：{count}", "menu.file": "文件"}"#),
        )
        .expect("valid catalogs");
        assert_eq!(
            catalogs.resolve("status.item_count", &[("count", "3")]),
            "Items: 3"
        );
        assert_eq!(catalogs.resolve("menu.file", &[]), "文件");
        assert_eq!(catalogs.resolve("menu.unknown", &[]), "menu.unknown");
    }

    #[test]
    fn loads_checked_in_catalogs() {
        let zh = Catalogs::load(SOURCE_LOCALE).expect("source catalog should load");
        assert_eq!(zh.resolve("window.title", &[]), "Winds");
        assert_eq!(
            zh.resolve("status.item_count", &[("count", "8")]),
            "项目总数：8"
        );
        let en = Catalogs::load("en-US").expect("English catalog should load");
        assert_eq!(en.resolve("window.title", &[]), "Winds");
        assert_eq!(
            en.resolve("status.item_count", &[("count", "8")]),
            "Items: 8"
        );
        assert_eq!(en.resolve("menu.file", &[]), "File");
        assert_eq!(en.resolve("menu.unknown", &[]), "menu.unknown");
        assert!(Catalogs::load("fr-FR").is_err());
    }
}
