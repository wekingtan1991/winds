//! Directory watching: `DirTarget` resolution, debounced change merging and refresh coupling.
//!
//! Platform watch backends implement the synchronous [`DirectoryWatchBackend`]
//! interface and are injected by the host (see ADR-0009). The coordinator
//! resolves each declared [`DirTarget`] to an internal directory path, debounces
//! raw backend notifications, merges them into entry-level [`EntryChange`]s and
//! re-enumerates the directory through [`ListingEngine::refresh`] before the
//! delivery reaches its sink. A backend buffer overflow is never treated as an
//! empty event stream: it degrades to a refresh re-enumeration that recovers
//! changes the backend could not report.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::contract::{DirTarget, EntryName};
use crate::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
use crate::listing::{ListingEngine, ListingError, RefreshReport};
use crate::paths::extended_io_path;

/// Default quiet window used to merge bursts of raw backend notifications.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(120);

/// Change action reported by a directory watch backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchAction {
    /// The entry appeared in the watched directory.
    Added,
    /// The entry disappeared from the watched directory.
    Removed,
    /// The entry metadata or content changed.
    Modified,
    /// Old name side of an entry rename; paired with [`Self::RenamedNewName`].
    RenamedOldName,
    /// New name side of an entry rename; paired with [`Self::RenamedOldName`].
    RenamedNewName,
}

/// One raw change to a single entry name inside a watched directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchChange {
    /// Action reported by the backend.
    pub action: WatchAction,
    /// Single entry name relative to the watched directory.
    pub name: EntryName,
}

/// Raw notification delivered by a watch backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchNotification {
    /// One batch of raw entry changes.
    Changes(Vec<WatchChange>),
    /// The backend buffer overflowed and changes were dropped by the system;
    /// consumers must recover them through re-enumeration.
    Overflow,
    /// The backend read loop ended unexpectedly and this subscription will
    /// emit no further notifications; the declaration is dead and consumers
    /// must re-enumerate to recover any missed changes.
    Stopped,
}

/// Callback through which a backend delivers raw notifications.
pub type WatchEventSink = Arc<dyn Fn(WatchNotification) + Send + Sync>;

/// Handle to one active backend watch; dropping the handle stops watching.
///
/// Implementations stop their worker and release the OS handle on drop, so a
/// released watch never invokes its sink after the handle is gone.
pub trait WatchSubscription: Send {}

/// Synchronous platform watch backend injected by the host (see ADR-0009).
pub trait DirectoryWatchBackend: Send + Sync {
    /// Starts watching `directory` without recursion and forwards raw
    /// notifications to `sink`.
    ///
    /// The call returns only after the backend is armed, so changes made after
    /// it returns are observed. Returns [`WatchError::Unavailable`] when the
    /// platform cannot watch directories.
    fn watch(
        &self,
        directory: &Path,
        sink: WatchEventSink,
    ) -> Result<Box<dyn WatchSubscription>, WatchError>;
}

/// Entry-level change produced by merging raw backend notifications.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryChange {
    /// The entry appeared in the watched directory.
    Added {
        /// Entry display name.
        name: EntryName,
    },
    /// The entry disappeared from the watched directory.
    Removed {
        /// Entry display name.
        name: EntryName,
    },
    /// The entry was renamed inside the watched directory.
    Renamed {
        /// Previous entry name.
        from: EntryName,
        /// Current entry name.
        to: EntryName,
    },
    /// The entry metadata or content changed.
    Updated {
        /// Entry display name.
        name: EntryName,
    },
}

/// Why a merged watch delivery was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchCause {
    /// At least one raw change notification arrived in the quiet window.
    Changes,
    /// The backend reported a buffer overflow; the refresh recovers lost changes.
    Overflow,
    /// The backend terminated its read loop; the final refresh recovers any
    /// missed changes and the declaration is dead until declared again.
    Stopped,
}

/// Merged change batch delivered to a [`WatchSink`] after the quiet window.
#[derive(Debug)]
pub struct WatchDelivery {
    /// Watched logical target.
    pub target: DirTarget,
    /// What triggered this delivery.
    pub cause: WatchCause,
    /// Entry-level changes merged from the raw notifications in this window.
    pub changes: Vec<EntryChange>,
    /// Result of the refresh re-enumeration triggered by this delivery.
    pub refresh: Result<RefreshReport, ListingError>,
}

/// Consumer of merged watch deliveries.
pub trait WatchSink: Send + Sync {
    /// Receives one merged delivery; called from a background thread.
    ///
    /// Implementations must not call [`DirectoryWatch::release`] or
    /// [`DirectoryWatch::declare`] synchronously for the delivered target;
    /// dispatch the reaction through the consumer's own event loop instead, so
    /// a release can wait for the in-flight delivery without deadlocking.
    fn deliver(&self, delivery: WatchDelivery);
}

impl<F> WatchSink for F
where
    F: Fn(WatchDelivery) + Send + Sync,
{
    fn deliver(&self, delivery: WatchDelivery) {
        self(delivery);
    }
}

/// Errors produced by directory watching.
#[derive(Debug, Error)]
pub enum WatchError {
    /// The declared target cannot be resolved to a watchable directory.
    #[error("watch target cannot be resolved")]
    UnresolvedTarget {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// No platform watch backend was injected or the platform cannot watch.
    #[error("directory watching is unavailable")]
    Unavailable,
    /// The platform backend failed to start watching.
    #[error("watch backend failed to start")]
    Backend {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying platform error.
        #[source]
        source: io::Error,
    },
}

impl UserFacingError for WatchError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::UnresolvedTarget { .. } | Self::Backend { .. } => MessageKey::WATCH_FAILED,
            Self::Unavailable => MessageKey::WATCH_UNAVAILABLE,
        }
    }
}

/// Coordinates watch declarations over a [`ListingEngine`] and an injected backend.
///
/// Each declared [`DirTarget`] is resolved to its internal directory path,
/// watched by the backend, debounced, merged into entry-level changes and
/// refreshed through [`ListingEngine::refresh`] before delivery.
pub struct DirectoryWatch {
    engine: Arc<ListingEngine>,
    backend: Arc<dyn DirectoryWatchBackend>,
    debounce: Duration,
    active: Mutex<HashMap<DirTarget, ActiveWatch>>,
}

struct ActiveWatch {
    state: Arc<WatchState>,
    // Held only so dropping the declaration stops the backend subscription.
    _subscription: Box<dyn WatchSubscription>,
}

impl DirectoryWatch {
    /// Creates a coordinator over `engine` with the injected backend and quiet window.
    pub fn new(
        engine: Arc<ListingEngine>,
        backend: Arc<dyn DirectoryWatchBackend>,
        debounce: Duration,
    ) -> Self {
        Self {
            engine,
            backend,
            debounce,
            active: Mutex::new(HashMap::new()),
        }
    }

    /// Declares a watch for `target`; merged deliveries are sent to `sink`.
    ///
    /// Declaring a target that is already watched replaces the previous
    /// declaration and stops its backend subscription; an in-flight delivery
    /// of the previous declaration finishes before this call returns. An
    /// unresolvable target leaves existing declarations untouched.
    pub fn declare(&self, target: &DirTarget, sink: Arc<dyn WatchSink>) -> Result<(), WatchError> {
        let resolved = self
            .engine
            .resolve_target(target)
            .map_err(unresolved_target)?;
        let directory = extended_io_path(resolved.absolute());
        let state = Arc::new(WatchState {
            engine: Arc::clone(&self.engine),
            target: target.clone(),
            sink,
            debounce: self.debounce,
            inner: Mutex::new(WatchInner {
                live: true,
                pending: Vec::new(),
                overflow: false,
                last_event: Instant::now(),
                flush_scheduled: false,
                final_pending: false,
                delivering_thread: None,
            }),
            delivery: Mutex::new(()),
        });
        let callback_state = Arc::clone(&state);
        let callback: WatchEventSink =
            Arc::new(move |notification| callback_state.on_notification(notification));
        let subscription = self.backend.watch(&directory, callback)?;
        let previous = lock(&self.active).insert(
            target.clone(),
            ActiveWatch {
                state,
                _subscription: subscription,
            },
        );
        if let Some(previous) = previous {
            previous.state.close();
        }
        Ok(())
    }

    /// Releases the watch declaration of `target`, if any.
    ///
    /// The backend subscription stops and queued or late notifications are
    /// dropped. A delivery already handed to the sink finishes before this
    /// call returns; no new delivery starts afterwards.
    pub fn release(&self, target: &DirTarget) {
        let removed = lock(&self.active).remove(target);
        if let Some(active) = removed {
            active.state.close();
        }
    }

    /// Reports whether `target` currently has a live watch declaration.
    ///
    /// A declaration whose backend emitted [`WatchNotification::Stopped`] is
    /// cleaned up here and reported as not watched; declare again to re-arm.
    pub fn is_watching(&self, target: &DirTarget) -> bool {
        let mut active = lock(&self.active);
        let Some(entry) = active.get(target) else {
            return false;
        };
        if entry.state.is_live() {
            return true;
        }
        let removed = active.remove(target);
        drop(active);
        if let Some(removed) = removed {
            removed.state.close();
        }
        false
    }
}

struct WatchState {
    engine: Arc<ListingEngine>,
    target: DirTarget,
    sink: Arc<dyn WatchSink>,
    debounce: Duration,
    inner: Mutex<WatchInner>,
    delivery: Mutex<()>,
}

struct WatchInner {
    live: bool,
    pending: Vec<WatchChange>,
    overflow: bool,
    last_event: Instant,
    flush_scheduled: bool,
    final_pending: bool,
    delivering_thread: Option<std::thread::ThreadId>,
}

impl WatchState {
    fn on_notification(self: &Arc<Self>, notification: WatchNotification) {
        let mut inner = lock(&self.inner);
        if !inner.live {
            return;
        }
        if matches!(&notification, WatchNotification::Stopped) {
            // The backend worker ended; mark the declaration dead and hand the
            // final degraded refresh to a core thread so the backend worker
            // returns immediately and can always be joined safely.
            inner.live = false;
            inner.final_pending = true;
            let pending = std::mem::take(&mut inner.pending);
            inner.flush_scheduled = false;
            drop(inner);
            let worker = Arc::clone(self);
            let spawned = std::thread::Builder::new()
                .name("winds-watch-final".to_owned())
                .spawn(move || worker.flush_final(pending));
            if spawned.is_err() {
                lock(&self.inner).final_pending = false;
            }
            return;
        }
        match notification {
            WatchNotification::Changes(changes) if changes.is_empty() => return,
            WatchNotification::Changes(changes) => inner.pending.extend(changes),
            WatchNotification::Overflow => inner.overflow = true,
            WatchNotification::Stopped => unreachable!("handled above"),
        }
        inner.last_event = Instant::now();
        if inner.flush_scheduled {
            return;
        }
        inner.flush_scheduled = true;
        drop(inner);
        let worker = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("winds-watch-debounce".to_owned())
            .spawn(move || worker.flush_loop());
        if spawned.is_err() {
            lock(&self.inner).flush_scheduled = false;
        }
    }

    /// Waits until the quiet window after the last notification has elapsed,
    /// then flushes the merged batch. New notifications during the window
    /// extend the wait instead of producing an early delivery.
    fn flush_loop(self: Arc<Self>) {
        loop {
            let wait = {
                let inner = lock(&self.inner);
                if !inner.live {
                    return;
                }
                self.debounce.saturating_sub(inner.last_event.elapsed())
            };
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
            let batch = {
                let mut inner = lock(&self.inner);
                if !inner.live {
                    return;
                }
                if !self
                    .debounce
                    .saturating_sub(inner.last_event.elapsed())
                    .is_zero()
                {
                    continue;
                }
                let pending = std::mem::take(&mut inner.pending);
                let overflow = std::mem::replace(&mut inner.overflow, false);
                inner.flush_scheduled = false;
                (pending, overflow)
            };
            self.flush(batch.0, batch.1);
            return;
        }
    }

    fn flush(&self, pending: Vec<WatchChange>, overflow: bool) {
        // Serialize refresh and delivery per target so a later burst cannot
        // deliver a newer snapshot before an earlier one.
        let _sequential = lock(&self.delivery);
        if !self.is_live() {
            return;
        }
        let changes = merge_changes(pending);
        let cause = if overflow {
            WatchCause::Overflow
        } else {
            WatchCause::Changes
        };
        let refresh = self.engine.refresh(&self.target);
        {
            let mut inner = lock(&self.inner);
            if !inner.live {
                return;
            }
            inner.delivering_thread = Some(std::thread::current().id());
        }
        self.sink.deliver(WatchDelivery {
            target: self.target.clone(),
            cause,
            changes,
            refresh,
        });
        lock(&self.inner).delivering_thread = None;
    }

    /// Final degraded delivery after [`WatchNotification::Stopped`]; the
    /// declaration is already marked dead, so this bypasses the liveness gate
    /// but still honours a release that cancelled the pending stop first.
    fn flush_final(&self, pending: Vec<WatchChange>) {
        let _sequential = lock(&self.delivery);
        {
            let mut inner = lock(&self.inner);
            if !inner.final_pending {
                return;
            }
            inner.final_pending = false;
            inner.delivering_thread = Some(std::thread::current().id());
        }
        let changes = merge_changes(pending);
        let refresh = self.engine.refresh(&self.target);
        self.sink.deliver(WatchDelivery {
            target: self.target.clone(),
            cause: WatchCause::Stopped,
            changes,
            refresh,
        });
        lock(&self.inner).delivering_thread = None;
    }

    fn close(&self) {
        let delivering_here = {
            let mut inner = lock(&self.inner);
            inner.live = false;
            inner.pending.clear();
            inner.overflow = false;
            inner.flush_scheduled = false;
            inner.final_pending = false;
            inner.delivering_thread == Some(std::thread::current().id())
        };
        if delivering_here {
            // Defensive: a sink re-entered release from inside its delivery;
            // waiting on the delivery lock would self-deadlock.
            return;
        }
        // A flush that already passed its liveness check holds the delivery
        // lock through the sink call; waiting here guarantees no delivery is in
        // flight once close returns.
        let _finished = lock(&self.delivery);
    }

    fn is_live(&self) -> bool {
        lock(&self.inner).live
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unresolved_target(error: ListingError) -> WatchError {
    let context = match error {
        ListingError::EnumerationFailed { context, .. }
        | ListingError::PageOutOfRange { context }
        | ListingError::PageTooLarge { context } => context,
    };
    WatchError::UnresolvedTarget { context }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NetChange {
    Added,
    Removed,
    Updated,
}

/// Merges raw notifications in arrival order into deterministic entry-level changes.
///
/// Same-name notifications collapse into one net change (adding then removing
/// cancels out, removing then re-adding counts as an update), and adjacent
/// rename old/new pairs become [`EntryChange::Renamed`]; an unpaired old name
/// degrades to `Removed` and an unpaired new name to `Added`.
fn merge_changes(changes: Vec<WatchChange>) -> Vec<EntryChange> {
    let mut nets: BTreeMap<EntryName, NetChange> = BTreeMap::new();
    let mut renames: Vec<(EntryName, EntryName)> = Vec::new();
    let mut pending_old: Option<EntryName> = None;
    for change in changes {
        match change.action {
            WatchAction::RenamedOldName => {
                if let Some(dangling) = pending_old.replace(change.name) {
                    apply_removed(&mut nets, dangling);
                }
            }
            WatchAction::RenamedNewName => match pending_old.take() {
                Some(old) => apply_rename(&mut nets, &mut renames, old, change.name),
                None => apply_added(&mut nets, change.name),
            },
            WatchAction::Added => apply_added(&mut nets, change.name),
            WatchAction::Removed => apply_removed(&mut nets, change.name),
            WatchAction::Modified => apply_modified(&mut nets, change.name),
        }
    }
    if let Some(dangling) = pending_old {
        apply_removed(&mut nets, dangling);
    }
    let mut output: Vec<EntryChange> = nets
        .into_iter()
        .map(|(name, net)| match net {
            NetChange::Added => EntryChange::Added { name },
            NetChange::Removed => EntryChange::Removed { name },
            NetChange::Updated => EntryChange::Updated { name },
        })
        .collect();
    output.extend(
        renames
            .into_iter()
            .map(|(from, to)| EntryChange::Renamed { from, to }),
    );
    output.sort_by(|left, right| {
        entry_change_name(left)
            .cmp(entry_change_name(right))
            .then_with(|| entry_change_kind(left).cmp(&entry_change_kind(right)))
            .then_with(|| entry_change_to_name(left).cmp(entry_change_to_name(right)))
    });
    output
}

fn apply_added(nets: &mut BTreeMap<EntryName, NetChange>, name: EntryName) {
    match nets.get(&name) {
        None => {
            nets.insert(name, NetChange::Added);
        }
        Some(NetChange::Removed) => {
            nets.insert(name, NetChange::Updated);
        }
        Some(NetChange::Added | NetChange::Updated) => {}
    }
}

fn apply_removed(nets: &mut BTreeMap<EntryName, NetChange>, name: EntryName) {
    match nets.get(&name) {
        None => {
            nets.insert(name, NetChange::Removed);
        }
        Some(NetChange::Added) => {
            nets.remove(&name);
        }
        Some(NetChange::Removed) => {}
        Some(NetChange::Updated) => {
            nets.insert(name, NetChange::Removed);
        }
    }
}

fn apply_modified(nets: &mut BTreeMap<EntryName, NetChange>, name: EntryName) {
    match nets.get(&name) {
        None => {
            nets.insert(name, NetChange::Updated);
        }
        Some(NetChange::Added | NetChange::Updated) => {}
        Some(NetChange::Removed) => {
            nets.insert(name, NetChange::Updated);
        }
    }
}

fn apply_rename(
    nets: &mut BTreeMap<EntryName, NetChange>,
    renames: &mut Vec<(EntryName, EntryName)>,
    from: EntryName,
    to: EntryName,
) {
    let prior = nets.remove(&from);
    nets.remove(&to);
    match prior {
        // Created and renamed inside the same quiet window: the net change is
        // the new name appearing.
        Some(NetChange::Added) => {
            nets.insert(to, NetChange::Added);
        }
        Some(NetChange::Removed | NetChange::Updated) | None => {
            renames.push((from, to));
        }
    }
}

fn entry_change_name(change: &EntryChange) -> &EntryName {
    match change {
        EntryChange::Added { name }
        | EntryChange::Removed { name }
        | EntryChange::Updated { name } => name,
        EntryChange::Renamed { from, .. } => from,
    }
}

fn entry_change_kind(change: &EntryChange) -> u8 {
    match change {
        EntryChange::Added { .. } => 0,
        EntryChange::Removed { .. } => 1,
        EntryChange::Updated { .. } => 2,
        EntryChange::Renamed { .. } => 3,
    }
}

fn entry_change_to_name(change: &EntryChange) -> &str {
    match change {
        EntryChange::Renamed { to, .. } => to.as_str(),
        EntryChange::Added { .. } | EntryChange::Removed { .. } | EntryChange::Updated { .. } => "",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EntryChange, NetChange, WatchAction, WatchChange, apply_added, apply_modified,
        apply_removed, merge_changes,
    };
    use crate::contract::EntryName;

    fn name(text: &str) -> EntryName {
        EntryName::new(text).expect("valid test name")
    }

    fn change(action: WatchAction, text: &str) -> WatchChange {
        WatchChange {
            action,
            name: name(text),
        }
    }

    #[test]
    fn repeated_changes_collapse_into_one_net_entry_change() {
        let merged = merge_changes(vec![
            change(WatchAction::Modified, "b.txt"),
            change(WatchAction::Modified, "b.txt"),
            change(WatchAction::Added, "a.txt"),
            change(WatchAction::Modified, "a.txt"),
        ]);
        assert_eq!(
            merged,
            vec![
                EntryChange::Added {
                    name: name("a.txt")
                },
                EntryChange::Updated {
                    name: name("b.txt")
                },
            ]
        );
    }

    #[test]
    fn add_then_remove_in_one_window_cancels_out() {
        let merged = merge_changes(vec![
            change(WatchAction::Added, "临时.tmp"),
            change(WatchAction::Removed, "临时.tmp"),
        ]);
        assert!(merged.is_empty());
    }

    #[test]
    fn remove_then_add_counts_as_update() {
        let merged = merge_changes(vec![
            change(WatchAction::Removed, "重建.txt"),
            change(WatchAction::Added, "重建.txt"),
        ]);
        assert_eq!(
            merged,
            vec![EntryChange::Updated {
                name: name("重建.txt")
            }]
        );
    }

    #[test]
    fn rename_old_and_new_name_pair_into_one_rename() {
        let merged = merge_changes(vec![
            change(WatchAction::RenamedOldName, "旧名.txt"),
            change(WatchAction::RenamedNewName, "新名.txt"),
            change(WatchAction::Added, "新增.txt"),
            change(WatchAction::Removed, "移除.txt"),
        ]);
        assert_eq!(
            merged,
            vec![
                EntryChange::Added {
                    name: name("新增.txt")
                },
                EntryChange::Renamed {
                    from: name("旧名.txt"),
                    to: name("新名.txt"),
                },
                EntryChange::Removed {
                    name: name("移除.txt")
                },
            ]
        );
    }

    #[test]
    fn modify_before_rename_still_yields_one_rename() {
        let merged = merge_changes(vec![
            change(WatchAction::Modified, "旧名.txt"),
            change(WatchAction::RenamedOldName, "旧名.txt"),
            change(WatchAction::RenamedNewName, "新名.txt"),
        ]);
        assert_eq!(
            merged,
            vec![EntryChange::Renamed {
                from: name("旧名.txt"),
                to: name("新名.txt"),
            }]
        );
    }

    #[test]
    fn create_then_rename_counts_as_adding_the_new_name() {
        let merged = merge_changes(vec![
            change(WatchAction::Added, "临时.txt"),
            change(WatchAction::Modified, "临时.txt"),
            change(WatchAction::RenamedOldName, "临时.txt"),
            change(WatchAction::RenamedNewName, "定稿.txt"),
        ]);
        assert_eq!(
            merged,
            vec![EntryChange::Added {
                name: name("定稿.txt")
            }]
        );
    }

    #[test]
    fn unpaired_rename_sides_degrade_to_remove_and_add() {
        let dangling_old = merge_changes(vec![
            change(WatchAction::RenamedOldName, "消失.txt"),
            change(WatchAction::Modified, "其他.txt"),
        ]);
        assert_eq!(
            dangling_old,
            vec![
                EntryChange::Updated {
                    name: name("其他.txt"),
                },
                EntryChange::Removed {
                    name: name("消失.txt"),
                },
            ]
        );

        let dangling_new = merge_changes(vec![change(WatchAction::RenamedNewName, "出现.txt")]);
        assert_eq!(
            dangling_new,
            vec![EntryChange::Added {
                name: name("出现.txt")
            }]
        );
    }

    #[test]
    fn rename_over_existing_name_replaces_the_target_net_change() {
        let merged = merge_changes(vec![
            change(WatchAction::Removed, "覆盖目标.txt"),
            change(WatchAction::RenamedOldName, "来源.txt"),
            change(WatchAction::RenamedNewName, "覆盖目标.txt"),
        ]);
        assert_eq!(
            merged,
            vec![EntryChange::Renamed {
                from: name("来源.txt"),
                to: name("覆盖目标.txt"),
            }]
        );
    }

    #[test]
    fn net_state_transitions_cover_repeated_events() {
        let mut nets = std::collections::BTreeMap::new();
        apply_added(&mut nets, name("a"));
        apply_added(&mut nets, name("a"));
        apply_modified(&mut nets, name("a"));
        assert_eq!(nets.get(&name("a")), Some(&NetChange::Added));

        apply_removed(&mut nets, name("a"));
        assert!(!nets.contains_key(&name("a")));

        apply_modified(&mut nets, name("b"));
        apply_removed(&mut nets, name("b"));
        assert_eq!(nets.get(&name("b")), Some(&NetChange::Removed));
        apply_modified(&mut nets, name("b"));
        assert_eq!(nets.get(&name("b")), Some(&NetChange::Updated));
    }
}
