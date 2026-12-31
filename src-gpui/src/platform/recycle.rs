//! Windows host capabilities for the recycle bin and medium classification.
//!
//! The capability interfaces live in `winds-core` and the Windows API
//! implementation lives here (ADR-0009). [`WindowsRecycleBin`] implements the
//! delete-direction sink (recycle and purge) and the restore-direction
//! [`RecycleBin`] used by undo rollback; one object serving both directions
//! keeps the token agreement structural. The token names the recycle-bin
//! metadata (`$I`) record of the deleted entry, so a restore can move the
//! stored data (`$R`) back without shell round trips.
//! [`WindowsMediaProbe`] classifies the medium behind a path through
//! `GetDriveTypeW`.

use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
mod imp {
    use std::fs;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOTE, DRIVE_REMOVABLE};
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    use windows::core::PCWSTR;
    use winds_core::diagnostics::DiagnosticContext;
    use winds_core::operations::{MediaKind, MediaProbe, RecycleBinSink};
    use winds_core::paths::{PathsError, extended_io_path};
    use winds_core::undo::{RecycleBin, RecycleEntry, UndoError};

    /// Classifies the medium behind a path through `GetDriveTypeW`.
    pub struct WindowsMediaProbe;

    impl MediaProbe for WindowsMediaProbe {
        fn classify(&self, path: &Path) -> Result<MediaKind, PathsError> {
            let operation = "media_classify";
            let root = super::drive_root_of(path).ok_or_else(|| PathsError::InvalidDrive {
                context: DiagnosticContext::with_path(operation, path),
            })?;
            let root_wide: Vec<u16> = root
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root_wide` is a valid NUL-terminated UTF-16 string for
            // the duration of the call and the result is read immediately.
            let kind = unsafe { GetDriveTypeW(PCWSTR(root_wide.as_ptr())) };
            Ok(match kind {
                DRIVE_FIXED => MediaKind::Fixed,
                DRIVE_REMOVABLE => MediaKind::Removable,
                DRIVE_REMOTE => MediaKind::Network,
                _ => MediaKind::Unknown,
            })
        }
    }

    /// Moves deleted entries into the Windows recycle bin and restores them.
    pub struct WindowsRecycleBin;

    impl RecycleBinSink for WindowsRecycleBin {
        fn recycle(&self, path: &Path) -> Result<RecycleEntry, io::Error> {
            delete_to_recycle_bin(path)?;
            find_recycle_metadata(path)
                .map(|metadata_path| RecycleEntry::new(metadata_path.to_string_lossy().as_ref()))
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "the recycle-bin record of the deleted entry was not found",
                    )
                })
        }

        fn purge(&self, path: &Path) -> Result<(), io::Error> {
            let target = extended_io_path(path);
            match fs::symlink_metadata(&target) {
                Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(target),
                Ok(_) => fs::remove_file(target),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            }
        }
    }

    impl RecycleBin for WindowsRecycleBin {
        fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
            let operation = "restore_recycle_entry";
            let metadata_path = PathBuf::from(entry.token());
            let stored =
                recycle_data_path(&metadata_path).ok_or_else(|| UndoError::RollbackFailed {
                    context: DiagnosticContext::new(operation),
                    source: io::Error::new(io::ErrorKind::InvalidInput, "malformed recycle token"),
                })?;
            if fs::symlink_metadata(extended_io_path(&stored)).is_err() {
                return Err(UndoError::EntryUnavailable {
                    context: DiagnosticContext::with_path(operation, &stored),
                });
            }
            if fs::symlink_metadata(extended_io_path(target)).is_ok() {
                return Err(UndoError::Conflict {
                    context: DiagnosticContext::with_path(operation, target),
                });
            }
            // The bin lives on the same volume as the original path, so the
            // restore is a non-replacing move; an occupant that landed after
            // the pre-check is never overwritten.
            let renamer = super::super::rollback::no_replace_renamer();
            move_with_transient_retry(renamer.as_ref(), &stored, target, operation)?;
            // The metadata record has served its purpose once the entry is
            // back; Explorer clears it the same way.
            let _ = fs::remove_file(extended_io_path(&metadata_path));
            Ok(())
        }
    }

    /// Renames without replacement, retrying a few times when the move fails
    /// with a sharing or access violation.
    ///
    /// The stored item was written moments ago and shell indexing and real-time
    /// scanners regularly hold it open for tens of milliseconds; a bounded
    /// retry absorbs that window without masking real conflicts.
    fn move_with_transient_retry(
        renamer: &dyn winds_core::undo::NoReplaceRename,
        stored: &Path,
        target: &Path,
        operation: &'static str,
    ) -> Result<(), UndoError> {
        const RETRY_DELAYS_MS: [u64; 3] = [50, 100, 200];
        let mut attempts = 0;
        loop {
            match renamer.rename_no_replace(stored, target) {
                Ok(()) => return Ok(()),
                Err(source)
                    if attempts < RETRY_DELAYS_MS.len()
                        && matches!(source.raw_os_error(), Some(5 | 32)) =>
                {
                    std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempts]));
                    attempts += 1;
                }
                Err(source) => {
                    return Err(match source.kind() {
                        io::ErrorKind::NotFound => UndoError::EntryUnavailable {
                            context: DiagnosticContext::with_path(operation, stored),
                        },
                        io::ErrorKind::AlreadyExists => UndoError::Conflict {
                            context: DiagnosticContext::with_path(operation, target),
                        },
                        _ => UndoError::RollbackFailed {
                            context: DiagnosticContext::with_path(operation, target),
                            source,
                        },
                    });
                }
            }
        }
    }

    fn delete_to_recycle_bin(path: &Path) -> io::Result<()> {
        // The shell API keeps the plain form: it neither accepts `\\?\`
        // prefixes nor writes them into the recycle-bin metadata.
        let mut from_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .chain(std::iter::once(0))
            .collect();
        let mut operation = SHFILEOPSTRUCTW {
            hwnd: Default::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from_wide.as_mut_ptr()),
            pTo: PCWSTR::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
            fAnyOperationsAborted: Default::default(),
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: PCWSTR::null(),
        };
        // SAFETY: `from_wide` stays alive and double-NUL-terminated for the
        // duration of the call; the operation struct borrows it by pointer.
        let code = unsafe { SHFileOperationW(&mut operation) };
        if code != 0 {
            return Err(io::Error::other("the shell refused the delete"));
        }
        if operation.fAnyOperationsAborted.as_bool() {
            return Err(io::Error::other("the shell aborted the delete"));
        }
        Ok(())
    }

    /// Finds the newest recycle-bin metadata record that names `path`.
    ///
    /// Candidates are visited newest-write-time first, so the record the shell
    /// just wrote matches on the first read and the common case stays
    /// independent of the bin's total size; the walk remains exhaustive in the
    /// worst case, so the token stays correct regardless of which per-user bin
    /// folder the shell chose.
    fn find_recycle_metadata(path: &Path) -> Option<PathBuf> {
        let root = super::drive_root_of(path)?;
        let bin_root = root.join("$RECYCLE.BIN");
        let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
        for folder in read_dirs(&bin_root) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let candidate = entry.path();
                let is_metadata = candidate
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_uppercase().starts_with("$I"));
                if !is_metadata {
                    continue;
                }
                let written = entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .unwrap_or(UNIX_EPOCH);
                candidates.push((written, candidate));
            }
        }
        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.0));
        for (_, candidate) in candidates {
            let Ok(bytes) = fs::read(&candidate) else {
                continue;
            };
            let Some((original, _deleted_at)) = parse_recycle_metadata(&bytes) else {
                continue;
            };
            if paths_match(&original, path) {
                return Some(candidate);
            }
        }
        None
    }

    fn read_dirs(root: &Path) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
    }

    /// Parses the recycle-bin `$I` metadata record into the original path and
    /// the deletion time as a Windows file time.
    ///
    /// Version 1 records keep a fixed 260-character name area; version 2
    /// records prefix the name with its character count.
    pub(super) fn parse_recycle_metadata(bytes: &[u8]) -> Option<(String, u64)> {
        if bytes.len() < 24 {
            return None;
        }
        let version = u64::from_le_bytes(bytes[0..8].try_into().ok()?);
        let deleted_at = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
        let (start, name_bytes) = if version >= 2 {
            if bytes.len() < 28 {
                return None;
            }
            let chars = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
            if bytes.len() < 28 + chars * 2 {
                return None;
            }
            // Version 2 stores the name length behind the 24-byte header and
            // the wide path right after that length field.
            (28, chars)
        } else {
            // The fixed area follows the 24-byte header and ends with the
            // first NUL of the stored wide string.
            let mut chars = 0usize;
            for pair in bytes[24..].as_chunks::<2>().0 {
                if *pair == [0, 0] {
                    break;
                }
                chars += 1;
            }
            (24, chars)
        };
        if bytes.len() < start + name_bytes * 2 {
            return None;
        }
        let name = decode_utf16(&bytes[start..start + name_bytes * 2]);
        (!name.is_empty()).then_some((name, deleted_at))
    }

    fn decode_utf16(bytes: &[u8]) -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }

    /// Compares two paths the way Windows resolves them: separator shape is
    /// normalized and ASCII case is ignored.
    fn paths_match(left: &str, right: &Path) -> bool {
        let normalize = |text: &str| text.replace('/', "\\");
        normalize(left).eq_ignore_ascii_case(&normalize(right.to_string_lossy().as_ref()))
    }

    /// Derives the stored-data (`$R`) path from a metadata (`$I`) path: the
    /// two share the bin folder and the record identifier.
    pub(super) fn recycle_data_path(metadata_path: &Path) -> Option<PathBuf> {
        let name = metadata_path.file_name()?.to_str()?;
        let identifier = name
            .strip_prefix("$I")
            .or_else(|| name.strip_prefix("$i"))?;
        (!identifier.is_empty()).then(|| metadata_path.with_file_name(format!("$R{identifier}")))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::path::Path;

    use winds_core::diagnostics::{DiagnosticContext, PathsError};
    use winds_core::operations::{MediaKind, MediaProbe, RecycleBinSink};
    use winds_core::undo::{RecycleBin, RecycleEntry, UndoError};

    /// Conservative placeholder for non-Windows builds: Winds targets Windows
    /// only, and every capability reports itself unavailable so callers take
    /// the conservative degrade path.
    pub struct UnavailableMediaProbe;

    impl MediaProbe for UnavailableMediaProbe {
        fn classify(&self, _path: &Path) -> Result<MediaKind, PathsError> {
            Err(PathsError::InvalidDrive {
                context: DiagnosticContext::new("media_classify"),
            })
        }
    }

    /// Conservative placeholder for non-Windows builds.
    pub struct UnavailableRecycleBin;

    impl RecycleBinSink for UnavailableRecycleBin {
        fn recycle(&self, _path: &Path) -> Result<RecycleEntry, io::Error> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }

        fn purge(&self, _path: &Path) -> Result<(), io::Error> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }

    impl RecycleBin for UnavailableRecycleBin {
        fn restore(&self, _entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
            Err(UndoError::RollbackFailed {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
                source: io::Error::from(io::ErrorKind::Unsupported),
            })
        }
    }
}

/// Extracts the volume root of an absolute path: the drive form `C:\` or the
/// UNC share form `\\server\share\`. // secret-scan:allow (fictional form)
fn drive_root_of(path: &Path) -> Option<PathBuf> {
    let first = path.components().next()?;
    match first {
        Component::Prefix(prefix) => {
            let text = prefix.as_os_str().to_string_lossy();
            let is_drive = text.len() == 2 && text.as_bytes()[1] == b':';
            let is_unc_share = text.len() > 2 && text.starts_with("\\\\");
            (is_drive || is_unc_share).then(|| PathBuf::from(format!("{text}\\")))
        }
        _ => None,
    }
}

#[cfg(windows)]
pub use imp::{WindowsMediaProbe, WindowsRecycleBin};

#[cfg(not(windows))]
pub use imp::{UnavailableMediaProbe, UnavailableRecycleBin};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::drive_root_of;
    #[cfg(windows)]
    use super::imp::{parse_recycle_metadata, recycle_data_path};
    use winds_core::operations::MediaKind;
    #[cfg(windows)]
    use winds_core::operations::{MediaProbe, RecycleBinSink};
    #[cfg(windows)]
    use winds_core::undo::RecycleBin;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "winds-recycle-{}-{:?}-{label}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&dir).expect("create temporary fixture directory");
        dir
    }

    /// Whether this environment can recycle through the shell at all: CI
    /// runners may not expose a usable recycle bin, in which case the shell
    /// hard-deletes and no `$I` record appears. The real-bin tests self-skip
    /// there instead of failing; the wiring stays covered by the local
    /// staging-bin tests in the page and dialogs suites.
    #[cfg(windows)]
    fn shell_recycle_available() -> bool {
        let dir = temp_dir("probe");
        let file = dir.join("probe.txt");
        fs::write(&file, b"probe").expect("create the probe file");
        let available = match super::WindowsRecycleBin.recycle(&file) {
            Ok(token) => {
                // Clean the probe record out of the bin again.
                if let Some(stored) = recycle_data_path(Path::new(token.token())) {
                    let _ = super::WindowsRecycleBin.purge(&stored);
                    let _ = fs::remove_file(Path::new(token.token()));
                }
                true
            }
            Err(_) => false,
        };
        let _ = fs::remove_dir_all(&dir);
        available
    }

    #[test]
    fn drive_roots_resolve_from_drive_and_unc_paths() {
        assert_eq!(
            drive_root_of(Path::new(r"C:\data\reports")).map(|p| p.to_string_lossy().into_owned()),
            Some(r"C:\".to_owned())
        );
        assert_eq!(
            drive_root_of(Path::new(r"\\server\share\folder")) // secret-scan:allow (fictional)
                .map(|p| p.to_string_lossy().into_owned()),
            Some(r"\\server\share\".to_owned()) // secret-scan:allow (fictional)
        );
        assert_eq!(drive_root_of(Path::new("relative/path")), None);
        assert_eq!(drive_root_of(Path::new("")), None);
    }

    #[cfg(windows)]
    #[test]
    fn recycle_metadata_round_trip_moves_the_entry_to_the_bin_and_back() {
        use winds_core::undo::RecycleEntry;

        if !shell_recycle_available() {
            eprintln!("shell recycle unavailable on this environment; skipping");
            return;
        }
        let dir = temp_dir("roundtrip");
        let file = dir.join("report.txt");
        fs::write(&file, b"restorable content").expect("create the fixture file");

        let bin = super::WindowsRecycleBin;
        let token = bin.recycle(&file).expect("the shell recycles the file");
        assert!(!file.exists(), "the entry leaves its original location");

        let metadata_path = PathBuf::from(token.token());
        let data_path = recycle_data_path(&metadata_path).expect("the token yields a data path");
        assert!(
            fs::symlink_metadata(&data_path).is_ok(),
            "the recycle bin keeps the stored data"
        );

        bin.restore(&RecycleEntry::new(token.token()), &file)
            .expect("the restore moves the entry back");
        assert_eq!(
            fs::read(&file).expect("the restored file exists"),
            b"restorable content"
        );
        assert!(
            fs::symlink_metadata(&data_path).is_err(),
            "the stored data left the bin"
        );
        assert!(
            fs::symlink_metadata(&metadata_path).is_err(),
            "the metadata record was cleaned up"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn restore_refuses_an_occupied_target_and_keeps_both_entries() {
        use winds_core::undo::RecycleEntry;

        if !shell_recycle_available() {
            eprintln!("shell recycle unavailable on this environment; skipping");
            return;
        }
        let dir = temp_dir("occupied");
        let file = dir.join("occupied.txt");
        fs::write(&file, b"original").expect("create the fixture file");
        let late_occupant = dir.join("replacement.txt");
        fs::write(&late_occupant, b"late occupant").expect("create the occupant");

        let bin = super::WindowsRecycleBin;
        let token = bin.recycle(&file).expect("the shell recycles the file");

        let error = bin
            .restore(&RecycleEntry::new(token.token()), &late_occupant)
            .expect_err("an occupied target is refused");
        assert!(
            matches!(error, winds_core::undo::UndoError::Conflict { .. }),
            "the restore reports a conflict, got {error:?}"
        );
        assert_eq!(
            fs::read(&late_occupant).expect("the occupant survives"),
            b"late occupant"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn restore_reports_an_entry_the_bin_no_longer_holds() {
        use winds_core::undo::RecycleEntry;

        let dir = temp_dir("gone");
        let bin = super::WindowsRecycleBin;
        let error = bin
            .restore(
                &RecycleEntry::new(dir.join("$I00000000").to_string_lossy().as_ref()),
                &dir.join("gone.txt"),
            )
            .expect_err("a missing bin item is reported");
        assert!(
            matches!(error, winds_core::undo::UndoError::EntryUnavailable { .. }),
            "the restore reports the missing entry, got {error:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn purge_removes_files_and_directories_and_ignores_missing_entries() {
        let dir = temp_dir("purge");
        let file = dir.join("purge-me.txt");
        fs::write(&file, b"content").expect("create the fixture file");
        let folder = dir.join("purge-folder");
        fs::create_dir_all(folder.join("inner")).expect("create the fixture folder");
        fs::write(folder.join("inner").join("child.txt"), b"child").expect("fill the folder");

        let bin = super::WindowsRecycleBin;
        bin.purge(&file).expect("the file purges");
        bin.purge(&folder).expect("the folder purges");
        assert!(!file.exists() && !folder.exists());
        bin.purge(&dir.join("never-existed.txt"))
            .expect("a missing entry purges as a no-op");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn media_probe_classifies_the_fixed_system_volume() {
        let probe = super::WindowsMediaProbe;
        let kind = probe
            .classify(&std::env::temp_dir())
            .expect("the temp directory resolves to a volume");
        assert_eq!(
            kind,
            MediaKind::Fixed,
            "CI and dev machines run on fixed disks"
        );
    }

    #[cfg(windows)]
    #[test]
    fn media_probe_rejects_relative_paths() {
        let probe = super::WindowsMediaProbe;
        assert!(probe.classify(Path::new("relative/path")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn recycle_metadata_parsing_reads_both_record_versions() {
        // Version 2: 8-byte version, 8-byte size, 8-byte time, 4-byte length,
        // then the wide path.
        let path = r"D:\reports\季度.xlsx";
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&4096u64.to_le_bytes());
        bytes.extend_from_slice(&133_000_000_000_000_000u64.to_le_bytes());
        bytes.extend_from_slice(&(path.encode_utf16().count() as u32).to_le_bytes());
        for unit in path.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (parsed, deleted_at) = parse_recycle_metadata(&bytes).expect("version 2 parses");
        assert_eq!(parsed, path);
        assert_eq!(deleted_at, 133_000_000_000_000_000);

        // Version 1: the fixed 260-wide-char name area ends at the first NUL.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&8u64.to_le_bytes());
        bytes.extend_from_slice(&42u64.to_le_bytes());
        for unit in r"C:\old\notes.txt".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let padding = 24 + 260 * 2 - bytes.len();
        bytes.extend(std::iter::repeat_n(0u8, padding));
        let (parsed, deleted_at) = parse_recycle_metadata(&bytes).expect("version 1 parses");
        assert_eq!(parsed, r"C:\old\notes.txt");
        assert_eq!(deleted_at, 42);
        assert!(
            parse_recycle_metadata(&bytes[..16]).is_none(),
            "a truncated record is rejected"
        );
    }

    #[cfg(windows)]
    #[test]
    fn recycle_tokens_derive_the_data_path_from_the_metadata_name() {
        let metadata = PathBuf::from(r"C:\$RECYCLE.BIN\S-1-5-21\$IA1B2C3D4");
        assert_eq!(
            recycle_data_path(&metadata),
            Some(PathBuf::from(r"C:\$RECYCLE.BIN\S-1-5-21\$RA1B2C3D4"))
        );
        assert_eq!(recycle_data_path(Path::new("no-dollar.txt")), None);
    }
}
