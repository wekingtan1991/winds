//! Locale-driven display name for restored entries whose original path is occupied.

use std::path::Path;

use crate::contract::EntryName;

/// Template for naming a restored entry when its original position is occupied.
///
/// The template comes from the `undo.conflict_recovery_name` locale key and is
/// resolved while the active interface language is known. `{stem}` is replaced
/// by the name without its final extension, `{ext}` by the extension including
/// the leading dot (empty when the name has none). Unknown placeholders stay
/// verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictNameTemplate {
    template: String,
}

impl ConflictNameTemplate {
    /// Wraps a locale-resolved format string.
    pub fn new(template: impl Into<String>) -> Self {
        Self {
            template: template.into(),
        }
    }

    /// Returns the conflict-recovery display name for `original`.
    ///
    /// Returns `None` when the formatted result is not a valid single entry name.
    pub fn recover_name(&self, original: &EntryName) -> Option<EntryName> {
        let path = Path::new(original.as_str());
        let stem = path.file_stem()?.to_string_lossy();
        let extension = match path.extension() {
            Some(extension) => format!(".{}", extension.to_string_lossy()),
            None => String::new(),
        };
        EntryName::new(self.substitute(&stem, &extension))
    }

    fn substitute(&self, stem: &str, extension: &str) -> String {
        let template: Vec<char> = self.template.chars().collect();
        let mut out = String::with_capacity(self.template.len() + stem.len() + extension.len());
        let mut index = 0;
        while index < template.len() {
            match template[index] {
                // Escaped braces follow the locale placeholder syntax.
                '{' if matches!(template.get(index + 1), Some('{')) => {
                    out.push('{');
                    index += 2;
                }
                '}' if matches!(template.get(index + 1), Some('}')) => {
                    out.push('}');
                    index += 2;
                }
                '{' if starts_with(&template[index..], "{stem}") => {
                    out.push_str(stem);
                    index += "{stem}".len();
                }
                '{' if starts_with(&template[index..], "{ext}") => {
                    out.push_str(extension);
                    index += "{ext}".len();
                }
                other => {
                    out.push(other);
                    index += 1;
                }
            }
        }
        out
    }
}

fn starts_with(chars: &[char], prefix: &str) -> bool {
    let mut cursor = chars.iter();
    prefix
        .chars()
        .all(|expected| cursor.next() == Some(&expected))
}

#[cfg(test)]
mod tests {
    use super::ConflictNameTemplate;
    use crate::contract::EntryName;

    fn template() -> ConflictNameTemplate {
        ConflictNameTemplate::new("{stem} (冲突恢复){ext}")
    }

    fn recover(name: &str) -> String {
        let original = EntryName::new(name).expect("valid original name");
        template()
            .recover_name(&original)
            .expect("valid recovered name")
            .as_str()
            .to_owned()
    }

    #[test]
    fn recovery_name_keeps_only_the_final_extension() {
        assert_eq!(recover("report.txt"), "report (冲突恢复).txt");
        assert_eq!(recover("report.tar.gz"), "report.tar (冲突恢复).gz");
        assert_eq!(recover("notes"), "notes (冲突恢复)");
        assert_eq!(recover(".gitignore"), ".gitignore (冲突恢复)");
    }

    #[test]
    fn placeholders_inside_the_original_name_are_not_expanded_again() {
        assert_eq!(recover("{ext}.txt"), "{ext} (冲突恢复).txt");
    }

    #[test]
    fn unknown_placeholders_stay_verbatim() {
        let template = ConflictNameTemplate::new("{stem} {other}{ext}");
        let original = EntryName::new("a.md").expect("valid name");
        let name = template.recover_name(&original).expect("valid result");
        assert_eq!(name.as_str(), "a {other}.md");
    }

    #[test]
    fn doubled_braces_are_literal_braces() {
        let template = ConflictNameTemplate::new("{{{stem}}}{ext}");
        let original = EntryName::new("a.txt").expect("valid name");
        let name = template.recover_name(&original).expect("valid result");
        assert_eq!(name.as_str(), "{a}.txt");
    }
}
