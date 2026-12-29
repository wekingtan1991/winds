//! Test-control hooks for isolated probe instances.
//!
//! The frame-timing probe validates its command line and fixture manifest here
//! before any window opens, then renders the fixture list on a fixed timeline
//! and writes a trace. Errors carry a summary only: never paths, command lines
//! or credentials.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, App, AppContext, Bounds, Context, FrameEvent, FrameTimingCollector, IntoElement,
    Render, UniformListScrollHandle, Window, WindowBounds, WindowId, WindowOptions, px, size,
};
use serde_json::Value;

pub mod input;
pub mod state;
pub mod trace;

pub use self::input::{TestAction, execute_action, load_actions};

use self::trace::{
    DrawRecord, Environment, Geometry, Output, Phase, PresentRecord, Setup, Timeline,
    VisibilitySample, pulse, scroll_position, selection_step, trace_json,
};
use super::i18n::{Catalogs, SOURCE_LOCALE};
use super::tables::{ListAnimations, ListTypeLabels, apply_scroll, parse_iso_utc, render_list};
use super::theme::{Fonts, Palette, load_palette};
use winds_core::contract::{
    EntryAttributes, EntryIdIssuer, EntryKind, EntryName, EntryRow, FileEntry, PlaceholderState,
    RootId,
};
use winds_view_logic::window::visible_rows;

/// Command-line flag that selects the probe instead of the product window.
pub const PROBE_FLAG: &str = "--perf-probe";
/// Environment variable naming the isolated test identity of the instance.
pub const TEST_ID_ENV: &str = "WINDS_TEST_ID";
/// Exit code when the probe could not start.
pub const EXIT_INVALID: i32 = 2;
/// Exit code when the trace could not be written.
pub const EXIT_TRACE: i32 = 3;

/// Frames are drawn but discarded until the pipeline has warmed up.
pub const DEFAULT_WARMUP: Duration = Duration::from_millis(1_000);
/// Static scene sampled to calibrate the display's refresh period.
pub const DEFAULT_CALIBRATION: Duration = Duration::from_millis(2_500);
/// Animated scene that the verdict is computed from.
pub const DEFAULT_SCENARIO: Duration = Duration::from_secs(10);
/// Default window width in pixels.
pub const DEFAULT_WIDTH: u32 = 1_200;
/// Default window height in pixels.
pub const DEFAULT_HEIGHT: u32 = 800;

/// Frames kept after the scenario so its last presents reach the collector.
const SETTLE_FRAMES: u32 = 3;

const MIN_CALIBRATION: Duration = Duration::from_millis(500);
const MIN_SCENARIO: Duration = Duration::from_secs(1);
const WIDTH_RANGE: (u32, u32) = (320, 7_680);
const HEIGHT_RANGE: (u32, u32) = (240, 4_320);
const SHORT_PHASE: &str =
    "`--calibration-ms` must be at least 500 and `--scenario-ms` at least 1000";

/// The probe's command line, validated before any window opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeArgs {
    /// Manifest file of the fixture to render.
    pub fixture: PathBuf,
    /// File the frame-timing trace is written to.
    pub trace_out: PathBuf,
    /// Duration of the warmup phase before frames are recorded.
    pub warmup: Duration,
    /// Duration of the static calibration phase.
    pub calibration: Duration,
    /// Duration of the animated scenario phase.
    pub scenario: Duration,
    /// Window width in pixels.
    pub width: u32,
    /// Window height in pixels.
    pub height: u32,
    /// Isolated test identity of this instance.
    pub test_id: String,
    /// Whether the probe window opens as the active window (`--probe-active`).
    pub probe_active: bool,
}

/// Accepts only names that cannot collide with a real instance's identity.
pub fn validate_test_id(test_id: &str) -> Result<(), String> {
    let rest = test_id.strip_prefix("winds-test-").unwrap_or("");
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let first = rest.bytes().next().is_some_and(|b| b != b'-' && plain(b));
    if rest.len() <= 40 && first && rest.bytes().all(plain) {
        Ok(())
    } else {
        Err("WINDS_TEST_ID must look like winds-test-<name>".to_owned())
    }
}

/// Parses and validates the probe arguments; `args` includes [`PROBE_FLAG`].
///
/// `test_id` is the value of [`TEST_ID_ENV`]. Errors repeat neither argument
/// values nor paths.
pub fn parse_probe_args(args: &[String], test_id: Option<&str>) -> Result<ProbeArgs, String> {
    let test_id = test_id.ok_or("WINDS_TEST_ID must name an isolated test identity")?;
    let test_id = test_id.to_owned();
    validate_test_id(&test_id)?;
    let mut fixture = None;
    let mut trace_out = None;
    let mut warmup = DEFAULT_WARMUP;
    let mut calibration = DEFAULT_CALIBRATION;
    let mut scenario = DEFAULT_SCENARIO;
    let (mut width, mut height) = (DEFAULT_WIDTH, DEFAULT_HEIGHT);
    let mut probe_active = false;

    let mut flags = args.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match flag {
            PROBE_FLAG => {}
            "--fixture" => fixture = Some(PathBuf::from(value()?)),
            "--trace-out" => trace_out = Some(PathBuf::from(value()?)),
            "--warmup-ms" => warmup = Duration::from_millis(parse_millis(flag, value()?)?),
            "--calibration-ms" => {
                calibration = Duration::from_millis(parse_millis(flag, value()?)?);
            }
            "--scenario-ms" => scenario = Duration::from_millis(parse_millis(flag, value()?)?),
            "--width" => width = parse_dimension(flag, value()?, WIDTH_RANGE)?,
            "--height" => height = parse_dimension(flag, value()?, HEIGHT_RANGE)?,
            "--probe-active" => probe_active = true,
            _ => return Err("unknown probe argument".to_owned()),
        }
    }
    if calibration < MIN_CALIBRATION || scenario < MIN_SCENARIO {
        return Err(SHORT_PHASE.to_owned());
    }
    Ok(ProbeArgs {
        fixture: fixture.ok_or("`--fixture` must point at a fixture manifest")?,
        trace_out: trace_out.ok_or("`--trace-out` must name the trace file")?,
        warmup,
        calibration,
        scenario,
        width,
        height,
        test_id,
        probe_active,
    })
}

fn parse_millis(flag: &str, value: &str) -> Result<u64, String> {
    value
        .parse()
        .map_err(|_| format!("`{flag}` must be a number of milliseconds"))
}

fn parse_dimension(flag: &str, value: &str, (min, max): (u32, u32)) -> Result<u32, String> {
    let pixels: u32 = value
        .parse()
        .map_err(|_| format!("`{flag}` must be a number of pixels"))?;
    if (min..=max).contains(&pixels) {
        Ok(pixels)
    } else {
        Err(format!("`{flag}` must be between {min} and {max}"))
    }
}

/// One entry of a fixture manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureEntry {
    /// Entry name relative to the fixture's data directory.
    pub name: String,
    /// Whether the entry is a directory.
    pub is_dir: bool,
    /// Size in bytes; zero for directories.
    pub size: u64,
    /// Modification time as the manifest stores it (ISO 8601, UTC).
    pub mtime_utc: String,
}

/// The profile name and entries of a fixture manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    /// Fixture profile named by the manifest.
    pub profile: String,
    /// Entries in manifest order.
    pub entries: Vec<FixtureEntry>,
}

/// Reads the manifest `tools/perf/new-fixture.ps1` writes.
pub fn parse_manifest(text: &str) -> Result<Fixture, String> {
    let root: Value = serde_json::from_str(text)
        .map_err(|error| format!("the fixture manifest is not valid json: {error}"))?;
    let profile = root["profile"].as_str().unwrap_or_default().to_owned();
    let raw = root["entries"]
        .as_array()
        .ok_or("the fixture manifest has no `entries` array")?;
    let mut entries = Vec::with_capacity(raw.len());
    for entry in raw {
        let string = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        entries.push(FixtureEntry {
            name: string("name").ok_or("a fixture entry has no string `name`")?,
            is_dir: entry["kind"] == "dir",
            size: entry["size"].as_u64().unwrap_or(0),
            mtime_utc: string("mtimeUtc").ok_or("a fixture entry has no string `mtimeUtc`")?,
        });
    }
    Ok(Fixture { profile, entries })
}

fn fixtures_root() -> Result<PathBuf, String> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or("%LOCALAPPDATA% is not set")?;
    fixtures_root_under(Path::new(&local))
}

fn fixtures_root_under(local_app_data: &Path) -> Result<PathBuf, String> {
    let root = crate::platform::data::fixtures_dir(local_app_data);
    root.canonicalize()
        .map_err(|_| "the perf-fixtures root does not exist; generate a fixture first".to_owned())
}

/// Accepts only manifests stored under the fixture root.
pub fn ensure_fixture_path(path: &Path) -> Result<PathBuf, String> {
    ensure_fixture_path_under(path, &fixtures_root()?)
}

fn ensure_fixture_path_under(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let canonical = path
        .canonicalize()
        .map_err(|_| "cannot read the fixture manifest".to_owned())?;
    if !canonical.starts_with(root) {
        return Err("the fixture manifest must live under the perf-fixtures root".to_owned());
    }
    Ok(canonical)
}

// --- the probe view -------------------------------------------------------

fn fixture_rows(entries: &[FixtureEntry]) -> Vec<EntryRow> {
    let issuer = EntryIdIssuer::new();
    let root = RootId("fixture".to_owned());
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let name = EntryName::new(entry.name.clone())
                .or_else(|| EntryName::new(format!("entry-{index}")))
                .expect("the fallback fixture name is valid");
            EntryRow::Data(FileEntry {
                id: issuer.issue_degraded(&root, 0, index as u64),
                name,
                kind: if entry.is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                size: if entry.is_dir { None } else { Some(entry.size) },
                modified: parse_iso_utc(&entry.mtime_utc),
                attributes: EntryAttributes::default(),
                placeholder: PlaceholderState::Local,
            })
        })
        .collect()
}

struct ProbeView {
    started_at: Instant,
    timeline: Timeline,
    window_id: WindowId,
    entries: Rc<Vec<EntryRow>>,
    labels: ListTypeLabels,
    palette: Rc<Palette>,
    fonts: Rc<Fonts>,
    animations: ListAnimations,
    scroll: UniformListScrollHandle,
    collector: FrameTimingCollector,
    draws: Vec<DrawRecord>,
    presents: Vec<PresentRecord>,
    samples: Vec<VisibilitySample>,
    settled: u32,
    selection_step: u64,
    geometry: Option<Geometry>,
    environment: Environment,
    trace_setup: Setup,
}

impl ProbeView {
    fn new(
        setup: Setup,
        entries: Vec<EntryRow>,
        labels: ListTypeLabels,
        palette: Palette,
        fonts: Fonts,
        window_id: WindowId,
        environment: Environment,
    ) -> Self {
        let animations = ListAnimations::new(entries.len());
        Self {
            started_at: Instant::now(),
            timeline: setup.timeline,
            window_id,
            entries: Rc::new(entries),
            labels,
            palette: Rc::new(palette),
            fonts: Rc::new(fonts),
            animations,
            scroll: UniformListScrollHandle::new(),
            collector: FrameTimingCollector::new(),
            draws: Vec::new(),
            presents: Vec::new(),
            samples: Vec::new(),
            settled: 0,
            selection_step: u64::MAX,
            geometry: None,
            environment,
            trace_setup: setup,
        }
    }

    /// Keeps the frame events of this window.
    fn record(&mut self, events: &[FrameEvent]) {
        for event in events {
            match *event {
                FrameEvent::Draw(timing) if timing.window_id == self.window_id => {
                    self.draws
                        .push(DrawRecord::capture(&timing, self.started_at));
                }
                FrameEvent::Present(timing) if timing.window_id == self.window_id => {
                    self.presents
                        .push(PresentRecord::capture(&timing, self.started_at));
                }
                _ => {}
            }
        }
    }

    /// Advances every animation to `into`, the time spent in the scenario.
    fn drive_scenario(&mut self, into: Duration, list_height: f32, now: Instant) {
        let row_height = self.palette.row_h;
        let rows = self.entries.len();
        self.animations.scroll_y = scroll_position(into, rows as f32 * row_height, list_height);
        apply_scroll(&self.scroll, self.animations.scroll_y);

        let visible = visible_rows(self.animations.scroll_y, list_height, row_height, rows);
        self.animations
            .track_visible_rows(visible.start, visible.end, now);
        let step = selection_step(into);
        if step != self.selection_step {
            self.selection_step = step;
            let shown = visible.end.saturating_sub(visible.start);
            if shown > 0 {
                self.animations
                    .select(visible.start + step as usize % shown, now);
            }
        }
        self.animations.pulse = pulse(into, self.palette.motion_fast);
    }

    fn scene(&self, now: Instant) -> AnyElement {
        render_list(
            self.entries.as_slice(),
            &self.animations,
            &self.scroll,
            &self.palette,
            &self.fonts,
            &self.labels,
            now,
        )
    }

    /// Writes the trace and quits on the next frame.
    fn finish(&mut self, window: &mut Window) {
        let events = self.collector.collect_unseen();
        self.record(&events);
        let geometry = self.geometry.unwrap_or(Geometry {
            width: 0,
            height: 0,
            list_height: 0.0,
        });
        let trace = trace_json(
            &self.trace_setup,
            geometry,
            &self.environment,
            &self.draws,
            &self.presents,
            &self.samples,
        );
        let output = &self.trace_setup.output;
        if let Err(error) = write_trace(&output.trace_out, &trace) {
            output.exit_code.set(EXIT_TRACE);
            eprintln!("winds perf probe: cannot write the trace: {error}");
        }
        window.on_next_frame(|_, cx| cx.quit());
    }
}

impl Render for ProbeView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.started_at);

        // Collector events are produced after the frame that caused them, so
        // this drains the previous frame.
        let events = self.collector.collect_unseen();
        self.record(&events);
        self.samples.push(VisibilitySample {
            at: elapsed.as_nanos() as u64,
            visible: window.is_visible(),
            active: window.is_window_active(),
        });

        let viewport = window.viewport_size();
        let list_height =
            f32::from(viewport.height - px(self.palette.row_h) - px(self.palette.status_h))
                .max(0.0);
        self.geometry = Some(Geometry {
            width: (f32::from(viewport.width) * self.environment.scale_factor).round() as u32,
            height: (f32::from(viewport.height) * self.environment.scale_factor).round() as u32,
            list_height,
        });

        let phase = self.timeline.phase_at(elapsed);
        match phase {
            Phase::Scenario => {
                self.drive_scenario(self.timeline.scenario_elapsed(elapsed), list_height, now)
            }
            Phase::Done => {
                self.settled += 1;
                if self.settled > SETTLE_FRAMES {
                    self.finish(window);
                    return self.scene(now);
                }
            }
            Phase::Warmup | Phase::Calibration => {}
        }
        // The probe animates by design, so it keeps requesting frames without
        // the `reduce_motion` check decorative animations owe.
        window.request_animation_frame();
        self.scene(now)
    }
}

/// Writes the trace through a staging file so a partial write never looks
/// like a finished run.
fn write_trace(path: &Path, trace: &Value) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("the trace path has no parent directory")?;
    fs::create_dir_all(parent).map_err(|error| error.kind().to_string())?;
    let mut staging = path.to_path_buf();
    staging.set_extension("json.tmp");
    let file = fs::File::create(&staging).map_err(|error| error.kind().to_string())?;
    serde_json::to_writer(file, trace).map_err(|error| error.to_string())?;
    fs::rename(&staging, path).map_err(|error| error.kind().to_string())
}

// --- entry point ----------------------------------------------------------

/// Runs the frame-timing probe; returns the process exit code.
pub fn run_probe(args: &ProbeArgs) -> i32 {
    let fail = |error: String| {
        eprintln!("winds perf probe: {error}");
        EXIT_INVALID
    };
    let _instance = match crate::host::enter_instance(Some(&args.test_id)) {
        Ok(crate::host::EnterInstance::Ready(instance)) => instance,
        Ok(crate::host::EnterInstance::AlreadyRunning) => {
            return fail("another instance with this test identity is already running".to_owned());
        }
        Err(error) => return fail(error),
    };
    let fixture_path = match ensure_fixture_path(&args.fixture) {
        Ok(path) => path,
        Err(error) => return fail(error),
    };
    let manifest = match fs::read_to_string(&fixture_path) {
        Ok(text) => text,
        Err(error) => {
            return fail(format!(
                "cannot read the fixture manifest: {}",
                error.kind()
            ));
        }
    };
    let fixture = match parse_manifest(&manifest) {
        Ok(fixture) => fixture,
        Err(error) => return fail(error),
    };
    let palette = match load_palette() {
        Ok(palette) => palette,
        Err(error) => return fail(error),
    };
    let catalogs = match Catalogs::load(SOURCE_LOCALE) {
        Ok(catalogs) => catalogs,
        Err(error) => return fail(error),
    };
    let labels = ListTypeLabels::from_catalogs(&catalogs);

    let output = Rc::new(Output {
        trace_out: args.trace_out.clone(),
        exit_code: Cell::new(0),
    });
    let exit_code = Rc::clone(&output);
    let exit_in_window = Rc::clone(&output);
    let setup = Setup {
        timeline: Timeline {
            warmup: args.warmup,
            calibration: args.calibration,
            scenario: args.scenario,
        },
        test_id: args.test_id.clone(),
        profile: fixture.profile,
        entries: fixture.entries.len(),
        dirs: fixture.entries.iter().filter(|entry| entry.is_dir).count(),
        font_ui: None,
        font_mono: None,
        motion_fast_ms: palette.motion_fast.as_millis() as u64,
        motion_base_ms: palette.motion_base.as_millis() as u64,
        motion_enter_ms: palette.motion_enter.as_millis() as u64,
        row_height: palette.row_h,
        output,
    };
    let entries = fixture_rows(&fixture.entries);
    let (width, height) = (args.width as f32, args.height as f32);
    let focus = args.probe_active;

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        gpui_kit::set_trace_enabled(true);
        let mut setup = setup;
        let fonts = Fonts::resolve(&cx.text_system().all_font_names(), &palette);
        setup.font_ui = fonts.ui.clone();
        setup.font_mono = fonts.mono.clone();
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        // The window is inactive by default, so every inactive or power-saving
        // frame throttle is turned off: the probe measures the framework, not
        // the policy. It shows without taking focus; `--probe-active` turns
        // the active-window path on for the active retest (WND-21).
        let options = WindowOptions {
            focus,
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            thermal_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let environment = Environment::capture(window, cx);
            let window_id = window.window_handle().window_id();
            cx.new(|_| {
                ProbeView::new(
                    setup,
                    entries,
                    labels,
                    palette,
                    fonts,
                    window_id,
                    environment,
                )
            })
        });
        // The window opens asynchronously; without one the probe must not wait forever.
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("winds perf probe: cannot open the probe window: {error}");
                exit_in_window.exit_code.set(EXIT_INVALID);
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
    exit_code.exit_code.get()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    const GOOD_ID: Option<&str> = Some("winds-test-perf-1");

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn with(extra: &[&str]) -> Vec<String> {
        let mut all = args(&["--perf-probe", "--fixture", "m", "--trace-out", "t"]);
        all.extend(args(extra));
        all
    }

    fn temp_dir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("winds-wnd15-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn constants_and_test_identity_rules_are_fixed() {
        assert_eq!(PROBE_FLAG, "--perf-probe");
        assert_eq!(TEST_ID_ENV, "WINDS_TEST_ID");
        assert_eq!((EXIT_INVALID, EXIT_TRACE), (2, 3));
        assert!(validate_test_id("winds-test-perf-1a").is_ok());
        assert!(validate_test_id(&format!("winds-test-{}", "a".repeat(40))).is_ok());
        assert!(validate_test_id(&format!("winds-test-{}", "a".repeat(41))).is_err());
        for bad in ["", "winds-test-", "winds-test-Perf", "winds-test-a_b"] {
            assert!(validate_test_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_defaults_full_flags_and_the_probe_active_switch() {
        let parsed = parse_probe_args(&with(&[]), GOOD_ID).expect("defaults");
        assert_eq!(parsed.fixture, PathBuf::from("m"));
        assert_eq!(parsed.trace_out, PathBuf::from("t"));
        assert_eq!(parsed.warmup, Duration::from_millis(1_000));
        assert_eq!(parsed.calibration, Duration::from_millis(2_500));
        assert_eq!(parsed.scenario, Duration::from_secs(10));
        assert_eq!((parsed.width, parsed.height), (1_200, 800));
        assert_eq!(parsed.test_id, "winds-test-perf-1");
        assert!(!parsed.probe_active);
        let mut full_args = with(&["--warmup-ms", "0", "--calibration-ms", "500"]);
        full_args.extend(args(&["--scenario-ms", "1000", "--width", "320"]));
        full_args.extend(args(&["--height", "4320", "--probe-active"]));
        let full = parse_probe_args(&full_args, GOOD_ID).expect("full flags");
        assert_eq!(full.warmup, Duration::ZERO);
        assert_eq!(full.calibration, Duration::from_millis(500));
        assert_eq!(full.scenario, Duration::from_millis(1_000));
        assert_eq!((full.width, full.height), (320, 4_320));
        assert!(full.probe_active);
        assert_eq!(parse_millis("--warmup-ms", "250"), Ok(250));
        assert!(parse_millis("--warmup-ms", "-1").is_err());
        assert_eq!(parse_dimension("--width", "320", (320, 7_680)), Ok(320));
        assert!(parse_dimension("--width", "319", (320, 7_680)).is_err());
        assert!(parse_dimension("--width", "wide", (320, 7_680)).is_err());
    }

    #[test]
    fn rejects_broken_command_lines() {
        assert!(parse_probe_args(&with(&[]), None).is_err());
        assert!(parse_probe_args(&with(&[]), Some("dev")).is_err());
        for command in [
            &["--perf-probe"][..],
            &["--perf-probe", "--fixture"][..],
            &["--perf-probe", "--fixture", "--trace-out", "t"][..],
            &["--perf-probe", "--trace-out", "t"][..],
            &["--perf-probe", "--fixture", "f"][..],
        ] {
            assert!(parse_probe_args(&args(command), GOOD_ID).is_err());
        }
        for extra in [
            &["--bogus"][..],
            &["--probe-active", "yes"][..],
            &["--warmup-ms", "soon"][..],
            &["--calibration-ms", "499"][..],
            &["--scenario-ms", "999"][..],
            &["--width", "319"][..],
            &["--height", "4321"][..],
        ] {
            assert!(
                parse_probe_args(&with(extra), GOOD_ID).is_err(),
                "{extra:?}"
            );
        }
    }

    #[test]
    fn error_summaries_do_not_echo_arguments_or_credentials() {
        let marker = "winds-secret-token-9f3a";
        let commands = [
            with(&["--token=winds-secret-token-9f3a"]),
            args(&["--perf-probe", "--fixture", marker]),
            args(&["--perf-probe", "--fixture", "--trace-out", marker]),
        ];
        for command in &commands {
            let error = parse_probe_args(command, GOOD_ID).expect_err("must fail");
            assert!(!error.contains(marker) && !error.contains("--token"));
        }
        let error = parse_probe_args(&with(&[]), Some("winds-test-UPPER")).expect_err("bad id");
        assert!(!error.contains("UPPER"));
    }

    #[test]
    fn validates_fixture_paths_with_real_directories() {
        let temp = temp_dir();
        let local = temp.join("local");
        let root_dir = local.join("Winds").join("perf-fixtures");
        let profile = root_dir.join("typical-500");
        fs::create_dir_all(&profile).expect("create fixture tree");
        let manifest = profile.join("manifest.json");
        fs::write(&manifest, "{}").expect("write manifest");
        let outside = temp.join("secret-outside.json");
        fs::write(&outside, "{}").expect("write outside manifest");
        let sibling = local
            .join("Winds")
            .join("perf-fixtures-evil")
            .join("manifest.json");
        fs::create_dir_all(sibling.parent().expect("parent")).expect("create sibling");
        fs::write(&sibling, "{}").expect("write sibling manifest");
        let missing = profile.join("missing.json");
        let root = fixtures_root_under(&local).expect("root exists");
        assert_eq!(root, root_dir.canonicalize().expect("canonical root"));
        let resolved = ensure_fixture_path_under(&manifest, &root).expect("inside root");
        assert_eq!(
            resolved,
            manifest.canonicalize().expect("canonical manifest")
        );
        let temp_text = temp.display().to_string();
        for rejected in [&outside, &sibling, &missing] {
            let error = ensure_fixture_path_under(rejected, &root).expect_err("rejected");
            assert!(!error.contains(&temp_text) && !error.contains("secret-outside"));
            assert!(!error.contains("perf-fixtures-evil") && !error.contains("missing.json"));
        }
        let absent = temp.join("absent-local");
        let error = fixtures_root_under(&absent).expect_err("missing root");
        assert!(!error.contains(&temp_text) && !error.contains("absent-local"));
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn reads_a_fixture_manifest() {
        let text = r#"{"profile":"typical-500","entries":[
            {"name":"reports","kind":"dir","mtimeUtc":"2026-03-20T02:18:00Z"},
            {"name":"报表.txt","kind":"file","size":1536,"mtimeUtc":"2025-01-02T03:04:05Z"}]}"#;
        let fixture = parse_manifest(text).expect("valid manifest");
        assert_eq!(fixture.profile, "typical-500");
        assert_eq!(fixture.entries.len(), 2);
        assert!(fixture.entries[0].is_dir && fixture.entries[0].size == 0);
        assert_eq!(fixture.entries[1].name, "报表.txt");
        assert!(!fixture.entries[1].is_dir && fixture.entries[1].size == 1_536);
        assert_eq!(fixture.entries[1].mtime_utc, "2025-01-02T03:04:05Z");
        assert!(parse_manifest("[]").is_err());
        assert!(parse_manifest(r#"{"entries":{}}"#).is_err());
        assert!(parse_manifest(r#"{"entries":[{"name":1}]}"#).is_err());
        assert!(parse_manifest(r#"{"entries":[{"name":"a"}]}"#).is_err());
        let error = parse_manifest("not json winds-secret-token-9f3a").expect_err("bad json");
        assert!(!error.contains("winds-secret-token-9f3a"));
    }
}
