//! Native host entry point. GPUI wiring lands after the spike pins exact versions (ADR-0001).

mod frontend;
mod platform;

fn main() {
    let areas = frontend::describe_areas();
    match frontend::theme::load_theme() {
        Ok(theme) => eprintln!(
            "Winds host skeleton: canvas={}, mode={}, platform={}, areas={}",
            theme.canvas,
            theme.mode,
            platform::windows::platform_name(),
            areas.len()
        ),
        Err(error) => eprintln!("Winds host skeleton: {error}"),
    }
}
