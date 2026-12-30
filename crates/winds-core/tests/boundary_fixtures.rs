//! Boundary fixture family (WND-39): validates what
//! `tools/perf/new-fixture.ps1` generates for the `boundary-*` profiles.
//!
//! Fixture generation is a local tool action, so every test skips silently
//! when the fixture directory is absent and the suite stays green on machines
//! without fixtures. The manifest itself stays parser-free on purpose (the
//! core crate has no JSON dependency): parity between the manifest `count`
//! and the real directory walk plus direct byte-level checks on disk cover
//! the contract that probes and walk-throughs rely on.

use std::fs;
use std::path::{Path, PathBuf};

use winds_core::paths::extended_io_path;

fn fixtures_root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    if base.is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join("Winds").join("perf-fixtures"))
}

fn fixture_dir(profile: &str) -> Option<PathBuf> {
    let dir = fixtures_root()?.join(profile);
    fs::symlink_metadata(extended_io_path(&dir)).ok()?;
    Some(dir)
}

fn manifest_text(profile: &str) -> Option<String> {
    let dir = fixture_dir(profile)?;
    fs::read_to_string(extended_io_path(&dir.join("manifest.json"))).ok()
}

/// Reads the manifest `count` value without a JSON parser: everything between
/// the colon after the key and the next non-digit, regardless of whitespace.
fn manifest_count(text: &str) -> Option<u64> {
    let key = "\"count\"";
    let start = text.find(key)? + key.len();
    let digits: String = text[start..]
        .chars()
        .skip_while(|c| c.is_whitespace() || *c == ':')
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Counts entries recursively through the verbatim prefix, so entries beyond
/// MAX_PATH are reachable too.
fn walk_count(dir: &Path) -> usize {
    let mut total = 0;
    for entry in fs::read_dir(extended_io_path(dir)).expect("data directory is listable") {
        let entry = entry.expect("directory entry is readable");
        total += 1;
        if entry.file_type().expect("file type is readable").is_dir() {
            total += walk_count(&dir.join(entry.file_name()));
        }
    }
    total
}

fn list_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(extended_io_path(dir)).expect("data directory is listable") {
        let entry = entry.expect("directory entry is readable");
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names
}

#[test]
fn boundary_fixture_manifests_match_the_on_disk_walk() {
    for profile in [
        "boundary-reserved",
        "boundary-deep",
        "boundary-unicode",
        "boundary-content",
    ] {
        let Some(text) = manifest_text(profile) else {
            continue;
        };
        assert!(text.contains("\"format\""), "manifest declares a format");
        assert!(text.contains("\"entries\""), "manifest declares entries");
        assert!(text.contains(profile), "manifest names its own profile");
        let count = manifest_count(&text).expect("manifest carries a numeric count");
        assert!(count <= 500, "profile {profile} stays within the entry cap");
        let data = fixture_dir(profile)
            .expect("fixture dir exists")
            .join("data");
        let walked = walk_count(&data) as u64;
        assert_eq!(
            walked, count,
            "profile {profile}: disk walk matches the manifest count"
        );
    }
}

#[test]
fn boundary_reserved_profile_lists_reserved_device_names() {
    let Some(dir) = fixture_dir("boundary-reserved") else {
        return;
    };
    let data = dir.join("data");
    let names = list_names(&data);
    let plain = [
        "CON",
        "PRN",
        "AUX",
        "NUL",
        "COM1",
        "COM9",
        "LPT1",
        "LPT9",
        "CON.txt",
        "NUL.txt",
        "com1.txt",
        "plain.txt",
    ];
    for name in plain {
        assert!(
            names.iter().any(|listed| listed == name),
            "reserved fixture lists {name}"
        );
    }
    // Existence checks go through the verbatim prefix: a plain path would
    // resolve the final component to the device itself.
    for name in ["CON", "NUL.txt", "com1.txt", "plain.txt"] {
        let meta = fs::symlink_metadata(extended_io_path(&data.join(name)))
            .unwrap_or_else(|error| panic!("entry {name} exists via the verbatim prefix: {error}"));
        assert!(meta.is_file(), "entry {name} is a file");
    }
    let count = names.len();
    assert_eq!(count, 27, "reserved fixture holds its fixed plan");
}

#[test]
fn boundary_deep_profile_reaches_beyond_max_path() {
    let Some(dir) = fixture_dir("boundary-deep") else {
        return;
    };
    let mut cursor = dir.join("data");
    for level in 0..128 {
        cursor = cursor.join(format!("level{level:03}"));
        let meta = fs::symlink_metadata(extended_io_path(&cursor))
            .unwrap_or_else(|error| panic!("level {level} exists through the chain: {error}"));
        assert!(meta.is_dir(), "level {level} is a directory");
    }
    let deep = cursor.join("deep.txt");
    assert!(
        fs::symlink_metadata(extended_io_path(&deep)).is_ok(),
        "deepest level carries deep.txt"
    );
    let long = cursor.join(format!("{}.txt", "a".repeat(240)));
    let meta = fs::symlink_metadata(extended_io_path(&long))
        .expect("the 244-character name is reachable through the verbatim prefix");
    assert!(meta.is_file(), "the long single component is a file");
    let mid = dir.join("data").join(
        Path::new("level000")
            .join("level001")
            .join("level002")
            .join("level003")
            .join("level004")
            .join("level005")
            .join("level006")
            .join("level007")
            .join("level008")
            .join("level009")
            .join("note.txt"),
    );
    assert!(
        fs::symlink_metadata(extended_io_path(&mid)).is_ok(),
        "mid-tree files exist"
    );
}

#[test]
fn boundary_unicode_profile_keeps_nfc_nfd_and_surrogate_names() {
    let Some(dir) = fixture_dir("boundary-unicode") else {
        return;
    };
    let data = dir.join("data");
    let names = list_names(&data);
    let nfc = "caf\u{00e9}.txt";
    let nfd = "caf\u{0065}\u{0301}.txt";
    let ext_b = "\u{20000}.txt";
    let emoji = "\u{1f600}.txt";
    let emoji_dir = "\u{1f601}";
    for name in [
        nfc,
        nfd,
        ext_b,
        emoji,
        " head.txt",
        "tail.txt ",
        "dot.txt.",
        "dots.txt..",
    ] {
        assert!(
            names.iter().any(|listed| listed == name),
            "unicode fixture lists {name:?}"
        );
    }
    assert_ne!(nfc, nfd, "the NFC and NFD forms are byte-different");
    // Trailing dots are unreachable through plain paths; the verbatim prefix
    // must find them.
    let meta = fs::symlink_metadata(extended_io_path(&data.join("dot.txt.")))
        .expect("the trailing-dot entry exists via the verbatim prefix");
    assert!(meta.is_file(), "the trailing-dot entry is a file");
    let dir_meta = fs::symlink_metadata(extended_io_path(&data.join(emoji_dir)))
        .expect("the emoji directory exists");
    assert!(dir_meta.is_dir(), "the emoji directory is a directory");
}

#[test]
fn boundary_content_profile_carries_real_text_bodies() {
    let Some(dir) = fixture_dir("boundary-content") else {
        return;
    };
    let data = dir.join("data");
    let readme = fs::read(extended_io_path(&data.join("readme.md"))).expect("readme.md is real");
    assert!(readme.starts_with(b"#"), "readme.md opens with a heading");
    assert!(
        readme.windows(2).any(|pair| pair == &b"\r\n"[..]),
        "readme.md uses CRLF"
    );
    let large = fs::read(extended_io_path(&data.join("large.txt"))).expect("large.txt is real");
    assert!(large.len() >= 60_000, "large.txt carries a padded body");
    let empty = fs::read(extended_io_path(&data.join("empty.txt"))).expect("empty.txt is real");
    assert!(empty.is_empty(), "empty.txt stays zero bytes");
    let utf16 = fs::read(extended_io_path(&data.join("utf16.txt"))).expect("utf16.txt is real");
    assert!(
        utf16.starts_with(&[0xFF, 0xFE]),
        "utf16.txt opens with a LE BOM"
    );
    let bom = fs::read(extended_io_path(&data.join("bom-utf8.txt"))).expect("bom-utf8.txt is real");
    assert!(
        bom.starts_with(&[0xEF, 0xBB, 0xBF]),
        "bom-utf8.txt opens with a UTF-8 BOM"
    );
    let no_final =
        fs::read(extended_io_path(&data.join("no-final-newline.txt"))).expect("file is real");
    assert!(
        !no_final.ends_with(&b"\n"[..]),
        "no-final-newline.txt keeps its missing newline"
    );
    let unicode = fs::read(extended_io_path(&data.join("unicode.txt"))).expect("file is real");
    let mut emoji_bytes = [0u8; 4];
    let emoji = '\u{1f600}'.encode_utf8(&mut emoji_bytes);
    assert!(
        unicode.windows(4).any(|window| window == emoji.as_bytes()),
        "unicode.txt carries real emoji bytes"
    );
}
