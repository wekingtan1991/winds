//! Behavioral specifications for the path engine owned by `winds-core`.

use std::path::{Path, PathBuf};

use tempfile::tempdir;
use winds_core::contract::{DirTarget, EntryId};
use winds_core::diagnostics::{DiagnosedError, MessageKey, UserFacingError};
use winds_core::paths::{
    PathEngine, PathIntent, PathsError, PlaceholderProbe, PlaceholderState, RootId, RootKind,
    drive_letter, extension, join, normalize, normalize_relative, parse_root, unc_parts,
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
        !entry_id.0.contains(dir.path().to_string_lossy().as_ref()),
        "logical entry id must not carry a path string",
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
        .resolve_dir_target(&DirTarget(entry_id.clone()), PathIntent::LocateDirectory)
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
    assert!(matches!(
        engine.resolve_entry(&EntryId("broken-id".to_owned()), PathIntent::ReadEntry),
        Err(PathsError::InvalidEntryId { .. })
    ));
    assert!(matches!(
        engine.resolve_entry(
            &EntryId("18446744073709551615:root-1:file.txt".to_owned()),
            PathIntent::ReadEntry
        ),
        Err(PathsError::InvalidEntryId { .. })
    ));
    assert!(matches!(
        engine.resolve_entry(
            &EntryId("8:root-999:file.txt".to_owned()),
            PathIntent::ReadEntry
        ),
        Err(PathsError::UnknownRoot { .. })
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
