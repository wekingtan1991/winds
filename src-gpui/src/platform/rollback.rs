//! Windows host capability for non-replacing rollback renames.
//!
//! Undo rollback must never overwrite an entry that appeared after the
//! target pre-check (ADR-0004). The capability interface lives in
//! `winds-core` and the Windows API implementation lives here (ADR-0009).

use winds_core::undo::NoReplaceRename;

/// Returns the host rollback rename capability to inject into `UndoContext`.
///
/// The export is kept available so the host can inject it when assembling the
/// undo context; until then it has no in-binary caller.
#[allow(dead_code)]
pub fn no_replace_renamer() -> &'static dyn NoReplaceRename {
    imp::renamer()
}

#[cfg(windows)]
#[allow(dead_code)]
mod imp {
    use std::ffi::c_void;
    use std::fs;
    use std::io::{self, Write};
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_NOT_SAME_DEVICE, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfoEx,
        OPEN_EXISTING, SYNCHRONIZE, SetFileInformationByHandle,
    };
    use windows::core::{HRESULT, PCWSTR};
    use winds_core::paths::extended_io_path;
    use winds_core::undo::NoReplaceRename;

    pub(super) fn renamer() -> &'static dyn NoReplaceRename {
        &WindowsNoReplaceRename
    }

    struct WindowsNoReplaceRename;

    impl NoReplaceRename for WindowsNoReplaceRename {
        fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
            if from.as_os_str().eq_ignore_ascii_case(to.as_os_str()) {
                // A case-only rename targets one and the same entry on Windows.
                return fs::rename(extended_io_path(from), extended_io_path(to));
            }
            let source_wide: Vec<u16> = extended_io_path(from)
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let target_wide: Vec<u16> = extended_io_path(to).as_os_str().encode_wide().collect();
            let name_bytes = target_wide.len() * size_of::<u16>();
            let buffer_size = offset_of!(FILE_RENAME_INFO, FileName) + name_bytes;
            let buffer_size = u32::try_from(buffer_size).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "rename target path is too long",
                )
            })?;
            let mut buffer = vec![0u8; buffer_size as usize];

            // SAFETY: `source_wide` is NUL-terminated, `buffer` holds at least
            // `offset_of!(FileName) + name_bytes` bytes, and `CloseHandle`
            // runs before returning.
            unsafe {
                let handle = CreateFileW(
                    PCWSTR(source_wide.as_ptr()),
                    (DELETE | SYNCHRONIZE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                    None,
                )
                .map_err(|error| win32_error(error.code()))?;
                let result = (|| {
                    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
                    // Flags = 0 omits FILE_RENAME_FLAG_REPLACE_IF_EXISTS; an
                    // existing target fails with ERROR_ALREADY_EXISTS instead
                    // of being replaced (FileRenameInfoEx semantics).
                    (*info).Anonymous.Flags = 0;
                    (*info).RootDirectory = HANDLE::default();
                    (*info).FileNameLength = u32::try_from(name_bytes).map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "rename target path is too long",
                        )
                    })?;
                    std::ptr::copy_nonoverlapping(
                        target_wide.as_ptr(),
                        (*info).FileName.as_mut_ptr(),
                        target_wide.len(),
                    );
                    SetFileInformationByHandle(
                        handle,
                        FileRenameInfoEx,
                        buffer.as_ptr().cast::<c_void>(),
                        buffer_size,
                    )
                    .map_err(|error| win32_error(error.code()))
                })();
                let _ = CloseHandle(handle);
                result
            }
            .or_else(|error| match error.raw_os_error() {
                Some(code)
                    if code == ERROR_ALREADY_EXISTS.0 as i32
                        || code == ERROR_FILE_EXISTS.0 as i32 =>
                {
                    Err(io::Error::from(io::ErrorKind::AlreadyExists))
                }
                Some(code) if code == ERROR_NOT_SAME_DEVICE.0 as i32 => {
                    copy_exclusive_delete(from, to)
                }
                _ => Err(error),
            })
        }
    }

    /// Cross-volume rollback degrades to copy plus delete (ADR-0004), using an
    /// exclusive create so a late occupant at `to` is never replaced.
    fn copy_exclusive_delete(from: &Path, to: &Path) -> io::Result<()> {
        let source_io = extended_io_path(from);
        let target_io = extended_io_path(to);
        let mut reader = fs::File::open(&source_io)?;
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target_io)?;
        let result = (|| -> io::Result<()> {
            io::copy(&mut reader, &mut target)?;
            target.flush()?;
            drop(target);
            fs::remove_file(&source_io)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&target_io);
        }
        result
    }

    /// Preserves the Win32 error code (including `AlreadyExists`) in `io::Error`.
    fn win32_error(code: HRESULT) -> io::Error {
        io::Error::from_raw_os_error((code.0 as u32 & 0xFFFF) as i32)
    }

    #[cfg(test)]
    mod tests {
        use std::fs;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU64, Ordering};

        use winds_core::undo::NoReplaceRename;

        use super::WindowsNoReplaceRename;

        fn unique_dir() -> PathBuf {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "winds-rollback-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("create temporary fixture directory");
            dir
        }

        #[test]
        fn no_replace_rename_refuses_an_occupied_target_and_keeps_the_occupant() {
            let dir = unique_dir();
            let from = dir.join("source.txt");
            let to = dir.join("target.txt");
            fs::write(&from, "moved content").expect("create source");
            fs::write(&to, "late occupant").expect("create occupant");

            let error = WindowsNoReplaceRename
                .rename_no_replace(&from, &to)
                .expect_err("occupied target must be refused");
            assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(
                fs::read_to_string(&from).expect("source kept"),
                "moved content"
            );
            assert_eq!(
                fs::read_to_string(&to).expect("occupant kept"),
                "late occupant"
            );

            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn no_replace_rename_moves_when_the_target_is_free() {
            let dir = unique_dir();
            let from = dir.join("source.txt");
            let to = dir.join("target.txt");
            fs::write(&from, "moved content").expect("create source");

            WindowsNoReplaceRename
                .rename_no_replace(&from, &to)
                .expect("free target accepts the move");
            assert_eq!(
                fs::read_to_string(&to).expect("target holds content"),
                "moved content"
            );
            assert!(!from.exists());

            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn no_replace_rename_handles_case_only_rename_on_the_same_entry() {
            let dir = unique_dir();
            let from = dir.join("notes.txt");
            let to = dir.join("NOTES.txt");
            fs::write(&from, "case content").expect("create source");

            WindowsNoReplaceRename
                .rename_no_replace(&from, &to)
                .expect("case-only rename succeeds");
            assert_eq!(dir.read_dir().expect("read dir").count(), 1);
            assert_eq!(
                fs::read_to_string(&to).expect("content kept"),
                "case content"
            );

            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
mod imp {
    use std::io;
    use std::path::Path;

    use winds_core::undo::NoReplaceRename;

    pub(super) fn renamer() -> &'static dyn NoReplaceRename {
        &UnavailableNoReplaceRename
    }

    struct UnavailableNoReplaceRename;

    impl NoReplaceRename for UnavailableNoReplaceRename {
        fn rename_no_replace(&self, _from: &Path, _to: &Path) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }
}
