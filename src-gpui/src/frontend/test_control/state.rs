//! Window and page snapshots for probe state assertions.

use std::fs;
use std::path::Path;

use gpui_kit::Window;
use serde_json::{Value, json};
use winds_app::ports::directory::DirectoryPort;

use super::super::pages::ProductPage;

/// Captures the current window metrics and page texts as a JSON snapshot.
pub fn snapshot<P: DirectoryPort + 'static>(window: &Window, page: &ProductPage<P>) -> Value {
    json!({
        "version": 1,
        "window": {
            "scaleFactor": window.scale_factor(),
            "active": window.is_window_active(),
            "visible": window.is_visible(),
            "viewportWidth": f32::from(window.viewport_size().width),
            "viewportHeight": f32::from(window.viewport_size().height),
        },
        "page": page.probe_state(),
    })
}

/// Writes a snapshot through a staging file so a partial write never looks
/// like a finished file. Errors carry only the operating-system error kind.
pub fn write_snapshot(path: &Path, snapshot: &Value) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "the state path has no parent directory".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| error.kind().to_string())?;
    let mut staging = path.to_path_buf();
    staging.set_extension("json.tmp");
    let file = fs::File::create(&staging).map_err(|error| error.kind().to_string())?;
    serde_json::to_writer(file, snapshot).map_err(|error| error.to_string())?;
    fs::rename(&staging, path).map_err(|error| error.kind().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("winds-wnd50-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn writes_a_snapshot_through_a_staging_file() {
        let dir = temp_dir();
        let path = dir.join("nested").join("state.json");
        let snapshot = json!({"version": 1, "window": {"scaleFactor": 1.0}});
        write_snapshot(&path, &snapshot).expect("snapshot writes");
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read state"))
            .expect("valid json");
        assert_eq!(written, snapshot);
        assert!(!path.with_extension("json.tmp").exists());
        let error = write_snapshot(Path::new("state.json"), &snapshot).expect_err("no parent");
        assert!(!error.contains("state.json"));
        let _ = fs::remove_dir_all(&dir);
    }
}
