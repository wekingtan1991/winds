//! Windows directory watch backend over `ReadDirectoryChangesW`.
//!
//! The backend keeps one overlapped read per watched directory on a worker
//! thread and translates `FILE_NOTIFY_INFORMATION` records into raw
//! [`WatchNotification`] batches for `winds-core`. An empty completion is the
//! documented buffer-overflow signal and degrades to
//! [`WatchNotification::Overflow`] so the core refreshes instead of dropping
//! changes.

use std::sync::Arc;

use winds_core::watch::DirectoryWatchBackend;

/// Returns the platform directory watch backend injected by the host at start-up.
pub fn default_backend() -> Arc<dyn DirectoryWatchBackend> {
    imp::backend()
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::thread::{self, JoinHandle};

    use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED,
        FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE,
        FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::core::{HRESULT, PCWSTR};
    use winds_core::contract::EntryName;
    use winds_core::diagnostics::DiagnosticContext;
    use winds_core::watch::{
        WatchAction, WatchChange, WatchError, WatchEventSink, WatchNotification, WatchSubscription,
    };

    pub(super) fn backend() -> Arc<dyn super::DirectoryWatchBackend> {
        Arc::new(WindowsWatchBackend)
    }

    const NOTIFY_FILTER: FILE_NOTIFY_CHANGE = FILE_NOTIFY_CHANGE(
        FILE_NOTIFY_CHANGE_FILE_NAME.0
            | FILE_NOTIFY_CHANGE_DIR_NAME.0
            | FILE_NOTIFY_CHANGE_ATTRIBUTES.0
            | FILE_NOTIFY_CHANGE_SIZE.0
            | FILE_NOTIFY_CHANGE_LAST_WRITE.0
            | FILE_NOTIFY_CHANGE_CREATION.0,
    );
    const OPEN_FLAGS: windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES =
        windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(
            FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OVERLAPPED.0,
        );
    const SHARE_MODE: windows::Win32::Storage::FileSystem::FILE_SHARE_MODE =
        windows::Win32::Storage::FileSystem::FILE_SHARE_MODE(
            FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0,
        );
    const NOTIFY_BUFFER_BYTES: usize = 64 * 1024;

    /// `ReadDirectoryChangesW` backend; one overlapped read loop per watch.
    pub(super) struct WindowsWatchBackend;

    impl super::DirectoryWatchBackend for WindowsWatchBackend {
        fn watch(
            &self,
            directory: &Path,
            sink: WatchEventSink,
        ) -> Result<Box<dyn WatchSubscription>, WatchError> {
            let directory_context = directory.to_path_buf();
            let wide: Vec<u16> = directory
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let control = Arc::new(Control::default());
            let (armed_tx, armed_rx) = mpsc::sync_channel::<Result<(), WatchError>>(1);
            let worker_control = Arc::clone(&control);
            let worker = thread::Builder::new()
                .name("winds-dir-watch".to_owned())
                .spawn(move || {
                    worker_loop(wide, directory_context, sink, &worker_control, armed_tx);
                })
                .map_err(|source| WatchError::Backend {
                    context: DiagnosticContext::with_path("watch_directory", directory),
                    source,
                })?;
            match armed_rx.recv() {
                Ok(Ok(())) => Ok(Box::new(WindowsWatchSubscription {
                    control,
                    worker: Some(worker),
                })),
                Ok(Err(error)) => {
                    let _ = worker.join();
                    Err(error)
                }
                Err(_) => {
                    let _ = worker.join();
                    Err(WatchError::Backend {
                        context: DiagnosticContext::with_path("watch_directory", directory),
                        source: io::Error::other("watch worker stopped before arming"),
                    })
                }
            }
        }
    }

    /// Shared stop gate between the subscription and its worker thread.
    ///
    /// Holding the gate while checking the stop flag and issuing the next
    /// overlapped read prevents a stop request from slipping between them and
    /// leaving a read pending with no cancel.
    #[derive(Default)]
    struct Control {
        gate: Mutex<Gate>,
    }

    #[derive(Default)]
    struct Gate {
        handle: usize,
        stopped: bool,
    }

    impl Control {
        fn lock(&self) -> MutexGuard<'_, Gate> {
            self.gate.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn request_stop(&self) {
            let mut gate = self.lock();
            gate.stopped = true;
            if gate.handle != 0 {
                let handle = HANDLE(gate.handle as *mut c_void);
                // SAFETY: the handle stays open until the worker clears it
                // after this gate unlocks; cancelling only aborts pending IO.
                let _ = unsafe { CancelIoEx(handle, None) };
            }
        }
    }

    struct WindowsWatchSubscription {
        control: Arc<Control>,
        worker: Option<JoinHandle<()>>,
    }

    impl Drop for WindowsWatchSubscription {
        fn drop(&mut self) {
            self.control.request_stop();
            if let Some(worker) = self.worker.take()
                && worker.thread().id() != std::thread::current().id()
            {
                let _ = worker.join();
            }
        }
    }

    impl WatchSubscription for WindowsWatchSubscription {}

    fn os_error(code: HRESULT) -> io::Error {
        io::Error::other(format!("windows watch error 0x{:08X}", code.0 as u32))
    }

    fn worker_loop(
        wide: Vec<u16>,
        directory: PathBuf,
        sink: WatchEventSink,
        control: &Control,
        armed: SyncSender<Result<(), WatchError>>,
    ) {
        // SAFETY: `wide` is a NUL-terminated UTF-16 path and the flags open a
        // directory handle for overlapped reads.
        let opened = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                SHARE_MODE,
                None,
                OPEN_EXISTING,
                OPEN_FLAGS,
                None,
            )
        };
        let handle = match opened {
            Ok(handle) => handle,
            Err(error) => {
                let _ = armed.send(Err(WatchError::Backend {
                    context: DiagnosticContext::with_path("watch_directory", &directory),
                    source: os_error(error.code()),
                }));
                return;
            }
        };
        {
            let mut gate = control.lock();
            if gate.stopped {
                drop(gate);
                // SAFETY: the handle is owned here and closed exactly once.
                let _ = unsafe { CloseHandle(handle) };
                let _ = armed.send(Err(WatchError::Backend {
                    context: DiagnosticContext::with_path("watch_directory", &directory),
                    source: io::Error::other("watch stopped before arming"),
                }));
                return;
            }
            gate.handle = handle.0 as usize;
        }

        let mut buffer = vec![0u8; NOTIFY_BUFFER_BYTES];
        let mut armed = Some(armed);
        let mut failed = false;
        loop {
            let mut overlapped = OVERLAPPED::default();
            {
                let gate = control.lock();
                if gate.stopped {
                    break;
                }
                // SAFETY: `buffer` and `overlapped` outlive the pending
                // overlapped read; the handle is open while the gate is held.
                let issued = unsafe {
                    ReadDirectoryChangesW(
                        handle,
                        buffer.as_mut_ptr().cast::<c_void>(),
                        buffer.len() as u32,
                        false,
                        NOTIFY_FILTER,
                        None,
                        Some(&mut overlapped),
                        None,
                    )
                };
                match issued {
                    Ok(()) => {}
                    Err(error) if error.code() == HRESULT::from_win32(ERROR_IO_PENDING.0) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if let Some(sender) = armed.take() {
                let _ = sender.send(Ok(()));
            }
            let mut transferred = 0u32;
            // SAFETY: the overlapped structure was passed to the read above and
            // the handle stays open until the read completes or is cancelled.
            let completed =
                unsafe { GetOverlappedResult(handle, &overlapped, &mut transferred, true) };
            if completed.is_err() {
                // A stop request cancels the pending read; any other failure
                // while the watch is live is reported below.
                if !control.lock().stopped {
                    failed = true;
                }
                break;
            }
            if let Some(notification) = parse_notify_buffer(&buffer[..transferred as usize]) {
                sink(notification);
            }
        }

        control.lock().handle = 0;
        // SAFETY: the handle is owned by this worker and closed exactly once.
        let _ = unsafe { CloseHandle(handle) };
        if let Some(sender) = armed.take() {
            let message = if failed {
                "watch backend failed to start"
            } else {
                "watch stopped before arming"
            };
            let _ = sender.send(Err(WatchError::Backend {
                context: DiagnosticContext::with_path("watch_directory", &directory),
                source: io::Error::other(message),
            }));
        } else if failed {
            // The watch was armed and then lost its read loop: report the
            // terminal loss so the core refreshes once and clears the dead
            // declaration instead of silently missing every later change.
            sink(WatchNotification::Stopped);
        }
    }

    /// Parses one `ReadDirectoryChangesW` completion buffer into raw changes.
    ///
    /// An empty completion is the documented buffer-overflow signal.
    pub(super) fn parse_notify_buffer(buffer: &[u8]) -> Option<WatchNotification> {
        if buffer.is_empty() {
            return Some(WatchNotification::Overflow);
        }
        let mut changes = Vec::new();
        let mut offset = 0usize;
        while let Some(header_end) = offset.checked_add(12) {
            let Some(header) = buffer.get(offset..header_end) else {
                break;
            };
            let next = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
            let action = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            let name_bytes =
                u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
            let Some(name_end) = header_end.checked_add(name_bytes) else {
                break;
            };
            if !name_bytes.is_multiple_of(2) || name_end > buffer.len() {
                break;
            }
            let units: Vec<u16> = buffer[header_end..name_end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            if let Ok(text) = String::from_utf16(&units)
                && let Some(name) = EntryName::new(text)
                && let Some(action) = map_action(action)
            {
                changes.push(WatchChange { action, name });
            }
            if next == 0 {
                break;
            }
            let Some(advance) = offset.checked_add(next) else {
                break;
            };
            if advance <= offset || advance > buffer.len() {
                break;
            }
            offset = advance;
        }
        if changes.is_empty() {
            None
        } else {
            Some(WatchNotification::Changes(changes))
        }
    }

    fn map_action(raw: u32) -> Option<WatchAction> {
        if raw == FILE_ACTION_ADDED.0 {
            Some(WatchAction::Added)
        } else if raw == FILE_ACTION_REMOVED.0 {
            Some(WatchAction::Removed)
        } else if raw == FILE_ACTION_MODIFIED.0 {
            Some(WatchAction::Modified)
        } else if raw == FILE_ACTION_RENAMED_OLD_NAME.0 {
            Some(WatchAction::RenamedOldName)
        } else if raw == FILE_ACTION_RENAMED_NEW_NAME.0 {
            Some(WatchAction::RenamedNewName)
        } else {
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::sync::mpsc;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use winds_core::contract::{
            DirTarget, DirectoryEnumerator, EntryName, EntryRow, FilterIntent, PageRequest,
        };
        use winds_core::listing::ListingEngine;
        use winds_core::watch::{
            DirectoryWatch, EntryChange, WatchCause, WatchDelivery, WatchNotification, WatchSink,
        };

        use super::{WindowsWatchBackend, parse_notify_buffer};

        struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            fn new(tag: &str) -> Self {
                let path =
                    std::env::temp_dir().join(format!("winds-watch-{tag}-{}", std::process::id()));
                let _ = fs::remove_dir_all(&path);
                fs::create_dir_all(&path).expect("create temporary watch directory");
                Self { path }
            }

            fn path(&self) -> &Path {
                &self.path
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        fn name(text: &str) -> EntryName {
            EntryName::new(text).expect("valid test name")
        }

        fn record(action: u32, text: &str, next: u32) -> Vec<u8> {
            let units: Vec<u16> = text.encode_utf16().collect();
            let mut record = Vec::with_capacity(12 + units.len() * 2 + 2);
            record.extend_from_slice(&next.to_le_bytes());
            record.extend_from_slice(&action.to_le_bytes());
            record.extend_from_slice(&((units.len() * 2) as u32).to_le_bytes());
            for unit in units {
                record.extend_from_slice(&unit.to_le_bytes());
            }
            while record.len() % 4 != 0 {
                record.push(0);
            }
            record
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

        #[test]
        fn parse_notify_buffer_reads_actions_and_names() {
            let first = record(1, "新建.txt", 44);
            let second = record(4, "a.txt", 0);
            let mut buffer = first;
            buffer.resize(44, 0);
            buffer.extend_from_slice(&second);
            let parsed = parse_notify_buffer(&buffer).expect("records parse");
            let WatchNotification::Changes(changes) = parsed else {
                panic!("records yield a change batch");
            };
            assert_eq!(changes.len(), 2);
            assert_eq!(changes[0].name, name("新建.txt"));
            assert_eq!(changes[1].name, name("a.txt"));
        }

        #[test]
        fn empty_completion_is_reported_as_overflow() {
            assert_eq!(parse_notify_buffer(&[]), Some(WatchNotification::Overflow));
            assert_eq!(parse_notify_buffer(&[0u8; 4]), None);
        }

        #[test]
        fn scenario_case_watch_merges_events_and_unregisters_on_leave() {
            let dir = TempDir::new("scenario");
            fs::write(dir.path().join("移除.txt"), "remove").expect("write removed file");
            fs::write(dir.path().join("旧名.txt"), "rename").expect("write renamed file");

            let mut engine = ListingEngine::new();
            let root = engine
                .register_root(dir.path())
                .expect("temporary root registers");
            let engine = Arc::new(engine);
            let target = engine.directory_target(&root, "").expect("root target");
            let before = engine
                .list_page(&page_request(&target, None))
                .expect("initial page");
            assert_eq!(before.cursor().total, 2);

            let watch = DirectoryWatch::new(
                Arc::clone(&engine),
                Arc::new(WindowsWatchBackend),
                Duration::from_millis(250),
            );
            let (sender, receiver) = mpsc::channel::<WatchDelivery>();
            let sender = Mutex::new(sender);
            let sink: Arc<dyn WatchSink> = Arc::new(move |delivery| {
                let _ = sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .send(delivery);
            });
            watch.declare(&target, sink).expect("watch declares");

            fs::write(dir.path().join("新增.txt"), "new").expect("add file");
            fs::remove_file(dir.path().join("移除.txt")).expect("remove file");
            fs::rename(dir.path().join("旧名.txt"), dir.path().join("新名.txt"))
                .expect("rename file");

            let delivery = receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("real directory changes are delivered");
            assert_eq!(delivery.cause, WatchCause::Changes);
            assert!(delivery.changes.contains(&EntryChange::Added {
                name: name("新增.txt"),
            }));
            assert!(delivery.changes.contains(&EntryChange::Removed {
                name: name("移除.txt"),
            }));
            assert!(delivery.changes.contains(&EntryChange::Renamed {
                from: name("旧名.txt"),
                to: name("新名.txt"),
            }));
            let report = delivery.refresh.expect("refresh succeeds");
            assert_eq!(report.total, 2);
            assert_eq!(report.added, 1);
            assert_eq!(report.removed, 1);
            assert_eq!(report.updated, 1);
            let after = engine
                .list_page(&page_request(&target, Some(report.snapshot)))
                .expect("replacement snapshot pages");
            assert_eq!(names(&after), ["新名.txt", "新增.txt"]);
            assert!(
                receiver.recv_timeout(Duration::from_millis(350)).is_err(),
                "the burst merges into a single delivery"
            );

            // Leaving the directory releases the declaration and stops deliveries.
            watch.release(&target);
            assert!(!watch.is_watching(&target));
            fs::write(dir.path().join("离开后.txt"), "late").expect("write after leave");
            assert!(
                receiver.recv_timeout(Duration::from_millis(500)).is_err(),
                "released watch delivers nothing"
            );
            drop(watch);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;
    use std::sync::Arc;

    use winds_core::watch::{DirectoryWatchBackend, WatchError, WatchEventSink, WatchSubscription};

    pub(super) fn backend() -> Arc<dyn DirectoryWatchBackend> {
        Arc::new(UnsupportedWatchBackend)
    }

    /// Placeholder for non-Windows builds; Winds targets Windows only.
    struct UnsupportedWatchBackend;

    impl DirectoryWatchBackend for UnsupportedWatchBackend {
        fn watch(
            &self,
            _directory: &Path,
            _sink: WatchEventSink,
        ) -> Result<Box<dyn WatchSubscription>, WatchError> {
            Err(WatchError::Unavailable)
        }
    }
}
