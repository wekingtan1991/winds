//! Product host: start-up preparation, single-instance gate and window lifecycle.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions, px, size,
};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::listing::ListingEngine;
use winds_core::paths::AddressLocation;

use crate::directory_port::EngineDirectoryPort;
use crate::frontend::i18n::{Catalogs, SOURCE_LOCALE};
use crate::frontend::pages::ProductPage;
use crate::frontend::test_control::state::{self, write_snapshot};
use crate::frontend::test_control::{
    EXIT_INVALID, TEST_ID_ENV, TestAction, execute_action, load_actions, validate_test_id,
};
use crate::frontend::theme::{Fonts, Palette, load_palette};
use crate::platform::data::DataDirs;
use crate::platform::windows::{LockError, SingleInstanceLock, instance_lock_name};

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
    _dirs: DataDirs,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // Runs while the lock is still held, before fields are dropped.
        self._dirs.cleanup();
    }
}

/// Resolves the data layout, acquires the identity lock and prepares its directories.
pub fn enter_instance(test_id: Option<&str>) -> Result<EnterInstance, String> {
    let dirs = DataDirs::resolve(test_id)?;
    match SingleInstanceLock::acquire(&instance_lock_name(test_id)) {
        Ok(lock) => {
            let instance = Instance {
                _lock: lock,
                _dirs: dirs,
            };
            if instance._dirs.is_isolated() {
                // Wipe whatever a killed run of the same identity left behind.
                instance._dirs.cleanup();
            }
            if let Err(error) = instance._dirs.ensure() {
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
    let _instance = match enter_instance(test_id.as_deref()) {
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
    let start_dir = match product_start_directory(&_instance._dirs) {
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
    run_window(WindowRuntime {
        palette,
        catalogs,
        focus,
        engine,
        home,
        location,
        exit_after: parsed.exit_after,
        actions,
        capture: WindowCapture {
            screenshot: parsed.screenshot,
            state: parsed.state,
        },
        announce: test_id.is_some(),
    })
}

/// Picks the directory the product window opens: the user profile for a real
/// instance, or the isolated instance's empty staging directory for probes.
fn product_start_directory(dirs: &DataDirs) -> Result<PathBuf, String> {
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
    pub engine: Arc<ListingEngine>,
    pub location: AddressLocation,
}

/// Registers `start_dir` with a fresh engine and describes it as the start
/// location. Errors carry a summary only.
pub fn product_start(start_dir: &std::path::Path) -> Result<ProductStart, String> {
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
        exit_after,
        actions,
        capture,
        announce,
    } = runtime;
    let exit_code = Rc::new(Cell::new(0));
    let failure_code = Rc::clone(&exit_code);
    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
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
        let opened = cx.open_window(options, move |window, cx| {
            let port = EngineDirectoryPort::new(
                Arc::clone(&engine),
                home.clone(),
                cx.background_executor().clone(),
            );
            let navigation = Rc::new(DirectoryNavigation::new(port));
            navigation.navigate(location.target().clone());
            cx.new(|cx| {
                ProductPage::new(palette, fonts, &catalogs, navigation, location, window, cx)
            })
        });
        let WindowCapture { screenshot, state } = capture;
        cx.spawn(async move |cx| {
            let Ok(window) = opened.await else {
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
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                return;
            }
            let any_window: AnyWindowHandle = window.into();
            settle_frame(any_window, cx).await;
            for action in actions.iter().flatten() {
                if let TestAction::Wait { ms } = action {
                    cx.background_executor()
                        .timer(Duration::from_millis(*ms))
                        .await;
                    continue;
                }
                if let TestAction::WaitLoaded { max_ms } = action {
                    match wait_loaded(window, cx, Duration::from_millis(*max_ms)).await {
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
                let snapshot = window.update(cx, |page, window, _| state::snapshot(window, page));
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

/// Lets the event loop draw at least one frame, bounded so a hidden window cannot stall.
async fn settle_frame(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let painted = Rc::new(Cell::new(false));
    let flag = Rc::clone(&painted);
    let attached = window.update(cx, |_, window, _| {
        window.refresh();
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
async fn wait_loaded(
    window: WindowHandle<ProductPage<EngineDirectoryPort>>,
    cx: &mut AsyncApp,
    limit: Duration,
) -> Result<(usize, u64), String> {
    let started = std::time::Instant::now();
    loop {
        let loaded = window
            .update(cx, |page, _, _| page.load_state())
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
        ACTIVE_FLAG, EXIT_AFTER_FLAG, Instance, TEST_ACTIONS_FLAG, TEST_SCREENSHOT_FLAG,
        TEST_STATE_FLAG, parse_product_args, product_start_directory,
    };
    use crate::platform::data::DataDirs;
    use crate::platform::windows::SingleInstanceLock;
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
        drop(Instance {
            _lock: lock,
            _dirs: isolated,
        });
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
            _dirs: real,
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
