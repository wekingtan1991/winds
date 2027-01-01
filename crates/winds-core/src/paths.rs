//! Path parsing, normalization, and validation owned by `winds-core`.
//!
//! Absolute roots are registered once during backend bootstrap. Callers across
//! the view boundary supply only logical identifiers or relative fragments; all
//! path assembly uses `std::path::Path` and `PathBuf` inside this module.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::contract::{DirTarget, EntryId, EntryIdKind};
use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

pub use crate::contract::{PlaceholderState, RootId};

/// Number of leading components forming an absolute root.
#[cfg(windows)]
const ROOT_COMPONENTS: usize = 2;
/// Number of leading components forming an absolute root.
#[cfg(not(windows))]
const ROOT_COMPONENTS: usize = 1;

/// Errors produced while resolving or validating a path.
#[derive(Debug, Error)]
pub enum PathsError {
    /// The path escapes its root or contains a forbidden traversal segment.
    #[error("path escapes its root")]
    OutOfBounds {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The drive letter is invalid.
    #[error("invalid drive letter")]
    InvalidDrive {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The UNC path is malformed.
    #[error("invalid UNC path")]
    InvalidUnc {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The path refers to a placeholder or reparse point that is not permitted.
    #[error("placeholder or reparse point is not permitted")]
    ReparsePoint {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The logical root identifier has not been registered.
    #[error("unknown root identifier")]
    UnknownRoot {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The logical entry identifier is malformed or cannot be represented.
    #[error("invalid entry identifier")]
    InvalidEntryId {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The address-bar text is not a usable absolute path.
    #[error("invalid address input")]
    InvalidAddress {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// A new entry name violates the Windows naming rules (reserved device
    /// name, trailing dots or spaces, forbidden characters, or length limit).
    #[error("entry name violates Windows naming rules")]
    InvalidEntryName {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
}

impl UserFacingError for PathsError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::OutOfBounds { .. } => MessageKey::PATHS_OUT_OF_BOUNDS,
            Self::InvalidDrive { .. } => MessageKey::PATHS_INVALID_DRIVE,
            Self::InvalidUnc { .. } => MessageKey::PATHS_INVALID_UNC,
            Self::ReparsePoint { .. } => MessageKey::PATHS_REPARSE_POINT,
            Self::UnknownRoot { .. } => MessageKey::PATHS_UNKNOWN_ROOT,
            Self::InvalidEntryId { .. } => MessageKey::PATHS_INVALID_ENTRY_ID,
            Self::InvalidAddress { .. } => MessageKey::PATHS_INVALID_ADDRESS,
            Self::InvalidEntryName { .. } => MessageKey::PATHS_INVALID_ENTRY_NAME,
        }
    }
}

impl DiagnosedError for PathsError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::OutOfBounds { context }
            | Self::InvalidDrive { context }
            | Self::InvalidUnc { context }
            | Self::ReparsePoint { context }
            | Self::UnknownRoot { context }
            | Self::InvalidEntryId { context }
            | Self::InvalidAddress { context }
            | Self::InvalidEntryName { context } => context,
        }
    }
}

fn out_of_bounds(operation: &'static str, path: &Path) -> PathsError {
    PathsError::OutOfBounds {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn invalid_drive(operation: &'static str, path: &Path) -> PathsError {
    PathsError::InvalidDrive {
        context: DiagnosticContext::with_path(operation, path),
    }
}

#[cfg(windows)]
fn invalid_unc(operation: &'static str, path: &Path) -> PathsError {
    PathsError::InvalidUnc {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn unknown_root(operation: &'static str, path: &Path) -> PathsError {
    PathsError::UnknownRoot {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn invalid_entry_id(operation: &'static str, path: &Path) -> PathsError {
    PathsError::InvalidEntryId {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn invalid_address(operation: &'static str, text: &str) -> PathsError {
    PathsError::InvalidAddress {
        context: DiagnosticContext::with_path(operation, text),
    }
}

fn contains_nul(value: &OsStr) -> bool {
    value.to_string_lossy().contains('\0')
}

fn validate_name(name: &OsStr, operation: &'static str, path: &Path) -> Result<(), PathsError> {
    if name.is_empty() || contains_nul(name) {
        return Err(out_of_bounds(operation, path));
    }
    Ok(())
}

#[cfg(windows)]
fn valid_unc_component(value: &OsStr) -> bool {
    let text = value.to_string_lossy();
    !text.is_empty()
        && text != "."
        && text != ".."
        && !text.chars().any(|ch| {
            matches!(
                ch,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
            )
        })
}

#[cfg(windows)]
fn looks_like_unc(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\")
}

/// Classification of an absolute path root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootKind {
    /// Windows drive root such as `C:\`; the letter is normalized to uppercase.
    Drive {
        /// Uppercase ASCII drive letter.
        letter: char,
    },
    /// UNC root such as `\\文件服务器\共享目录\`.
    Unc {
        /// Server or host name.
        server: String,
        /// Shared folder name.
        share: String,
    },
    /// POSIX root `/`, produced only on non-Windows hosts.
    Posix,
}

impl RootKind {
    /// Returns the normalized drive letter for drive roots, or `None` otherwise.
    pub fn drive_letter(&self) -> Option<char> {
        match self {
            Self::Drive { letter } => Some(*letter),
            Self::Unc { .. } | Self::Posix => None,
        }
    }

    /// Returns the server and share names for UNC roots, or `None` otherwise.
    pub fn unc(&self) -> Option<(&str, &str)> {
        match self {
            Self::Unc { server, share } => Some((server, share)),
            Self::Drive { .. } | Self::Posix => None,
        }
    }
}

/// Normalized absolute root retained inside the path engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRoot {
    kind: RootKind,
    path: PathBuf,
}

impl PathRoot {
    /// Returns the parsed root classification.
    pub fn kind(&self) -> &RootKind {
        &self.kind
    }

    /// Returns the absolute root path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the normalized drive letter when this root is a drive.
    pub fn drive_letter(&self) -> Option<char> {
        self.kind.drive_letter()
    }

    /// Returns the server and share names when this root is a UNC share.
    pub fn unc(&self) -> Option<(&str, &str)> {
        self.kind.unc()
    }

    fn same_root(&self, other: &Self) -> bool {
        let kind_matches = match (&self.kind, &other.kind) {
            // UNC server and share names compare case-insensitively like
            // the rest of the Windows path; only the variant matters here,
            // the case-insensitive path check below settles the text.
            (RootKind::Unc { .. }, RootKind::Unc { .. }) => true,
            (left, right) => left == right,
        };
        kind_matches && paths_equal_ci(&self.path, &other.path)
    }
}

/// Windows path semantics compare case-insensitively; POSIX stays exact.
/// Comparisons fold to lowercase on Windows and keep the original text in
/// displays and entry ids untouched.
#[cfg(windows)]
fn paths_equal_ci(left: &Path, right: &Path) -> bool {
    let mut right_parts = right.components();
    for left_part in left.components() {
        match right_parts.next() {
            Some(right_part) => {
                if !components_match_ci(&left_part, &right_part) {
                    return false;
                }
            }
            None => return false,
        }
    }
    right_parts.next().is_none()
}

#[cfg(not(windows))]
fn paths_equal_ci(left: &Path, right: &Path) -> bool {
    left == right
}

/// True when `prefix` matches the leading components of `full` under the
/// same case rules as [`paths_equal_ci`].
#[cfg(windows)]
fn is_case_insensitive_prefix(prefix: &Path, full: &Path) -> bool {
    let mut prefix_parts = prefix.components();
    for full_part in full.components() {
        match prefix_parts.next() {
            None => return true,
            Some(prefix_part) => {
                if !components_match_ci(&prefix_part, &full_part) {
                    return false;
                }
            }
        }
    }
    prefix_parts.next().is_none()
}

#[cfg(not(windows))]
fn is_case_insensitive_prefix(prefix: &Path, full: &Path) -> bool {
    full.starts_with(prefix)
}

// Only the Windows helpers fold case, so this exists on Windows alone; the
// non-Windows fallbacks compare paths exactly and never call it.
#[cfg(windows)]
fn components_match_ci(left: &Component, right: &Component) -> bool {
    left.as_os_str().to_string_lossy().to_lowercase()
        == right.as_os_str().to_string_lossy().to_lowercase()
}

/// Strips a case-insensitive `base` prefix from `full`, returning the
/// remaining components. `None` when `base` does not case-insensitively
/// match the leading components of `full`.
#[cfg(windows)]
fn strip_prefix_ci(base: &Path, full: &Path) -> Option<PathBuf> {
    let mut base_parts = base.components();
    let mut remainder = PathBuf::new();
    for full_part in full.components() {
        match base_parts.next() {
            None => remainder.push(full_part.as_os_str()),
            Some(base_part) => {
                if !components_match_ci(&base_part, &full_part) {
                    return None;
                }
            }
        }
    }
    if base_parts.next().is_some() {
        return None;
    }
    Some(remainder)
}

#[cfg(not(windows))]
fn strip_prefix_ci(base: &Path, full: &Path) -> Option<PathBuf> {
    full.strip_prefix(base).ok().map(Path::to_path_buf)
}

/// A normalized absolute path together with its registered root and relative path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPath {
    root_id: RootId,
    root_kind: RootKind,
    absolute: PathBuf,
    relative: PathBuf,
}

impl ResolvedPath {
    /// Returns the logical identifier of the registered root.
    pub fn root_id(&self) -> &RootId {
        &self.root_id
    }

    /// Returns the classification of the registered root.
    pub fn root_kind(&self) -> &RootKind {
        &self.root_kind
    }

    /// Returns the normalized internal absolute path.
    pub fn absolute(&self) -> &Path {
        &self.absolute
    }

    /// Returns the path relative to the registered root.
    pub fn relative(&self) -> &Path {
        &self.relative
    }

    /// Returns the extension of the resolved entry, without the leading dot.
    pub fn extension(&self) -> Option<&OsStr> {
        extension(&self.absolute)
    }
}

/// One navigable breadcrumb step of an [`AddressLocation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationSegment {
    label: String,
    target: DirTarget,
    display: String,
}

impl LocationSegment {
    /// Display label of the step, which is the anchor or folder name.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Logical directory target reached by selecting this step.
    pub fn target(&self) -> &DirTarget {
        &self.target
    }

    /// Normalized absolute path text of this step; display only.
    pub fn display(&self) -> &str {
        &self.display
    }
}

/// A navigable directory resolved from address-bar text or a logical target.
///
/// `display` and the segment labels are display text only; navigation and
/// history state refer to the logical [`DirTarget`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressLocation {
    target: DirTarget,
    display: String,
    segments: Vec<LocationSegment>,
}

impl AddressLocation {
    /// Returns the logical target of the current directory.
    pub fn target(&self) -> &DirTarget {
        &self.target
    }

    /// Returns the normalized absolute path text shown in the address bar.
    pub fn display(&self) -> &str {
        &self.display
    }

    /// Returns the breadcrumb steps from the anchor root down to this location.
    pub fn segments(&self) -> &[LocationSegment] {
        &self.segments
    }

    /// Returns the ancestor location represented by breadcrumb step `index`.
    pub fn segment_location(&self, index: usize) -> Option<Self> {
        let segment = self.segments.get(index)?;
        Some(Self {
            target: segment.target.clone(),
            display: segment.display.clone(),
            segments: self.segments[..=index].to_vec(),
        })
    }
}

/// Interface slot for the platform-specific placeholder probe.
///
/// The probe must classify an entry without hydrating it. Platform-specific
/// filesystem attributes are supplied by the host capability implementation.
pub trait PlaceholderProbe {
    /// Classifies `path` without triggering an on-demand download.
    fn classify(&self, path: &Path) -> Result<PlaceholderState, PathsError>;
}

/// Intent carried by a port operation when resolving a logical target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathIntent {
    /// Locate a directory for enumeration or watching.
    LocateDirectory,
    /// Read or open an entry; on-demand placeholders are permitted.
    ReadEntry,
    /// Write, rename, or delete an entry; on-demand placeholders are refused.
    ModifyEntry,
}

/// Registry of absolute roots and the sole authority for logical-to-path resolution.
#[derive(Default)]
pub struct PathEngine {
    roots: Vec<(RootId, PathRoot)>,
    probe: Option<Box<dyn PlaceholderProbe + Send + Sync>>,
}

impl PathEngine {
    /// Creates an engine with no registered roots and no placeholder probe.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a validated absolute root, returning its logical identifier.
    ///
    /// Registering the same root twice is idempotent and returns the original
    /// identifier. Paths are compared case-insensitively on Windows, so
    /// drive-letter and tail-segment variants (including UNC server and
    /// share names) collapse onto the first registration.
    pub fn register_root(&mut self, absolute: impl Into<PathBuf>) -> Result<RootId, PathsError> {
        let absolute = absolute.into();
        let root = parse_root(&absolute)?;
        if let Some((existing_id, _)) = self
            .roots
            .iter()
            .find(|(_, existing)| existing.same_root(&root))
        {
            return Ok(existing_id.clone());
        }
        let id = RootId(format!("root-{}", self.roots.len() + 1));
        self.roots.push((id.clone(), root));
        Ok(id)
    }

    /// Returns all registered roots in registration order.
    pub fn roots(&self) -> &[(RootId, PathRoot)] {
        &self.roots
    }

    /// Attaches the platform-specific placeholder probe.
    pub fn set_placeholder_probe(&mut self, probe: Box<dyn PlaceholderProbe + Send + Sync>) {
        self.probe = Some(probe);
    }

    /// Creates an opaque logical entry identifier for a root-relative fragment.
    pub fn make_entry_id(
        &self,
        root: &RootId,
        relative: impl AsRef<Path>,
    ) -> Result<EntryId, PathsError> {
        let relative = relative.as_ref();
        let normalized = normalize_fragment("make_entry_id", relative)?;
        if !self.roots.iter().any(|(id, _)| id == root) {
            return Err(unknown_root("make_entry_id", relative));
        }
        let text = normalized
            .to_str()
            .ok_or_else(|| invalid_entry_id("make_entry_id", relative))?;
        Ok(EntryId::from_token(
            format!("{}:{}:{}", root.0.len(), root.0, text),
            EntryIdKind::PathDerived,
        ))
    }

    /// Resolves a logical entry identifier against a registered root and intent.
    pub fn resolve_entry(
        &self,
        id: &EntryId,
        intent: PathIntent,
    ) -> Result<ResolvedPath, PathsError> {
        let (root_id, relative) = decode_entry_id(id)?;
        self.resolve(&root_id, relative, intent)
    }

    /// Resolves a declared watch/selection target through its logical identifier.
    pub fn resolve_dir_target(
        &self,
        target: &DirTarget,
        intent: PathIntent,
    ) -> Result<ResolvedPath, PathsError> {
        self.resolve_entry(target.entry_id(), intent)
    }

    /// Resolves a relative fragment under a registered root and validates the intent.
    pub fn resolve(
        &self,
        root: &RootId,
        relative: impl AsRef<Path>,
        intent: PathIntent,
    ) -> Result<ResolvedPath, PathsError> {
        let relative = relative.as_ref();
        let (root_id, registered) = self
            .roots
            .iter()
            .find(|(id, _)| id == root)
            .ok_or_else(|| unknown_root("resolve", relative))?;
        let normalized_relative = normalize_fragment("resolve", relative)?;
        let absolute = registered.path.join(&normalized_relative);
        let state = match &self.probe {
            Some(probe) => probe.classify(&absolute)?,
            None => PlaceholderState::Local,
        };
        if intent == PathIntent::ModifyEntry
            && matches!(
                state,
                PlaceholderState::OnDemand | PlaceholderState::Undetermined
            )
        {
            return Err(PathsError::ReparsePoint {
                context: DiagnosticContext::with_path("resolve", &absolute),
            });
        }
        Ok(ResolvedPath {
            root_id: root_id.clone(),
            root_kind: registered.kind.clone(),
            absolute,
            relative: normalized_relative,
        })
    }

    /// Describes a registered logical target as display text and breadcrumb trail.
    ///
    /// The trail starts at the anchor root that owns the target, so a target
    /// below a registered directory root shows that directory as its first step.
    pub fn describe_location(&self, target: &DirTarget) -> Result<AddressLocation, PathsError> {
        let resolved = self.resolve_dir_target(target, PathIntent::LocateDirectory)?;
        self.describe_resolved(&resolved)
    }

    /// Describes a path already resolved against a registered root.
    pub(crate) fn describe_resolved(
        &self,
        resolved: &ResolvedPath,
    ) -> Result<AddressLocation, PathsError> {
        let (_, root) = self
            .roots
            .iter()
            .find(|(id, _)| id == resolved.root_id())
            .ok_or_else(|| unknown_root("describe_location", resolved.absolute()))?;
        self.location_at(resolved.root_id(), root.path(), resolved.relative())
    }

    /// Describes a child directory of `parent` by a single entry name.
    ///
    /// Path construction stays in `winds-core`: callers supply only a logical
    /// parent target and an entry name from an enumeration response. Separators,
    /// absolute paths, `.` and `..` are rejected.
    pub fn child_location(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<AddressLocation, PathsError> {
        let resolved = self.resolve_dir_target(parent, PathIntent::LocateDirectory)?;
        let child = Path::new(name);
        let mut components = child.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(segment)), None) => {
                validate_name(segment, "child_location", child)?;
            }
            _ => return Err(out_of_bounds("child_location", child)),
        }
        let (_, root) = self
            .roots
            .iter()
            .find(|(id, _)| id == resolved.root_id())
            .ok_or_else(|| unknown_root("child_location", resolved.absolute()))?;
        let mut relative = resolved.relative().to_path_buf();
        relative.push(child);
        self.location_at(resolved.root_id(), root.path(), &relative)
    }

    /// Creates the path-derived entry target of a child entry of `parent`.
    ///
    /// Snapshot-issued entry identifiers encode filesystem identity and the
    /// path engine cannot resolve them; entry-targeting operations bridge
    /// through this method with a logical parent target and an entry name, so
    /// callers still never assemble paths.
    pub fn child_entry_target(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<DirTarget, PathsError> {
        let resolved = self.resolve_dir_target(parent, PathIntent::LocateDirectory)?;
        let child = Path::new(name);
        let mut components = child.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(segment)), None) => {
                validate_name(segment, "child_entry_target", child)?;
            }
            _ => return Err(out_of_bounds("child_entry_target", child)),
        }
        let child_relative = resolved.relative().join(child);
        Ok(DirTarget::new(
            self.make_entry_id(resolved.root_id(), &child_relative)?,
        ))
    }

    /// Resolves address-bar text into a navigable location.
    ///
    /// Text inside an already registered root anchors at the longest
    /// matching root (case-insensitively on Windows); any other absolute
    /// path registers its volume root (drive or UNC share) as the anchor
    /// and resolves relative to it. Display text keeps the case the user
    /// typed; only the anchor carries the registered spelling.
    pub fn resolve_address(
        &mut self,
        input: &str,
        home: &Path,
    ) -> Result<AddressLocation, PathsError> {
        let absolute = parse_address_text(input, home)?;
        let (root_id, anchor) = match self.match_registered_root(&absolute) {
            Some((root_id, anchor)) => (root_id.clone(), anchor.to_path_buf()),
            None => {
                let volume: PathBuf = absolute.components().take(ROOT_COMPONENTS).collect();
                let root_id = self.register_root(&volume)?;
                let anchor = self
                    .roots
                    .iter()
                    .find(|(id, _)| id == &root_id)
                    .map(|(_, root)| root.path().to_path_buf())
                    .ok_or_else(|| unknown_root("resolve_address", &volume))?;
                (root_id, anchor)
            }
        };
        let relative = strip_prefix_ci(&anchor, &absolute)
            .ok_or_else(|| unknown_root("resolve_address", &absolute))?;
        self.location_at(&root_id, &anchor, &relative)
    }

    fn match_registered_root(&self, absolute: &Path) -> Option<(&RootId, &Path)> {
        self.roots
            .iter()
            .filter(|(_, root)| is_case_insensitive_prefix(root.path(), absolute))
            .max_by_key(|(_, root)| root.path().as_os_str().len())
            .map(|(id, root)| (id, root.path()))
    }

    fn location_at(
        &self,
        root_id: &RootId,
        anchor: &Path,
        relative: &Path,
    ) -> Result<AddressLocation, PathsError> {
        let anchor_display = anchor.to_string_lossy().into_owned();
        let mut segments = vec![LocationSegment {
            label: anchor_label(anchor),
            target: DirTarget::new(self.make_entry_id(root_id, "")?),
            display: anchor_display,
        }];
        let mut cumulative = PathBuf::new();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(out_of_bounds("location_at", relative));
            };
            cumulative.push(name);
            segments.push(LocationSegment {
                label: name.to_string_lossy().into_owned(),
                target: DirTarget::new(self.make_entry_id(root_id, &cumulative)?),
                display: anchor.join(&cumulative).to_string_lossy().into_owned(),
            });
        }
        let Some(last) = segments.last() else {
            return Err(out_of_bounds("location_at", relative));
        };
        Ok(AddressLocation {
            target: last.target.clone(),
            display: last.display.clone(),
            segments,
        })
    }
}

/// Display label of an anchor root: the volume label for volume roots, or
/// the final directory name for directory roots.
fn anchor_label(anchor: &Path) -> String {
    if anchor.components().count() == ROOT_COMPONENTS {
        #[cfg(windows)]
        if let Some(Component::Prefix(prefix)) = anchor.components().next() {
            use std::path::Prefix;
            match prefix.kind() {
                Prefix::Disk(letter) => {
                    return format!("{}:", char::from(letter).to_ascii_uppercase());
                }
                Prefix::UNC(server, share) => {
                    return format!(
                        r"\\{}\{}",
                        server.to_string_lossy(),
                        share.to_string_lossy()
                    );
                }
                _ => {}
            }
        }
    }
    anchor
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| anchor.to_string_lossy().into_owned())
}

fn decode_entry_id(id: &EntryId) -> Result<(RootId, PathBuf), PathsError> {
    let token = id.token();
    let raw = Path::new(token);
    let reject = || invalid_entry_id("decode_entry_id", raw);
    let (length_text, rest) = token.split_once(':').ok_or_else(reject)?;
    let length: usize = length_text.parse().map_err(|_| reject())?;
    if rest.len() <= length {
        return Err(reject());
    }
    let Some(tail) = rest.get(length..) else {
        return Err(reject());
    };
    let Some(relative) = tail.strip_prefix(':') else {
        return Err(reject());
    };
    let root = &rest[..length];
    if root.is_empty() {
        return Err(reject());
    }
    Ok((RootId(root.to_owned()), PathBuf::from(relative)))
}

/// Parses raw address-bar text into a normalized absolute path.
///
/// A matched pair of double quotes around the whole input is stripped, a
/// leading `~` or `~\` expands to `home`, and repeated separators collapse
/// into one while the leading UNC pair stays. Windows drive and UNC forms are
/// accepted, including a bare `D:` for a drive root. Empty, relative,
/// unpaired-quote and `~name` forms are rejected with
/// [`PathsError::InvalidAddress`]; malformed UNC shares and escaping `..`
/// fragments keep their dedicated errors.
pub fn parse_address_text(input: &str, home: &Path) -> Result<PathBuf, PathsError> {
    const OPERATION: &str = "parse_address_text";
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(invalid_address(OPERATION, input));
    }
    let unquoted =
        strip_wrapping_quotes(trimmed).ok_or_else(|| invalid_address(OPERATION, trimmed))?;
    let text = unquoted.trim();
    if text.is_empty() || text.contains('\0') || text.contains('"') {
        return Err(invalid_address(OPERATION, text));
    }
    let candidate = expand_home(text, home).ok_or_else(|| invalid_address(OPERATION, text))?;
    #[cfg(windows)]
    {
        parse_windows_address(&candidate, text)
    }
    #[cfg(not(windows))]
    {
        if !candidate.is_absolute() {
            return Err(invalid_address(OPERATION, text));
        }
        Ok(parse_root(&candidate)?.path)
    }
}

fn strip_wrapping_quotes(text: &str) -> Option<&str> {
    if let Some(inner) = text.strip_prefix('"') {
        return inner.strip_suffix('"').filter(|inner| !inner.contains('"'));
    }
    if text.contains('"') {
        return None;
    }
    Some(text)
}

fn expand_home(text: &str, home: &Path) -> Option<PathBuf> {
    if text == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = text.strip_prefix("~\\").or_else(|| text.strip_prefix("~/")) {
        return Some(if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        });
    }
    if text.starts_with('~') {
        return None;
    }
    Some(PathBuf::from(text))
}

#[cfg(windows)]
fn parse_windows_address(candidate: &Path, raw: &str) -> Result<PathBuf, PathsError> {
    const OPERATION: &str = "parse_address_text";
    let text = candidate
        .to_str()
        .ok_or_else(|| invalid_address(OPERATION, raw))?;
    let collapsed = collapse_windows_separators(text);
    let bytes = collapsed.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let is_unc = collapsed.starts_with(r"\\");
    if !has_drive && !is_unc {
        return Err(invalid_address(OPERATION, raw));
    }
    let normalized = if bytes.len() == 2 {
        format!("{}:\\", char::from(bytes[0]).to_ascii_uppercase())
    } else if has_drive {
        let mut upper = collapsed.clone();
        let letter = char::from(bytes[0]).to_ascii_uppercase().to_string();
        upper.replace_range(0..1, &letter);
        upper
    } else {
        collapsed
    };
    Ok(parse_root(&normalized)?.path)
}

#[cfg(windows)]
fn collapse_windows_separators(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut leading = 0usize;
    while matches!(chars.peek(), Some('\\') | Some('/')) {
        chars.next();
        leading += 1;
    }
    match leading {
        0 => {}
        1 => out.push('\\'),
        _ => out.push_str(r"\\"),
    }
    let mut previous_was_separator = leading > 0;
    for ch in chars {
        if ch == '\\' || ch == '/' {
            if !previous_was_separator {
                out.push('\\');
            }
            previous_was_separator = true;
        } else {
            out.push(ch);
            previous_was_separator = false;
        }
    }
    out
}

/// Parses an absolute base path, returning its root classification and normalized path.
///
/// The returned path is the full normalized absolute path, such as
/// `C:\Winds\目录` or `\\文件服务器\共享目录\中文`, not just the volume prefix.
#[cfg(windows)]
pub fn parse_root(path: impl AsRef<Path>) -> Result<PathRoot, PathsError> {
    use std::path::Prefix;

    let input = path.as_ref();
    const OPERATION: &str = "parse_root";
    let mut components = input.components();
    let prefix = match components.next() {
        Some(Component::Prefix(prefix)) => prefix.kind(),
        _ => {
            return Err(if looks_like_unc(input) {
                invalid_unc(OPERATION, input)
            } else {
                invalid_drive(OPERATION, input)
            });
        }
    };
    let has_root_dir = matches!(components.next(), Some(Component::RootDir));
    let kind = match prefix {
        Prefix::Disk(letter) if letter.is_ascii_alphabetic() && has_root_dir => RootKind::Drive {
            letter: char::from(letter.to_ascii_uppercase()),
        },
        Prefix::UNC(server, share)
            if has_root_dir && valid_unc_component(server) && valid_unc_component(share) =>
        {
            RootKind::Unc {
                server: server.to_string_lossy().into_owned(),
                share: share.to_string_lossy().into_owned(),
            }
        }
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return Err(invalid_unc(OPERATION, input)),
        _ => return Err(invalid_drive(OPERATION, input)),
    };
    let volume: PathBuf = match &kind {
        RootKind::Drive { letter } => PathBuf::from(format!("{letter}:\\")),
        _ => input.components().take(ROOT_COMPONENTS).collect(),
    };
    let path = normalize_tail(OPERATION, input, &volume)?;
    Ok(PathRoot { kind, path })
}

/// Parses an absolute POSIX base path on non-Windows hosts.
#[cfg(not(windows))]
pub fn parse_root(path: impl AsRef<Path>) -> Result<PathRoot, PathsError> {
    let input = path.as_ref();
    if !matches!(input.components().next(), Some(Component::RootDir)) {
        return Err(invalid_drive("parse_root", input));
    }
    let volume: PathBuf = input.components().take(ROOT_COMPONENTS).collect();
    let path = normalize_tail("parse_root", input, &volume)?;
    Ok(PathRoot {
        kind: RootKind::Posix,
        path,
    })
}

fn normalize_fragment(operation: &'static str, relative: &Path) -> Result<PathBuf, PathsError> {
    let mut stack: Vec<OsString> = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => {
                validate_name(name, operation, relative)?;
                stack.push(name.to_os_string());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(out_of_bounds(operation, relative));
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(out_of_bounds(operation, relative));
            }
        }
    }
    let mut result = PathBuf::new();
    for name in stack {
        result.push(name);
    }
    Ok(result)
}

fn normalize_tail(
    operation: &'static str,
    path: &Path,
    volume: &Path,
) -> Result<PathBuf, PathsError> {
    let mut stack: Vec<OsString> = Vec::new();
    for component in path.components().skip(ROOT_COMPONENTS) {
        match component {
            Component::Normal(name) => {
                validate_name(name, operation, path)?;
                stack.push(name.to_os_string());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(out_of_bounds(operation, path));
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(out_of_bounds(operation, path));
            }
        }
    }
    let mut result = volume.to_path_buf();
    for name in stack {
        result.push(name);
    }
    Ok(result)
}

/// Normalizes a relative fragment lexically, rejecting rooted or escaping input.
pub fn normalize_relative(relative: impl AsRef<Path>) -> Result<PathBuf, PathsError> {
    normalize_fragment("normalize_relative", relative.as_ref())
}

/// Normalizes an absolute drive or UNC path lexically without touching the filesystem.
pub fn normalize(path: impl AsRef<Path>) -> Result<PathBuf, PathsError> {
    Ok(parse_root(path)?.path)
}

/// Joins a relative fragment onto `base` using `PathBuf` and normalizes the result.
pub fn join(base: impl AsRef<Path>, relative: impl AsRef<Path>) -> Result<PathBuf, PathsError> {
    let base = normalize(base)?;
    let relative = normalize_relative(relative)?;
    Ok(base.join(relative))
}

/// Returns the extension of `path` without the leading dot.
pub fn extension(path: &Path) -> Option<&OsStr> {
    path.extension()
}

/// Returns the normalized drive letter, or `None` for a UNC or POSIX root.
pub fn drive_letter(path: &Path) -> Result<Option<char>, PathsError> {
    Ok(parse_root(path)?.kind.drive_letter())
}

/// Returns the `(server, share)` pair, or `None` for a drive or POSIX root.
pub fn unc_parts(path: &Path) -> Result<Option<(String, String)>, PathsError> {
    Ok(parse_root(path)?
        .kind
        .unc()
        .map(|(server, share)| (server.to_owned(), share.to_owned())))
}

/// Maximum UTF-16 code units of a single path component on NTFS volumes.
pub const MAX_ENTRY_NAME_UNITS: usize = 255;

/// Windows-reserved DOS device names that cannot act as file or folder names.
///
/// The classic set follows the Win32 naming rules: the name before the first
/// extension separator is compared case-insensitively, so `CON.txt` is
/// reserved while `concourse.txt` is a regular name.
const RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Validates a name the user wants to give to a new or renamed entry.
///
/// The rules follow native Windows semantics: reserved device names (with or
/// without an extension), trailing dots and spaces, forbidden characters,
/// control characters, and components beyond
/// [`MAX_ENTRY_NAME_UNITS`] are rejected. Leading dots and spaces stay valid,
/// matching the shell. Create and rename call sites must run this check
/// before touching the filesystem.
pub fn validate_new_entry_name(name: &OsStr) -> Result<(), PathsError> {
    const OPERATION: &str = "validate_new_entry_name";
    let invalid = || PathsError::InvalidEntryName {
        context: DiagnosticContext::with_path(OPERATION, Path::new(name)),
    };
    let text = name.to_str().ok_or_else(invalid)?;
    if text.is_empty() {
        return Err(invalid());
    }
    if text.chars().any(|ch| {
        (ch as u32) < 0x20 || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }) {
        return Err(invalid());
    }
    if text.encode_utf16().count() > MAX_ENTRY_NAME_UNITS {
        return Err(invalid());
    }
    if text.trim_end_matches(['.', ' ']).len() != text.len() {
        return Err(invalid());
    }
    // The device-name rule applies to the base before the first extension
    // separator; trailing spaces inside that base are ignored by NT as well.
    let base = text.split('.').next().unwrap_or(text);
    let base = base.trim_end_matches([' ', '.']);
    if RESERVED_DEVICE_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(base))
    {
        return Err(invalid());
    }
    Ok(())
}

/// Converts a normalized absolute path into the extended-length form used by
/// internal filesystem calls (`\\?\C:\...` or `\\?\UNC\server\share\...`).
///
/// Display text, registered roots and entry identifiers never carry the
/// prefix; only filesystem call sites apply this conversion, which makes
/// paths beyond the classic MAX_PATH budget work regardless of the
/// deployment `LongPathsEnabled` policy. Already-verbatim input is kept,
/// trailing separators are dropped except on the bare drive root, and
/// anything that is not a drive or UNC form passes through unchanged.
#[cfg(windows)]
pub fn extended_io_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let prefixed: String = if text.starts_with(r"\\?\UNC\") || text.starts_with(r"\\?\") {
        text.into_owned()
    } else if let Some(rest) = text.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{text}")
    };
    trim_extended_trailing_separator(prefixed)
}

/// Passes paths through unchanged on hosts without the extended-length form.
#[cfg(not(windows))]
pub fn extended_io_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(windows)]
fn trim_extended_trailing_separator(mut text: String) -> PathBuf {
    while text.ends_with('\\') {
        let without = &text[..text.len() - 1];
        let bytes = without.as_bytes();
        // `\\?\C:` is the drive root without its separator; NT requires the
        // trailing backslash there, so it is the only form that keeps one.
        let is_bare_drive = without.len() == 6
            && bytes.starts_with(br"\\?\")
            && bytes[4].is_ascii_alphabetic()
            && bytes[5] == b':';
        if is_bare_drive {
            break;
        }
        text.pop();
    }
    PathBuf::from(text)
}

#[cfg(all(test, windows))]
mod tests {
    use std::path::Path;

    use super::{PathEngine, PathIntent, PathsError};
    use crate::contract::{EntryId, EntryIdKind};

    fn raw_id(token: &str) -> EntryId {
        EntryId::from_token(token.to_owned(), EntryIdKind::PathDerived)
    }

    #[test]
    fn decode_entry_id_rejects_malformed_tokens_and_unknown_roots() {
        let mut engine = PathEngine::new();
        engine
            .register_root(r"C:\winds-fixture")
            .expect("drive root is valid");

        assert!(matches!(
            engine.resolve_entry(&raw_id("broken-id"), PathIntent::ReadEntry),
            Err(PathsError::InvalidEntryId { .. })
        ));
        assert!(matches!(
            engine.resolve_entry(
                &raw_id("18446744073709551615:root-1:file.txt"),
                PathIntent::ReadEntry
            ),
            Err(PathsError::InvalidEntryId { .. })
        ));
        assert!(matches!(
            engine.resolve_entry(&raw_id("8:root-999:file.txt"), PathIntent::ReadEntry),
            Err(PathsError::UnknownRoot { .. })
        ));
    }

    #[test]
    fn path_derived_id_never_carries_the_registered_absolute_path() {
        let dir = tempfile::tempdir().expect("real temporary directory is available");
        let mut engine = PathEngine::new();
        let root_id = engine
            .register_root(dir.path())
            .expect("real root is valid");
        let relative = Path::new("资料").join("说明.txt");
        let id = engine
            .make_entry_id(&root_id, &relative)
            .expect("logical id is created");

        assert!(!id.token().contains(dir.path().to_string_lossy().as_ref()));
        assert_eq!(
            engine
                .resolve_entry(&id, PathIntent::ReadEntry)
                .expect("logical id resolves")
                .relative(),
            relative
        );
    }

    /// Flips the case of every ASCII letter so a real directory name gets
    /// a differently-cased spelling of the same path.
    #[cfg(windows)]
    fn flip_case(text: &str) -> String {
        text.chars()
            .map(|c| {
                if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect()
    }

    #[cfg(windows)]
    #[test]
    fn registering_the_same_root_with_different_tail_case_is_idempotent() {
        let dir = tempfile::tempdir().expect("real temporary directory is available");
        let name = dir
            .path()
            .file_name()
            .expect("temporary directory has a name")
            .to_string_lossy()
            .into_owned();
        let variant = dir
            .path()
            .parent()
            .expect("parent exists")
            .join(flip_case(&name));
        let mut engine = PathEngine::new();

        let first = engine
            .register_root(dir.path())
            .expect("real root is valid");
        let second = engine
            .register_root(&variant)
            .expect("case variant is valid");

        assert_eq!(
            first, second,
            "case variants collapse onto the first registration"
        );
        assert_eq!(engine.roots().len(), 1, "no duplicate root is stored");
    }

    #[cfg(windows)]
    #[test]
    fn an_address_with_different_tail_case_hits_the_registered_root() {
        let dir = tempfile::tempdir().expect("real temporary directory is available");
        let name = dir
            .path()
            .file_name()
            .expect("temporary directory has a name")
            .to_string_lossy()
            .into_owned();
        let variant = dir
            .path()
            .parent()
            .expect("parent exists")
            .join(flip_case(&name));
        let variant_text = variant.to_string_lossy().into_owned();
        let home = dir
            .path()
            .ancestors()
            .last()
            .expect("ancestor exists")
            .to_path_buf();
        let mut engine = PathEngine::new();
        engine.register_root(dir.path()).expect("root registers");

        let at_anchor = engine
            .resolve_address(&variant_text, &home)
            .expect("address resolves");
        assert_eq!(
            at_anchor.segments.len(),
            1,
            "the case variant anchors at the registered root, not a volume"
        );
        assert_eq!(
            at_anchor.segments[0].label, name,
            "the anchor keeps the registered spelling"
        );

        let below = engine
            .resolve_address(&format!("{variant_text}\\资料"), &home)
            .expect("sub address resolves");
        assert_eq!(below.segments.len(), 2);
        assert_eq!(
            below.segments[1].label, "资料",
            "typed case stays in the label"
        );
        assert_eq!(
            below.segments[1].display,
            format!("{}\\资料", dir.path().to_string_lossy()),
            "display joins the registered anchor with the typed tail"
        );
    }

    #[cfg(windows)]
    #[test]
    fn unc_roots_and_addresses_compare_case_insensitively() {
        let mut engine = PathEngine::new();

        // Fictitious share names; the real machine never hosts them.
        let first = engine
            .register_root(r"\\Server\Share") // secret-scan:allow (fictional)
            .expect("unc root is valid");
        let second = engine
            .register_root(r"\\server\share") // secret-scan:allow (fictional)
            .expect("case variant is valid");
        assert_eq!(first, second, "unc variants collapse onto one root");
        assert_eq!(engine.roots().len(), 1);

        let home = Path::new(r"C:\winds-fixture");
        let location = engine
            .resolve_address(r"\\SERVER\Share\资料", home) // secret-scan:allow (fictional)
            .expect("address resolves");
        assert_eq!(
            location.segments.len(),
            2,
            "the address anchors at the registered share instead of failing"
        );
        assert_eq!(
            location.segments[0].label,
            r"\\Server\Share", // secret-scan:allow (fictional)
            "the anchor keeps the registered share spelling"
        );
        assert_eq!(location.segments[1].label, "资料");
    }
}
