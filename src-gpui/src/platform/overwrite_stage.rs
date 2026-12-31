//! Session overwrite staging area (ADR-0004「覆盖暂存区」, ADR-0009).
//!
//! The capability interfaces live in `winds-core`; this host implementation
//! moves replaced occupants into a session directory under the instance's
//! local data root. The area is session-only: construction clears whatever a
//! previous session left behind, the capacity is bounded (100 entries or
//! 512 MiB, FIFO), and backups older than 30 days are dropped at the next
//! capacity check. Staging a folder occupant is refused: replacing a folder
//! has merge semantics that this ticket does not take on, so the replace
//! fails with a redacted conflict instead of guessing.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use winds_core::paths::extended_io_path;
use winds_core::undo::{
    NoReplaceRename, OverwriteStageSink, OverwriteStaging, StagedOverwrite, Transaction, UndoStep,
};

/// Maximum staged entries (ADR-0004「覆盖暂存区」).
const MAX_ENTRIES: usize = 100;
/// Maximum staged bytes across the area (ADR-0004「覆盖暂存区」).
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// Age after which an unrestored backup is dropped at the next capacity check.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Session-scoped overwrite staging area on the local disk.
///
/// Staging and rollback are real blocking IO; the operations port schedules
/// them on the background executor (ADR-0007), so the object is `Send + Sync`.
pub struct SessionOverwriteStage {
    root: PathBuf,
    max_entries: usize,
    max_total_bytes: u64,
    max_age: Duration,
    rename: Arc<dyn NoReplaceRename>,
    state: Mutex<StagingState>,
}

struct StagingState {
    next_id: u64,
    entries: Vec<StagedRecord>,
}

struct StagedRecord {
    token: String,
    bytes: u64,
    staged_at: SystemTime,
}

impl SessionOverwriteStage {
    /// Creates the staging area under `root`, clearing whatever a previous
    /// session left there (ADR-0004: the area never survives a restart). A
    /// leftover that resists clearing fails construction, so the host degrades
    /// to overwrite-without-undo instead of staging onto unknown stale files.
    pub fn new(root: PathBuf) -> io::Result<Self> {
        Self::with_limits(root, MAX_ENTRIES, MAX_TOTAL_BYTES, MAX_AGE)
    }

    /// Constructor with explicit limits; the tests shrink them so the capacity
    /// and age rules stay observable without huge fixtures.
    fn with_limits(
        root: PathBuf,
        max_entries: usize,
        max_total_bytes: u64,
        max_age: Duration,
    ) -> io::Result<Self> {
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)?;
        if fs::read_dir(&root)?.next().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::DirectoryNotEmpty,
                "a previous session's staging area resists clearing",
            ));
        }
        Ok(Self {
            root,
            max_entries,
            max_total_bytes,
            max_age,
            rename: super::rollback::no_replace_renamer(),
            state: Mutex::new(StagingState {
                next_id: 1,
                entries: Vec::new(),
            }),
        })
    }

    fn staged_path(&self, token: &str) -> PathBuf {
        self.root.join(token)
    }

    /// Enforces the ADR-0004 capacity: drops expired backups first, then the
    /// oldest ones until the area fits both limits again. Removal failures
    /// are ignored after the transient retries: a backup that still resists
    /// removal drops out of the bookkeeping while its file lingers until the
    /// next startup clear.
    ///
    /// The FIFO eviction may drop a backup whose overwrite step is still on
    /// the undo stack; undoing that step then skips its restore. This is the
    /// degraded outcome the ADR's eviction rule implies, never a replacement
    /// of an existing entry.
    fn enforce_capacity(&self, state: &mut StagingState) {
        let now = SystemTime::now();
        let mut expired_tokens = Vec::new();
        state.entries.retain(|record| {
            let keep = now
                .duration_since(record.staged_at)
                .map(|age| age < self.max_age)
                .unwrap_or(false);
            if !keep {
                expired_tokens.push(record.token.clone());
            }
            keep
        });
        for token in &expired_tokens {
            self.remove_backup(token);
        }
        while state.entries.len() > self.max_entries
            || state.entries.iter().map(|record| record.bytes).sum::<u64>() > self.max_total_bytes
        {
            let Some(oldest) = state.entries.first() else {
                break;
            };
            self.remove_backup(&oldest.token);
            state.entries.remove(0);
        }
    }

    /// Removes a staged backup, retrying the transient locks indexers and
    /// scanners hold on freshly written files. A missing file is already
    /// gone; other persistent failures leave the file for the next startup
    /// clear instead of blocking the caller.
    fn remove_backup(&self, token: &str) {
        const RETRY_DELAYS_MS: [u64; 3] = [50, 100, 200];
        let stored = self.staged_path(token);
        let mut attempts = 0;
        loop {
            match fs::remove_file(extended_io_path(&stored)) {
                Ok(()) => return,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return,
                Err(error)
                    if attempts < RETRY_DELAYS_MS.len()
                        && matches!(error.raw_os_error(), Some(5 | 32)) =>
                {
                    std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempts]));
                    attempts += 1;
                }
                Err(_) => return,
            }
        }
    }
}

impl OverwriteStageSink for SessionOverwriteStage {
    fn stage(&self, occupant: &Path) -> Result<StagedOverwrite, io::Error> {
        let metadata = fs::symlink_metadata(extended_io_path(occupant))?;
        if metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a folder occupant is not staged",
            ));
        }
        let token = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let token = format!("ovw-{:016x}", state.next_id);
            state.next_id += 1;
            token
        };
        let stored = self.staged_path(&token);
        move_entry_aside(occupant, &stored)?;
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.entries.push(StagedRecord {
                bytes: metadata.len(),
                staged_at: SystemTime::now(),
                token: token.clone(),
            });
            self.enforce_capacity(&mut state);
        }
        Ok(StagedOverwrite::new(token))
    }

    fn restore(&self, staged: &StagedOverwrite, target: &Path) -> Result<(), io::Error> {
        let stored = self.staged_path(staged.token());
        if fs::symlink_metadata(extended_io_path(&stored)).is_err() {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        if fs::symlink_metadata(extended_io_path(target)).is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        // The move never replaces: an occupant landing inside the pre-check
        // window surfaces as AlreadyExists instead of being silently
        // destroyed (ADR-0004「还原语义」).
        rename_aside_no_replace(self.rename.as_ref(), &stored, target)?;
        self.forget(staged);
        Ok(())
    }

    fn discard(&self, staged: &StagedOverwrite) {
        self.remove_backup(staged.token());
        self.forget(staged);
    }
}

/// Moves without replacing through the host no-replace rename capability,
/// retrying the transient locks a freshly written file hits from indexers and
/// scanners. An `AlreadyExists` failure is final: the occupant that appeared
/// in the window wins, never gets overwritten.
fn rename_aside_no_replace(rename: &dyn NoReplaceRename, from: &Path, to: &Path) -> io::Result<()> {
    const RETRY_DELAYS_MS: [u64; 3] = [50, 100, 200];
    let mut attempts = 0;
    loop {
        match rename.rename_no_replace(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error),
            Err(error)
                if attempts < RETRY_DELAYS_MS.len()
                    && matches!(error.raw_os_error(), Some(5 | 32)) =>
            {
                std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempts]));
                attempts += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

impl SessionOverwriteStage {
    /// Drops the bookkeeping record of a token; the staged file itself is
    /// the caller's business.
    fn forget(&self, staged: &StagedOverwrite) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let token = staged.token().to_owned();
        state.entries.retain(|record| record.token != token);
    }
}

/// Newtype handing the shared staging area to the undo scope: `Arc<T>` is a
/// foreign type, so the releasable slot must be a local wrapper around it.
pub struct SessionOverwriteStageSlot(pub Arc<SessionOverwriteStage>);

impl OverwriteStaging for SessionOverwriteStageSlot {
    fn release(&mut self, transaction: &Transaction) {
        release_steps(&self.0, transaction);
    }
}

/// The backups of a transaction become unreachable once its step leaves the
/// undo stack: discard them so the session area cannot leak (ADR-0004).
fn release_steps(area: &SessionOverwriteStage, transaction: &Transaction) {
    for step in transaction.steps() {
        if let UndoStep::Overwrote { staged, .. } = step {
            OverwriteStageSink::discard(area, staged);
        }
    }
}

/// Moves a file from `from` to `to`, degrading a cross-volume move to copy
/// plus delete and retrying the transient locks a freshly written file hits
/// from indexers and scanners.
fn move_entry_aside(from: &Path, to: &Path) -> io::Result<()> {
    const RETRY_DELAYS_MS: [u64; 3] = [50, 100, 200];
    const ERROR_NOT_SAME_DEVICE: i32 = 17;
    let mut attempts = 0;
    loop {
        match fs::rename(extended_io_path(from), extended_io_path(to)) {
            Ok(()) => return Ok(()),
            Err(error) if error.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) => {
                return copy_entry_aside(from, to);
            }
            Err(error)
                if attempts < RETRY_DELAYS_MS.len()
                    && matches!(error.raw_os_error(), Some(5 | 32)) =>
            {
                std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempts]));
                attempts += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Cross-volume staging degrades to copy plus delete with the same transient
/// retry; a failed copy removes its partial target so no half file is left
/// behind, and a source that resists removal only stays in place.
fn copy_entry_aside(from: &Path, to: &Path) -> io::Result<()> {
    const RETRY_DELAYS_MS: [u64; 3] = [50, 100, 200];
    let mut attempts = 0;
    loop {
        let copied = fs::copy(extended_io_path(from), extended_io_path(to));
        match copied {
            Ok(_) => {
                let _ = fs::remove_file(extended_io_path(from));
                return Ok(());
            }
            Err(error)
                if attempts < RETRY_DELAYS_MS.len()
                    && matches!(error.raw_os_error(), Some(5 | 32)) =>
            {
                std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempts]));
                attempts += 1;
            }
            Err(error) => {
                let _ = fs::remove_file(extended_io_path(to));
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use winds_core::undo::{StagedOverwrite, Transaction, UndoOperation, UndoStep};

    use super::{SessionOverwriteStage, SessionOverwriteStageSlot};
    use winds_core::contract::{EntryId, EntryIdIssuer, FileIdentity};
    use winds_core::paths::RootId;

    fn entry_id(seed: u128) -> EntryId {
        EntryIdIssuer::new().issue_from_file_identity(
            &RootId("test".to_owned()),
            FileIdentity {
                volume_serial: 1,
                file_id: seed,
            },
        )
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("winds-overwrite-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn staging_moves_the_occupant_aside_and_restore_puts_it_back() {
        let root = temp_root("roundtrip");
        let area = SessionOverwriteStage::new(root.join("staging")).expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");
        let occupant = dir.join("资料.txt");
        fs::write(&occupant, "旧内容").expect("occupant is written");

        let staged = winds_core::undo::OverwriteStageSink::stage(&area, &occupant)
            .expect("the occupant stages");
        assert!(
            !occupant.exists(),
            "the staged occupant left its destination"
        );
        winds_core::undo::OverwriteStageSink::restore(&area, &staged, &occupant)
            .expect("the backup restores");
        assert_eq!(
            fs::read_to_string(&occupant).expect("the restored occupant reads"),
            "旧内容"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn restore_refuses_an_occupied_target_and_a_missing_backup() {
        let root = temp_root("occupied");
        let area = SessionOverwriteStage::new(root.join("staging")).expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");
        let occupant = dir.join("资料.txt");
        fs::write(&occupant, "旧内容").expect("occupant is written");
        let staged = winds_core::undo::OverwriteStageSink::stage(&area, &occupant)
            .expect("the occupant stages");
        fs::write(&occupant, "新内容").expect("an occupant lands at the target");

        let error = winds_core::undo::OverwriteStageSink::restore(&area, &staged, &occupant)
            .expect_err("an occupied target refuses the restore");
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        winds_core::undo::OverwriteStageSink::discard(&area, &staged);
        let error = winds_core::undo::OverwriteStageSink::restore(&area, &staged, &occupant)
            .expect_err("a discarded backup no longer restores");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn folder_occupants_are_refused_and_bookkeeping_tracks_staging() {
        let root = temp_root("capacity");
        let area = SessionOverwriteStage::new(root.join("staging")).expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");

        let folder = dir.join("子夹");
        fs::create_dir_all(&folder).expect("folder occupant is created");
        let error = winds_core::undo::OverwriteStageSink::stage(&area, &folder)
            .expect_err("a folder occupant is not staged");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);

        for n in 0..3 {
            let file = dir.join(format!("file-{n}.txt"));
            fs::write(&file, "内容").expect("occupant is written");
            winds_core::undo::OverwriteStageSink::stage(&area, &file).expect("the file stages");
        }
        // The staged files moved away; a fresh round of occupants stages and
        // the bookkeeping tracks all of them.
        for n in 0..3 {
            let file = dir.join(format!("file-{n}.txt"));
            fs::write(&file, "内容").expect("occupant is written again");
            winds_core::undo::OverwriteStageSink::stage(&area, &file)
                .expect("the file stages again");
        }
        assert_eq!(
            fs::read_dir(root.join("staging"))
                .expect("the staging area is readable")
                .count(),
            6,
            "every staged backup keeps its file"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn the_entry_capacity_evicts_the_oldest_backup_fifo() {
        let root = temp_root("fifo");
        let area =
            SessionOverwriteStage::with_limits(root.join("staging"), 2, u64::MAX, super::MAX_AGE)
                .expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");

        let mut tokens = Vec::new();
        for n in 0..3 {
            let file = dir.join(format!("file-{n}.txt"));
            fs::write(&file, "内容").expect("occupant is written");
            let staged =
                winds_core::undo::OverwriteStageSink::stage(&area, &file).expect("the file stages");
            tokens.push(staged);
        }
        // The third staging pushed the area over the two-entry limit, so the
        // oldest backup is evicted while the two newer ones stay restorable.
        assert!(
            !root.join("staging").join(tokens[0].token()).exists(),
            "the oldest backup is evicted"
        );
        assert!(
            root.join("staging").join(tokens[1].token()).exists()
                && root.join("staging").join(tokens[2].token()).exists(),
            "the newer backups stay"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn the_byte_capacity_evicts_backups_until_the_area_fits() {
        let root = temp_root("bytes");
        // One 10-byte file fits; a second one forces the first out.
        let area =
            SessionOverwriteStage::with_limits(root.join("staging"), 100, 10, super::MAX_AGE)
                .expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");

        let mut tokens = Vec::new();
        for n in 0..2 {
            let file = dir.join(format!("file-{n}.txt"));
            fs::write(&file, [b'a'; 10]).expect("occupant is written");
            let staged =
                winds_core::undo::OverwriteStageSink::stage(&area, &file).expect("the file stages");
            tokens.push(staged);
        }
        assert!(
            !root.join("staging").join(tokens[0].token()).exists(),
            "the over-limit oldest backup is evicted"
        );
        assert!(
            root.join("staging").join(tokens[1].token()).exists(),
            "the newest backup stays"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn an_expired_backup_is_dropped_at_the_next_capacity_check() {
        let root = temp_root("age");
        let area = SessionOverwriteStage::with_limits(
            root.join("staging"),
            100,
            u64::MAX,
            Duration::from_millis(100),
        )
        .expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");
        let first = dir.join("first.txt");
        fs::write(&first, "旧内容").expect("occupant is written");
        let staged =
            winds_core::undo::OverwriteStageSink::stage(&area, &first).expect("the file stages");
        std::thread::sleep(Duration::from_millis(250));

        let second = dir.join("second.txt");
        fs::write(&second, "旧内容").expect("occupant is written");
        winds_core::undo::OverwriteStageSink::stage(&area, &second).expect("the file stages");
        assert!(
            !root.join("staging").join(staged.token()).exists(),
            "the expired backup is dropped"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn releasing_a_transaction_discards_its_staged_backups() {
        let root = temp_root("release");
        let area = SessionOverwriteStage::new(root.join("staging")).expect("area is creatable");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");
        let occupant = dir.join("资料.txt");
        fs::write(&occupant, "旧内容").expect("occupant is written");
        let staged = winds_core::undo::OverwriteStageSink::stage(&area, &occupant)
            .expect("the occupant stages");

        let transaction = Transaction::complete(
            UndoOperation::Move,
            vec![UndoStep::overwrote(entry_id(1), occupant.clone(), staged)],
        );
        let mut slot = SessionOverwriteStageSlot(std::sync::Arc::new(area));
        winds_core::undo::OverwriteStaging::release(&mut slot, &transaction);
        assert_eq!(
            fs::read_dir(root.join("staging"))
                .expect("the staging area is readable")
                .count(),
            0,
            "the released backup is gone"
        );
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn a_staged_backup_never_survives_a_restart() {
        let root = temp_root("restart");
        let dir = root.join("dest");
        fs::create_dir_all(&dir).expect("destination is creatable");
        let occupant = dir.join("资料.txt");
        fs::write(&occupant, "旧内容").expect("occupant is written");
        let area = SessionOverwriteStage::new(root.join("staging")).expect("area is creatable");
        let staged = winds_core::undo::OverwriteStageSink::stage(&area, &occupant)
            .expect("the occupant stages");
        drop(area);

        let reopened = SessionOverwriteStage::new(root.join("staging")).expect("area reopens");
        let error = winds_core::undo::OverwriteStageSink::restore(&reopened, &staged, &occupant)
            .expect_err("a restart clears the staging area");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        fs::remove_dir_all(&root).expect("temp root cleanup succeeds");
    }

    #[test]
    fn debug_output_of_a_staged_backup_stays_redacted() {
        let staged = StagedOverwrite::new("C:/secret/ovw-1");
        assert!(
            !format!("{staged:?}").contains("secret"),
            "the token never leaks through Debug"
        );
    }
}
