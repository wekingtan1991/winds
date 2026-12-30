//! Behavioral specifications for the path engine owned by `winds-core`.

use std::path::{Path, PathBuf};

use tempfile::tempdir;
use winds_core::contract::DirTarget;
use winds_core::diagnostics::{DiagnosedError, MessageKey, UserFacingError};
use winds_core::paths::{
    PathEngine, PathIntent, PathsError, PlaceholderProbe, PlaceholderState, RootId, RootKind,
    drive_letter, extension, join, normalize, normalize_relative, parse_address_text, parse_root,
    unc_parts,
};

#[test]
fn normalize_relative_collapses_dot_and_rejects_escaping_fragments() {
    let normalized = normalize_relative(Path::new("子目录").join(".").join("..").join("报告.txt"))
        .expect("inner parent traversal stays within the relative fragment");
    assert_eq!(normalized, PathBuf::from("报告.txt"));

    assert!(matches!(
        normalize_relative(r"..\outside.txt"),
        Err(PathsError::OutOfBounds { .. })
    ));
    assert!(matches!(
        normalize_relative(r"C:\Windows"),
        Err(PathsError::OutOfBounds { .. })
    ));
    assert!(matches!(
        normalize_relative(r"\\文件服务器\共享目录"),
        Err(PathsError::OutOfBounds { .. })
    ));
    assert!(matches!(
        normalize_relative("a\\..\\..\\b"),
        Err(PathsError::OutOfBounds { .. })
    ));
}

#[cfg(windows)]
#[test]
fn join_and_normalize_work_on_real_windows_path_with_chinese_names() {
    let dir = tempdir().expect("real temporary directory is available");
    let subdir = dir.path().join("子目录");
    std::fs::create_dir(&subdir).expect("subdirectory is created");
    let file = subdir.join("中文 报告.txt");
    std::fs::write(&file, "内容").expect("file is written");

    let fragment = Path::new("子目录")
        .join(".")
        .join("..")
        .join("子目录")
        .join("中文 报告.txt");
    let joined = join(dir.path(), fragment).expect("join stays within the base");
    assert_eq!(joined, file);
    assert_eq!(
        std::fs::read_to_string(&joined).expect("joined path resolves"),
        "内容"
    );
    assert_eq!(extension(&joined).and_then(|ext| ext.to_str()), Some("txt"));

    assert!(matches!(
        join(dir.path(), r"..\outside.txt"),
        Err(PathsError::OutOfBounds { .. })
    ));
}

#[cfg(windows)]
#[test]
fn normalize_rejects_parent_escape_above_drive_and_unc_roots() {
    assert_eq!(
        normalize(r"C:\winds\.\缓存\..\报告.txt").expect("inner traversal is normalizable"),
        PathBuf::from(r"C:\winds\报告.txt")
    );
    assert!(matches!(
        normalize(r"C:\a\..\..\b"),
        Err(PathsError::OutOfBounds { .. })
    ));
    assert_eq!(
        normalize(r"\\文件服务器\共享目录\中文\.\..\报告.txt")
            .expect("inner traversal is normalizable within a UNC root"),
        PathBuf::from(r"\\文件服务器\共享目录\报告.txt")
    );
    assert!(matches!(
        normalize(r"\\文件服务器\共享目录\..\b"),
        Err(PathsError::OutOfBounds { .. })
    ));
}

#[cfg(windows)]
#[test]
fn drive_letter_parses_case_insensitively_and_rejects_invalid_letters() {
    let parsed = parse_root(r"c:\资料\中文").expect("lowercase drive is valid");
    assert_eq!(parsed.kind(), &RootKind::Drive { letter: 'C' });
    assert_eq!(
        drive_letter(Path::new(r"c:\资料\中文")).expect("drive is parsed"),
        Some('C')
    );
    assert_eq!(
        drive_letter(Path::new(r"\\文件服务器\共享目录\dir")).expect("UNC is parsed"),
        None
    );

    assert!(matches!(
        parse_root(r"1:\data"),
        Err(PathsError::InvalidDrive { .. })
    ));
    assert!(matches!(
        parse_root(r"C:relative"),
        Err(PathsError::InvalidDrive { .. })
    ));
    assert!(matches!(
        parse_root(r"relative\path"),
        Err(PathsError::InvalidDrive { .. })
    ));
    assert!(matches!(
        parse_root(r"\\?\C:\data"),
        Err(PathsError::InvalidDrive { .. })
    ));
}

#[cfg(windows)]
#[test]
fn unc_parsing_accepts_chinese_server_and_share_and_rejects_malformed_forms() {
    let parsed =
        parse_root(r"\\文件服务器\共享目录\中文\报告.txt").expect("Chinese UNC path is valid");
    assert_eq!(
        parsed.kind(),
        &RootKind::Unc {
            server: "文件服务器".to_owned(),
            share: "共享目录".to_owned(),
        }
    );
    assert_eq!(
        unc_parts(Path::new(r"\\文件服务器\共享目录\中文")).expect("UNC parts are parsed"),
        Some(("文件服务器".to_owned(), "共享目录".to_owned()))
    );
    assert_eq!(
        unc_parts(Path::new(r"C:\Windows")).expect("drive is parsed"),
        None
    );

    assert!(matches!(
        parse_root(r"\\server"),
        Err(PathsError::InvalidUnc { .. })
    ));
    assert!(matches!(
        parse_root(r"\\文件服务器\坏:共享"),
        Err(PathsError::InvalidUnc { .. })
    ));
    assert!(matches!(
        parse_root(r"\\server\.."),
        Err(PathsError::InvalidUnc { .. })
    ));
}

#[cfg(windows)]
#[test]
fn engine_resolves_logical_entry_and_dir_target_from_registered_real_root() {
    let dir = tempdir().expect("real temporary directory is available");
    let subdir = dir.path().join("资料");
    std::fs::create_dir(&subdir).expect("subdirectory is created");
    let file = subdir.join("说明.txt");
    std::fs::write(&file, "正文").expect("file is written");

    let mut engine = PathEngine::new();
    let root_id = engine
        .register_root(dir.path())
        .expect("real root is valid");
    let same_root = engine
        .register_root(dir.path())
        .expect("root registration is idempotent");
    assert_eq!(root_id, same_root);
    assert_eq!(engine.roots().len(), 1);

    let entry_id = engine
        .make_entry_id(&root_id, Path::new("资料").join("说明.txt"))
        .expect("logical id is created");
    assert!(
        !format!("{entry_id:?}").contains(dir.path().to_string_lossy().as_ref()),
        "logical entry id must not expose a path string in diagnostics",
    );

    let resolved = engine
        .resolve_entry(&entry_id, PathIntent::ReadEntry)
        .expect("logical id resolves to internal path");
    assert_eq!(resolved.root_id(), &root_id);
    assert_eq!(resolved.absolute(), file);
    assert_eq!(resolved.relative(), Path::new("资料").join("说明.txt"));
    assert_eq!(
        resolved.root_kind(),
        &RootKind::Drive {
            letter: root_drive_letter(dir.path())
        }
    );
    assert_eq!(
        std::fs::read_to_string(resolved.absolute()).expect("path is real"),
        "正文"
    );

    let from_target = engine
        .resolve_dir_target(
            &DirTarget::new(entry_id.clone()),
            PathIntent::LocateDirectory,
        )
        .expect("dir target resolves through the same logical id");
    assert_eq!(from_target, resolved);
}

#[cfg(windows)]
fn root_drive_letter(path: &Path) -> char {
    parse_root(path)
        .expect("temp root has a drive")
        .kind()
        .drive_letter()
        .expect("drive root")
}

#[cfg(windows)]
#[test]
fn engine_rejects_unknown_root_and_out_of_bounds_relative_fragments() {
    let mut engine = PathEngine::new();
    let root_id = engine
        .register_root(r"C:\winds-fixture")
        .expect("drive root is valid");

    assert!(matches!(
        engine.resolve(
            &RootId("root-999".to_owned()),
            "子目录",
            PathIntent::ReadEntry
        ),
        Err(PathsError::UnknownRoot { .. })
    ));
    assert!(matches!(
        engine.resolve(&root_id, r"..\outside.txt", PathIntent::ReadEntry),
        Err(PathsError::OutOfBounds { .. })
    ));
}

#[cfg(windows)]
struct FixedPlaceholderProbe {
    placeholder: PathBuf,
}

#[cfg(windows)]
impl PlaceholderProbe for FixedPlaceholderProbe {
    fn classify(&self, path: &Path) -> Result<PlaceholderState, PathsError> {
        if path == self.placeholder {
            Ok(PlaceholderState::OnDemand)
        } else {
            Ok(PlaceholderState::Local)
        }
    }
}

#[cfg(windows)]
#[test]
fn placeholder_probe_refuses_mutating_intent_and_allows_read_on_demand() {
    let mut engine = PathEngine::new();
    let root_id = engine
        .register_root(r"\\文件服务器\共享目录")
        .expect("UNC root is valid");
    let placeholder = engine
        .make_entry_id(&root_id, Path::new("云盘").join("按需.txt"))
        .expect("logical id is created");
    let regular = engine
        .make_entry_id(&root_id, "本地.txt")
        .expect("logical id is created");

    engine.set_placeholder_probe(Box::new(FixedPlaceholderProbe {
        placeholder: PathBuf::from(r"\\文件服务器\共享目录\云盘\按需.txt"),
    }));

    assert_eq!(
        engine
            .resolve_entry(&placeholder, PathIntent::ReadEntry)
            .expect("on-demand read is permitted")
            .absolute(),
        Path::new(r"\\文件服务器\共享目录\云盘\按需.txt")
    );
    assert_eq!(
        engine
            .resolve_entry(&placeholder, PathIntent::LocateDirectory)
            .expect("locating a directory does not hydrate content")
            .absolute(),
        Path::new(r"\\文件服务器\共享目录\云盘\按需.txt")
    );
    assert!(matches!(
        engine.resolve_entry(&placeholder, PathIntent::ModifyEntry),
        Err(PathsError::ReparsePoint { .. })
    ));
    assert!(
        engine
            .resolve_entry(&regular, PathIntent::ModifyEntry)
            .is_ok()
    );
}

#[cfg(windows)]
#[test]
fn path_engine_errors_retain_internal_path_for_diagnosis_but_never_leak_it() {
    let mut engine = PathEngine::new();
    let root_id = engine
        .register_root(r"C:\winds-fixture")
        .expect("drive root is valid");
    let error = engine
        .resolve(&root_id, r"..\private\report.txt", PathIntent::ReadEntry)
        .expect_err("escaping fragment is rejected");

    let context = error.diagnostic_context();
    assert_eq!(context.operation, "resolve");
    let internal_path = context
        .path
        .as_deref()
        .expect("context retains the attempted path");
    assert!(
        internal_path
            .to_string_lossy()
            .contains(r"..\private\report.txt"),
        "context records the attempted internal path",
    );
    assert_eq!(error.message_key(), MessageKey::PATHS_OUT_OF_BOUNDS);
    assert_eq!(error.user_summary().key(), MessageKey::PATHS_OUT_OF_BOUNDS);
    assert!(!format!("{error}").contains(internal_path.to_string_lossy().as_ref()));

    let invalid_drive = parse_root(r"1:\data").expect_err("invalid drive is rejected");
    let invalid_unc = parse_root(r"\\server").expect_err("malformed UNC is rejected");
    assert_eq!(invalid_drive.message_key(), MessageKey::PATHS_INVALID_DRIVE);
    assert_eq!(invalid_unc.message_key(), MessageKey::PATHS_INVALID_UNC);
    assert!(
        matches!(
            normalize_relative(r"..\x"),
            Err(PathsError::OutOfBounds { .. })
        ),
        "out-of-bounds error is structurally typed",
    );
}

#[cfg(windows)]
#[test]
fn address_text_parses_quoted_tilde_collapsed_drive_and_unc_forms() {
    let home = Path::new(r"C:\home-fixture");

    assert_eq!(
        parse_address_text(r"d:\资料\中文 报告.txt", home).expect("drive path is valid"),
        PathBuf::from(r"D:\资料\中文 报告.txt")
    );
    assert_eq!(
        parse_address_text("c:", home).expect("bare drive addresses its root"),
        PathBuf::from(r"C:\")
    );
    assert_eq!(
        parse_address_text(r"C:/资料///子目录\\文件", home).expect("separators collapse"),
        PathBuf::from(r"C:\资料\子目录\文件")
    );
    assert_eq!(
        parse_address_text(r#"  "C:\\Program Files\\Winds"  "#, home)
            .expect("quoted path with spaces is valid"),
        PathBuf::from(r"C:\Program Files\Winds")
    );
    assert_eq!(
        parse_address_text("~", home).expect("bare tilde expands to home"),
        PathBuf::from(r"C:\home-fixture")
    );
    assert_eq!(
        parse_address_text(r"~\文档", home).expect("tilde subpath expands to home"),
        PathBuf::from(r"C:\home-fixture\文档")
    );
    assert_eq!(
        parse_address_text("~/资料", home).expect("tilde forward-slash subpath expands to home"),
        PathBuf::from(r"C:\home-fixture\资料")
    );
    assert_eq!(
        parse_address_text(r"C:\资料\.\缓存\..\报告.txt", home).expect("inner dot segments fold"),
        PathBuf::from(r"C:\资料\报告.txt")
    );
    assert_eq!(
        parse_address_text(r"\\文件服务器\\共享目录\\中文", home)
            .expect("UNC with repeated separators is valid"),
        PathBuf::from(r"\\文件服务器\共享目录\中文")
    );
    assert_eq!(
        parse_address_text(r#""\\文件服务器/共享目录/中文""#, home)
            .expect("quoted UNC with forward slashes is valid"),
        PathBuf::from(r"\\文件服务器\共享目录\中文")
    );
}

#[cfg(windows)]
#[test]
fn address_text_rejects_empty_relative_malformed_and_escaping_forms() {
    let home = Path::new(r"C:\home-fixture");
    let is_invalid_address = |input: &str| {
        matches!(
            parse_address_text(input, home),
            Err(PathsError::InvalidAddress { .. })
        )
    };

    assert!(is_invalid_address(""));
    assert!(is_invalid_address("   "));
    assert!(is_invalid_address(r"relative\path"));
    assert!(is_invalid_address(r#""C:\未闭合"#));
    assert!(is_invalid_address(r#"C:\带"引号"\目录"#));
    assert!(is_invalid_address("~someone"));
    assert!(is_invalid_address(r"1:\data"));

    assert!(matches!(
        parse_address_text(r"C:\a\..\..\b", home),
        Err(PathsError::OutOfBounds { .. })
    ));
    assert!(matches!(
        parse_address_text(r"\\server", home),
        Err(PathsError::InvalidUnc { .. })
    ));

    let error = parse_address_text(r"relative\private\report.txt", home)
        .expect_err("relative input is rejected");
    assert_eq!(
        error.user_summary().key(),
        MessageKey::PATHS_INVALID_ADDRESS
    );
    assert!(!format!("{error}").contains("private"));
}

#[cfg(windows)]
#[test]
fn register_root_treats_drive_letter_case_as_the_same_root() {
    let mut engine = PathEngine::new();
    let lower = engine
        .register_root(r"c:\winds-fixture")
        .expect("lowercase drive root is valid");
    let upper = engine
        .register_root(r"C:\winds-fixture")
        .expect("uppercase drive root is valid");
    assert_eq!(lower, upper);
    assert_eq!(engine.roots().len(), 1);
    assert_eq!(
        parse_root(r"c:\winds-fixture")
            .expect("lowercase drive root parses")
            .path(),
        Path::new(r"C:\winds-fixture")
    );
}

#[cfg(windows)]
#[test]
fn engine_resolves_address_input_into_anchor_relative_segments_and_targets() {
    let dir = tempdir().expect("real temporary directory is available");
    let subdir = dir.path().join("子目录");
    std::fs::create_dir(&subdir).expect("subdirectory is created");
    let mut engine = PathEngine::new();
    let root = engine
        .register_root(dir.path())
        .expect("temp root registers");

    let location = engine
        .resolve_address(&subdir.to_string_lossy(), dir.path())
        .expect("path inside the registered root resolves");
    let labels: Vec<&str> = location
        .segments()
        .iter()
        .map(|segment| segment.label())
        .collect();
    assert_eq!(
        labels,
        vec![
            dir.path()
                .file_name()
                .expect("leaf name")
                .to_str()
                .expect("utf-8"),
            "子目录"
        ],
        "a location inside a registered root anchors at that root",
    );
    assert_eq!(location.display(), subdir.to_string_lossy());
    assert_eq!(engine.roots().len(), 1, "existing root is reused");

    let resolved = engine
        .resolve_dir_target(location.target(), PathIntent::LocateDirectory)
        .expect("resolved target points at the real directory");
    assert_eq!(resolved.absolute(), subdir);
    assert_eq!(
        engine
            .describe_location(location.target())
            .expect("round trip"),
        location
    );

    let ancestor = location
        .segment_location(0)
        .expect("anchor step resolves to its own location");
    let root_target = DirTarget::new(
        engine
            .make_entry_id(&root, "")
            .expect("root target id is created"),
    );
    assert_eq!(ancestor.target(), &root_target);
    assert_eq!(ancestor.segments().len(), 1);
    assert_eq!(ancestor.display(), dir.path().to_string_lossy());
    assert_eq!(location.segment_location(2), None);

    let home_location = engine
        .resolve_address("~", dir.path())
        .expect("tilde expands to the supplied home");
    assert_eq!(home_location.target(), ancestor.target());

    let outside = engine
        .resolve_address(r"C:\Windows\System32", dir.path())
        .expect("path outside registered roots resolves from its volume");
    assert_eq!(engine.roots().len(), 2, "volume root is registered once");
    assert_eq!(engine.roots()[1].1.kind(), &RootKind::Drive { letter: 'C' });
    let labels: Vec<&str> = outside
        .segments()
        .iter()
        .map(|segment| segment.label())
        .collect();
    assert_eq!(labels, vec!["C:", "Windows", "System32"]);
    assert_eq!(outside.display(), r"C:\Windows\System32");

    let unc = engine
        .resolve_address(r"\\文件服务器\共享目录\中文", dir.path())
        .expect("UNC path resolves from its share root");
    let labels: Vec<&str> = unc
        .segments()
        .iter()
        .map(|segment| segment.label())
        .collect();
    assert_eq!(labels, vec![r"\\文件服务器\共享目录", "中文"]);
}

#[test]
fn child_location_resolves_a_single_entry_name_under_the_parent_target() {
    let dir = tempdir().expect("temp directory");
    let subdir = dir.path().join("子目录");
    std::fs::create_dir(&subdir).expect("create child directory");
    let mut engine = PathEngine::new();
    let root = engine
        .register_root(dir.path())
        .expect("register directory root");
    let parent = DirTarget::new(
        engine
            .make_entry_id(&root, "")
            .expect("parent target id is created"),
    );

    let child = engine
        .child_location(&parent, "子目录")
        .expect("single entry name resolves to a child location");
    assert_eq!(child.display(), subdir.to_string_lossy());
    let labels: Vec<&str> = child
        .segments()
        .iter()
        .map(|segment| segment.label())
        .collect();
    assert_eq!(
        labels,
        vec![
            dir.path().file_name().unwrap().to_string_lossy().as_ref(),
            "子目录"
        ]
    );
    assert_eq!(
        engine
            .describe_location(child.target())
            .expect("child target round trips"),
        child
    );

    for rejected in ["..", ".", r"a\b", r"a/b", "C:\\Windows", ""] {
        assert!(matches!(
            engine.child_location(&parent, rejected),
            Err(PathsError::OutOfBounds { .. })
        ));
    }
}

/// Path boundary behavior spec agreed for the whole project (WND-36):
/// reserved device names, trailing dots and spaces, invalid characters,
/// component length limits, and the extended-length IO form.
#[cfg(windows)]
mod boundary_suite {
    use std::ffi::OsStr;
    use std::path::Path;

    use winds_core::diagnostics::MessageKey;
    use winds_core::paths::{MAX_ENTRY_NAME_UNITS, extended_io_path, validate_new_entry_name};

    use super::*;

    fn invalid_entry_name(name: &str) -> bool {
        matches!(
            validate_new_entry_name(OsStr::new(name)),
            Err(PathsError::InvalidEntryName { .. })
        )
    }

    #[test]
    fn new_entry_names_reject_reserved_device_names_case_insensitively() {
        for name in [
            "CON",
            "con",
            "Con.txt",
            "NUL.TXT",
            "prn.",
            "aux .md",
            "com1",
            "COM9.tar.gz",
            "lpt9",
        ] {
            assert!(
                invalid_entry_name(name),
                "reserved device name {name:?} must be rejected",
            );
        }
        for name in [
            "concourse.txt",
            "console",
            "com0",
            "com10",
            "lpt0",
            "我的CON",
            "note.con",
            "auxx",
        ] {
            assert!(
                validate_new_entry_name(OsStr::new(name)).is_ok(),
                "{name:?} is not a reserved name and must be accepted",
            );
        }
    }

    #[test]
    fn new_entry_names_reject_trailing_dots_and_spaces_like_the_shell() {
        for name in ["a.", "a ", "a.  ", "报告。 ", "b...   ", "   "] {
            assert!(
                invalid_entry_name(name),
                "name with trailing dots or spaces {name:?} must be rejected",
            );
        }
        for name in [".hidden", "a.b", " 前导空格", "...a"] {
            assert!(
                validate_new_entry_name(OsStr::new(name)).is_ok(),
                "leading dots or spaces in {name:?} follow native behavior and stay valid",
            );
        }
    }

    #[test]
    fn new_entry_names_reject_reserved_control_and_separator_characters() {
        for name in [
            "a<b", "c>d", "e:f", "g\"h", "i|j", "k?l", "m*n", "a\\b", "a/b", "\u{0007}",
        ] {
            assert!(
                invalid_entry_name(name),
                "forbidden character in {name:?} must be rejected",
            );
        }
    }

    #[test]
    fn new_entry_names_reject_empty_and_over_limit_components() {
        assert!(invalid_entry_name(""));
        let at_limit = "a".repeat(MAX_ENTRY_NAME_UNITS);
        assert!(
            validate_new_entry_name(OsStr::new(&at_limit)).is_ok(),
            "a {MAX_ENTRY_NAME_UNITS}-code-unit name is valid",
        );
        let over_limit = "a".repeat(MAX_ENTRY_NAME_UNITS + 1);
        assert!(
            invalid_entry_name(&over_limit),
            "names longer than {MAX_ENTRY_NAME_UNITS} UTF-16 code units must be rejected",
        );
        let emoji_over_limit = "📝".repeat(MAX_ENTRY_NAME_UNITS / 2 + 1);
        assert!(
            invalid_entry_name(&emoji_over_limit),
            "emoji names are measured in UTF-16 code units, not characters",
        );
    }

    #[test]
    fn invalid_entry_names_carry_a_dedicated_locale_key() {
        let error = validate_new_entry_name(OsStr::new("CON")).expect_err("reserved name fails");
        assert_eq!(error.message_key(), MessageKey::PATHS_INVALID_ENTRY_NAME);
    }

    #[test]
    fn extended_io_path_converts_drive_unc_and_is_idempotent() {
        assert_eq!(
            extended_io_path(Path::new(r"C:\目录\a.txt")),
            Path::new(r"\\?\C:\目录\a.txt")
        );
        assert_eq!(
            extended_io_path(Path::new(r"\\服务器\共享\a.txt")),
            Path::new(r"\\?\UNC\服务器\共享\a.txt")
        );
        assert_eq!(
            extended_io_path(Path::new(r"\\?\C:\a.txt")),
            Path::new(r"\\?\C:\a.txt"),
            "already-verbatim drive paths stay unchanged",
        );
        assert_eq!(
            extended_io_path(Path::new(r"\\?\UNC\服务器\共享\a.txt")),
            Path::new(r"\\?\UNC\服务器\共享\a.txt"),
            "already-verbatim UNC paths stay unchanged",
        );
        assert_eq!(
            extended_io_path(Path::new(r"C:\目录\")),
            Path::new(r"\\?\C:\目录"),
            "trailing separators are dropped so NT accepts the path",
        );
        assert_eq!(
            extended_io_path(Path::new(r"C:\")),
            Path::new(r"\\?\C:\"),
            "the bare drive root keeps its trailing separator",
        );
        assert_eq!(
            extended_io_path(Path::new(r"\\服务器\共享\")),
            Path::new(r"\\?\UNC\服务器\共享"),
            "the UNC share root drops its trailing separator",
        );
    }

    #[test]
    fn paths_longer_than_max_path_enumerate_through_the_extended_form() {
        let dir = tempdir().expect("real temporary directory is available");
        let mut relative = PathBuf::new();
        for index in 0..30 {
            let segment = format!("深嵌套层{index:02}目录");
            relative.push(segment);
        }
        let deep = dir.path().join(&relative);
        assert!(
            deep.to_string_lossy().chars().count() > 260,
            "fixture exceeds the classic MAX_PATH budget",
        );

        // The fixture itself must be created through the extended-length form
        // because plain >260 character paths fail without the OS policy.
        let mut verbatim = format!(r"\\?\{}", dir.path().display());
        for segment in relative.components() {
            verbatim.push('\\');
            verbatim.push_str(&segment.as_os_str().to_string_lossy());
            std::fs::create_dir(&verbatim).expect("deep component is created");
        }
        verbatim.push('\\');
        verbatim.push_str("结果.txt");
        std::fs::write(&verbatim, "内容").expect("leaf file is written");

        let mut engine = PathEngine::new();
        let root = engine.register_root(dir.path()).expect("root registers");
        let location = engine
            .resolve(&root, &relative, PathIntent::ReadEntry)
            .expect("deep relative path resolves");
        assert_eq!(location.absolute(), deep);
        let leaf = deep.join("结果.txt");
        assert_eq!(
            std::fs::read_to_string(extended_io_path(&leaf)).expect("deep read"),
            "内容",
        );
    }
}
