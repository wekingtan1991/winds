//! Native host entry point: opens the product window by default.
//!
//! `--perf-probe` runs the frame-timing probe and `--perf-experience` the
//! experience-layer probe instead of the product window.

mod directory_port;
mod frontend;
mod host;
mod logging;
mod operations_port;
mod platform;

fn main() {
    // The earliest moment the product can stamp: the experience probe counts
    // cold start from here.
    let entered_at = std::time::Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let test_id = std::env::var(frontend::test_control::TEST_ID_ENV).ok();
    let code = if args
        .iter()
        .any(|arg| arg == frontend::test_control::PROBE_FLAG)
    {
        run_perf_probe(&args, test_id.as_deref())
    } else if args
        .iter()
        .any(|arg| arg == frontend::test_control::EXPERIENCE_FLAG)
    {
        run_experience_probe(&args, test_id.as_deref(), entered_at)
    } else {
        host::run_product(&args)
    };
    if code != 0 {
        std::process::exit(code);
    }
}

/// Runs the frame-timing probe and returns its exit code.
fn run_perf_probe(args: &[String], test_id: Option<&str>) -> i32 {
    use frontend::test_control as probe;
    match probe::parse_probe_args(args, test_id) {
        Ok(probe_args) => probe::run_probe(&probe_args),
        Err(error) => {
            eprintln!("winds perf probe: {error}");
            probe::EXIT_INVALID
        }
    }
}

/// Runs the experience-layer probe and returns its exit code.
fn run_experience_probe(
    args: &[String],
    test_id: Option<&str>,
    entered_at: std::time::Instant,
) -> i32 {
    use frontend::test_control as probe;
    match probe::parse_experience_args(args, test_id) {
        Ok(probe_args) => probe::run_experience_probe(&probe_args, entered_at),
        Err(error) => {
            eprintln!("winds experience probe: {error}");
            probe::EXIT_INVALID
        }
    }
}
