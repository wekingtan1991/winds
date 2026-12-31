//! Experience-layer probe driver: the real product page on a fixed timeline.
//!
//! The driver is the window's root view and renders the real `ProductPage`
//! beneath it, so paging, placeholder rows and the virtual list all run on the
//! product code path. Its timeline: the first page renders (first window),
//! a static calibration, a scroll scenario through several pages, then a few
//! folder switches through the address bar. It stamps the wall clock through
//! the page's [`ExperienceRecorder`] and writes a trace the frame-timing
//! engine judges beside the synthetic probe's.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext, AsyncWindowContext, Bounds, Context, Entity, FrameEvent, FrameTimingCollector,
    IntoElement, Render, Window, WindowBounds, WindowId, WindowOptions, px, size,
};
use serde_json::json;
use winds_app::ports::directory::DirectoryPort;
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_app::usecases::entry_ops::EntryOperations;

use super::super::i18n::{Catalogs, SOURCE_LOCALE};
use super::super::pages::ProductPage;
use super::super::theme::{Fonts, load_palette};
use super::experience::{
    ExperienceRecorder, FIRST_WINDOW, SCROLL_PERIOD, Timeline, scroll_position, wall_clock_json,
};
use super::trace::{DrawRecord, Environment, Geometry, PresentRecord, VisibilitySample};
use super::{EXIT_INVALID, EXIT_TRACE, TestAction, execute_action, write_trace};
use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;
use crate::platform::instance::{
    EnterInstance, ProductStart, enter_instance, home_directory, product_start,
};

/// Command-line flag that selects the experience probe.
pub const EXPERIENCE_FLAG: &str = "--perf-experience";
/// Trace kind of the experience probe, accepted beside the synthetic one.
pub(crate) const TRACE_KIND: &str = "winds-experience-timing";
/// Trace format version, shared with the synthetic probe.
pub(crate) const TRACE_FORMAT: u32 = 1;
/// Static scene sampled to calibrate the display's refresh period.
pub const DEFAULT_CALIBRATION: Duration = Duration::from_millis(2_500);
/// The real list scrolls for this long.
pub const DEFAULT_SCENARIO: Duration = Duration::from_secs(10);
/// The scroll position swings this far around the middle of the list: wide
/// enough that the visible range crosses several page boundaries of the paged
/// list, so page fills are measured on the way. The synthetic probe's 1500 px
/// swing only exercises rendering.
pub(crate) const SCROLL_AMPLITUDE_PX: f32 = 7000.0;
/// Frames kept after the switches so their last presents reach the collector.
pub(crate) const SETTLE_FRAMES: u32 = 3;
/// Folder switches the probe drives after the scroll scenario, each through
/// the address bar: to the subdirectory, back, to the subdirectory again.
pub const DEFAULT_SWITCHES: usize = 3;
/// Address bar, list header and status bar together, in logical pixels.
const LIST_CHROME_H: f32 = 112.0;
/// Default window size, matching the synthetic probe.
const DEFAULT_WINDOW: (f32, f32) = (1200.0, 800.0);
const MIN_CALIBRATION: Duration = Duration::from_millis(500);
const MIN_SCENARIO: Duration = Duration::from_secs(1);
/// Upper bound for a page load the probe waits on, before it aborts.
const LOAD_LIMIT: Duration = Duration::from_secs(30);
/// Upper bound for waiting on a presented frame between switch actions.
const SETTLE_LIMIT: Duration = Duration::from_millis(60);
const SHORT_PHASE: &str =
    "`--calibration-ms` must be at least 500 and `--scenario-ms` at least 1000";

/// What the probe does at a moment of its timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The first page has not been applied yet.
    FirstWindow,
    /// Static scene sampled to calibrate the display's refresh period.
    Calibration,
    /// The real list scrolls through its pages on a sine.
    Scenario,
    /// The switch task is driving the address bar between frames.
    Switching,
    /// Everything is driven; the trace is written and the window quits.
    Done,
}

/// What the probe knows before its window opens.
struct Setup {
    timeline: Timeline,
    test_id: String,
    profile: String,
    entries: usize,
    dirs: usize,
    /// Address-bar paths the switches alternate between: the fixture directory
    /// and a subdirectory of it. Never written to the trace.
    switch_paths: [String; 2],
    trace_out: PathBuf,
    exit_code: Rc<Cell<i32>>,
}

/// The probe window's root: drives the real page and records the trace.
struct ExperienceProbe<P: DirectoryPort + 'static> {
    page: Entity<ProductPage<P>>,
    recorder: Rc<ExperienceRecorder>,
    setup: Setup,
    /// When the first page's own draw ran; the origin of every frame stamp.
    started_at: Option<Instant>,
    /// When the process entered `main`, the origin of the wall clock.
    entered_at: Instant,
    phase: Phase,
    window_id: WindowId,
    collector: FrameTimingCollector,
    draws: Vec<DrawRecord>,
    presents: Vec<PresentRecord>,
    samples: Vec<VisibilitySample>,
    settled: u32,
    environment: Environment,
    geometry: Option<Geometry>,
    /// Row height the page reported once its list was up, for the trace.
    row_height: f32,
    /// Start of the latest unpaired draw, on the recorder's clock: what the
    /// next presentation pairs with when it closes wall-clock waits.
    pending_draw: Option<u64>,
}

/// The probe's command line, validated before any window opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperienceArgs {
    /// Manifest of the fixture whose directory the probe opens.
    pub fixture: PathBuf,
    /// File the experience trace is written to.
    pub trace_out: PathBuf,
    /// Duration of the static calibration phase.
    pub calibration: Duration,
    /// Duration of the scroll scenario phase.
    pub scenario: Duration,
    /// Isolated test identity of this instance.
    pub test_id: String,
}

/// Parses `--perf-experience` arguments; `args` includes the flag. Errors
/// repeat neither argument values nor paths.
pub fn parse_experience_args(
    args: &[String],
    test_id: Option<&str>,
) -> Result<ExperienceArgs, String> {
    let test_id = test_id
        .ok_or("WINDS_TEST_ID must name an isolated test identity")?
        .to_owned();
    super::validate_test_id(&test_id)?;
    let mut fixture = None;
    let mut trace_out = None;
    let mut calibration = DEFAULT_CALIBRATION;
    let mut scenario = DEFAULT_SCENARIO;
    let mut flags = args.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        let millis = |flag: &str, value: &str| {
            value
                .parse::<u64>()
                .map(Duration::from_millis)
                .map_err(|_| format!("`{flag}` must be a number of milliseconds"))
        };
        match flag {
            EXPERIENCE_FLAG => {}
            "--fixture" => fixture = Some(PathBuf::from(value()?)),
            "--trace-out" => trace_out = Some(PathBuf::from(value()?)),
            "--calibration-ms" => calibration = millis(flag, value()?)?,
            "--scenario-ms" => scenario = millis(flag, value()?)?,
            _ => return Err("unknown experience probe argument".to_owned()),
        }
    }
    if calibration < MIN_CALIBRATION || scenario < MIN_SCENARIO {
        return Err(SHORT_PHASE.to_owned());
    }
    Ok(ExperienceArgs {
        fixture: fixture.ok_or("`--fixture` must point at a fixture manifest")?,
        trace_out: trace_out.ok_or("`--trace-out` must name the trace file")?,
        calibration,
        scenario,
        test_id,
    })
}

/// Where the probe starts and where it switches to, read from a fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperienceSetup {
    pub profile: String,
    pub entries: usize,
    pub dirs: usize,
    pub start_dir: PathBuf,
    pub switch_paths: [String; 2],
}

/// Reads the fixture manifest and works out where the probe starts and where
/// it switches to. The manifest must live under the perf-fixtures root; the
/// subdirectory is the manifest's first directory entry, so it is the same on
/// every run of a fixture.
pub fn experience_setup(manifest: &Path) -> Result<ExperienceSetup, String> {
    experience_setup_under(manifest, &super::fixtures_root()?)
}

/// [`experience_setup`] against an explicit fixtures root.
fn experience_setup_under(manifest: &Path, root: &Path) -> Result<ExperienceSetup, String> {
    // Only the check runs on the canonical manifest; the paths the probe uses
    // stay plain, because the path engine takes plain absolute paths and
    // refuses the verbatim prefix `canonicalize` returns.
    super::ensure_fixture_path_under(manifest, root)?;
    let manifest =
        std::path::absolute(manifest).map_err(|_| "cannot read the fixture manifest".to_owned())?;
    let text = std::fs::read_to_string(&manifest)
        .map_err(|error| format!("cannot read the fixture manifest: {}", error.kind()))?;
    let fixture = super::parse_manifest(&text)?;
    let fixture_dir = manifest
        .parent()
        .ok_or("the fixture manifest has no fixture directory")?;
    let start_dir = fixture_dir.join("data");
    if !start_dir.is_dir() {
        return Err(
            "the fixture has no data directory; generate it with tools/perf/new-fixture.ps1"
                .to_owned(),
        );
    }
    let subdir = fixture
        .entries
        .iter()
        .find(|entry| entry.is_dir)
        .ok_or("the fixture has no directory entry to switch to")?;
    let sub_dir = start_dir.join(&subdir.name);
    if !sub_dir.is_dir() {
        return Err("the fixture's first directory entry is missing on disk".to_owned());
    }
    let switch_paths = [path_text(&start_dir)?, path_text(&sub_dir)?];
    Ok(ExperienceSetup {
        profile: fixture.profile,
        entries: fixture.entries.len(),
        dirs: fixture.entries.iter().filter(|entry| entry.is_dir).count(),
        start_dir,
        switch_paths,
    })
}

/// A path as the address bar accepts it; errors carry only the error kind.
fn path_text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "a fixture path is not valid address text".to_owned())
}

/// Lets the event loop present a frame, bounded so a hidden window cannot
/// stall (the product host's own settle between simulated actions).
async fn settle_frame(cx: &mut AsyncWindowContext) {
    let presented = Rc::new(Cell::new(false));
    let flag = Rc::clone(&presented);
    let attached = cx.update(|window, _| {
        window.refresh();
        window.on_next_frame(move |_, _| flag.set(true));
    });
    if attached.is_err() {
        return;
    }
    let started = Instant::now();
    while !presented.get() && started.elapsed() < SETTLE_LIMIT {
        cx.background_executor()
            .timer(Duration::from_millis(2))
            .await;
    }
}

/// Drives the folder switches from between frames: Ctrl+L, a presented frame
/// (the address input renders, takes focus and registers its input handler),
/// the path, a presented frame, Enter, then a wait for the new location's
/// page. Actions dispatched inside `render` miss that handler, which only
/// exists once a frame has been laid out.
async fn drive_switches(
    paths: [String; 2],
    switches: usize,
    mut loaded: impl FnMut(&AsyncWindowContext) -> bool,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    for index in 0..switches {
        // The probe starts in the fixture, so the first switch leaves for the
        // subdirectory and the next one comes back.
        let path = paths[(index + 1) % 2].clone();
        let actions = [
            TestAction::Key {
                chord: "ctrl+l".to_owned(),
            },
            TestAction::Type { text: path },
            TestAction::Key {
                chord: "enter".to_owned(),
            },
        ];
        for action in &actions {
            cx.update(|window, cx| execute_action(window, cx, action))
                .map_err(|_| "the window closed during a switch".to_owned())??;
            settle_frame(cx).await;
        }
        let started = Instant::now();
        while !loaded(cx) {
            if started.elapsed() > LOAD_LIMIT {
                return Err("a folder switch did not arrive in time".to_owned());
            }
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
        settle_frame(cx).await;
    }
    Ok(())
}

impl<P: DirectoryPort + 'static> ExperienceProbe<P> {
    /// Nanoseconds between the frame origin and `at`.
    fn elapsed_ns(&self, at: Instant) -> u64 {
        self.started_at.map_or(0, |started| {
            at.saturating_duration_since(started).as_nanos() as u64
        })
    }

    /// Collects the previous frame's events; each presentation pairs with the
    /// latest unpaired draw and closes the wall-clock waits its frame shows.
    fn collect(&mut self) {
        for event in self.collector.collect_unseen() {
            match event {
                FrameEvent::Draw(timing) if timing.window_id == self.window_id => {
                    // Draws of the loading screen predate the first page and
                    // stay out of the frame record. The origin is taken during
                    // the first page's own draw, so that frame is kept whole.
                    let Some(started_at) = self.started_at else {
                        continue;
                    };
                    if timing.draw_end <= started_at {
                        continue;
                    }
                    self.draws.push(DrawRecord::capture(&timing, started_at));
                    // A presentation belongs to the latest unpaired draw; a
                    // draw that was never presented is superseded by the next
                    // one. On the recorder's clock, so the draw and the wait
                    // stamps share one origin.
                    self.pending_draw = Some(self.recorder.at(timing.draw_start));
                }
                FrameEvent::Present(timing) if timing.window_id == self.window_id => {
                    // Collector events arrive one frame late: a presentation
                    // that predates the first page is a loading-screen frame;
                    // it is dropped, so it neither enters the frame record
                    // nor closes the first-window wait.
                    let Some(started_at) = self.started_at else {
                        continue;
                    };
                    if timing.present_start < started_at {
                        continue;
                    }
                    self.presents
                        .push(PresentRecord::capture(&timing, started_at));
                    // The paired draw tells the recorder when the presented
                    // frame was built; both stamps share the recorder's origin.
                    let paired = self.pending_draw.take();
                    self.recorder
                        .frame_submitted(paired, self.recorder.at(timing.present_start));
                }
                _ => {}
            }
        }
    }

    /// Scrolls the real list `into` the scenario; the page requests whichever
    /// page the visible range then needs.
    fn drive_scroll(&mut self, into: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, row_height) = self.page.read(cx).list_geometry();
        self.row_height = row_height;
        let list_height = (f32::from(window.viewport_size().height) - LIST_CHROME_H).max(0.0);
        let scroll_y = scroll_position(
            into,
            rows as f32 * row_height,
            list_height,
            SCROLL_AMPLITUDE_PX,
        );
        self.page.update(cx, |page, _| page.scroll_to(scroll_y));
    }

    /// Hands the switches to a task that dispatches them between frames and
    /// comes back to finish the probe.
    fn start_switches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Switching;
        let paths = self.setup.switch_paths.clone();
        let page = self.page.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = drive_switches(
                paths,
                DEFAULT_SWITCHES,
                |cx| page.read_with(cx, |page, _| page.load_state().0),
                cx,
            )
            .await;
            let _ = this.update(cx, |probe, cx| {
                if let Err(reason) = outcome {
                    probe.setup.exit_code.set(EXIT_INVALID);
                    eprintln!("winds experience probe: {reason}");
                }
                probe.phase = Phase::Done;
                cx.notify();
            });
        })
        .detach();
    }

    /// Stops the probe: a wait the product owed never settled.
    fn abort(&mut self, reason: &str, window: &mut Window) {
        self.phase = Phase::Done;
        self.setup.exit_code.set(EXIT_INVALID);
        eprintln!("winds experience probe: {reason}");
        window.on_next_frame(|_, cx| cx.quit());
    }

    /// Writes the trace and quits on the next frame.
    fn finish(&mut self, window: &mut Window) {
        self.collect();
        let setup = &self.setup;
        let geometry = self.geometry.unwrap_or(Geometry {
            width: 0,
            height: 0,
            list_height: 0.0,
        });
        let trace = json!({
            "format": TRACE_FORMAT,
            "kind": TRACE_KIND,
            "testId": setup.test_id,
            "build": { "debugAssertions": cfg!(debug_assertions) },
            "fixture": {
                "profile": setup.profile,
                "entries": setup.entries,
                "dirs": setup.dirs,
            },
            "window": {
                "width": geometry.width,
                "height": geometry.height,
                "scaleFactor": self.environment.scale_factor,
                "rowHeight": self.row_height,
                "listHeight": geometry.list_height,
            },
            "tokens": null,
            "scenario": {
                "scrollPeriodMs": SCROLL_PERIOD.as_millis() as u64,
                "scrollAmplitudePx": SCROLL_AMPLITUDE_PX,
                "switches": DEFAULT_SWITCHES,
            },
            "environment": {
                "refreshIntervalNs": self.environment.refresh_ns,
                "reduceMotion": self.environment.reduce_motion,
                "powerMode": self.environment.power_mode,
                "thermalState": self.environment.thermal_state,
            },
            "timeline": {
                "warmupNs": 0,
                "calibrationNs": setup.timeline.calibration.as_nanos() as u64,
                "scenarioNs": setup.timeline.scenario.as_nanos() as u64,
            },
            "draws": self.draws.iter().map(|draw| json!({
                "start": draw.start, "end": draw.end, "dirty": draw.dirty, "signal": draw.signal,
                "invalidations": draw.invalidations, "refreshNs": draw.refresh, "phasesNs": draw.phases,
            })).collect::<Vec<_>>(),
            "presents": self.presents.iter().map(|present| json!({
                "start": present.start, "end": present.end,
            })).collect::<Vec<_>>(),
            "samples": self.samples.iter().map(|sample| json!({
                "at": sample.at, "visible": sample.visible, "active": sample.active,
            })).collect::<Vec<_>>(),
            "wallClock": wall_clock_json(&self.recorder.samples()),
        });
        if let Err(error) = write_trace(&setup.trace_out, &trace) {
            self.setup.exit_code.set(EXIT_TRACE);
            eprintln!("winds experience probe: cannot write the trace: {error}");
        }
        window.on_next_frame(|_, cx| cx.quit());
    }
}

impl<P: DirectoryPort + 'static> Render for ExperienceProbe<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();

        if self.phase == Phase::FirstWindow {
            if self.page.read(cx).load_state().0 {
                // The first page is applied: the origin of every frame stamp.
                self.started_at = Some(now);
                self.phase = Phase::Calibration;
            } else if now.saturating_duration_since(self.entered_at) > LOAD_LIMIT {
                self.abort("the first page did not arrive in time", window);
                return self.page.clone().into_any_element();
            }
        }
        if self.started_at.is_some() {
            self.collect();
            let elapsed = self.elapsed_ns(now);
            self.samples.push(VisibilitySample {
                at: elapsed,
                visible: window.is_visible(),
                active: window.is_window_active(),
            });
            self.geometry = Some(Geometry {
                width: (f32::from(window.viewport_size().width) * self.environment.scale_factor)
                    .round() as u32,
                height: (f32::from(window.viewport_size().height) * self.environment.scale_factor)
                    .round() as u32,
                list_height: (f32::from(window.viewport_size().height) - LIST_CHROME_H).max(0.0),
            });
            let since_start = now.saturating_duration_since(self.started_at.unwrap_or(now));
            let into = since_start.saturating_sub(self.setup.timeline.calibration);
            match self.phase {
                Phase::Calibration if since_start >= self.setup.timeline.calibration => {
                    self.phase = Phase::Scenario
                }
                Phase::Scenario if into < self.setup.timeline.scenario => {
                    self.drive_scroll(into, window, cx)
                }
                Phase::Scenario => self.start_switches(window, cx),
                Phase::Done => {
                    self.settled += 1;
                    if self.settled > SETTLE_FRAMES {
                        self.finish(window);
                        return self.page.clone().into_any_element();
                    }
                }
                _ => {}
            }
        }
        window.request_animation_frame();
        self.page.clone().into_any_element()
    }
}

/// Runs the experience probe; returns the process exit code. `entered_at` is
/// the moment the process entered `main`: the first window's wait counts
/// from there, so cold start covers everything the product does before its
/// first page shows.
pub fn run_experience_probe(args: &ExperienceArgs, entered_at: Instant) -> i32 {
    let fail = |error: String| {
        eprintln!("winds experience probe: {error}");
        EXIT_INVALID
    };
    let _instance = match enter_instance(Some(&args.test_id)) {
        Ok(EnterInstance::Ready(instance)) => instance,
        Ok(EnterInstance::AlreadyRunning) => {
            return fail("another instance with this test identity is already running".to_owned());
        }
        Err(error) => return fail(error),
    };
    let setup = match experience_setup(&args.fixture) {
        Ok(setup) => setup,
        Err(error) => return fail(error),
    };
    let ProductStart { engine, location } = match product_start(&setup.start_dir) {
        Ok(start) => start,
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
    let exit_code = Rc::new(Cell::new(0));
    let exit_in_window = Rc::clone(&exit_code);
    let setup = Setup {
        timeline: Timeline {
            calibration: args.calibration,
            scenario: args.scenario,
        },
        test_id: args.test_id.clone(),
        profile: setup.profile,
        entries: setup.entries,
        dirs: setup.dirs,
        switch_paths: setup.switch_paths,
        trace_out: args.trace_out.clone(),
        exit_code: Rc::clone(&exit_code),
    };

    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        gpui_kit::set_trace_enabled(true);
        let fonts = Fonts::resolve(&cx.text_system().all_font_names(), &palette);
        let bounds = Bounds::centered(None, size(px(DEFAULT_WINDOW.0), px(DEFAULT_WINDOW.1)), cx);
        // Same window policy as the synthetic probe: shown without focus, with
        // every inactive or power-saving frame throttle turned off.
        let options = WindowOptions {
            focus: false,
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            thermal_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let recorder = Rc::new(ExperienceRecorder::from_origin(entered_at));
        let opened = cx.open_window(options, {
            let recorder = Rc::clone(&recorder);
            move |window, cx| {
                let environment = Environment::capture(window, cx);
                let window_id = window.window_handle().window_id();
                let port = EngineDirectoryPort::new(
                    Arc::clone(&engine),
                    home_directory(),
                    cx.background_executor().clone(),
                );
                let navigation = Rc::new(DirectoryNavigation::new(port));
                navigation.navigate(location.target().clone());
                let operations_port = EngineOperationsPort::new(
                    Arc::clone(&engine),
                    cx.background_executor().clone(),
                );
                let page = cx.new(|cx| {
                    let mut page = ProductPage::new(
                        palette.clone(),
                        fonts.clone(),
                        &catalogs,
                        navigation,
                        Rc::new(EntryOperations::new(operations_port)),
                        location.clone(),
                        window,
                        cx,
                    );
                    page.record_experience(Rc::clone(&recorder));
                    page
                });
                // The product is built and about to wait for its first page.
                recorder.begin(FIRST_WINDOW);
                cx.new(|_| ExperienceProbe {
                    page,
                    recorder,
                    setup,
                    started_at: None,
                    entered_at,
                    phase: Phase::FirstWindow,
                    window_id,
                    collector: FrameTimingCollector::new(),
                    draws: Vec::new(),
                    presents: Vec::new(),
                    samples: Vec::new(),
                    settled: 0,
                    environment,
                    geometry: None,
                    row_height: 0.0,
                    pending_draw: None,
                })
            }
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("winds experience probe: cannot open the probe window: {error}");
                exit_in_window.set(EXIT_INVALID);
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
    exit_code.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD_ID: Option<&str> = Some("winds-test-perf-1");

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn with(extra: &[&str]) -> Vec<String> {
        let mut all = args(&[EXPERIENCE_FLAG, "--fixture", "m", "--trace-out", "t"]);
        all.extend(args(extra));
        all
    }

    #[test]
    fn parses_defaults_and_every_flag() {
        let parsed = parse_experience_args(&with(&[]), GOOD_ID).expect("defaults");
        assert_eq!(parsed.fixture, PathBuf::from("m"));
        assert_eq!(parsed.trace_out, PathBuf::from("t"));
        assert_eq!(parsed.calibration, DEFAULT_CALIBRATION);
        assert_eq!(parsed.scenario, DEFAULT_SCENARIO);
        assert_eq!(parsed.test_id, "winds-test-perf-1");
        let full = parse_experience_args(
            &with(&["--calibration-ms", "500", "--scenario-ms", "1000"]),
            GOOD_ID,
        )
        .expect("full flags");
        assert_eq!(full.calibration, Duration::from_millis(500));
        assert_eq!(full.scenario, Duration::from_secs(1));
    }

    #[test]
    fn rejects_broken_command_lines_without_echoing_them() {
        assert!(parse_experience_args(&with(&[]), None).is_err());
        assert!(parse_experience_args(&with(&[]), Some("dev")).is_err());
        for extra in [
            &["--bogus"][..],
            &["--calibration-ms", "499"][..],
            &["--scenario-ms", "999"][..],
            &["--calibration-ms", "soon"][..],
            &["--fixture"][..],
        ] {
            assert!(
                parse_experience_args(&with(extra), GOOD_ID).is_err(),
                "{extra:?}"
            );
        }
        for command in [
            &["--perf-experience", "--trace-out", "t"][..],
            &["--perf-experience", "--fixture", "f"][..],
        ] {
            assert!(parse_experience_args(&args(command), GOOD_ID).is_err());
        }
    }

    #[test]
    fn setup_reads_the_manifest_and_picks_the_manifests_first_directory() {
        let temp = std::env::temp_dir().join(format!("winds-wnd55-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let local = temp.join("local");
        let profile = local
            .join("Winds")
            .join("perf-fixtures")
            .join("typical-500");
        let data = profile.join("data");
        std::fs::create_dir_all(data.join("zeta")).expect("create fixture tree");
        std::fs::create_dir_all(data.join("alpha")).expect("create fixture tree");
        std::fs::write(data.join("file.txt"), b"").expect("write file");
        let manifest = profile.join("manifest.json");
        std::fs::write(
            &manifest,
            r#"{"profile":"typical-500","entries":[
                {"name":"zeta","kind":"dir","mtimeUtc":"2026-03-20T02:18:00Z"},
                {"name":"file.txt","kind":"file","size":1,"mtimeUtc":"2026-03-20T02:18:00Z"},
                {"name":"alpha","kind":"dir","mtimeUtc":"2026-03-20T02:18:00Z"}
            ]}"#,
        )
        .expect("write manifest");
        let root = super::super::fixtures_root_under(&local).expect("root exists");
        let setup = experience_setup_under(&manifest, &root).expect("setup resolves");
        assert_eq!(setup.profile, "typical-500");
        assert_eq!((setup.entries, setup.dirs), (3, 2));
        // The manifest lists directories first, so the first entry is the
        // switch target whatever the name order on disk is.
        assert!(setup.switch_paths[0].ends_with("data"));
        assert!(setup.switch_paths[1].ends_with("zeta"));
        assert_eq!(setup.start_dir, data);

        // A manifest outside the root is refused without echoing the path.
        let outside = temp.join("outside.json");
        std::fs::write(&outside, "{}").expect("write outside manifest");
        let error = experience_setup_under(&outside, &root).expect_err("outside is refused");
        assert!(!error.contains("outside.json"));

        // A fixture without a directory entry has nowhere to switch to.
        let bare = profile.join("bare").join("manifest.json");
        std::fs::create_dir_all(bare.parent().expect("parent")).expect("create bare fixture");
        std::fs::create_dir_all(profile.join("bare").join("data")).expect("create bare data");
        std::fs::write(
            &bare,
            r#"{"profile":"typical-500","entries":[{"name":"a.txt","kind":"file","size":1,"mtimeUtc":"2026-03-20T02:18:00Z"}]}"#,
        )
        .expect("write bare manifest");
        assert!(experience_setup_under(&bare, &root).is_err());
        let _ = std::fs::remove_dir_all(&temp);
    }
}
