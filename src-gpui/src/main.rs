//! Native host entry point. GPUI wiring lands after the spike pins exact versions (ADR-0001).
//!
//! `--perf-probe` runs the frame-timing probe instead of the skeleton.

mod frontend;
mod platform;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args
        .iter()
        .any(|arg| arg == frontend::test_control::PROBE_FLAG)
    {
        run_perf_probe(&args);
        return;
    }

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

/// Runs the frame-timing probe and exits with its code on failure.
fn run_perf_probe(args: &[String]) {
    use frontend::test_control as probe;
    let test_id = std::env::var(probe::TEST_ID_ENV).ok();
    let code = match probe::parse_probe_args(args, test_id.as_deref()) {
        Ok(probe_args) => probe::run_probe(&probe_args),
        Err(error) => {
            eprintln!("winds perf probe: {error}");
            probe::EXIT_INVALID
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
}
