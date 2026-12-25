//! Windows host hooks: the single-instance lock and its identity-scoped names.

/// Session-local lock name shared by dev builds and the installed app.
pub const REAL_INSTANCE_LOCK: &str = "Local\\Winds.SingleInstance";

/// Returns the lock name of the real instance or one isolated test identity.
pub fn instance_lock_name(test_id: Option<&str>) -> String {
    match test_id {
        Some(id) => format!("{REAL_INSTANCE_LOCK}.{id}"),
        None => REAL_INSTANCE_LOCK.to_owned(),
    }
}

/// Why a single-instance lock could not be acquired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    /// Another live process already holds the lock.
    AlreadyRunning,
    /// The operating system did not provide a lock handle.
    Unavailable,
}

#[cfg(windows)]
mod imp {
    use super::LockError;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            attributes: *mut c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn CloseHandle(object: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    /// Named mutex handle held open for the process lifetime.
    pub struct SingleInstanceLock {
        handle: *mut c_void,
    }

    impl SingleInstanceLock {
        /// Acquires a session-local named mutex; drop or process exit releases it.
        pub fn acquire(name: &str) -> Result<Self, LockError> {
            let wide: Vec<u16> = std::ffi::OsStr::new(name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: attributes are null, initial owner is false and `wide` is
            // a valid NUL-terminated UTF-16 string for the duration of the call.
            let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(LockError::Unavailable);
            }
            // SAFETY: reads the calling thread's last error right after the call.
            let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if exists {
                // SAFETY: the handle came from CreateMutexW and is not used again.
                unsafe { CloseHandle(handle) };
                return Err(LockError::AlreadyRunning);
            }
            Ok(Self { handle })
        }
    }

    impl Drop for SingleInstanceLock {
        fn drop(&mut self) {
            // SAFETY: the handle is owned by this guard and closed exactly once.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::LockError;

    /// Placeholder for non-Windows builds; Winds targets Windows only.
    pub struct SingleInstanceLock;

    impl SingleInstanceLock {
        /// Reports that the single-instance lock needs the Windows named mutex.
        pub fn acquire(_name: &str) -> Result<Self, LockError> {
            Err(LockError::Unavailable)
        }
    }
}

pub use imp::SingleInstanceLock;

#[cfg(test)]
mod tests {
    use super::{LockError, SingleInstanceLock, instance_lock_name};

    #[test]
    fn lock_names_isolate_test_identities_from_the_real_instance() {
        let real = instance_lock_name(None);
        let test = instance_lock_name(Some("winds-test-a"));
        assert_eq!(real, "Local\\Winds.SingleInstance");
        assert_ne!(real, test);
        assert!(test.ends_with(".winds-test-a"));
    }

    #[cfg(windows)]
    #[test]
    fn second_holder_is_blocked_and_drop_releases_the_lock() {
        let name = format!("Local\\Winds.Test.{}.lock", std::process::id());
        let first = SingleInstanceLock::acquire(&name).expect("first holder acquires the lock");
        assert_eq!(
            SingleInstanceLock::acquire(&name).err(),
            Some(LockError::AlreadyRunning)
        );
        drop(first);
        let _reacquired = SingleInstanceLock::acquire(&name).expect("drop releases the lock");
    }
}
