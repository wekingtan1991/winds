//! Instance start-up preparation: data directories, single-instance lock and start location.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use winds_core::listing::ListingEngine;
use winds_core::paths::AddressLocation;

use super::data::DataDirs;
use super::windows::{LockError, SingleInstanceLock, instance_lock_name};

/// Outcome of preparing an instance before it opens a window.
pub enum EnterInstance {
    /// Data directories exist and the single-instance lock is held.
    Ready(Instance),
    /// Another live process already holds this identity's lock.
    AlreadyRunning,
}

/// Guard keeping an instance's single-instance lock alive for its lifetime.
pub struct Instance {
    _lock: SingleInstanceLock,
    dirs: DataDirs,
}

impl Instance {
    /// Data roots prepared for this instance.
    pub fn dirs(&self) -> &DataDirs {
        &self.dirs
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // Runs while the lock is still held, before fields are dropped.
        self.dirs.cleanup();
    }
}

/// Resolves the data layout, acquires the identity lock and prepares its directories.
///
/// `test_id` selects an isolated instance subtree when `Some`; `None` is the
/// real instance. Returns [`EnterInstance::AlreadyRunning`] when another live
/// process holds the identity lock, or a path-free error summary when the
/// layout or lock cannot be prepared.
pub fn enter_instance(test_id: Option<&str>) -> Result<EnterInstance, String> {
    let dirs = DataDirs::resolve(test_id)?;
    match SingleInstanceLock::acquire(&instance_lock_name(test_id)) {
        Ok(lock) => {
            let instance = Instance { _lock: lock, dirs };
            if instance.dirs.is_isolated() {
                // Wipe whatever a killed run of the same identity left behind.
                instance.dirs.cleanup();
            }
            if let Err(error) = instance.dirs.ensure() {
                return Err(format!(
                    "cannot prepare the data directories: {}",
                    error.kind()
                ));
            }
            Ok(EnterInstance::Ready(instance))
        }
        Err(LockError::AlreadyRunning) => Ok(EnterInstance::AlreadyRunning),
        Err(LockError::Unavailable) => Err("cannot acquire the single-instance lock".to_owned()),
    }
}

/// Picks the directory the product window opens: the user profile for a real
/// instance, or the isolated instance's empty staging directory for probes.
pub fn product_start_directory(dirs: &DataDirs) -> Result<PathBuf, String> {
    if dirs.is_isolated() {
        return Ok(dirs.staging_dir());
    }
    let directory = home_directory();
    if !directory.is_dir() {
        return Err("the start directory is unavailable".to_owned());
    }
    Ok(directory)
}

/// A listing engine with `start_dir` registered as its root, together with
/// the location the product page opens there.
pub struct ProductStart {
    /// Engine with the start directory registered as its root.
    pub engine: Arc<ListingEngine>,
    /// Initial location described by `engine` for the product page.
    pub location: AddressLocation,
}

/// Registers `start_dir` with a fresh engine and describes it as the start
/// location. Errors carry a summary only.
pub fn product_start(start_dir: &Path) -> Result<ProductStart, String> {
    let mut engine = ListingEngine::new();
    let root = engine
        .register_root(start_dir)
        .map_err(|_| "cannot register the start directory".to_owned())?;
    let target = engine
        .directory_target(&root, "")
        .map_err(|_| "cannot create the start directory target".to_owned())?;
    let location = engine
        .describe_location(&target)
        .map_err(|_| "cannot describe the start directory".to_owned())?;
    Ok(ProductStart {
        engine: Arc::new(engine),
        location,
    })
}

/// User home directory used as the start directory and for `~` expansion.
pub fn home_directory() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::{DataDirs, Instance, SingleInstanceLock, product_start, product_start_directory};

    #[test]
    fn isolated_instances_start_in_their_own_empty_staging_directory() {
        let root = std::env::temp_dir().join(format!("winds-start-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = DataDirs::for_instance(
            &root.join("local"),
            &root.join("roaming"),
            Some("winds-test-start"),
        );
        dirs.ensure().expect("isolated layout is creatable");
        let start = product_start_directory(&dirs).expect("isolated start directory");
        assert_eq!(start, dirs.staging_dir());
        assert!(start.is_dir());
        assert_eq!(
            std::fs::read_dir(&start)
                .expect("staging directory is readable")
                .count(),
            0
        );
        let start_info = product_start(&start).expect("start directory registers with engine");
        assert_eq!(start_info.location.display(), start.display().to_string());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn dropping_an_isolated_instance_removes_its_roots_but_a_real_instance_keeps_theirs() {
        let root =
            std::env::temp_dir().join(format!("winds-instance-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let local = root.join("local");
        let roaming = root.join("roaming");

        let isolated = DataDirs::for_instance(&local, &roaming, Some("winds-test-a"));
        isolated.ensure().expect("isolated layout is creatable");
        std::fs::write(isolated.settings_file(), "{\"stale\":true}").expect("stale write");
        let lock = SingleInstanceLock::acquire(&format!(
            "Local\\Winds.Test.Guard.{}.isolated",
            std::process::id()
        ))
        .expect("test lock acquires");
        let instance = Instance {
            _lock: lock,
            dirs: isolated.clone(),
        };
        assert_eq!(instance.dirs().staging_dir(), isolated.staging_dir());
        drop(instance);
        assert!(
            !local
                .join("Winds")
                .join("instances")
                .join("winds-test-a")
                .exists()
        );
        assert!(
            !roaming
                .join("Winds")
                .join("instances")
                .join("winds-test-a")
                .exists()
        );

        let real = DataDirs::for_instance(&local, &roaming, None);
        real.ensure().expect("real layout is creatable");
        let lock = SingleInstanceLock::acquire(&format!(
            "Local\\Winds.Test.Guard.{}.real",
            std::process::id()
        ))
        .expect("test lock acquires");
        drop(Instance {
            _lock: lock,
            dirs: real,
        });
        assert!(local.join("Winds").join("logs").is_dir());
        assert!(
            roaming
                .join("Winds")
                .join("settings.json")
                .parent()
                .is_some_and(|p| p.is_dir())
        );
        std::fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }
}
