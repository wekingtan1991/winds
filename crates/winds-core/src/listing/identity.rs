//! Filesystem identity probing for stable entry identifiers.
//!
//! NTFS exposes a persistent 128-bit file id together with the volume serial
//! number. Other filesystems and network shares fall back to degraded ids.
//! The platform probe stays private to `winds-core`; callers only observe the
//! stability declaration on `PageResponse`.

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    use crate::contract::FileIdentity;
    use crate::paths::RootKind;

    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ID_INFO_CLASS: i32 = 18;

    #[repr(C)]
    struct FileIdInfo {
        volume_serial_number: u64,
        file_id: [u8; 16],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: *mut c_void,
        ) -> *mut c_void;

        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            file_information_class: i32,
            file_information: *mut c_void,
            buffer_size: u32,
        ) -> i32;

        fn CloseHandle(object: *mut c_void) -> i32;

        fn GetVolumeInformationW(
            root_path_name: *const u16,
            volume_name_buffer: *mut u16,
            volume_name_size: u32,
            volume_serial_number: *mut u32,
            maximum_component_length: *mut u32,
            file_system_flags: *mut u32,
            file_system_name_buffer: *mut u16,
            file_system_name_size: u32,
        ) -> i32;
    }

    fn invalid_handle() -> *mut c_void {
        (-1isize) as *mut c_void
    }

    fn wide_null(value: &std::ffi::OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn supports_stable_ids(root_kind: &RootKind) -> bool {
        match root_kind {
            RootKind::Drive { letter } => drive_is_ntfs(*letter),
            RootKind::Unc { .. } | RootKind::Posix => false,
        }
    }

    fn drive_is_ntfs(letter: char) -> bool {
        let root = format!("{letter}:\\");
        let wide = wide_null(std::ffi::OsStr::new(&root));
        let mut file_system_name = [0u16; 32];
        let mut serial = 0u32;
        let mut max_component = 0u32;
        let mut flags = 0u32;
        // SAFETY: all pointers reference valid, writable buffers for the call;
        // the root path is NUL-terminated UTF-16.
        let ok = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                ptr::null_mut(),
                0,
                &mut serial,
                &mut max_component,
                &mut flags,
                file_system_name.as_mut_ptr(),
                file_system_name.len() as u32,
            )
        };
        if ok == 0 {
            return false;
        }
        let end = file_system_name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(file_system_name.len());
        String::from_utf16_lossy(&file_system_name[..end]).eq_ignore_ascii_case("NTFS")
    }

    pub(crate) fn probe_file_identity(path: &Path) -> Option<FileIdentity> {
        let wide = wide_null(path.as_os_str());
        // SAFETY: `wide` is a NUL-terminated UTF-16 path; the returned handle is
        // checked against the invalid sentinel before use.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == invalid_handle() {
            return None;
        }
        let mut info = FileIdInfo {
            volume_serial_number: 0,
            file_id: [0u8; 16],
        };
        // SAFETY: `handle` is a valid open handle and `info` is a correctly
        // sized writable FILE_ID_INFO buffer.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FILE_ID_INFO_CLASS,
                &mut info as *mut FileIdInfo as *mut c_void,
                std::mem::size_of::<FileIdInfo>() as u32,
            )
        };
        // SAFETY: the handle was opened in this function and is closed once.
        unsafe {
            CloseHandle(handle);
        }
        if ok == 0 {
            return None;
        }
        Some(FileIdentity {
            volume_serial: info.volume_serial_number,
            file_id: u128::from_le_bytes(info.file_id),
        })
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    use crate::contract::FileIdentity;
    use crate::paths::RootKind;

    pub(crate) fn supports_stable_ids(_root_kind: &RootKind) -> bool {
        false
    }

    pub(crate) fn probe_file_identity(_path: &Path) -> Option<FileIdentity> {
        None
    }
}

pub(crate) use platform::{probe_file_identity, supports_stable_ids};
