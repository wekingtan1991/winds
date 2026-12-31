//! Data contract crossing the view boundary. No path strings live here.
//!
//! `EntryId` values are issued exclusively by `winds-core`. The view layer
//! carries opaque handles, declared intents, and bounded pages; it never
//! assembles paths or decides identifier stability.

use std::fmt;
use std::time::SystemTime;

use crate::diagnostics::DiagnosticContext;
use crate::listing::ListingError;

/// Logical identifier of a root registered inside `winds-core`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RootId(pub String);

/// Stability guarantee declared by `winds-core` for the identifiers of a directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryIdStability {
    /// Backed by a persistent NTFS FileId; unchanged while the entry is not replaced.
    Stable,
    /// Filesystem has no persistent file id (non-NTFS or network); ids may be reissued on refresh.
    ReissuedOnRefresh,
    /// Deterministic identifier of a built-in virtual root.
    VirtualRoot,
}

/// Namespace that issued an opaque entry identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryIdKind {
    /// Issued from a persistent filesystem identity.
    IssuedFile,
    /// Issued without a persistent filesystem identity.
    Degraded,
    /// Deterministic built-in virtual root identifier.
    VirtualRoot,
    /// Path-derived identifier retained for internal path round-trips.
    PathDerived,
}

/// Opaque logical entry identifier issued exclusively by `winds-core`.
///
/// The token is never a filesystem path, and `Debug` redacts it so identifiers
/// cannot leak path material into logs. The view layer compares and stores
/// identifiers but must not interpret or construct them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EntryId {
    token: String,
    kind: EntryIdKind,
}

impl fmt::Debug for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryId")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl EntryId {
    /// Returns the namespace that issued this identifier.
    pub const fn kind(&self) -> EntryIdKind {
        self.kind
    }

    /// Exposes the opaque token for internal decoding within `winds-core`.
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn from_token(token: String, kind: EntryIdKind) -> Self {
        Self { token, kind }
    }
}

/// Watch or navigation target declared by the view layer; path resolution stays in `winds-core`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DirTarget {
    id: EntryId,
}

impl DirTarget {
    /// Wraps a core-issued entry identifier as a directory target.
    pub const fn new(id: EntryId) -> Self {
        Self { id }
    }

    /// Returns the logical identifier of the target.
    pub const fn entry_id(&self) -> &EntryId {
        &self.id
    }
}

/// Built-in virtual roots whose identifiers are issued deterministically by `winds-core`.
///
/// Virtual root identifiers do not depend on mount order, paths, or session state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VirtualRoot {
    /// This PC.
    ThisPc,
    /// Recycle Bin.
    RecycleBin,
    /// Network neighborhood (reserved; not enabled in the baseline).
    Network,
}

impl VirtualRoot {
    /// Returns the fixed token issued for this virtual root.
    pub const fn token(self) -> &'static str {
        match self {
            Self::ThisPc => "virtual:this-pc",
            Self::RecycleBin => "virtual:recycle-bin",
            Self::Network => "virtual:network",
        }
    }

    /// Returns the deterministic core-issued identifier for this virtual root.
    pub fn entry_id(self) -> EntryId {
        EntryId::from_token(self.token().to_owned(), EntryIdKind::VirtualRoot)
    }
}

/// Filesystem-level identity backing a stable entry identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileIdentity {
    /// Volume serial number.
    pub volume_serial: u64,
    /// 128-bit file identifier reported by NTFS.
    pub file_id: u128,
}

/// Sole issuer of filesystem-backed entry identifiers inside `winds-core`.
///
/// View-layer code receives issued identifiers through enumeration responses;
/// it does not mint its own identifiers for navigation or selection.
#[derive(Clone, Copy, Debug, Default)]
pub struct EntryIdIssuer;

impl EntryIdIssuer {
    /// Creates the stateless issuer.
    pub const fn new() -> Self {
        Self
    }

    /// Issues a stable identifier from a persistent filesystem identity (NTFS FileId).
    pub fn issue_from_file_identity(&self, root: &RootId, identity: FileIdentity) -> EntryId {
        let token = format!(
            "fs:{}:{}:{}:{}",
            root.0.len(),
            root.0,
            identity.volume_serial,
            identity.file_id
        );
        EntryId::from_token(token, EntryIdKind::IssuedFile)
    }

    /// Issues an identifier on a filesystem without persistent file ids.
    ///
    /// `generation` advances on refresh, so responses carrying these identifiers
    /// must declare [`EntryIdStability::ReissuedOnRefresh`].
    pub fn issue_degraded(&self, root: &RootId, generation: u64, ordinal: u64) -> EntryId {
        let token = format!(
            "degraded:{}:{}:{}:{}",
            root.0.len(),
            root.0,
            generation,
            ordinal
        );
        EntryId::from_token(token, EntryIdKind::Degraded)
    }
}

/// On-demand classification of a cloud placeholder entry (see ADR-0002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceholderState {
    /// All content is present locally.
    Local,
    /// Only metadata is local; content is downloaded on demand with a prompt.
    OnDemand,
    /// The platform probe cannot determine the state; mutations stay conservative.
    Undetermined,
}

/// Single file or directory display name.
///
/// Separators and traversal segments are rejected so a name can never become a path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryName(String);

impl EntryName {
    /// Validates and wraps a single file name.
    pub fn new(name: impl Into<String>) -> Option<Self> {
        let name = name.into();
        if name.is_empty() || name == "." || name == ".." || name.contains('\0') {
            return None;
        }
        if name
            .chars()
            .any(|ch| matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        {
            return None;
        }
        Some(Self(name))
    }

    /// Returns the display name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Type of an enumerated filesystem entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Reparse point, symlink, or junction.
    Link,
}

/// Logical display flags derived from filesystem attributes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryAttributes {
    /// Read-only attribute.
    pub read_only: bool,
    /// Hidden attribute.
    pub hidden: bool,
    /// System attribute.
    pub system: bool,
    /// Archive attribute.
    pub archive: bool,
    /// Reparse point attribute.
    pub reparse_point: bool,
}

/// Metadata of one enumerated filesystem entry. No path string crosses this boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Core-issued stable or degraded logical identifier.
    pub id: EntryId,
    /// Single display name, validated against path separators.
    pub name: EntryName,
    /// Entry kind.
    pub kind: EntryKind,
    /// File size in bytes; `None` for directories.
    pub size: Option<u64>,
    /// Last modification time when available.
    pub modified: Option<SystemTime>,
    /// Logical attribute flags.
    pub attributes: EntryAttributes,
    /// Cloud placeholder classification.
    pub placeholder: PlaceholderState,
}

/// Shape of a row inside a directory page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A filesystem entry row.
    Data,
    /// A group header row (reserved; the first release emits data rows only).
    GroupHeader,
}

/// Reserved group header row for grouped listing views.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupHeader {
    /// Header display label.
    pub label: String,
}

/// One row of a directory page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryRow {
    /// A filesystem entry.
    Data(FileEntry),
    /// A group header.
    GroupHeader(GroupHeader),
}

impl EntryRow {
    /// Returns the row shape without inspecting its payload.
    pub const fn row_kind(&self) -> RowKind {
        match self {
            Self::Data(_) => RowKind::Data,
            Self::GroupHeader(_) => RowKind::GroupHeader,
        }
    }
}

/// Identity of one sorted listing snapshot; invalidated by refresh or mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SnapshotId(pub u64);

/// Index interval inside one sorted snapshot, supporting arbitrary scroll jumps.
///
/// Total row count and snapshot validity travel with the cursor so the view
/// layer can detect invalidation without enumerating the directory itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageCursor {
    /// Snapshot this interval refers to.
    pub snapshot: SnapshotId,
    /// Inclusive start index inside the snapshot.
    pub start: u64,
    /// Exclusive end index inside the snapshot.
    pub end: u64,
    /// Total row count in the snapshot at enumeration time.
    pub total: u64,
    /// Whether the snapshot is still valid for the requested target.
    pub snapshot_valid: bool,
}

impl PageCursor {
    /// Creates a cursor describing one snapshot interval.
    pub const fn new(
        snapshot: SnapshotId,
        start: u64,
        end: u64,
        total: u64,
        snapshot_valid: bool,
    ) -> Self {
        Self {
            snapshot,
            start,
            end,
            total,
            snapshot_valid,
        }
    }
}

/// Field used by `winds-core` to sort a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortField {
    /// Display name.
    Name,
    /// Entry kind.
    Kind,
    /// File size.
    Size,
    /// Modification time.
    Modified,
    /// Attribute flags.
    Attributes,
}

/// Direction of a sort intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    /// Ascending order.
    Ascending,
    /// Descending order.
    Descending,
}

/// Sort intent declared by the view layer and executed by `winds-core`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortIntent {
    /// Sort key.
    pub field: SortField,
    /// Sort direction.
    pub direction: SortDirection,
}

/// Filter intent declared by the view layer and executed by `winds-core`.
///
/// The first release produces no filtering; new variants extend the contract
/// without moving filtering logic into the view layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FilterIntent {
    /// No filter applied.
    #[default]
    None,
}

/// Request for one bounded page of a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRequest {
    /// Logical target directory; never a path string.
    pub target: DirTarget,
    /// Inclusive start index in the sorted snapshot, enabling arbitrary jumps.
    pub start: u64,
    /// Requested number of rows, capped by `MAX_PAGE_SIZE`.
    pub page_size: usize,
    /// Snapshot to reuse when valid; `None` starts a new sorted snapshot.
    pub snapshot: Option<SnapshotId>,
    /// Sort intent executed by `winds-core`.
    pub sort: Option<SortIntent>,
    /// Filter intent executed by `winds-core`.
    pub filter: FilterIntent,
}

impl PageRequest {
    /// Validates the request against the single-page limit.
    pub fn validate(&self) -> Result<(), ListingError> {
        if self.page_size > crate::MAX_PAGE_SIZE {
            return Err(ListingError::PageTooLarge {
                context: DiagnosticContext::new("page_request"),
            });
        }
        Ok(())
    }
}

/// One bounded page of listing rows.
///
/// The constructor enforces `MAX_PAGE_SIZE`; the fields are private so no
/// unbounded page can be constructed to cross the view boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageResponse {
    rows: Vec<EntryRow>,
    cursor: PageCursor,
    id_stability: EntryIdStability,
}

impl PageResponse {
    /// Creates a page, rejecting more than `MAX_PAGE_SIZE` rows.
    pub fn new(
        rows: Vec<EntryRow>,
        cursor: PageCursor,
        id_stability: EntryIdStability,
    ) -> Result<Self, ListingError> {
        if rows.len() > crate::MAX_PAGE_SIZE {
            return Err(ListingError::PageTooLarge {
                context: DiagnosticContext::new("page_response"),
            });
        }
        Ok(Self {
            rows,
            cursor,
            id_stability,
        })
    }

    /// Returns the rows in this page.
    pub fn rows(&self) -> &[EntryRow] {
        &self.rows
    }

    /// Returns the snapshot index interval and invalidation state.
    pub const fn cursor(&self) -> PageCursor {
        self.cursor
    }

    /// Returns the identifier stability guarantee declared for this directory.
    pub const fn id_stability(&self) -> EntryIdStability {
        self.id_stability
    }
}

/// Sole directory enumeration contract exposed by `winds-core`.
///
/// Implementations return bounded pages only; an API returning a whole
/// directory in one call is forbidden by the architecture red line.
pub trait DirectoryEnumerator {
    /// Returns one bounded page described by `request`.
    fn list_page(&self, request: &PageRequest) -> Result<PageResponse, ListingError>;
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{DirTarget, EntryId, FileEntry, PageResponse};

    #[test]
    fn logical_types_cannot_be_used_as_paths() {
        trait RejectPathLike {}
        impl<T: AsRef<Path>> RejectPathLike for T {}

        // Adding `impl AsRef<Path>` for any of these local types now conflicts
        // with the blanket impl, keeping path-like usage out of the contract.
        impl RejectPathLike for EntryId {}
        impl RejectPathLike for DirTarget {}
        impl RejectPathLike for FileEntry {}
        impl RejectPathLike for PageResponse {}

        fn assert_path_free<T: RejectPathLike>() {}
        assert_path_free::<EntryId>();
        assert_path_free::<DirTarget>();
        assert_path_free::<FileEntry>();
        assert_path_free::<PageResponse>();
    }
}
