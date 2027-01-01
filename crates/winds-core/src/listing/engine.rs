//! Real filesystem enumeration, sort-key snapshots, and refresh re-enumeration.
//!
//! The engine owns a `PathEngine` plus active snapshots keyed by directory target. It
//! returns only `PageResponse` values through `DirectoryEnumerator`; snapshot
//! storage and per-entry sort keys stay private to `winds-core`.
//!
//! Lock discipline: the sort and the row building of a large resort or
//! refresh run outside the store lock. The lock keeps request validation,
//! bounded state extraction (row copies, previous-entry snapshots), map
//! replacement, and page slicing, so sorting never extends the critical
//! section that target resolution waits on.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::contract::{
    DirTarget, DirectoryEnumerator, EntryAttributes, EntryId, EntryIdIssuer, EntryIdStability,
    EntryKind, EntryName, EntryRow, FileEntry, FileIdentity, FilterIntent, PageCursor, PageRequest,
    PageResponse, PlaceholderState, RootId, SnapshotId, SortDirection, SortField, SortIntent,
};
use crate::diagnostics::{DiagnosedError, DiagnosticContext};
use crate::listing::ListingError;
use crate::listing::identity;
use crate::listing::sort::{SortKey, compare_rows, sort_key_for};
use crate::paths::{
    AddressLocation, PathEngine, PathIntent, PathsError, ResolvedPath, extended_io_path,
};

/// Default sort intent applied when a page request omits one.
pub const DEFAULT_SORT: SortIntent = SortIntent {
    field: SortField::Name,
    direction: SortDirection::Ascending,
};

/// Summary of one refresh re-enumeration of a directory target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshReport {
    /// Identifier of the replacement sorted snapshot.
    pub snapshot: SnapshotId,
    /// Total data rows in the replacement snapshot.
    pub total: u64,
    /// Entries whose identifier did not exist in the previous snapshot.
    pub added: u64,
    /// Entries from the previous snapshot that are no longer present.
    pub removed: u64,
    /// Entries whose identifier was preserved and whose metadata changed.
    pub updated: u64,
    /// Identifier stability guarantee declared for the replacement snapshot.
    pub id_stability: EntryIdStability,
}

/// Real directory enumerator implementing the single paged enumeration contract.
pub struct ListingEngine {
    paths: Mutex<PathEngine>,
    store: Mutex<SnapshotStore>,
    #[cfg(test)]
    read_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    sort_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for ListingEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ListingEngine {
    /// Creates an engine with no registered roots.
    #[must_use]
    pub fn new() -> Self {
        Self {
            paths: Mutex::new(PathEngine::new()),
            store: Mutex::new(SnapshotStore::default()),
            #[cfg(test)]
            read_hook: None,
            #[cfg(test)]
            sort_hook: None,
        }
    }

    /// Registers an absolute root path and returns its logical identifier.
    pub fn register_root(&mut self, absolute: impl Into<PathBuf>) -> Result<RootId, PathsError> {
        self.lock_paths_mut().register_root(absolute)
    }

    /// Mutable access to the path engine for placeholder-probe injection.
    pub fn path_engine_mut(&mut self) -> &mut PathEngine {
        self.lock_paths_mut()
    }

    /// Runs `read` against the shared path engine while holding its lock.
    ///
    /// Mutation-capable consumers (the file-operations engine) borrow the
    /// registered-root authority this way without taking `&mut self`, so the
    /// engine stays shareable behind an `Arc`.
    pub fn with_path_engine<R>(&self, read: impl FnOnce(&PathEngine) -> R) -> R {
        let paths = self.lock_paths();
        read(&paths)
    }

    /// Creates a logical directory target for a root-relative path.
    pub fn directory_target(
        &self,
        root: &RootId,
        relative: impl AsRef<Path>,
    ) -> Result<DirTarget, PathsError> {
        let paths = self.lock_paths();
        let id = paths.make_entry_id(root, relative)?;
        Ok(DirTarget::new(id))
    }

    /// Describes a logical target as address-bar display text and breadcrumb trail.
    ///
    /// Targets issued by the engine's snapshots resolve through the same entry
    /// index as enumeration requests.
    pub fn describe_location(&self, target: &DirTarget) -> Result<AddressLocation, PathsError> {
        let store = self.lock_store();
        let paths = self.lock_paths();
        let resolved = resolve_target_paths(&store.entry_paths, &paths, target)?;
        paths.describe_resolved(&resolved)
    }

    /// Describes a child directory of `parent` by a single entry name.
    pub fn child_location(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<AddressLocation, PathsError> {
        self.lock_paths().child_location(parent, name)
    }

    /// Creates the path-derived entry target of a child entry of `parent`.
    ///
    /// Snapshot-issued entry identifiers encode filesystem identity and the
    /// path engine cannot resolve them; entry-targeting operations bridge
    /// through this target instead of carrying snapshot ids.
    pub fn child_entry_target(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<DirTarget, PathsError> {
        self.lock_paths().child_entry_target(parent, name)
    }

    /// Resolves address-bar text into a navigable location.
    pub fn resolve_address(&self, input: &str, home: &Path) -> Result<AddressLocation, PathsError> {
        self.lock_paths().resolve_address(input, home)
    }

    /// Re-enumerates `target` and replaces its active snapshot, preserving ids
    /// where the filesystem supports persistent identity.
    ///
    /// An existing active snapshot keeps its sort intent; without one the
    /// default sort intent is used. The previous snapshot is invalidated.
    /// Rebuilding and sorting the replacement rows happen outside the store
    /// lock; only the previous-entry extraction and the final map replacement
    /// hold it. The retained intent and the diff baseline are read when
    /// preparation starts: a resort that commits between preparation and
    /// installation is superseded, and its intent reapplies on the next
    /// resort request.
    pub fn refresh(&self, target: &DirTarget) -> Result<RefreshReport, ListingError> {
        let resolved = self.resolve_target(target)?;
        let stable_capable = identity::supports_stable_ids(resolved.root_kind());
        let raw_entries = self.read_entries(&resolved, stable_capable)?;
        let all_stable = stable_capable && raw_entries.iter().all(|entry| entry.identity.is_some());

        // One short lock copies the previous entries for the diff and grabs
        // the degraded-identifier generation; everything below runs unlocked.
        let (previous, generation) = {
            let mut store = self.lock_store();
            let previous = store
                .active
                .get(target)
                .and_then(|id| store.snapshots.get(id))
                .map(|snapshot| {
                    let entries = snapshot
                        .rows
                        .iter()
                        .map(|row| (row.entry.id.token().to_owned(), row.entry.clone()))
                        .collect::<HashMap<_, _>>();
                    (snapshot.sort, snapshot.filter, entries)
                });
            let generation = store.allocate_generation(all_stable);
            (previous, generation)
        };
        let (sort, filter, mut old_entries) = match previous {
            Some((sort, filter, entries)) => (sort, filter, entries),
            None => (DEFAULT_SORT, FilterIntent::None, HashMap::new()),
        };

        let (id_stability, rows) = build_rows(
            resolved.root_id(),
            raw_entries,
            all_stable,
            generation,
            sort,
        );

        let mut added = 0u64;
        let mut updated = 0u64;
        for row in &rows {
            match old_entries.remove(row.entry.id.token()) {
                Some(old_entry) if old_entry != row.entry => updated += 1,
                Some(_) => {}
                None => added += 1,
            }
        }
        let removed = old_entries.len() as u64;
        let total = rows.len() as u64;

        let mut store = self.lock_store();
        let id = store.allocate_id();
        store.replace_snapshot(Snapshot {
            id,
            target: target.clone(),
            sort,
            filter,
            id_stability,
            resolved,
            rows,
        });
        Ok(RefreshReport {
            snapshot: id,
            total,
            added,
            removed,
            updated,
            id_stability,
        })
    }

    /// Resolves `target` while holding the store and path locks in the
    /// established `store` then `paths` order; both guards drop before any
    /// directory IO starts, and resort sorts run with the store lock
    /// released, so resolution is never blocked by reads or sorting.
    pub(crate) fn resolve_target(&self, target: &DirTarget) -> Result<ResolvedPath, ListingError> {
        let store = self.lock_store();
        let paths = self.lock_paths();
        resolve_target(&store.entry_paths, &paths, target)
    }

    /// Reads the directory entries for `resolved` without holding any lock.
    fn read_entries(
        &self,
        resolved: &ResolvedPath,
        stable_capable: bool,
    ) -> Result<Vec<RawEntry>, ListingError> {
        let entries = read_raw_entries(resolved, stable_capable)?;
        #[cfg(test)]
        if let Some(hook) = self.read_hook.as_ref() {
            hook();
        }
        Ok(entries)
    }

    /// Serves a snapshot-paged request, resorting the snapshot rows outside
    /// the store lock when the requested sort intent differs.
    ///
    /// Phase one validates the request and copies the rows under the lock;
    /// phase two sorts the copy with the lock released; phase three swaps
    /// the sorted rows back atomically. A snapshot replaced by a concurrent
    /// refresh is gone in phase three, and the request degrades to the
    /// invalid-snapshot response like any other stale snapshot.
    fn resort_page(
        &self,
        request: &PageRequest,
        snapshot_id: SnapshotId,
    ) -> Result<PageResponse, ListingError> {
        let (effective_sort, mut rows) = {
            let store = self.lock_store();
            let Some(snapshot) = store
                .snapshots
                .get(&snapshot_id)
                .filter(|snapshot| snapshot.target == request.target)
            else {
                return store.invalid_snapshot_page(snapshot_id, &request.target);
            };
            if snapshot.filter != request.filter {
                return store.invalid_snapshot_page(snapshot_id, &request.target);
            }
            let effective_sort = request.sort.unwrap_or(snapshot.sort);
            if effective_sort == snapshot.sort {
                return slice_snapshot(snapshot, request.start, request.page_size);
            }
            (effective_sort, snapshot.rows.clone())
        };

        // The store lock is released above; a large resort must not block
        // concurrent target resolution or page requests.
        #[cfg(test)]
        if let Some(hook) = self.sort_hook.as_ref() {
            hook();
        }
        sort_rows(&mut rows, effective_sort);

        let mut store = self.lock_store();
        let Some(mut snapshot) = store.snapshots.remove(&snapshot_id) else {
            return store.invalid_snapshot_page(snapshot_id, &request.target);
        };
        let old_id = snapshot.id;
        let target = snapshot.target.clone();
        let new_id = store.allocate_id();
        snapshot.id = new_id;
        snapshot.sort = effective_sort;
        snapshot.rows = rows;
        store.snapshots.insert(new_id, snapshot);
        if let Some(active) = store.active.get_mut(&target)
            && *active == old_id
        {
            *active = new_id;
        }
        let resorted = store
            .snapshots
            .get(&new_id)
            .ok_or_else(internal_listing_error)?;
        slice_snapshot(resorted, request.start, request.page_size)
    }

    fn lock_paths(&self) -> MutexGuard<'_, PathEngine> {
        self.paths.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_paths_mut(&mut self) -> &mut PathEngine {
        self.paths.get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_store(&self) -> MutexGuard<'_, SnapshotStore> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    fn set_read_hook(&mut self, hook: Arc<dyn Fn() + Send + Sync>) {
        self.read_hook = Some(hook);
    }

    #[cfg(test)]
    fn set_sort_hook(&mut self, hook: Arc<dyn Fn() + Send + Sync>) {
        self.sort_hook = Some(hook);
    }
}

impl DirectoryEnumerator for ListingEngine {
    fn list_page(&self, request: &PageRequest) -> Result<PageResponse, ListingError> {
        request.validate()?;
        let FilterIntent::None = request.filter;

        if let Some(snapshot_id) = request.snapshot {
            return self.resort_page(request, snapshot_id);
        }

        let sort = request.sort.unwrap_or(DEFAULT_SORT);
        let resolved = self.resolve_target(&request.target)?;
        let stable_capable = identity::supports_stable_ids(resolved.root_kind());
        let raw_entries = self.read_entries(&resolved, stable_capable)?;
        let all_stable = stable_capable && raw_entries.iter().all(|entry| entry.identity.is_some());
        let generation = {
            let mut store = self.lock_store();
            store.allocate_generation(all_stable)
        };
        let (id_stability, rows) = build_rows(
            resolved.root_id(),
            raw_entries,
            all_stable,
            generation,
            sort,
        );
        let mut store = self.lock_store();
        let id = store.allocate_id();
        store.replace_snapshot(Snapshot {
            id,
            target: request.target.clone(),
            sort,
            filter: request.filter,
            id_stability,
            resolved,
            rows,
        });
        let snapshot = store
            .snapshots
            .get(&id)
            .ok_or_else(internal_listing_error)?;
        slice_snapshot(snapshot, request.start, request.page_size)
    }
}

struct Snapshot {
    id: SnapshotId,
    target: DirTarget,
    sort: SortIntent,
    filter: FilterIntent,
    id_stability: EntryIdStability,
    resolved: ResolvedPath,
    rows: Vec<SnapshotRow>,
}

/// One snapshot row; `Clone` lets a resort copy the rows under the store
/// lock and sort the copy outside it.
#[derive(Clone)]
struct SnapshotRow {
    entry: FileEntry,
    sort_key: SortKey,
}

#[derive(Default)]
struct SnapshotStore {
    active: HashMap<DirTarget, SnapshotId>,
    snapshots: HashMap<SnapshotId, Snapshot>,
    entry_paths: HashMap<EntryId, (RootId, PathBuf)>,
    next_snapshot_id: u64,
    next_generation: u64,
}

impl SnapshotStore {
    fn allocate_id(&mut self) -> SnapshotId {
        self.next_snapshot_id = self.next_snapshot_id.wrapping_add(1);
        SnapshotId(self.next_snapshot_id)
    }

    fn invalid_snapshot_page(
        &self,
        snapshot_id: SnapshotId,
        target: &DirTarget,
    ) -> Result<PageResponse, ListingError> {
        let stability = self
            .active
            .get(target)
            .and_then(|id| self.snapshots.get(id))
            .map(|snapshot| snapshot.id_stability)
            .unwrap_or(EntryIdStability::ReissuedOnRefresh);
        let cursor = PageCursor::new(snapshot_id, 0, 0, 0, false);
        PageResponse::new(Vec::new(), cursor, stability)
    }

    fn allocate_generation(&mut self, all_stable: bool) -> u64 {
        if all_stable {
            return 0;
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        self.next_generation
    }

    fn replace_snapshot(&mut self, snapshot: Snapshot) {
        let id = snapshot.id;
        if let Some(old_id) = self.active.insert(snapshot.target.clone(), id)
            && let Some(old) = self.snapshots.remove(&old_id)
        {
            for row in &old.rows {
                self.entry_paths.remove(&row.entry.id);
            }
        }
        let root_id = snapshot.resolved.root_id().clone();
        let parent_relative = snapshot.resolved.relative().to_path_buf();
        for row in &snapshot.rows {
            let relative = parent_relative.join(row.entry.name.as_str());
            self.entry_paths
                .insert(row.entry.id.clone(), (root_id.clone(), relative));
        }
        self.snapshots.insert(id, snapshot);
    }
}

struct RawEntry {
    name: EntryName,
    kind: EntryKind,
    size: Option<u64>,
    modified: Option<SystemTime>,
    attributes: EntryAttributes,
    identity: Option<FileIdentity>,
}

fn resolve_target(
    entry_paths: &HashMap<EntryId, (RootId, PathBuf)>,
    paths: &PathEngine,
    target: &DirTarget,
) -> Result<ResolvedPath, ListingError> {
    resolve_target_paths(entry_paths, paths, target).map_err(|error| resolution_failed(&error))
}

fn resolve_target_paths(
    entry_paths: &HashMap<EntryId, (RootId, PathBuf)>,
    paths: &PathEngine,
    target: &DirTarget,
) -> Result<ResolvedPath, PathsError> {
    if let Some((root_id, relative)) = entry_paths.get(target.entry_id()) {
        return paths.resolve(root_id, relative, PathIntent::LocateDirectory);
    }
    paths.resolve_dir_target(target, PathIntent::LocateDirectory)
}

fn resolution_failed(error: &PathsError) -> ListingError {
    let mut context = DiagnosticContext::new("list_page");
    context.path = error.diagnostic_context().path.clone();
    ListingError::EnumerationFailed {
        context,
        source: io::Error::new(
            io::ErrorKind::NotFound,
            "directory target cannot be resolved",
        ),
    }
}

fn internal_listing_error() -> ListingError {
    ListingError::EnumerationFailed {
        context: DiagnosticContext::new("list_page"),
        source: io::Error::other("listing snapshot is unavailable"),
    }
}

fn enumeration_failed(path: &std::path::Path, source: io::Error) -> ListingError {
    ListingError::EnumerationFailed {
        context: DiagnosticContext::with_path("list_page", path),
        source,
    }
}

fn read_raw_entries(
    resolved: &ResolvedPath,
    stable_capable: bool,
) -> Result<Vec<RawEntry>, ListingError> {
    // Filesystem calls go through the extended-length form so directories
    // beyond the classic MAX_PATH budget keep working; display text keeps
    // the plain form and entry identifiers stay path-derived without the
    // prefix.
    let directory = extended_io_path(resolved.absolute());
    let read_dir =
        std::fs::read_dir(&directory).map_err(|source| enumeration_failed(&directory, source))?;
    let mut entries = Vec::new();
    for item in read_dir {
        let item = item.map_err(|source| enumeration_failed(&directory, source))?;
        let entry_path = item.path();
        // A name that cannot be represented as text is skipped so one
        // malformed entry never rejects the rest of the page.
        let Ok(name_text) = item.file_name().into_string() else {
            continue;
        };
        let Some(name) = EntryName::new(name_text) else {
            continue;
        };
        let metadata = item
            .metadata()
            .map_err(|source| enumeration_failed(&entry_path, source))?;
        let (kind, attributes) = classify_metadata(&metadata);
        let size = if kind == EntryKind::Directory {
            None
        } else {
            Some(metadata.len())
        };
        let modified = metadata.modified().ok();
        let identity = if stable_capable {
            identity::probe_file_identity(&entry_path)
        } else {
            None
        };
        entries.push(RawEntry {
            name,
            kind,
            size,
            modified,
            attributes,
            identity,
        });
    }
    Ok(entries)
}

#[cfg(windows)]
fn classify_metadata(metadata: &std::fs::Metadata) -> (EntryKind, EntryAttributes) {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
    const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x0000_0020;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

    let raw = metadata.file_attributes();
    let reparse_point = raw & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    let kind = if reparse_point {
        EntryKind::Link
    } else if metadata.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    };
    let attributes = EntryAttributes {
        read_only: raw & FILE_ATTRIBUTE_READONLY != 0,
        hidden: raw & FILE_ATTRIBUTE_HIDDEN != 0,
        system: raw & FILE_ATTRIBUTE_SYSTEM != 0,
        archive: raw & FILE_ATTRIBUTE_ARCHIVE != 0,
        reparse_point,
    };
    (kind, attributes)
}

#[cfg(not(windows))]
fn classify_metadata(metadata: &std::fs::Metadata) -> (EntryKind, EntryAttributes) {
    let file_type = metadata.file_type();
    let reparse_point = file_type.is_symlink();
    let kind = if reparse_point {
        EntryKind::Link
    } else if file_type.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    };
    let attributes = EntryAttributes {
        reparse_point,
        ..EntryAttributes::default()
    };
    (kind, attributes)
}

/// Builds the sorted snapshot rows for raw enumeration results outside any
/// lock. Callers read `all_stable` from the raw entries themselves and take
/// `generation` from a short store interaction before this call.
fn build_rows(
    root_id: &RootId,
    raw_entries: Vec<RawEntry>,
    all_stable: bool,
    generation: u64,
    sort: SortIntent,
) -> (EntryIdStability, Vec<SnapshotRow>) {
    let id_stability = if all_stable {
        EntryIdStability::Stable
    } else {
        EntryIdStability::ReissuedOnRefresh
    };
    let mut rows = build_snapshot_rows(root_id, raw_entries, all_stable, generation);
    sort_rows(&mut rows, sort);
    (id_stability, rows)
}

fn build_snapshot_rows(
    root_id: &RootId,
    raw_entries: Vec<RawEntry>,
    all_stable: bool,
    generation: u64,
) -> Vec<SnapshotRow> {
    let issuer = EntryIdIssuer::new();
    raw_entries
        .into_iter()
        .enumerate()
        .map(|(ordinal, raw)| {
            let id = match (all_stable, raw.identity) {
                (true, Some(identity)) => issuer.issue_from_file_identity(root_id, identity),
                _ => issuer.issue_degraded(root_id, generation, ordinal as u64),
            };
            let entry = FileEntry {
                id,
                name: raw.name,
                kind: raw.kind,
                size: raw.size,
                modified: raw.modified,
                attributes: raw.attributes,
                placeholder: PlaceholderState::Local,
            };
            let sort_key = sort_key_for(&entry);
            SnapshotRow { entry, sort_key }
        })
        .collect()
}

fn sort_rows(rows: &mut [SnapshotRow], sort: SortIntent) {
    rows.sort_by(|left, right| {
        compare_rows(
            &left.sort_key,
            &left.entry.id,
            &right.sort_key,
            &right.entry.id,
            sort,
        )
    });
}

fn slice_snapshot(
    snapshot: &Snapshot,
    start: u64,
    page_size: usize,
) -> Result<PageResponse, ListingError> {
    let total = snapshot.rows.len() as u64;
    if start > total {
        return Err(ListingError::PageOutOfRange {
            context: DiagnosticContext::new("list_page"),
        });
    }
    let end = start.saturating_add(page_size as u64).min(total);
    let rows = snapshot.rows[start as usize..end as usize]
        .iter()
        .map(|row| EntryRow::Data(row.entry.clone()))
        .collect();
    let cursor = PageCursor::new(snapshot.id, start, end, total, true);
    PageResponse::new(rows, cursor, snapshot.id_stability)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use tempfile::tempdir;

    use super::ListingEngine;
    use crate::contract::{
        DirectoryEnumerator, FilterIntent, PageRequest, RootId, SortDirection, SortField,
        SortIntent,
    };

    #[derive(Default)]
    struct SlowEnumerationGate {
        state: Mutex<GateState>,
        changed: Condvar,
    }

    #[derive(Default)]
    struct GateState {
        entered: bool,
        released: bool,
    }

    impl SlowEnumerationGate {
        fn shared() -> (Arc<Self>, Arc<dyn Fn() + Send + Sync>) {
            let gate = Arc::new(Self::default());
            let hook_gate = Arc::clone(&gate);
            let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || hook_gate.hold());
            (gate, hook)
        }

        fn hold(&self) {
            let mut state = self.state.lock().expect("gate state lock");
            state.entered = true;
            self.changed.notify_all();
            while !state.released {
                state = self.changed.wait(state).expect("gate wait");
            }
        }

        fn wait_until_entered(&self) -> bool {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut state = self.state.lock().expect("gate state lock");
            while !state.entered {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return false;
                }
                let (next, timeout) = self
                    .changed
                    .wait_timeout(state, remaining)
                    .expect("gate wait");
                state = next;
                if timeout.timed_out() && !state.entered {
                    return false;
                }
            }
            true
        }

        fn release(&self) {
            let mut state = self.state.lock().expect("gate state lock");
            state.released = true;
            self.changed.notify_all();
        }
    }

    fn page_request(target: &crate::contract::DirTarget) -> PageRequest {
        PageRequest {
            target: target.clone(),
            start: 0,
            page_size: 10,
            snapshot: None,
            sort: None,
            filter: FilterIntent::None,
        }
    }

    fn run_while_enumeration_is_gated<T: Send + 'static>(
        engine: Arc<ListingEngine>,
        gate: Arc<SlowEnumerationGate>,
        home: PathBuf,
        enumerate: impl FnOnce(&ListingEngine) -> T + Send + 'static,
    ) -> T {
        let enumerating = {
            let engine = Arc::clone(&engine);
            thread::spawn(move || enumerate(&engine))
        };
        if !gate.wait_until_entered() {
            gate.release();
            panic!("enumeration reaches the gated read step");
        }

        let input = home.to_string_lossy().into_owned();
        let (done_tx, done_rx) = mpsc::channel();
        let resolving = {
            let engine = Arc::clone(&engine);
            let home = home.clone();
            thread::spawn(move || {
                let resolved = engine.resolve_address(&input, &home);
                let _ = done_tx.send(resolved.is_ok());
            })
        };

        let resolved_in_time = done_rx.recv_timeout(Duration::from_secs(2));
        gate.release();
        let enumerated = enumerating.join().expect("enumeration thread joins");
        resolving.join().expect("resolution thread joins");
        assert!(
            resolved_in_time.expect("address resolution must not wait for slow enumeration"),
            "address resolution succeeds while enumeration is in flight"
        );
        enumerated
    }

    fn engine_with_root(path: &Path) -> (ListingEngine, RootId) {
        let mut engine = ListingEngine::new();
        let root = engine.register_root(path).expect("root registers");
        (engine, root)
    }

    #[test]
    fn address_resolution_advances_during_a_slow_fresh_enumeration() {
        let dir = tempdir().expect("temporary directory");
        fs::write(dir.path().join("说明.txt"), "x").expect("write file");
        let (mut engine, root) = engine_with_root(dir.path());
        let target = engine.directory_target(&root, "").expect("root target");
        let (gate, hook) = SlowEnumerationGate::shared();
        engine.set_read_hook(hook);
        let engine = Arc::new(engine);

        let page = run_while_enumeration_is_gated(
            Arc::clone(&engine),
            Arc::clone(&gate),
            dir.path().to_path_buf(),
            move |engine| {
                engine
                    .list_page(&page_request(&target))
                    .expect("fresh snapshot page")
            },
        );
        assert!(page.cursor().snapshot_valid);
        assert_eq!(page.cursor().total, 1);
    }

    #[test]
    fn address_resolution_advances_during_a_slow_refresh_enumeration() {
        let dir = tempdir().expect("temporary directory");
        fs::write(dir.path().join("说明.txt"), "x").expect("write file");
        let (mut engine, root) = engine_with_root(dir.path());
        let target = engine.directory_target(&root, "").expect("root target");
        let initial = engine
            .list_page(&page_request(&target))
            .expect("initial snapshot page");
        assert_eq!(initial.cursor().total, 1);

        let (gate, hook) = SlowEnumerationGate::shared();
        engine.set_read_hook(hook);
        let engine = Arc::new(engine);

        let report = run_while_enumeration_is_gated(
            Arc::clone(&engine),
            Arc::clone(&gate),
            dir.path().to_path_buf(),
            move |engine| engine.refresh(&target).expect("refresh succeeds"),
        );
        assert_eq!(report.total, 1);
        assert_eq!(report.added, 0);
        assert_eq!(report.removed, 0);
        assert_eq!(report.updated, 0);
    }

    #[test]
    fn resort_sorting_does_not_block_concurrent_target_resolution() {
        let dir = tempdir().expect("temporary directory");
        for ordinal in 0..8 {
            fs::write(dir.path().join(format!("entry-{ordinal:02}.txt")), "x").expect("write file");
        }
        let (mut engine, root) = engine_with_root(dir.path());
        let target = engine.directory_target(&root, "").expect("root target");
        let initial = engine
            .list_page(&page_request(&target))
            .expect("initial snapshot page");
        assert_eq!(initial.cursor().total, 8);

        let (gate, hook) = SlowEnumerationGate::shared();
        engine.set_sort_hook(hook);
        let engine = Arc::new(engine);

        // A different sort intent on the same snapshot cursor triggers a
        // resort instead of a fresh enumeration.
        let mut resort_request = page_request(&target);
        resort_request.snapshot = Some(initial.cursor().snapshot);
        resort_request.sort = Some(SortIntent {
            field: SortField::Size,
            direction: SortDirection::Descending,
        });

        let resorting = {
            let engine = Arc::clone(&engine);
            thread::spawn(move || engine.list_page(&resort_request))
        };
        if !gate.wait_until_entered() {
            gate.release();
            panic!("the resort reaches the gated sort step");
        }

        // Target resolution takes the store lock first, so while the resort
        // sort is parked in the gate outside the lock, resolution must
        // complete instead of waiting for the sort to finish.
        let (done_tx, done_rx) = mpsc::channel();
        let resolving = {
            let engine = Arc::clone(&engine);
            let target = target.clone();
            thread::spawn(move || {
                let _ = done_tx.send(engine.resolve_target(&target).is_ok());
            })
        };

        let resolved_in_time = done_rx.recv_timeout(Duration::from_secs(2));
        gate.release();
        let page = resorting
            .join()
            .expect("resort thread joins")
            .expect("resort page succeeds");
        resolving.join().expect("resolution thread joins");
        assert!(
            resolved_in_time.expect("target resolution must not wait for the resort sort"),
            "target resolution succeeds while the resort sort is in flight"
        );
        assert!(page.cursor().snapshot_valid);
        assert_eq!(page.cursor().total, 8);
        assert_ne!(
            page.cursor().snapshot,
            initial.cursor().snapshot,
            "a resort issues a new snapshot id"
        );
    }
}
