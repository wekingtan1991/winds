//! Data directory layout under `%LOCALAPPDATA%\Winds` and `%APPDATA%\Winds`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Directory name owned by Winds under the platform's local and roaming roots.
pub const APP_DIR: &str = "Winds";
/// Subtree holding the data roots of isolated test identities.
pub const INSTANCES_DIR: &str = "instances";
/// Log directory relative to an instance's local root.
pub const LOGS_DIR: &str = "logs";
/// Undo staging directory relative to an instance's local root.
pub const STAGING_DIR: &str = "staging";
/// Settings file name relative to an instance's roaming root.
pub const SETTINGS_FILE: &str = "settings.json";
/// Shared performance fixture directory relative to the `Winds` local root.
pub const FIXTURES_DIR: &str = "perf-fixtures";

/// Local and roaming data roots of one instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    local: PathBuf,
    roaming: PathBuf,
    isolated: bool,
}

impl DataDirs {
    /// Resolves the layout under the given platform roots.
    ///
    /// A test identity gets its own subtree under `instances/<id>` in both roots;
    /// the real instance uses the `Winds` roots directly.
    pub fn for_instance(local_app_data: &Path, app_data: &Path, test_id: Option<&str>) -> Self {
        let local = local_app_data.join(APP_DIR);
        let roaming = app_data.join(APP_DIR);
        match test_id {
            Some(id) => Self {
                local: local.join(INSTANCES_DIR).join(id),
                roaming: roaming.join(INSTANCES_DIR).join(id),
                isolated: true,
            },
            None => Self {
                local,
                roaming,
                isolated: false,
            },
        }
    }

    /// Resolves the layout for this process from `%LOCALAPPDATA%` and `%APPDATA%`.
    pub fn resolve(test_id: Option<&str>) -> Result<Self, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("%LOCALAPPDATA% is not set")?;
        let roaming = std::env::var_os("APPDATA").ok_or("%APPDATA% is not set")?;
        Ok(Self::for_instance(
            Path::new(&local),
            Path::new(&roaming),
            test_id,
        ))
    }

    /// Local root of this instance.
    pub fn local(&self) -> &Path {
        &self.local
    }

    /// Roaming root of this instance.
    pub fn roaming(&self) -> &Path {
        &self.roaming
    }

    /// Log directory of this instance.
    pub fn logs_dir(&self) -> PathBuf {
        self.local().join(LOGS_DIR)
    }

    /// Undo staging directory of this instance.
    pub fn staging_dir(&self) -> PathBuf {
        self.local().join(STAGING_DIR)
    }

    /// Settings file of this instance.
    pub fn settings_file(&self) -> PathBuf {
        self.roaming().join(SETTINGS_FILE)
    }

    /// Creates the instance roots and the local subdirectories the layout reserves.
    pub fn ensure(&self) -> io::Result<()> {
        fs::create_dir_all(self.logs_dir())?;
        fs::create_dir_all(self.staging_dir())?;
        let settings = self.settings_file();
        let roaming = settings
            .parent()
            .ok_or_else(|| io::Error::other("settings file has no parent directory"))?;
        fs::create_dir_all(roaming)
    }

    /// Whether these roots belong to an isolated test identity.
    pub fn is_isolated(&self) -> bool {
        self.isolated
    }

    /// Removes both roots of an isolated instance; a no-op for the real instance.
    pub fn cleanup(&self) {
        if !self.isolated {
            return;
        }
        for root in [&self.local, &self.roaming] {
            let _ = fs::remove_dir_all(root);
        }
    }
}

/// Shared performance fixture root; fixtures are not isolated per test identity.
pub fn fixtures_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_DIR).join(FIXTURES_DIR)
}

#[cfg(test)]
mod tests {
    use super::{DataDirs, fixtures_dir};
    use std::fs;
    use std::path::PathBuf;

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("winds-data-dirs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn real_and_test_instances_use_separate_roots() {
        let local = PathBuf::from("local");
        let roaming = PathBuf::from("roaming");
        let real = DataDirs::for_instance(&local, &roaming, None);
        assert_eq!(real.local(), local.join("Winds"));
        assert_eq!(real.roaming(), roaming.join("Winds"));
        assert_eq!(real.logs_dir(), local.join("Winds").join("logs"));
        assert_eq!(real.staging_dir(), local.join("Winds").join("staging"));
        assert_eq!(
            real.settings_file(),
            roaming.join("Winds").join("settings.json")
        );

        let test = DataDirs::for_instance(&local, &roaming, Some("winds-test-a"));
        let test_local = local.join("Winds").join("instances").join("winds-test-a");
        let test_roaming = roaming.join("Winds").join("instances").join("winds-test-a");
        assert_eq!(test.local(), test_local);
        assert_eq!(test.roaming(), test_roaming);
        assert_eq!(test.logs_dir(), test_local.join("logs"));
        assert_eq!(test.settings_file(), test_roaming.join("settings.json"));
        assert_eq!(
            fixtures_dir(&local),
            local.join("Winds").join("perf-fixtures")
        );
    }

    #[test]
    fn ensure_creates_the_reserved_directories_inside_the_instance_root() {
        let root = temp_root("ensure");
        let dirs = DataDirs::for_instance(
            &root.join("local"),
            &root.join("roaming"),
            Some("winds-test-a"),
        );
        dirs.ensure().expect("the layout directories are creatable");
        assert!(dirs.logs_dir().is_dir());
        assert!(dirs.staging_dir().is_dir());
        assert!(dirs.roaming().is_dir());
        assert!(dirs.local().starts_with(root.join("local")));
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn cleanup_removes_only_isolated_roots_and_resets_stale_files() {
        let root = temp_root("cleanup");
        let real = DataDirs::for_instance(&root.join("local"), &root.join("roaming"), None);
        let isolated = DataDirs::for_instance(
            &root.join("local"),
            &root.join("roaming"),
            Some("winds-test-a"),
        );
        real.ensure().expect("real layout is creatable");
        isolated.ensure().expect("isolated layout is creatable");
        fs::write(isolated.settings_file(), "{\"stale\":true}").expect("stale settings write");
        fs::write(real.settings_file(), "{\"keep\":true}").expect("real settings write");

        // A killed run may leave settings behind; the next holder wipes them.
        isolated.cleanup();
        assert!(!isolated.local().exists());
        assert!(!isolated.roaming().exists());
        assert!(real.settings_file().exists());

        isolated.ensure().expect("isolated layout is re-creatable");
        assert!(!isolated.settings_file().exists());

        // The real instance guard must never delete the shared data roots.
        real.cleanup();
        assert!(real.logs_dir().is_dir());
        assert!(real.settings_file().exists());

        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }
}
