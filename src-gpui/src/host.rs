//! Product host: start-up preparation, single-instance gate and window lifecycle.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Entity, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_app::usecases::entry_ops::EntryOperations;
use winds_core::listing::ListingEngine;
use winds_core::operations::RecycleBinSink;
use winds_core::paths::AddressLocation;
use winds_core::undo::{ConflictNameTemplate, OverwriteStageSink, OverwriteStaging};
use winds_core::watch::{DEFAULT_DEBOUNCE, DirectoryWatch};

use crate::directory_port::EngineDirectoryPort;
use crate::frontend::i18n::{Catalogs, SOURCE_LOCALE};
use crate::frontend::pages::ProductPage;
use crate::frontend::test_control::state::{self, write_snapshot};
use crate::frontend::test_control::{
    EXIT_INVALID, TEST_ID_ENV, TestAction, execute_action, load_actions, validate_test_id,
};
use crate::frontend::theme::{Fonts, Palette, install_component_theme, load_palette};
use crate::operations_port::{EngineOperationsPort, OperationCapabilities};
use crate::platform::instance::{
    EnterInstance, ProductStart, enter_instance, home_directory, product_start,
    product_start_directory,
};
use crate::platform::overwrite_stage::{SessionOverwriteStage, SessionOverwriteStageSlot};
use crate::platform::recycle::{WindowsMediaProbe, WindowsRecycleBin};

/// Default product window size in logical pixels (design baseline 1440×900).
const DEFAULT_WINDOW_WIDTH: f32 = 1440.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 900.0;
/// Minimum product window size in logical pixels (design baseline 860×560).
const MIN_WINDOW_WIDTH: f32 = 860.0;
const MIN_WINDOW_HEIGHT: f32 = 560.0;

/// Flag shared with the test-control probe that opens the window as active.
pub const ACTIVE_FLAG: &str = "--probe-active";
/// Test-only flag that leaves an isolated product window after a delay.
pub const EXIT_AFTER_FLAG: &str = "--probe-exit-ms";
/// Test-only flag naming a JSON actions file that drives simulated input.
pub const TEST_ACTIONS_FLAG: &str = "--test-actions";
/// Test-only flag naming a PNG file the window screenshot is written to.
pub const TEST_SCREENSHOT_FLAG: &str = "--test-screenshot";
/// Test-only flag naming a JSON file the window and page state is written to.
pub const TEST_STATE_FLAG: &str = "--test-state";
/// Upper bound for waiting on a rendered frame between simulated actions.
const FRAME_SETTLE_LIMIT: Duration = Duration::from_millis(60);
/// Diagnostic marker printed after the product window of an isolated instance opens.
pub const WINDOW_OPENED_MARKER: &str = "winds: product window opened";
/// Diagnostic marker printed when the single-instance lock stops a second launch.
pub const ALREADY_RUNNING_MARKER: &str = "winds: another instance is already running";

/// Arguments of the product start-up path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductArgs {
    /// Open the window as the active window (`--probe-active`).
    pub active: bool,
    /// Leave through the last-window-closed path after this delay (`--probe-exit-ms`).
    pub exit_after: Option<Duration>,
    /// JSON file with simulated input actions (`--test-actions`).
    pub actions: Option<PathBuf>,
    /// PNG file the window screenshot is written to (`--test-screenshot`).
    pub screenshot: Option<PathBuf>,
    /// JSON file the window and page state is written to (`--test-state`).
    pub state: Option<PathBuf>,
}

/// Parses product start-up arguments; test-only flags require an isolated identity.
pub fn parse_product_args(args: &[String], test_id: Option<&str>) -> Result<ProductArgs, String> {
    let mut active = false;
    let mut exit_after = None;
    let mut actions = None;
    let mut screenshot = None;
    let mut state = None;
    let mut flags = args.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        match flag {
            ACTIVE_FLAG => active = true,
            crate::logging::DIAGNOSTIC_FLAG => {}
            EXIT_AFTER_FLAG => {
                let value = flags
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("`--probe-exit-ms` needs a millisecond value")?;
                let millis: u64 = value
                    .parse()
                    .map_err(|_| "`--probe-exit-ms` must be a whole number of milliseconds")?;
                exit_after = Some(Duration::from_millis(millis));
            }
            TEST_ACTIONS_FLAG => {
                let value = flags
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("`--test-actions` needs a file path")?;
                actions = Some(PathBuf::from(value));
            }
            TEST_SCREENSHOT_FLAG => {
                let value = flags
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("`--test-screenshot` needs a file path")?;
                screenshot = Some(PathBuf::from(value));
            }
            TEST_STATE_FLAG => {
                let value = flags
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or("`--test-state` needs a file path")?;
                state = Some(PathBuf::from(value));
            }
            _ => return Err("unknown host argument".to_owned()),
        }
    }
    if exit_after.is_some() && test_id.is_none() {
        return Err("`--probe-exit-ms` requires an isolated test identity".to_owned());
    }
    if actions.is_some() && test_id.is_none() {
        return Err("`--test-actions` requires an isolated test identity".to_owned());
    }
    if actions.is_some() && exit_after.is_some() {
        return Err("`--test-actions` cannot be combined with `--probe-exit-ms`".to_owned());
    }
    if screenshot.is_some() && test_id.is_none() {
        return Err("`--test-screenshot` requires an isolated test identity".to_owned());
    }
    if screenshot.is_some() && exit_after.is_some() {
        return Err("`--test-screenshot` cannot be combined with `--probe-exit-ms`".to_owned());
    }
    if state.is_some() && test_id.is_none() {
        return Err("`--test-state` requires an isolated test identity".to_owned());
    }
    if state.is_some() && exit_after.is_some() {
        return Err("`--test-state` cannot be combined with `--probe-exit-ms`".to_owned());
    }
    Ok(ProductArgs {
        active,
        exit_after,
        actions,
        screenshot,
        state,
    })
}

/// Runs the product host and returns the process exit code.
pub fn run_product(args: &[String]) -> i32 {
    let test_id = std::env::var(TEST_ID_ENV).ok();
    if let Some(id) = test_id.as_deref()
        && let Err(error) = validate_test_id(id)
    {
        eprintln!("winds: {error}");
        return EXIT_INVALID;
    }
    let parsed = match parse_product_args(args, test_id.as_deref()) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    let actions = match parsed.actions.as_deref() {
        Some(path) => match load_actions(path) {
            Ok(actions) => Some(actions),
            Err(error) => {
                eprintln!("winds: {error}");
                return EXIT_INVALID;
            }
        },
        None => None,
    };
    let instance = match enter_instance(test_id.as_deref()) {
        Ok(EnterInstance::Ready(instance)) => instance,
        Ok(EnterInstance::AlreadyRunning) => {
            eprintln!("{ALREADY_RUNNING_MARKER}");
            return 0;
        }
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    // Logging must never block startup: a failed init keeps the product
    // running without logs. The guard lives to the end of this function.
    let logging_tier = crate::logging::Tier::from_args(args);
    let _logging_guard = match crate::logging::init(&instance.dirs().logs_dir(), logging_tier) {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("winds: logging init failed: {error}");
            None
        }
    };
    tracing::info!(
        message = "app start",
        tier = ?logging_tier,
        isolated = instance.dirs().is_isolated(),
    );
    let start_dir = match product_start_directory(instance.dirs()) {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    let ProductStart { engine, location } = match product_start(&start_dir) {
        Ok(start) => start,
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    let home = home_directory();
    // The overwrite staging area is session-only: construction clears what a
    // previous run left behind. A failed setup only degrades the overwrite
    // undo capability; the conservative capability error covers it.
    let overwrite_stage =
        match SessionOverwriteStage::new(instance.dirs().staging_dir().join("overwrite")) {
            Ok(area) => Some(Arc::new(area)),
            Err(error) => {
                tracing::warn!(message = "overwrite staging unavailable", error = %error.kind());
                None
            }
        };
    let palette = match load_palette() {
        Ok(palette) => palette,
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    let catalogs = match Catalogs::load(SOURCE_LOCALE) {
        Ok(catalogs) => catalogs,
        Err(error) => {
            eprintln!("winds: {error}");
            return EXIT_INVALID;
        }
    };
    let focus = parsed.active || test_id.is_none();
    let watch = Arc::new(DirectoryWatch::new(
        Arc::clone(&engine),
        crate::platform::watch::default_backend(),
        DEFAULT_DEBOUNCE,
    ));
    let code = run_window(WindowRuntime {
        palette,
        catalogs,
        focus,
        engine,
        home,
        location,
        watch,
        overwrite_stage,
        exit_after: parsed.exit_after,
        actions,
        capture: WindowCapture {
            screenshot: parsed.screenshot,
            state: parsed.state,
        },
        announce: test_id.is_some(),
    });
    tracing::info!(message = "app exit", code);
    code
}

/// Writes one frame of the window into a PNG file (test-only).
fn capture_screenshot(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    path: &std::path::Path,
) -> Result<(), String> {
    let image = window
        .update(cx, |_, window, _| window.render_to_image())
        .map_err(|_| "the window closed before the screenshot".to_owned())?;
    let image = image.map_err(|error| format!("cannot capture the window: {error}"))?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return Err(format!(
            "cannot create the screenshot directory: {}",
            error.kind()
        ));
    }
    image
        .save(path)
        .map_err(|_| "cannot write the screenshot".to_owned())
}

/// Optional test-only outputs written after the simulated actions finish.
struct WindowCapture {
    screenshot: Option<PathBuf>,
    state: Option<PathBuf>,
}

struct WindowRuntime {
    palette: Palette,
    catalogs: Catalogs,
    focus: bool,
    engine: Arc<ListingEngine>,
    home: PathBuf,
    location: AddressLocation,
    watch: Arc<DirectoryWatch>,
    overwrite_stage: Option<Arc<SessionOverwriteStage>>,
    exit_after: Option<Duration>,
    actions: Option<Vec<TestAction>>,
    capture: WindowCapture,
    announce: bool,
}

fn run_window(runtime: WindowRuntime) -> i32 {
    let WindowRuntime {
        palette,
        catalogs,
        focus,
        engine,
        home,
        location,
        watch,
        overwrite_stage,
        exit_after,
        actions,
        capture,
        announce,
    } = runtime;
    let exit_code = Rc::new(Cell::new(0));
    let failure_code = Rc::clone(&exit_code);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            install_component_theme(&palette, cx);
            let fonts = Fonts::resolve(&cx.text_system().all_font_names(), &palette);
            let title = catalogs.resolve("window.title", &[]);
            let bounds = Bounds::centered(
                None,
                size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..TitlebarOptions::default()
                }),
                focus,
                window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
                ..WindowOptions::default()
            };
            // The library window-opening helper wraps the page in the component
            // root (`base::Root`), which mounts the dialog/notification state the
            // modal layers need, and still yields the plain `ProductPage` entity
            // so the test-control snapshot keeps reading the page itself.
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                let port = EngineDirectoryPort::with_watch(
                    Arc::clone(&engine),
                    home.clone(),
                    cx.background_executor().clone(),
                    Arc::clone(&watch),
                );
                let navigation = Rc::new(DirectoryNavigation::new(port));
                navigation.navigate(location.target().clone());
                // The host injects the Windows capabilities at start-up
                // (ADR-0009): the recycle object serves the delete and the
                // restore direction, so a token survives the round trip.
                let recycle = Arc::new(WindowsRecycleBin);
                let operations_port = EngineOperationsPort::with_capabilities(
                    Arc::clone(&engine),
                    cx.background_executor().clone(),
                    OperationCapabilities {
                        media: Some(Arc::new(WindowsMediaProbe)),
                        recycle_sink: Some(Arc::clone(&recycle) as Arc<dyn RecycleBinSink>),
                        recycle_restore: recycle,
                        overwrite_stage: overwrite_stage
                            .clone()
                            .map(|stage| stage as Arc<dyn OverwriteStageSink>),
                        conflict_names: ConflictNameTemplate::new(
                            catalogs.resolve("undo.conflict_recovery_name", &[]),
                        ),
                        no_replace_rename: Some(crate::platform::rollback::no_replace_renamer()),
                    },
                );
                // The same staging area also releases the backups of evicted
                // and undone transactions through the scope's slot (ADR-0004).
                let entry_operations = EntryOperations::with_overwrite_staging(
                    operations_port,
                    overwrite_stage.map(|stage| {
                        Box::new(SessionOverwriteStageSlot(stage)) as Box<dyn OverwriteStaging>
                    }),
                );
                cx.new(|cx| {
                    ProductPage::new(
                        palette,
                        fonts,
                        &catalogs,
                        navigation,
                        Rc::new(entry_operations),
                        location,
                        window,
                        cx,
                    )
                })
            });
            let WindowCapture { screenshot, state } = capture;
            cx.spawn(async move |cx| {
            let Ok((any_window, page)) = opened.await else {
                eprintln!("winds: cannot open the product window");
                failure_code.set(EXIT_INVALID);
                cx.update(|app| app.quit());
                return;
            };
            if announce {
                eprintln!("{WINDOW_OPENED_MARKER}");
            }
            if actions.is_none() && screenshot.is_none() && state.is_none() {
                if let Some(delay) = exit_after {
                    cx.background_executor().timer(delay).await;
                    let _ = any_window.update(cx, |_, window, _| window.remove_window());
                }
                return;
            }
            settle_frame(any_window, cx).await;
            for action in actions.iter().flatten() {
                if let TestAction::Wait { ms } = action {
                    cx.background_executor()
                        .timer(Duration::from_millis(*ms))
                        .await;
                    continue;
                }
                if let TestAction::WaitLoaded { max_ms } = action {
                    match wait_loaded(any_window, &page, cx, Duration::from_millis(*max_ms)).await {
                        Ok((total, enumeration_ms)) => {
                            eprintln!(
                                "winds: page loaded entries={total} enumerationMs={enumeration_ms}"
                            );
                        }
                        Err(error) => {
                            eprintln!("winds: {error}");
                            failure_code.set(EXIT_INVALID);
                            cx.update(|app| app.quit());
                            return;
                        }
                    }
                    settle_frame(any_window, cx).await;
                    continue;
                }
                if let TestAction::OpenConflict { undoable, batch } = action {
                    // The conflict dialog needs the page entity, so the host
                    // opens the fixed sample conflict itself; the dialog only
                    // decides and no entry is transferred.
                    let opened = any_window.update(cx, |_, window, app| {
                        let sample = crate::frontend::pages::conflict_sample(*undoable);
                        page.update(app, |page, cx| {
                            page.open_conflict_dialog(&sample, *batch, window, cx)
                        });
                    });
                    if opened.is_err() {
                        eprintln!("winds: the window closed before the conflict dialog opened");
                        failure_code.set(EXIT_INVALID);
                        cx.update(|app| app.quit());
                        return;
                    }
                    settle_frame(any_window, cx).await;
                    continue;
                }
                match any_window.update(cx, |_, window, app| execute_action(window, app, action)) {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        eprintln!("winds: {error}");
                        failure_code.set(EXIT_INVALID);
                        cx.update(|app| app.quit());
                        return;
                    }
                    Err(_) => {
                        failure_code.set(EXIT_INVALID);
                        cx.update(|app| app.quit());
                        return;
                    }
                }
                settle_frame(any_window, cx).await;
            }
            if let Some(path) = screenshot.as_deref() {
                settle_frame(any_window, cx).await;
                if let Err(error) = capture_screenshot(any_window, cx, path) {
                    eprintln!("winds: {error}");
                    failure_code.set(EXIT_INVALID);
                    cx.update(|app| app.quit());
                    return;
                }
            }
            if let Some(path) = state.as_deref() {
                let snapshot =
                    any_window.update(cx, |_, window, app| state::snapshot(window, page.read(app)));
                match snapshot {
                    Ok(snapshot) => {
                        if let Err(error) = write_snapshot(path, &snapshot) {
                            eprintln!("winds: cannot write the state snapshot: {error}");
                            failure_code.set(EXIT_INVALID);
                            cx.update(|app| app.quit());
                            return;
                        }
                    }
                    Err(_) => {
                        eprintln!("winds: the window closed before the state snapshot");
                        failure_code.set(EXIT_INVALID);
                        cx.update(|app| app.quit());
                        return;
                    }
                }
            }
            let _ = any_window.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
        });
    exit_code.get()
}

/// Draws a frame from the window's current state, then yields once to the
/// event loop, bounded so a hidden window cannot stall.
///
/// The frame is drawn synchronously: mouse dispatch hit-tests the frame
/// drawn last and, unlike keyboard dispatch, does not draw a dirty window
/// first, so leaving the frame to the platform's next request keeps a window
/// in which simulated input addresses the previous frame's elements. The
/// bounded wait afterwards keeps the event-loop turn asynchronous work (such
/// as a post-create page reload) gets between simulated actions.
async fn settle_frame(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let painted = Rc::new(Cell::new(false));
    let flag = Rc::clone(&painted);
    let attached = window.update(cx, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.on_next_frame(move |_, _| flag.set(true));
    });
    if attached.is_err() {
        return;
    }
    let started = std::time::Instant::now();
    while !painted.get() && started.elapsed() < FRAME_SETTLE_LIMIT {
        cx.background_executor()
            .timer(Duration::from_millis(2))
            .await;
    }
}

/// Waits until the page of the current location has loaded and returns its
/// total with the enumeration duration the port observed.
///
/// The page is read through the entity the library window helper returned,
/// so the wait never depends on the wrapping window root.
async fn wait_loaded(
    window: AnyWindowHandle,
    page: &Entity<ProductPage<EngineDirectoryPort>>,
    cx: &mut AsyncApp,
    limit: Duration,
) -> Result<(usize, u64), String> {
    let started = std::time::Instant::now();
    loop {
        let loaded = window
            .update(cx, |_, _, app| {
                let page = page.read(app);
                let (loaded_once, total, observation) = page.load_state();
                (loaded_once && page.page_request_idle(), total, observation)
            })
            .map_err(|_| "the window closed before the page loaded".to_owned())?;
        if loaded.0 {
            let enumeration_ms = loaded
                .2
                .map(|observation| observation.duration_ms)
                .unwrap_or(0);
            return Ok((loaded.1, enumeration_ms));
        }
        if started.elapsed() >= limit {
            return Err("the page did not load in time".to_owned());
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ACTIVE_FLAG, EXIT_AFTER_FLAG, TEST_ACTIONS_FLAG, TEST_SCREENSHOT_FLAG, TEST_STATE_FLAG,
        parse_product_args,
    };
    use std::path::PathBuf;
    use std::time::Duration;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn parses_the_active_flag_and_the_isolated_exit_delay() {
        let plain = parse_product_args(&[], None).expect("empty arguments are valid");
        assert!(!plain.active);
        assert_eq!(plain.exit_after, None);
        assert_eq!(plain.actions, None);

        let test_id = Some("winds-test-a");
        let parsed = parse_product_args(&args(&[ACTIVE_FLAG, EXIT_AFTER_FLAG, "1500"]), test_id)
            .expect("isolated arguments are valid");
        assert!(parsed.active);
        assert_eq!(parsed.exit_after, Some(Duration::from_millis(1500)));
        assert_eq!(parsed.actions, None);

        let scripted = parse_product_args(&args(&[TEST_ACTIONS_FLAG, "actions.json"]), test_id)
            .expect("an isolated actions file is valid");
        assert_eq!(scripted.actions, Some(PathBuf::from("actions.json")));
        assert_eq!(scripted.screenshot, None);
        assert_eq!(scripted.state, None);

        let captured = parse_product_args(
            &args(&[
                TEST_ACTIONS_FLAG,
                "actions.json",
                TEST_SCREENSHOT_FLAG,
                "shot.png",
                TEST_STATE_FLAG,
                "state.json",
            ]),
            test_id,
        )
        .expect("screenshot and state flags are valid together");
        assert_eq!(captured.screenshot, Some(PathBuf::from("shot.png")));
        assert_eq!(captured.state, Some(PathBuf::from("state.json")));
    }

    #[test]
    fn rejects_the_exit_delay_without_a_test_identity_and_bad_arguments() {
        assert!(parse_product_args(&args(&[EXIT_AFTER_FLAG, "10"]), None).is_err());
        assert!(parse_product_args(&args(&[EXIT_AFTER_FLAG]), Some("winds-test-a")).is_err());
        assert!(
            parse_product_args(&args(&[EXIT_AFTER_FLAG, "later"]), Some("winds-test-a")).is_err()
        );
        assert!(parse_product_args(&args(&["--unexpected"]), None).is_err());
    }

    #[test]
    fn rejects_actions_without_a_test_identity_or_with_the_exit_delay() {
        assert!(parse_product_args(&args(&[TEST_ACTIONS_FLAG, "actions.json"]), None).is_err());
        assert!(parse_product_args(&args(&[TEST_ACTIONS_FLAG]), Some("winds-test-a")).is_err());
        assert!(
            parse_product_args(
                &args(&[TEST_ACTIONS_FLAG, "--probe-active"]),
                Some("winds-test-a")
            )
            .is_err()
        );
        assert!(
            parse_product_args(
                &args(&[TEST_ACTIONS_FLAG, "actions.json", EXIT_AFTER_FLAG, "10"]),
                Some("winds-test-a")
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_screenshot_and_state_flags_outside_isolated_capture_modes() {
        let test_id = Some("winds-test-a");
        for flag in [TEST_SCREENSHOT_FLAG, TEST_STATE_FLAG] {
            assert!(parse_product_args(&args(&[flag, "out"]), None).is_err());
            assert!(parse_product_args(&args(&[flag]), test_id).is_err());
            assert!(parse_product_args(&args(&[flag, "--probe-active"]), test_id).is_err());
            assert!(
                parse_product_args(&args(&[flag, "out", EXIT_AFTER_FLAG, "10"]), test_id).is_err()
            );
        }
    }
}
