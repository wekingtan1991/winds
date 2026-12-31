//! Integration tests for directory watching: debounced merging, refresh
//! coupling, overflow degradation and the release lifecycle.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tempfile::tempdir;
use winds_core::contract::{
    DirTarget, DirectoryEnumerator, EntryIdIssuer, EntryName, EntryRow, FileIdentity, FilterIntent,
    PageRequest, RootId,
};
use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
use winds_core::listing::ListingEngine;
use winds_core::paths::extended_io_path;
use winds_core::watch::{
    DirectoryWatch, DirectoryWatchBackend, EntryChange, WatchAction, WatchCause, WatchChange,
    WatchDelivery, WatchError, WatchEventSink, WatchNotification, WatchSink, WatchSubscription,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn name(text: &str) -> EntryName {
    EntryName::new(text).expect("valid test name")
}

fn change(action: WatchAction, text: &str) -> WatchChange {
    WatchChange {
        action,
        name: name(text),
    }
}

#[derive(Default)]
struct BackendInner {
    watched: Vec<PathBuf>,
    sinks: Vec<WatchEventSink>,
    closed: Vec<Arc<AtomicBool>>,
    unavailable: bool,
    fail_start: bool,
}

struct FakeBackend {
    inner: Mutex<BackendInner>,
}

impl FakeBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(BackendInner::default()),
        })
    }

    fn with_unavailable() -> Arc<Self> {
        let backend = Self::new();
        lock(&backend.inner).unavailable = true;
        backend
    }

    fn with_failing_start() -> Arc<Self> {
        let backend = Self::new();
        lock(&backend.inner).fail_start = true;
        backend
    }

    fn watched(&self, index: usize) -> PathBuf {
        lock(&self.inner).watched[index].clone()
    }

    fn watch_count(&self) -> usize {
        lock(&self.inner).watched.len()
    }

    fn is_closed(&self, index: usize) -> bool {
        lock(&self.inner).closed[index].load(Ordering::SeqCst)
    }

    fn emit(&self, index: usize, notification: WatchNotification) {
        let sink = lock(&self.inner).sinks[index].clone();
        sink(notification);
    }
}

impl DirectoryWatchBackend for FakeBackend {
    fn watch(
        &self,
        directory: &Path,
        sink: WatchEventSink,
    ) -> Result<Box<dyn WatchSubscription>, WatchError> {
        let mut inner = lock(&self.inner);
        inner.watched.push(directory.to_path_buf());
        if inner.unavailable {
            return Err(WatchError::Unavailable);
        }
        if inner.fail_start {
            return Err(WatchError::Backend {
                context: DiagnosticContext::with_path("watch_directory", directory),
                source: std::io::Error::other("injected watch start failure"),
            });
        }
        inner.sinks.push(sink);
        let closed = Arc::new(AtomicBool::new(false));
        inner.closed.push(Arc::clone(&closed));
        Ok(Box::new(FakeSubscription { closed }))
    }
}

struct FakeSubscription {
    closed: Arc<AtomicBool>,
}

impl Drop for FakeSubscription {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

impl WatchSubscription for FakeSubscription {}

#[derive(Default)]
struct RecordingSink {
    deliveries: Mutex<Vec<WatchDelivery>>,
    changed: Condvar,
}

impl RecordingSink {
    fn shared() -> (Arc<Self>, Arc<dyn WatchSink>) {
        let recorder = Arc::new(Self::default());
        let target = Arc::clone(&recorder);
        let sink: Arc<dyn WatchSink> = Arc::new(move |delivery| {
            lock(&target.deliveries).push(delivery);
            target.changed.notify_all();
        });
        (recorder, sink)
    }

    fn wait_for(&self, count: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut deliveries = lock(&self.deliveries);
        while deliveries.len() < count {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, _) = self
                .changed
                .wait_timeout(deliveries, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            deliveries = next;
        }
        true
    }

    fn drain(&self) -> Vec<WatchDelivery> {
        std::mem::take(&mut *lock(&self.deliveries))
    }
}

fn engine_with_root(path: &Path) -> (Arc<ListingEngine>, RootId) {
    let mut engine = ListingEngine::new();
    let root = engine.register_root(path).expect("root registers");
    (Arc::new(engine), root)
}

fn page_request(
    target: &DirTarget,
    snapshot: Option<winds_core::contract::SnapshotId>,
) -> PageRequest {
    PageRequest {
        target: target.clone(),
        start: 0,
        page_size: 20,
        snapshot,
        sort: None,
        filter: FilterIntent::None,
    }
}

fn names(page: &winds_core::contract::PageResponse) -> Vec<String> {
    page.rows()
        .iter()
        .map(|row| match row {
            EntryRow::Data(entry) => entry.name.as_str().to_owned(),
            EntryRow::GroupHeader(_) => panic!("first release emits data rows only"),
        })
        .collect()
}

/// Merges backend notifications over a real temporary directory; the real
/// `ReadDirectoryChangesW` backend is exercised by the host scenario test.
#[test]
fn injected_directory_changes_are_merged_and_delivered_with_a_refreshed_snapshot() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("保留.txt"), "keep").expect("write kept file");
    fs::write(dir.path().join("旧名.txt"), "rename me").expect("write renamed file");
    fs::write(dir.path().join("移除.txt"), "remove me").expect("write removed file");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let before = engine
        .list_page(&page_request(&target, None))
        .expect("initial page");
    assert_eq!(before.cursor().total, 3);

    let backend = FakeBackend::new();
    let watch = DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(40),
    );
    let (recorder, sink) = RecordingSink::shared();
    watch.declare(&target, sink).expect("watch declares");
    assert!(watch.is_watching(&target));
    assert_eq!(backend.watched(0), extended_io_path(dir.path()));

    fs::write(dir.path().join("新增.txt"), "new").expect("add file");
    fs::remove_file(dir.path().join("移除.txt")).expect("remove file");
    fs::rename(dir.path().join("旧名.txt"), dir.path().join("新名.txt")).expect("rename file");

    // Two back-to-back raw batches simulate the system splitting one burst
    // between notifications; the quiet window merges them into one delivery.
    backend.emit(
        0,
        WatchNotification::Changes(vec![
            change(WatchAction::Added, "新增.txt"),
            change(WatchAction::Removed, "移除.txt"),
        ]),
    );
    backend.emit(
        0,
        WatchNotification::Changes(vec![
            change(WatchAction::Modified, "新增.txt"),
            change(WatchAction::RenamedOldName, "旧名.txt"),
            change(WatchAction::RenamedNewName, "新名.txt"),
        ]),
    );

    assert!(
        recorder.wait_for(1, Duration::from_secs(3)),
        "merged batch is delivered"
    );
    let mut deliveries = recorder.drain();
    assert_eq!(deliveries.len(), 1, "burst merges into a single delivery");
    let delivery = deliveries.remove(0);
    assert_eq!(delivery.target, target);
    assert_eq!(delivery.cause, WatchCause::Changes);
    assert_eq!(
        delivery.changes,
        vec![
            EntryChange::Added {
                name: name("新增.txt"),
            },
            EntryChange::Renamed {
                from: name("旧名.txt"),
                to: name("新名.txt"),
            },
            EntryChange::Removed {
                name: name("移除.txt"),
            },
        ]
    );

    let report = delivery.refresh.expect("refresh succeeds");
    assert_eq!(report.total, 3);
    #[cfg(windows)]
    {
        assert_eq!(report.added, 1);
        assert_eq!(report.removed, 1);
        assert_eq!(report.updated, 1);
    }
    let after = engine
        .list_page(&page_request(&target, Some(report.snapshot)))
        .expect("replacement snapshot pages");
    assert!(after.cursor().snapshot_valid);
    assert_eq!(names(&after), ["保留.txt", "新名.txt", "新增.txt"]);
    watch.release(&target);
}

#[test]
fn buffer_overflow_degrades_to_refresh_reexamination_without_losing_changes() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    fs::write(dir.path().join("b.txt"), "b").expect("write b");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let before = engine
        .list_page(&page_request(&target, None))
        .expect("initial page");
    assert_eq!(before.cursor().total, 2);

    let backend = FakeBackend::new();
    let watch = DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    );
    let (recorder, sink) = RecordingSink::shared();
    watch.declare(&target, sink).expect("watch declares");

    // The backend loses the individual changes and only reports the overflow;
    // the delivery must still recover them through a refresh re-enumeration.
    fs::write(dir.path().join("c.txt"), "c").expect("add c");
    fs::remove_file(dir.path().join("a.txt")).expect("remove a");
    backend.emit(0, WatchNotification::Overflow);

    assert!(
        recorder.wait_for(1, Duration::from_secs(3)),
        "overflow delivery arrives"
    );
    let deliveries = recorder.drain();
    let delivery = deliveries.into_iter().next().expect("one delivery");
    assert_eq!(delivery.cause, WatchCause::Overflow);
    assert!(delivery.changes.is_empty());
    let report = delivery.refresh.expect("overflow refresh succeeds");
    assert_eq!(report.total, 2);
    #[cfg(windows)]
    {
        assert_eq!(report.added, 1);
        assert_eq!(report.removed, 1);
    }
    let after = engine
        .list_page(&page_request(&target, Some(report.snapshot)))
        .expect("replacement snapshot pages");
    assert_eq!(names(&after), ["b.txt", "c.txt"]);

    // Known changes reported alongside an overflow stay in the delivery while
    // the same refresh still recovers everything else.
    fs::write(dir.path().join("d.txt"), "d").expect("add d");
    backend.emit(
        0,
        WatchNotification::Changes(vec![change(WatchAction::Added, "d.txt")]),
    );
    backend.emit(0, WatchNotification::Overflow);
    assert!(
        recorder.wait_for(1, Duration::from_secs(3)),
        "overflow with pending changes delivers"
    );
    let deliveries = recorder.drain();
    let delivery = deliveries.into_iter().next().expect("one delivery");
    assert_eq!(delivery.cause, WatchCause::Overflow);
    assert_eq!(
        delivery.changes,
        vec![EntryChange::Added {
            name: name("d.txt"),
        }]
    );
    let report = delivery.refresh.expect("overflow refresh succeeds");
    assert_eq!(report.total, 3);
    watch.release(&target);
}

#[test]
fn releasing_a_watch_stops_delivery_and_drops_late_notifications() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let backend = FakeBackend::new();
    let watch = DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    );
    let (recorder, sink) = RecordingSink::shared();
    watch
        .declare(&target, sink.clone())
        .expect("watch declares");
    assert_eq!(backend.watch_count(), 1);
    assert!(!backend.is_closed(0));

    // Leaving releases the declaration before the quiet window elapses.
    backend.emit(
        0,
        WatchNotification::Changes(vec![change(WatchAction::Added, "a.txt")]),
    );
    watch.release(&target);
    assert!(!watch.is_watching(&target));
    assert!(
        backend.is_closed(0),
        "release drops the backend subscription"
    );
    std::thread::sleep(Duration::from_millis(120));
    assert!(
        recorder.drain().is_empty(),
        "no delivery after the declaration is released"
    );

    // A late notification arriving after release is ignored even though the
    // backend still holds the callback.
    backend.emit(
        0,
        WatchNotification::Changes(vec![change(WatchAction::Modified, "a.txt")]),
    );
    std::thread::sleep(Duration::from_millis(120));
    assert!(recorder.drain().is_empty());

    // Releasing an unknown target and redeclaring the same target both work.
    watch.release(&target);
    watch.declare(&target, sink).expect("watch redeclares");
    assert!(watch.is_watching(&target));
    assert_eq!(backend.watch_count(), 2);
    backend.emit(1, WatchNotification::Overflow);
    assert!(recorder.wait_for(1, Duration::from_secs(3)));
    watch.release(&target);
    assert!(backend.is_closed(1));
}

#[test]
fn declare_errors_map_to_redacted_watch_summaries() {
    let dir = tempdir().expect("temporary directory");
    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let unknown = DirTarget::new(EntryIdIssuer::new().issue_from_file_identity(
        &RootId("foreign".to_owned()),
        FileIdentity {
            volume_serial: 7,
            file_id: 99,
        },
    ));

    let backend = FakeBackend::new();
    let watch = DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    );
    let (_recorder, sink) = RecordingSink::shared();
    let error = watch
        .declare(&unknown, sink.clone())
        .expect_err("unresolvable target is rejected");
    assert_eq!(error.user_summary().key(), MessageKey::WATCH_FAILED);
    assert_eq!(
        backend.watch_count(),
        0,
        "backend never sees unresolved targets"
    );
    assert!(!watch.is_watching(&unknown));

    let unavailable = DirectoryWatch::new(
        Arc::clone(&engine),
        FakeBackend::with_unavailable(),
        Duration::from_millis(30),
    );
    let error = unavailable
        .declare(&target, sink.clone())
        .expect_err("unavailable backend is rejected");
    assert_eq!(error.user_summary().key(), MessageKey::WATCH_UNAVAILABLE);
    assert!(!unavailable.is_watching(&target));

    let failing = DirectoryWatch::new(
        Arc::clone(&engine),
        FakeBackend::with_failing_start(),
        Duration::from_millis(30),
    );
    let error = failing
        .declare(&target, sink)
        .expect_err("start failure is reported");
    assert_eq!(error.user_summary().key(), MessageKey::WATCH_FAILED);
    assert!(!failing.is_watching(&target));
}

#[test]
fn snapshot_issued_child_target_resolves_to_watchable_directory_path() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("子目录")).expect("create child directory");
    fs::write(dir.path().join("文件.txt"), "x").expect("write file");

    let (engine, root) = engine_with_root(dir.path());
    let root_target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&page_request(&root_target, None))
        .expect("root page");
    let child_id = page
        .rows()
        .iter()
        .find_map(|row| match row {
            EntryRow::Data(entry) if entry.name.as_str() == "子目录" => Some(entry.id.clone()),
            _ => None,
        })
        .expect("child directory row");
    let child_target = DirTarget::new(child_id);

    let backend = FakeBackend::new();
    let watch = DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    );
    let (_recorder, sink) = RecordingSink::shared();
    watch
        .declare(&child_target, sink)
        .expect("snapshot-issued child target resolves");
    assert_eq!(
        backend.watched(0),
        extended_io_path(&dir.path().join("子目录"))
    );
    watch.release(&child_target);
}

#[test]
fn notifications_arriving_during_the_quiet_window_extend_it_into_one_delivery() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    fs::write(dir.path().join("b.txt"), "b").expect("write b");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    engine
        .list_page(&page_request(&target, None))
        .expect("initial page");
    let backend = FakeBackend::new();
    let debounce = Duration::from_millis(1000);
    let watch = DirectoryWatch::new(Arc::clone(&engine), backend.clone(), debounce);
    let (recorder, sink) = RecordingSink::shared();
    watch.declare(&target, sink).expect("watch declares");

    let started = Instant::now();
    backend.emit(
        0,
        WatchNotification::Changes(vec![change(WatchAction::Modified, "a.txt")]),
    );
    std::thread::sleep(Duration::from_millis(600));
    backend.emit(
        0,
        WatchNotification::Changes(vec![change(WatchAction::Modified, "b.txt")]),
    );
    // Past the original deadline (t0 + debounce) but before the extended one
    // (second notification + debounce): nothing may have been delivered yet.
    let after_original_deadline = debounce + Duration::from_millis(300);
    if let Some(remaining) = after_original_deadline.checked_sub(started.elapsed()) {
        std::thread::sleep(remaining);
    }
    assert!(started.elapsed() >= after_original_deadline);
    assert!(
        recorder.drain().is_empty(),
        "a notification inside the quiet window postpones the delivery"
    );

    assert!(recorder.wait_for(1, Duration::from_secs(4)));
    std::thread::sleep(Duration::from_millis(200));
    let deliveries = recorder.drain();
    assert_eq!(deliveries.len(), 1, "the burst yields one merged delivery");
    assert_eq!(
        deliveries[0].changes,
        vec![
            EntryChange::Updated {
                name: name("a.txt")
            },
            EntryChange::Updated {
                name: name("b.txt")
            },
        ]
    );
    watch.release(&target);
}

#[test]
fn release_waits_for_an_in_flight_delivery_and_stops_afterwards() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    engine
        .list_page(&page_request(&target, None))
        .expect("initial page");

    let backend = FakeBackend::new();
    let watch = Arc::new(DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    ));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (allow_tx, allow_rx) = std::sync::mpsc::channel::<()>();
    let allow_rx = Mutex::new(allow_rx);
    let sink: Arc<dyn WatchSink> = Arc::new(move |_delivery| {
        let _ = entered_tx.send(());
        let _ = lock(&allow_rx).recv();
    });
    watch.declare(&target, sink).expect("watch declares");

    backend.emit(0, WatchNotification::Overflow);
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("delivery reaches the sink");

    let release_watch = Arc::clone(&watch);
    let release_target = target.clone();
    let (released_tx, released_rx) = std::sync::mpsc::channel::<()>();
    let releaser = std::thread::spawn(move || {
        release_watch.release(&release_target);
        let _ = released_tx.send(());
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while watch.is_watching(&target) {
        assert!(
            Instant::now() < deadline,
            "release removes the declaration from the registry"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        released_rx.try_recv().is_err(),
        "release waits until the in-flight delivery finishes"
    );
    allow_tx.send(()).expect("release the blocked sink");
    released_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("release returns after the delivery completes");
    releaser.join().expect("release thread joins");
    assert!(!watch.is_watching(&target));

    backend.emit(0, WatchNotification::Overflow);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        entered_rx.try_recv().is_err(),
        "no new delivery starts after release returns"
    );
}

#[test]
fn redeclaring_a_target_replaces_the_previous_watch() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    engine
        .list_page(&page_request(&target, None))
        .expect("initial page");

    let backend = FakeBackend::new();
    let watch = Arc::new(DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    ));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (allow_tx, allow_rx) = std::sync::mpsc::channel::<()>();
    let allow_rx = Mutex::new(allow_rx);
    let old_sink: Arc<dyn WatchSink> = Arc::new(move |_delivery| {
        let _ = entered_tx.send(());
        let _ = lock(&allow_rx).recv();
    });
    watch.declare(&target, old_sink).expect("first declaration");
    backend.emit(0, WatchNotification::Overflow);
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the old declaration enters its delivery");

    let (new_recorder, new_sink) = RecordingSink::shared();
    let declare_watch = Arc::clone(&watch);
    let declare_target = target.clone();
    let (declared_tx, declared_rx) = std::sync::mpsc::channel();
    let declarer = std::thread::spawn(move || {
        let result = declare_watch.declare(&declare_target, new_sink);
        let _ = declared_tx.send(result.is_ok());
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while backend.watch_count() < 2 {
        assert!(
            Instant::now() < deadline,
            "replacement starts the new backend subscription"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        declared_rx.try_recv().is_err(),
        "redeclaration waits until the in-flight old delivery finishes"
    );
    allow_tx.send(()).expect("release the blocked old sink");
    assert!(
        declared_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("redeclaration returns")
    );
    declarer.join().expect("declarer thread joins");
    assert!(
        backend.is_closed(0),
        "replacement drops the previous backend subscription"
    );
    assert!(watch.is_watching(&target));

    backend.emit(1, WatchNotification::Overflow);
    assert!(new_recorder.wait_for(1, Duration::from_secs(3)));
    assert_eq!(new_recorder.drain().len(), 1);
    assert!(
        entered_rx.try_recv().is_err(),
        "the replaced declaration delivers nothing more"
    );
    watch.release(&target);
    assert!(backend.is_closed(1));
}

#[test]
fn backend_termination_degrades_once_and_clears_the_declaration() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let before = engine
        .list_page(&page_request(&target, None))
        .expect("initial page");
    assert_eq!(before.cursor().total, 1);

    let backend = FakeBackend::new();
    let watch = Arc::new(DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    ));
    let (recorder, sink) = RecordingSink::shared();
    watch.declare(&target, sink).expect("watch declares");

    // Changes happen while the backend read loop dies; only the terminal
    // signal arrives, and the final degraded refresh must recover them.
    fs::write(dir.path().join("b.txt"), "b").expect("add b");
    backend.emit(0, WatchNotification::Stopped);
    assert!(
        recorder.wait_for(1, Duration::from_secs(3)),
        "termination delivers a final degraded refresh"
    );
    let deliveries = recorder.drain();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].cause, WatchCause::Stopped);
    let report = deliveries[0].refresh.as_ref().expect("refresh succeeds");
    assert_eq!(report.total, 2);
    #[cfg(windows)]
    assert_eq!(report.added, 1);
    assert!(
        !watch.is_watching(&target),
        "a terminated declaration is no longer reported as watched"
    );

    backend.emit(0, WatchNotification::Overflow);
    std::thread::sleep(Duration::from_millis(120));
    assert!(recorder.drain().is_empty());

    // Declaring again re-arms cleanly with a fresh backend subscription.
    let (new_recorder, new_sink) = RecordingSink::shared();
    watch
        .declare(&target, new_sink)
        .expect("dead declaration can be replaced");
    assert_eq!(backend.watch_count(), 2);
    assert!(backend.is_closed(0));
    assert!(watch.is_watching(&target));
    backend.emit(1, WatchNotification::Overflow);
    assert!(new_recorder.wait_for(1, Duration::from_secs(3)));
    watch.release(&target);
    assert!(backend.is_closed(1));
}

#[test]
fn termination_delivery_from_a_backend_thread_releases_without_deadlock() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");
    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    engine
        .list_page(&page_request(&target, None))
        .expect("initial page");

    let backend = FakeBackend::new();
    let watch = Arc::new(DirectoryWatch::new(
        Arc::clone(&engine),
        backend.clone(),
        Duration::from_millis(30),
    ));
    let watch_in_sink = Arc::clone(&watch);
    let sink_target = target.clone();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let sink: Arc<dyn WatchSink> = Arc::new(move |_delivery| {
        let _ = entered_tx.send(());
        watch_in_sink.release(&sink_target);
    });
    watch.declare(&target, sink).expect("watch declares");

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let emitter_backend = Arc::clone(&backend);
    let emitter = std::thread::spawn(move || {
        emitter_backend.emit(0, WatchNotification::Stopped);
        let _ = done_tx.send(());
    });
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("terminal delivery reaches the sink");
    done_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the backend worker thread returns promptly");
    emitter.join().expect("emitter thread joins");
    assert!(!watch.is_watching(&target));
    assert!(
        backend.is_closed(0),
        "the re-entrant release drops the backend subscription"
    );
}
