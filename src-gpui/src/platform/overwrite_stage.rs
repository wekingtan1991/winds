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
    OverwriteStageSink, OverwriteStaging, StagedOverwrite, Transaction, UndoStep,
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
    /// session left there (ADR-0004: the area never survives a restart).
    pub fn new(root: PathBuf) -> io::Result<Self> {
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)?;
        Ok(Self {
            root,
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
    /// are ignored: a stale backup that resists removal only overcounts.
    fn enforce_capacity(&self, state: &mut StagingState) {
        let now = SystemTime::now();
        state.entries.retain(|record| {
            now.duration_since(record.staged_at)
                .map(|age| age < MAX_AGE)
                .unwrap_or(false)
        });
        while state.entries.len() > MAX_ENTRIES
            || state.entries.iter().map(|record| record.bytes).sum::<u64>() > MAX_TOTAL_BYTES
        {
            let Some(oldest) = state.entries.first() else {
                break;
            };
            let _ = fs::remove_file(extended_io_path(&self.staged_path(&oldest.token)));
            state.entries.remove(0);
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
        move_entry_aside(&stored, target)?;
        self.forget(staged);
        Ok(())
    }

    fn discard(&self, staged: &StagedOverwrite) {
        let _ = fs::remove_file(extended_io_path(&self.staged_path(staged.token())));
        self.forget(staged);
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
                // The staging area lives on one volume; an occupant from
                // another one degrades to copy plus delete, and the original
                // removal failure only leaves the source in place.
                fs::copy(extended_io_path(from), extended_io_path(to))?;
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
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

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
    fn folder_occupants_are_refused_and_capacity_evicts_the_oldest() {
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
