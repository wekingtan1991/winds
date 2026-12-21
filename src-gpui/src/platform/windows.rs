//! Windows-specific host hooks. Placeholder until the host integration phase.

pub fn platform_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else {
        "non-windows"
    }
}
