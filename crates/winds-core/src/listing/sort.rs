//! Sort-key snapshot representation and deterministic comparators.
//!
//! A snapshot stores one `SortKey` per entry at generation time. Re-sorting
//! after a sort-intent change only reorders those keys and never rescans the
//! directory. The comparison rules are recorded in
//! `docs/architecture/core/listing.md`.

use std::cmp::Ordering;
use std::path::Path;
use std::time::SystemTime;

use crate::contract::{
    EntryAttributes, EntryId, EntryKind, FileEntry, SortDirection, SortField, SortIntent,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum NameToken {
    Text(String),
    Number { trimmed: String, raw: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NaturalNameKey {
    tokens: Vec<NameToken>,
    raw: String,
}

impl NaturalNameKey {
    fn new(name: &str) -> Self {
        let chars: Vec<char> = name.chars().collect();
        let mut tokens = Vec::new();
        let mut index = 0;
        while index < chars.len() {
            let start = index;
            if chars[index].is_ascii_digit() {
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
                let raw: String = chars[start..index].iter().collect();
                let trimmed = raw.trim_start_matches('0');
                let trimmed = if trimmed.is_empty() {
                    "0".to_owned()
                } else {
                    trimmed.to_owned()
                };
                tokens.push(NameToken::Number { trimmed, raw });
            } else {
                while index < chars.len() && !chars[index].is_ascii_digit() {
                    index += 1;
                }
                let text: String = chars[start..index]
                    .iter()
                    .flat_map(|ch| ch.to_lowercase())
                    .collect();
                tokens.push(NameToken::Text(text));
            }
        }
        Self {
            tokens,
            raw: name.to_owned(),
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        for (left, right) in self.tokens.iter().zip(&other.tokens) {
            let ordering = match (left, right) {
                (
                    NameToken::Number {
                        trimmed: left_trimmed,
                        raw: left_raw,
                    },
                    NameToken::Number {
                        trimmed: right_trimmed,
                        raw: right_raw,
                    },
                ) => left_trimmed
                    .len()
                    .cmp(&right_trimmed.len())
                    .then_with(|| left_trimmed.cmp(right_trimmed))
                    .then_with(|| left_raw.len().cmp(&right_raw.len()))
                    .then_with(|| left_raw.cmp(right_raw)),
                (NameToken::Number { .. }, NameToken::Text(_)) => Ordering::Less,
                (NameToken::Text(_), NameToken::Number { .. }) => Ordering::Greater,
                (NameToken::Text(left), NameToken::Text(right)) => left.cmp(right),
            };
            if ordering != Ordering::Equal {
                return ordering;
            }
        }
        self.tokens
            .len()
            .cmp(&other.tokens.len())
            .then_with(|| self.raw.cmp(&other.raw))
    }
}

/// Sort basis recorded for one entry in a sorted snapshot.
#[derive(Clone, Debug)]
pub(crate) struct SortKey {
    pub(crate) name: NaturalNameKey,
    pub(crate) kind: EntryKind,
    pub(crate) extension: String,
    pub(crate) size: Option<u64>,
    pub(crate) modified: Option<SystemTime>,
    pub(crate) attributes: u8,
}

fn attributes_mask(attributes: &EntryAttributes) -> u8 {
    let mut mask = 0u8;
    if attributes.read_only {
        mask |= 0b00001;
    }
    if attributes.hidden {
        mask |= 0b00010;
    }
    if attributes.system {
        mask |= 0b00100;
    }
    if attributes.archive {
        mask |= 0b01000;
    }
    if attributes.reparse_point {
        mask |= 0b10000;
    }
    mask
}

/// Computes the complete sort basis for one entry from its display metadata.
pub(crate) fn sort_key_for(entry: &FileEntry) -> SortKey {
    let extension = match entry.kind {
        EntryKind::Directory => String::new(),
        EntryKind::File | EntryKind::Link => Path::new(entry.name.as_str())
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
    };
    SortKey {
        name: NaturalNameKey::new(entry.name.as_str()),
        kind: entry.kind,
        extension,
        size: entry.size,
        modified: entry.modified,
        attributes: attributes_mask(&entry.attributes),
    }
}

fn kind_group(kind: EntryKind) -> u8 {
    match kind {
        EntryKind::Directory => 0,
        EntryKind::File => 1,
        EntryKind::Link => 2,
    }
}

fn apply_direction(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

fn compare_missing_last<T: Ord>(
    left: Option<&T>,
    right: Option<&T>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => apply_direction(left.cmp(right), direction),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_field(left: &SortKey, right: &SortKey, sort: SortIntent) -> Ordering {
    match sort.field {
        SortField::Name => apply_direction(left.name.compare(&right.name), sort.direction),
        SortField::Kind => apply_direction(left.extension.cmp(&right.extension), sort.direction),
        SortField::Size => {
            compare_missing_last(left.size.as_ref(), right.size.as_ref(), sort.direction)
        }
        SortField::Modified => compare_missing_last(
            left.modified.as_ref(),
            right.modified.as_ref(),
            sort.direction,
        ),
        SortField::Attributes => {
            apply_direction(left.attributes.cmp(&right.attributes), sort.direction)
        }
    }
}

/// Compares two snapshot rows according to the requested sort intent.
///
/// The entry-kind group order (directory, file, link) is stable in both
/// directions. Missing numeric or time keys remain last in both directions.
/// Remaining ties fall back to the natural name and opaque identifier token.
pub(crate) fn compare_rows(
    left_key: &SortKey,
    left_id: &EntryId,
    right_key: &SortKey,
    right_id: &EntryId,
    sort: SortIntent,
) -> Ordering {
    kind_group(left_key.kind)
        .cmp(&kind_group(right_key.kind))
        .then_with(|| compare_field(left_key, right_key, sort))
        .then_with(|| left_key.name.compare(&right_key.name))
        .then_with(|| left_id.token().cmp(right_id.token()))
}

#[cfg(test)]
mod tests {
    use super::{NaturalNameKey, SortDirection, compare_missing_last};

    fn natural_order(left: &str, right: &str) -> std::cmp::Ordering {
        NaturalNameKey::new(left).compare(&NaturalNameKey::new(right))
    }

    #[test]
    fn natural_name_orders_digits_by_value_and_ignores_case() {
        assert_eq!(
            natural_order("file2.txt", "file10.txt"),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            natural_order("File10.txt", "file10.txt"),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            natural_order("file02.txt", "file2.txt"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(natural_order("alpha", "Beta"), std::cmp::Ordering::Less);
    }

    #[test]
    fn missing_keys_stay_last_in_descending_order() {
        assert_eq!(
            compare_missing_last(Some(&1u64), None::<&u64>, SortDirection::Descending),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            compare_missing_last(None::<&u64>, Some(&1u64), SortDirection::Descending),
            std::cmp::Ordering::Greater
        );
    }
}
