//! Page views: the product window root page composing the single-pane skeleton.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, ShowContextMenu};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Render, Subscription, TestSupportExt,
    UniformListScrollHandle, Window, div, point, prelude::*, px,
};
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryPort, PageObservation};
use winds_app::ports::operations::{
    BatchTransferRequest, BatchTransferSource, DeleteRecord, OperationsPortError, UndoRecord,
};
use winds_app::usecases::directory_navigation::{DirectoryNavigation, PageLoad};
use winds_app::usecases::entry_ops::{EntryMutation, EntryOperations, PasteRecord};
use winds_core::contract::{
    EntryId, EntryKind, EntryName, EntryRow, FilterIntent, PageRequest, SnapshotId, SortField,
    SortIntent,
};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_core::operations::{
    CollisionAnswer, CollisionDecision, ConflictInfo, ConflictSide, MediaKind, OperationsError,
    PasteIntent, TransferProgress,
};
use winds_core::paths::AddressLocation;
use winds_view_logic::clipboard::{Clipboard, ClipboardEntry, ClipboardIntent};
use winds_view_logic::history::NavigationHistory;
use winds_view_logic::keybinding::{CommandIntent, Modifiers as LogicalModifiers};
use winds_view_logic::navigation::{ScrollFollow, navigation_target, scroll_follow};
use winds_view_logic::selection::SelectionModel;
use winds_view_logic::sort::{
    SortController, column_sort_state_key, sort_direction_key, sort_field_key,
};
use winds_view_logic::window::{LIST_PAGE_SIZE, PageRange, PageWindow, visible_rows};

use super::cards::{self, CardFocusMap, CardGroup, CardHandler, CardKind, CardTexts};
use super::dialogs::{
    self, ConfirmDecision, ConflictChoice, ConflictDialogModel, ConflictResolution,
};
use super::i18n::Catalogs;
use super::keys;
use super::menus::{
    self, ContextMenuPlan, DeleteGrade, MenuCommand, MenuTargetKind, OPEN_SELECTION_LIMIT,
};
use super::regions::{self, ColumnHeader, HeaderSortState, LIST_CHROME_H, SortHeaderLabels};
use super::summary;
use super::tables::{self, ListTypeLabels, RowClickHandler, RowMenuHandler};
use super::test_control::experience::{ExperienceRecorder, PAGE_FILL, SWITCH};
use super::theme::{Fonts, Palette, with_alpha_factor};

use crate::operations_port::EngineOperationsPort;

/// Width of the address-bar area that switches from the breadcrumb trail to
/// text editing on click, in logical pixels.
const ADDRESS_EDIT_ZONE_W: f32 = 44.0;
/// Leading entry names included in probe snapshots for order assertions.
const PROBE_NAME_SAMPLE: usize = 16;
/// Leading file names included in probe snapshots to skip the directory group.
const PROBE_FILE_SAMPLE: usize = 8;
/// Entry names the permanent-delete confirm preview lists before a count.
const CONFIRM_PREVIEW_LIMIT: usize = 3;

fn is_navigation_intent(intent: CommandIntent) -> bool {
    matches!(
        intent,
        CommandIntent::MoveUp
            | CommandIntent::MoveDown
            | CommandIntent::MoveToFirst
            | CommandIntent::MoveToLast
            | CommandIntent::PageUp
            | CommandIntent::PageDown
    )
}

/// Which user action an inline editor belongs to; decides the recorded
/// probe key of its commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditOrigin {
    /// Renaming an existing entry.
    Rename,
    /// Naming a freshly created folder.
    NewFolder,
    /// Naming a freshly created file.
    NewFile,
}

impl EditOrigin {
    fn probe_key(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::NewFolder => "createFolder",
            Self::NewFile => "createFile",
        }
    }

    fn default_name_key(self) -> &'static str {
        match self {
            Self::NewFolder => "menu.new_folder",
            Self::NewFile => "menu.default_file_name",
            Self::Rename => "menu.rename",
        }
    }
}

/// One active inline name editor anchored to a list row.
///
/// Keyboard and IME rule (WND-88): text-editing focus consumes keys before
/// the page's global key table, so navigation keys type text while the
/// editor is open. While an IME composition is active, Enter and Escape
/// belong to the IME first — the platform consumes them to commit or drop
/// the composition and the editor never sees a submit or cancel for those
/// keys. The editor commits on the first plain Enter after the composition
/// is delivered, and cancelling needs one further Escape.
struct InlineEditState {
    /// Text input holding the draft name and the editing focus.
    input: Entity<InputState>,
    /// Entry the editor acts on: the rename target, or the freshly created
    /// entry whose row appears with the post-create reload.
    target: EntryId,
    /// The entry's name at the moment the editor opened: the rename source
    /// name the commit addresses the entry through, or the created entry's
    /// (possibly fallback) name.
    row_name: String,
    origin: EditOrigin,
    /// Draft revision, bumped on every input change. A commit submits with
    /// the revision it saw; an outcome arriving for an older revision is
    /// stale and never touches the newer draft.
    draft_version: u64,
}

/// The editor context a rename commit captured at submit time: the outcome
/// needs it because the editor may have closed before the engine answered.
struct RenameCommitContext {
    /// Entry the rename addresses.
    target: EntryId,
    /// The rename source name the commit went through.
    row_name: String,
    /// The draft name the rename was submitted with.
    submitted_name: String,
    /// The draft revision at submit time; `None` for a blur commit whose
    /// editor had already closed.
    version: Option<u64>,
}

/// A finished create or rename awaiting its consuming frame. A rename
/// outcome carries the editor context and any blur draft captured after the
/// submit; a create outcome has none.
struct StagedEditOutcome {
    origin: EditOrigin,
    rename: Option<RenameCommitContext>,
    blur_draft: Option<String>,
    result: Result<EntryMutation, OperationsPortError>,
}

/// The draft of a failed blur commit, kept for the non-modal continue-edit
/// action: the row shows the original value while the draft waits here.
struct EditDraftStash {
    origin: EditOrigin,
    /// Entry the editor acted on.
    target: EntryId,
    /// The rename source name a resumed commit goes through.
    row_name: String,
    /// The draft text a resumed editor starts with.
    draft: String,
}

/// A finished create whose editor waits for the reloaded row, with the
/// number of frames already spent looking for it.
struct EditReady {
    name: String,
    origin: EditOrigin,
    misses: u8,
}

/// Frames to wait for a created entry's row before giving up; a created entry
/// may sit outside the loaded page window and never show in it.
const MAX_EDIT_READY_MISSES: u8 = 3;

/// The open permanent-delete strong confirm (WND-138).
///
/// The dialog is owned by the window's dialog layer; the page keeps only the
/// data it needs to record the decision and report the gate through probe
/// state. The gate never deletes on its own: an allow hands the pending
/// entries to the delete wiring (WND-141), which consumes the decision.
struct ConfirmState {
    /// Number of entries the delete would act on.
    count: usize,
    /// Names shown in the preview (first three selected entries).
    preview: Vec<String>,
    /// Decision recorded so far in this opening, if any.
    decision: Option<ConfirmDecision>,
}

/// A fixed sample conflict for test control and headless tests: the
/// incoming entry is both newer and larger than the occupant. No real entry
/// backs it; the dialog only decides.
pub(crate) fn conflict_sample(undoable: bool) -> ConflictInfo {
    ConflictInfo {
        name: EntryName::new("报告.txt").expect("the sample name is valid"),
        occupant: ConflictSide {
            size: Some(20_480),
            modified_unix: Some(1_798_790_400),
        },
        incoming: ConflictSide {
            size: Some(40_960),
            modified_unix: Some(1_798_794_000),
        },
        overwrite_undoable: undoable,
    }
}

/// The open overwrite-conflict decision dialog.
///
/// The dialog is owned by the window's dialog layer; the page keeps the
/// conflict metadata it was opened with, to report the dialog through probe
/// state and to record the resolution. The dialog never transfers on its
/// own: a paste conflict wiring consumes the resolution. The current paste
/// run answers conflicts with the keep-both auto-rename policy before any
/// dialog is raised, so the dialog stays reachable through test control
/// until that wiring lands.
struct ConflictState {
    /// The dialog opening this state belongs to.
    dialog_id: DialogId,
    /// The conflict the dialog was opened with.
    info: ConflictInfo,
    /// Whether the conflict belongs to a batch paste.
    batch: bool,
    /// Resolution recorded so far in this opening, if any.
    resolution: Option<ConflictResolution>,
}

impl ConflictState {
    /// The conflicting destination name.
    fn name(&self) -> &str {
        self.info.name.as_str()
    }

    /// Whether the replace keeps the occupant restorable in this session.
    fn undoable(&self) -> bool {
        self.info.overwrite_undoable
    }
}

/// One entry queued for deletion, addressed by its page-row name.
///
/// Snapshot-issued identifiers cannot reach the path engine; the row name
/// plus the current location is the bridge the operations port resolves.
struct DeleteTarget {
    name: String,
}

/// Result batch of a delete run awaiting the next frame's window context.
struct StagedDelete {
    /// One result per requested target, in request order.
    results: Vec<(DeleteTarget, Result<DeleteRecord, OperationsPortError>)>,
    /// Whether the run already carries the irreversible confirmation.
    allow_permanent: bool,
}

/// Root view of the product window: address/breadcrumb region, paged list region and status bar.
pub struct ProductPage<P: DirectoryPort> {
    palette: Palette,
    fonts: Fonts,
    catalogs: Catalogs,
    this_pc: String,
    breadcrumb_separator: String,
    address_label: String,
    columns: Vec<ColumnHeader>,
    sort_labels: SortHeaderLabels,
    sort: SortController,
    type_labels: ListTypeLabels,
    navigation: Rc<DirectoryNavigation<P>>,
    location: AddressLocation,
    history: NavigationHistory<AddressLocation>,
    focus: FocusHandle,
    address: Entity<InputState>,
    address_editing: bool,
    address_draft: String,
    address_error: Option<MessageKey>,
    _subscriptions: Vec<Subscription>,
    epoch: u64,
    scroll: UniformListScrollHandle,
    window: Rc<PageWindow>,
    selection: SelectionModel,
    focused_row: Option<usize>,
    pending: Option<PageRange>,
    loaded_once: bool,
    failed: Option<MessageKey>,
    failed_range: Option<PageRange>,
    /// Open context menu with its content plan; closed by the DismissEvent
    /// subscription installed when it opens.
    open_menu: Option<(Entity<PopupMenu>, ContextMenuPlan)>,
    /// Window-local anchor position the open menu was opened at.
    menu_position: Point<Pixels>,
    /// Probe key of the last executed menu command; command handlers land
    /// with their consuming tickets.
    last_menu_command: Option<&'static str>,
    /// Entry-mutation use case the inline editor commits through.
    ops: Rc<EntryOperations<EngineOperationsPort>>,
    /// The active inline name editor, if any.
    inline_edit: Option<InlineEditState>,
    /// A finished create whose editor opens once the reload brings its row.
    /// The entry is addressed by name: the create's outcome carries a
    /// path-derived id while the reloaded rows keep their snapshot-issued
    /// identifiers, so the name is the one value both sides share.
    edit_ready: Option<EditReady>,
    /// Result of an in-flight mutation staged for the next frame's window
    /// context, where the editor state is updated.
    staged_edit: Option<StagedEditOutcome>,
    /// Whether a create or rename request is still awaiting its outcome; set
    /// synchronously so repeated submits while one is in flight are ignored.
    edit_busy: bool,
    /// Redacted message key of the last rejected inline edit or create,
    /// shown in the bubble below the editor until the next input change.
    edit_error: Option<MessageKey>,
    /// The stashed draft of a failed blur commit, if any: the editor is
    /// closed and the row shows the original value while a non-modal
    /// continue-edit action restores the draft.
    edit_stash: Option<EditDraftStash>,
    /// Draft text captured when the editor blurred while its commit was in
    /// flight; the staged outcome consumes it when deciding the stash.
    pending_blur_draft: Option<String>,
    /// Probe key of the last committed inline edit.
    last_edit_commit: Option<&'static str>,
    /// Wall-clock stamps of navigations and page fills; absent outside probes.
    experience: Option<Rc<ExperienceRecorder>>,
    /// The open permanent-delete strong confirm, if any.
    confirm: Option<ConfirmState>,
    /// Probe key of the last decision the strong confirm returned.
    last_confirm: Option<&'static str>,
    /// The open overwrite-conflict decision dialog, if any (WND-142).
    conflict: Option<ConflictState>,
    /// Probe key of the last resolution the conflict dialog returned.
    last_conflict: Option<String>,
    /// Entries the strong confirm will purge once the decision allows it.
    pending_delete: Vec<DeleteTarget>,
    /// Whether a delete run is still awaiting its outcomes; set
    /// synchronously so repeated delete commands and undo runs are ignored
    /// while one is in flight.
    delete_busy: bool,
    /// Delete outcomes staged for the next frame's window context.
    staged_delete: Option<StagedDelete>,
    /// Probe key of the last delete run's outcome.
    last_delete: Option<&'static str>,
    /// Whether an undo rollback is still awaiting its outcome; set
    /// synchronously so undo and delete commands do not interleave.
    undo_busy: bool,
    /// Undo outcome staged for the next frame's window context: the outer
    /// `None` holds until the rollback lands, the inner one marks an undo
    /// scope with nothing left to roll back.
    staged_undo: Option<Option<Result<UndoRecord, OperationsPortError>>>,
    /// Probe key of the last undo run's outcome.
    last_undo: Option<&'static str>,
    /// Redacted message key of the last failed delete or undo step, shown
    /// in the status bar until the next operation starts.
    op_error: Option<MessageKey>,
    /// Window-local clipboard logical state: the copied or cut entries,
    /// their source directory and the cut intent.
    clipboard: Clipboard,
    /// Whether a paste run is still awaiting its outcome; set synchronously
    /// so repeated paste commands and the other file operations are ignored
    /// while one is in flight.
    paste_busy: bool,
    /// Paste outcome staged for the next frame's window context.
    staged_paste: Option<Result<PasteRecord, OperationsPortError>>,
    /// Cooperative cancellation of the running paste; navigation cancels it.
    paste_cancel: Option<CancelToken>,
    /// Latest progress snapshot the running paste reported, shared with the
    /// background callback for the probe state.
    paste_progress: Arc<Mutex<Option<TransferProgress>>>,
    /// Probe key of the last paste run's outcome.
    last_paste: Option<&'static str>,
    /// Bottom-right card group (WND-143): the running paste card plus the
    /// short-lived success cards of finished operations.
    cards: CardGroup,
    /// Card id of the running paste, so progress and cancel map back to it.
    paste_card: Option<u64>,
    /// Focus handles of the card roots, keyed by card id; focus inside a
    /// card pauses its countdown like hovering does.
    card_focuses: CardFocusMap,
    /// Focus handle of the status-bar "operations in progress" button.
    ops_button_focus: FocusHandle,
    /// Terminal state of the last non-clean run (WND-133): the status-bar
    /// slot shows its one-line verdict and the panel carries the details.
    summary: Option<summary::OperationSummary>,
    /// Whether the summary panel is expanded over the list corner.
    summary_open: bool,
    /// When the panel opened, driving its entrance animation.
    summary_opened_at: Option<Instant>,
    /// Focus handles of the summary slot, the panel container and its actions.
    summary_focus: FocusHandle,
    summary_panel_focus: FocusHandle,
    summary_retry_focus: FocusHandle,
    summary_close_focus: FocusHandle,
    /// The brief corner reminder for a partial run: countdown state plus
    /// its focus handle (hover or focus pauses the countdown).
    reminder: Option<(summary::ReminderState, FocusHandle)>,
    /// Whether the reminder card is hovered; the countdown pauses while it
    /// is or while the card holds keyboard focus.
    reminder_hovered: bool,
    /// Whether the operation-summary notice modal is on screen.
    notice_open: bool,
    /// Decision recorded while the notice was open.
    notice_decision: Option<dialogs::NoticeDecision>,
    /// Probe key of the last notice decision.
    last_notice: Option<&'static str>,
}

impl<P: DirectoryPort + 'static> ProductPage<P> {
    /// Builds the single pane from loaded theme, fonts, locale catalogs, the
    /// paged directory navigation use case and the initial location.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        palette: Palette,
        fonts: Fonts,
        catalogs: &Catalogs,
        navigation: Rc<DirectoryNavigation<P>>,
        ops: Rc<EntryOperations<EngineOperationsPort>>,
        location: AddressLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let address = cx.new(|cx| InputState::new(window, cx));
        let display = location.display().to_owned();
        address.update(cx, |state, cx| state.set_value(display.clone(), window, cx));
        let mut history = NavigationHistory::new();
        history.push(location.clone());
        let this_pc = catalogs.resolve("nav.this_pc", &[]);
        let breadcrumb_separator = catalogs.resolve("breadcrumb.separator", &[]);
        let address_label = catalogs.resolve("address.input_label", &[]);
        let columns = regions::default_columns(catalogs);
        let sort_labels = SortHeaderLabels::from_catalogs(catalogs);
        let type_labels = ListTypeLabels::from_catalogs(catalogs);
        // Input events are handled on a deferred tick so handlers never update
        // the emitting input entity while its own event is being delivered.
        let subscription = cx.subscribe_in(
            &address,
            window,
            |_this, _state, event: &InputEvent, window, cx| {
                let event = event.clone();
                cx.defer_in(window, move |this, window, cx| {
                    this.on_address_event(event, window, cx);
                });
            },
        );
        window.focus(&focus, cx);
        Self {
            palette,
            fonts,
            catalogs: catalogs.clone(),
            this_pc,
            breadcrumb_separator,
            address_label,
            columns,
            sort_labels,
            sort: SortController::new(),
            type_labels,
            navigation,
            address_draft: display,
            location,
            history,
            focus,
            address,
            address_editing: false,
            address_error: None,
            _subscriptions: vec![subscription],
            epoch: 0,
            scroll: UniformListScrollHandle::new(),
            window: Rc::new(PageWindow::empty()),
            selection: SelectionModel::new(),
            focused_row: None,
            pending: None,
            loaded_once: false,
            failed: None,
            failed_range: None,
            open_menu: None,
            menu_position: point(px(0.0), px(0.0)),
            last_menu_command: None,
            ops,
            inline_edit: None,
            edit_ready: None,
            staged_edit: None,
            edit_busy: false,
            edit_error: None,
            edit_stash: None,
            pending_blur_draft: None,
            last_edit_commit: None,
            experience: None,
            confirm: None,
            last_confirm: None,
            conflict: None,
            last_conflict: None,
            pending_delete: Vec::new(),
            delete_busy: false,
            staged_delete: None,
            last_delete: None,
            undo_busy: false,
            staged_undo: None,
            last_undo: None,
            op_error: None,
            clipboard: Clipboard::new(),
            paste_busy: false,
            staged_paste: None,
            paste_cancel: None,
            paste_progress: Arc::new(Mutex::new(None)),
            last_paste: None,
            cards: CardGroup::new(),
            paste_card: None,
            card_focuses: CardFocusMap::new(),
            ops_button_focus: cx.focus_handle().tab_stop(true),
            summary: None,
            summary_open: false,
            summary_opened_at: None,
            summary_focus: cx.focus_handle().tab_stop(true),
            summary_panel_focus: cx.focus_handle(),
            summary_retry_focus: cx.focus_handle().tab_stop(true),
            summary_close_focus: cx.focus_handle().tab_stop(true),
            reminder: None,
            reminder_hovered: false,
            notice_open: false,
            notice_decision: None,
            last_notice: None,
        }
    }

    /// Stamps navigations and page fills into `recorder` from now on.
    pub fn record_experience(&mut self, recorder: Rc<ExperienceRecorder>) {
        self.experience = Some(recorder);
    }

    /// Latest progress snapshot the running paste reported, or `null` before
    /// the first snapshot and after a new run replaced the shared cell.
    fn paste_progress_snapshot(&self) -> serde_json::Value {
        let progress = self
            .paste_progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        progress
            .as_ref()
            .map(|snapshot| {
                serde_json::json!({
                    "entriesTotal": snapshot.entries_total,
                    "entriesDone": snapshot.entries_done,
                    "bytesTotal": snapshot.bytes_total,
                    "bytesDone": snapshot.bytes_done,
                })
            })
            .unwrap_or(serde_json::Value::Null)
    }

    /// The status-bar "N operations in progress" button, present while a
    /// transfer runs and while a non-empty card group stays collapsed, so
    /// a fold always keeps a re-expand entry; folding or re-expanding
    /// keeps the task state, only the visual container hides. The button
    /// is a Tab stop and does not steal focus from the page.
    fn render_ops_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let running = self.cards.running_count();
        if running == 0 && (self.cards.is_empty() || !self.cards.collapsed()) {
            return None;
        }
        let label = if running > 0 {
            self.catalogs.resolve(
                "summary.ops_in_progress",
                &[("count", &running.to_string())],
            )
        } else {
            self.catalogs.resolve("progress.expand", &[])
        };
        Some(
            div()
                .id("ops-progress-button")
                .test_support()
                .track_focus(&self.ops_button_focus)
                .cursor_pointer()
                .flex_none()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(self.palette.radius_ctl / 2.0))
                .border_1()
                .border_color(self.palette.line_strong)
                .text_color(self.palette.fg_muted)
                .hover(|style| {
                    style.bg(with_alpha_factor(self.palette.fg, self.palette.hover_tint))
                })
                .aria_label(label.clone())
                .child(label)
                .on_click(cx.listener(|this, _: &gpui_kit::ClickEvent, window, cx| {
                    this.toggle_cards_collapsed(window, cx)
                }))
                .into_any_element(),
        )
    }

    /// Advances the card group one frame: feeds the running paste's latest
    /// progress snapshot into its smoother, syncs the keyboard-focus pause
    /// of every success card, drops expired countdowns and stale focus
    /// handles, and reports whether the overlay still needs animation
    /// frames so the frame loop stops once the last card left the screen.
    fn pump_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = std::time::Instant::now();
        let reduce_motion = cx.reduce_motion();
        if let Some(id) = self.paste_card {
            let snapshot = self
                .paste_progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(progress) = snapshot {
                self.cards.report_progress(id, &progress, now);
            }
        }
        let focused_ids: Vec<u64> = self
            .cards
            .succeeded_ids()
            .into_iter()
            .filter(|id| {
                self.card_focuses
                    .get(id)
                    .is_some_and(|handle| handle.contains_focused(window, cx))
            })
            .collect();
        for id in self.cards.succeeded_ids() {
            self.cards.set_focused(id, focused_ids.contains(&id), now);
        }
        self.cards.tick(now, reduce_motion);
        let alive: Vec<u64> = self.cards.card_ids();
        self.card_focuses.retain(|id, _| alive.contains(id));
        self.cards.needs_frames()
    }

    /// The locale-resolved strings the card group renders.
    fn card_texts(&self) -> CardTexts {
        CardTexts {
            undo: self.catalogs.resolve("action.undo", &[]),
            cancelling: self.catalogs.resolve("progress.cancelling", &[]),
            preparing: self.catalogs.resolve("progress.preparing", &[]),
            close: self.catalogs.resolve("dialog.close", &[]),
        }
    }

    /// First cancel press on a running card flips it to the disabled
    /// cancelling state and signals the shared paste token.
    fn on_card_cancel(&mut self, id: u64, _window: &mut Window, cx: &mut Context<Self>) {
        if self.cards.request_cancel(id) {
            if let Some(cancel) = &self.paste_cancel {
                cancel.cancel();
            }
            cx.notify();
        }
    }

    /// The undo action on a success card runs the same rollback as the
    /// menu command; the card only leaves the screen once the rollback
    /// can actually start, so a busy or gated undo keeps it visible.
    fn on_card_undo(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // The same gate as begin_undo: while a paste, a delete, another
        // undo or an open decision dialog owns the operations, discarding
        // the card would silently drop the user's undo request.
        if self.undo_busy
            || self.delete_busy
            || self.paste_busy
            || self.confirm.is_some()
            || self.conflict.is_some()
        {
            return;
        }
        self.cards.remove(id);
        self.card_focuses.remove(&id);
        self.begin_undo(window, cx);
    }

    /// The close button removes a success card ahead of its countdown.
    fn on_card_close(&mut self, id: u64, _window: &mut Window, cx: &mut Context<Self>) {
        self.cards.remove(id);
        self.card_focuses.remove(&id);
        cx.notify();
    }

    /// Hovering a success card pauses its countdown until the pointer
    /// leaves it again.
    fn on_card_hover(
        &mut self,
        id: u64,
        hovered: &bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cards
            .set_hover(id, *hovered, std::time::Instant::now());
        cx.notify();
    }

    /// The fold bar cycles which batch of cards the overlay expands.
    fn on_fold_clicked(&mut self, _id: u64, _window: &mut Window, cx: &mut Context<Self>) {
        self.cards.cycle_batch();
        cx.notify();
    }

    /// The status-bar operations button folds or re-expands the card
    /// group; only the visual container collapses, the state stays.
    fn toggle_cards_collapsed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let collapsed = self.cards.collapsed();
        self.cards.set_collapsed(!collapsed);
        cx.notify();
    }

    /// Drops the terminal operation-summary state a new run supersedes: the
    /// slot verdict, the expanded panel and the corner reminder leave
    /// together. Called from every operation's begin path.
    fn clear_summary_state(&mut self) {
        self.summary = None;
        self.summary_open = false;
        self.summary_opened_at = None;
        self.reminder = None;
        self.reminder_hovered = false;
    }

    /// Installs a run's terminal summary (WND-133): the status-bar slot
    /// gains its one-line verdict, the corner reminder counts down, and a
    /// zero-success or wholesale failure also opens the notice modal.
    fn install_summary(
        &mut self,
        summary: summary::OperationSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opens_notice = summary.opens_notice;
        self.summary = Some(summary);
        self.summary_open = false;
        self.summary_opened_at = None;
        self.reminder = Some((
            summary::ReminderState::new(Instant::now()),
            cx.focus_handle().tab_stop(true),
        ));
        self.reminder_hovered = false;
        if opens_notice {
            self.open_summary_notice(window, cx);
        }
        cx.notify();
    }

    /// Opens the notice modal for the current wholesale failure, resolving
    /// its texts from the locale catalogs. The decision handler records the
    /// choice on the page; the closed handler dismisses the modal state and
    /// applies the details action.
    fn open_summary_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notice_open || self.confirm.is_some() || self.conflict.is_some() {
            return;
        }
        let Some(summary) = self.summary.as_ref() else {
            return;
        };
        let mut reasons: Vec<MessageKey> = Vec::new();
        for row in &summary.failed {
            if let Some(key) = row.reason
                && !reasons.contains(&key)
            {
                reasons.push(key);
            }
        }
        let texts = dialogs::NoticeTexts {
            title: self.catalogs.resolve("summary.title", &[]),
            count_line: summary::slot_text(&self.catalogs, summary),
            reasons: reasons
                .iter()
                .map(|key| self.catalogs.resolve(key.as_str(), &[]))
                .collect(),
            view_details: self.catalogs.resolve("summary.action.view_details", &[]),
            close: self.catalogs.resolve("dialog.close", &[]),
        };
        let view_focus = cx.focus_handle().tab_stop(true);
        let page = cx.entity().downgrade();
        let decision_page = page.clone();
        let closed_page = page.clone();
        dialogs::open_summary_notice(
            texts,
            view_focus,
            Rc::new(
                move |decision: dialogs::NoticeDecision, cx: &mut gpui::App| {
                    // A failed update means the page entity is gone with the
                    // window; there is no state left to record a decision on.
                    let _ = decision_page
                        .update(cx, |page, cx| page.record_notice_decision(decision, cx));
                },
            ),
            Rc::new(move |window: &mut gpui::Window, cx: &mut gpui::App| {
                let page = closed_page.clone();
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.finish_notice(window, cx));
                });
            }),
            window,
            cx,
        );
        self.notice_open = true;
        self.notice_decision = None;
        cx.notify();
    }

    /// Records the decision the notice returned and exposes it to probes.
    fn record_notice_decision(
        &mut self,
        decision: dialogs::NoticeDecision,
        cx: &mut Context<Self>,
    ) {
        self.notice_decision = Some(decision);
        self.last_notice = Some(decision.probe_key());
        cx.notify();
    }

    /// Marks the notice closed. A close path that never dispatched a
    /// decision still counts as the informational close, and the details
    /// decision expands the summary panel with keyboard focus inside it.
    fn finish_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.notice_open) {
            let view_details = self.notice_decision == Some(dialogs::NoticeDecision::ViewDetails);
            self.notice_decision = None;
            if view_details && self.summary.is_some() {
                self.expand_summary_panel(window, cx);
            }
            cx.notify();
        }
    }

    /// Expands the summary panel and puts keyboard focus on its first
    /// action: the retry button when the run offers one, otherwise close.
    fn expand_summary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.summary_open = true;
        self.summary_opened_at = Some(Instant::now());
        let focus = if self.summary_retry_available() {
            self.summary_retry_focus.clone()
        } else {
            self.summary_close_focus.clone()
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Whether the current summary offers a retry action (only failed
    /// groups with a retry intent do).
    fn summary_retry_available(&self) -> bool {
        self.summary
            .as_ref()
            .is_some_and(|summary| !summary.failed.is_empty() && summary.retry.is_some())
    }

    /// Toggles the summary panel from the status-bar slot. Opening puts
    /// keyboard focus inside the panel; closing returns it to the slot so
    /// the keyboard path never strands.
    fn toggle_summary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.summary_open {
            self.summary_open = false;
            self.summary_opened_at = None;
            window.focus(&self.summary_focus, cx);
        } else {
            self.expand_summary_panel(window, cx);
        }
        cx.notify();
    }

    /// Closes the summary panel and returns keyboard focus to the slot.
    fn close_summary_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.summary_open {
            self.summary_open = false;
            self.summary_opened_at = None;
            window.focus(&self.summary_focus, cx);
            cx.notify();
        }
    }

    /// Whether keyboard focus rests on one of the panel's own actions.
    fn summary_panel_focused(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.summary_retry_focus.contains_focused(window, cx)
            || self.summary_close_focus.contains_focused(window, cx)
    }

    /// The failed group's retry action: a delete re-issues the stored
    /// names with their original irreversibility grade, a paste rebuilds
    /// the transfer for exactly the failed sources out of the retained
    /// clipboard. Either way the old summary leaves first so the new run
    /// installs a fresh verdict.
    fn on_summary_retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self.summary.as_ref() else {
            return;
        };
        let Some(retry) = summary.retry.clone() else {
            return;
        };
        self.clear_summary_state();
        match retry {
            summary::RetryIntent::Delete {
                names,
                allow_permanent,
            } => {
                let targets: Vec<DeleteTarget> = names
                    .into_iter()
                    .map(|name| DeleteTarget { name })
                    .collect();
                self.spawn_delete_run(targets, allow_permanent, window, cx);
            }
            summary::RetryIntent::Paste { names, intent } => {
                let Some(source) = self.clipboard.source().cloned() else {
                    return;
                };
                let sources: Vec<BatchTransferSource> = self
                    .clipboard
                    .entries()
                    .iter()
                    .filter(|entry| names.iter().any(|name| name == entry.name.as_str()))
                    .map(|entry| BatchTransferSource {
                        parent: source.clone(),
                        entry_id: entry.entry_id.clone(),
                        name: entry.name.as_str().to_owned(),
                    })
                    .collect();
                if sources.is_empty() {
                    return;
                }
                let request = BatchTransferRequest {
                    sources,
                    dest_parent: self.location.target().clone(),
                    intent,
                    allow_permanent_overwrite: false,
                };
                self.spawn_paste_request(request, window, cx);
            }
        }
    }

    /// A detail row click locates the entry in the list: the row becomes
    /// the single selection and scrolls into view; the panel stays open and
    /// keyboard focus never moves into the list (the red line keeps the
    /// view to the loaded window, so entries outside it stay unlocatable).
    fn on_summary_row(
        &mut self,
        group: usize,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.summary.as_ref() else {
            return;
        };
        let target = match group {
            0 => summary
                .failed
                .get(row)
                .and_then(|entry| entry.entry_id.clone()),
            1 => summary
                .skipped
                .get(row)
                .and_then(|entry| entry.entry_id.clone()),
            3 => summary
                .undo_skipped
                .get(row)
                .and_then(|entry| entry.entry_id.clone()),
            _ => None,
        };
        let Some(id) = target else {
            return;
        };
        let Some(page_row) = self.row_of_entry(&id) else {
            return;
        };
        self.selection.select_one(id);
        self.focused_row = Some(page_row);
        let row_height = self.palette.row_h;
        let list_height = (f32::from(window.viewport_size().height) - LIST_CHROME_H).max(0.0);
        let current_scroll = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let viewport = visible_rows(current_scroll, list_height, row_height, self.window.total());
        let follow_y = match scroll_follow(page_row, viewport) {
            ScrollFollow::None => None,
            ScrollFollow::ScrollUp { target_row } => Some(target_row as f32 * row_height),
            ScrollFollow::ScrollDown { target_row } => {
                Some(((target_row + 1) as f32 * row_height - list_height).max(0.0))
            }
        };
        if let Some(follow_y) = follow_y {
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-follow_y)));
        }
        cx.notify();
    }

    /// The reminder card's details action expands the panel like the slot.
    fn on_reminder_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.summary_open {
            self.expand_summary_panel(window, cx);
        }
        cx.notify();
    }

    /// Hovering or keyboard focus on the reminder card pauses its
    /// countdown until both leave.
    fn on_reminder_active(&mut self, active: &bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.reminder_hovered = *active;
        cx.notify();
    }

    /// Advances the reminder one frame: syncs the keyboard-focus pause,
    /// starts the exit fade at the deadline, drops the card once the fade
    /// finished, and reports whether the overlay still needs animation
    /// frames (the panel entrance shares the same loop).
    fn pump_summary(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let reduce_motion = cx.reduce_motion();
        if let Some((state, focus)) = &mut self.reminder {
            let focused = focus.contains_focused(window, cx);
            state.set_active(self.reminder_hovered || focused, now);
            if !state.is_leaving() && state.expired_deadline(now) {
                state.dismiss(now);
            }
        }
        if self
            .reminder
            .as_ref()
            .is_some_and(|(state, _)| state.expired(now))
        {
            self.reminder = None;
            self.reminder_hovered = false;
        }
        let reminder_needs = self
            .reminder
            .as_ref()
            .is_some_and(|(state, _)| state.needs_frames(now, reduce_motion));
        let entrance_needs = self.summary_opened_at.is_some_and(|opened_at| {
            !reduce_motion && now.duration_since(opened_at) < summary::SUMMARY_FADE
        });
        reminder_needs || entrance_needs
    }

    /// Operation-summary section of the probe state, locale-independent
    /// except the resolved slot text the steps also assert against the
    /// rendered string.
    fn summary_probe(&self) -> serde_json::Value {
        let groups = self.summary.as_ref();
        serde_json::json!({
            "present": self.summary.is_some(),
            "open": self.summary_open && self.summary.is_some(),
            "severity": groups.map(|summary| summary.severity.probe_key()),
            "text": groups.map(|summary| summary::slot_text(&self.catalogs, summary)),
            "partialCount": groups.map(|summary| summary.partial_count()),
            "failed": groups.map(|summary| summary.failed.len()).unwrap_or(0),
            "skipped": groups.map(|summary| summary.skipped.len()).unwrap_or(0),
            "conflicts": groups.map(|summary| summary.conflicts.len()).unwrap_or(0),
            "undoSkipped": groups.map(|summary| summary.undo_skipped.len()).unwrap_or(0),
            "rows": groups
                .map(|summary| {
                    let mut names: Vec<String> = summary
                        .failed
                        .iter()
                        .chain(summary.skipped.iter())
                        .chain(summary.undo_skipped.iter())
                        .filter_map(|entry| entry.name.clone())
                        .collect();
                    names.extend(summary.conflicts.iter().cloned());
                    names
                })
                .unwrap_or_default(),
            "reminder": self.reminder.is_some(),
            "notice": {
                "open": self.notice_open,
                "decision": self
                    .notice_decision
                    .map(dialogs::NoticeDecision::probe_key),
                "lastDecision": self.last_notice,
            },
        })
    }

    /// Card-group section of the probe state, locale-independent so the
    /// steps assert counts and flags without knowing the UI language.
    fn cards_probe(&self) -> serde_json::Value {
        let running = self.cards.running_probe(std::time::Instant::now());
        serde_json::json!({
            "active": self.cards.len(),
            "collapsed": self.cards.collapsed(),
            "running": self.cards.running_count(),
            "succeeded": self.cards.succeeded_count(),
            "undoable": self.cards.undoable_count(),
            "hidden": self.cards.hidden_count(),
            "runningPreparing": running.as_ref().map(|probe| probe.preparing),
            "cancelRequested": running.as_ref().map(|probe| probe.cancel_requested),
            "bytesTotal": running.as_ref().map(|probe| probe.bytes_total),
            "bytesDone": running.as_ref().map(|probe| probe.bytes_done),
            "entriesTotal": running.as_ref().map(|probe| probe.entries_total),
            "entriesDone": running.as_ref().map(|probe| probe.entries_done),
        })
    }

    /// Returns the displayed page texts as probe state assertions see them.
    pub fn probe_state(&self) -> serde_json::Value {
        serde_json::json!({
            "breadcrumbs": self.breadcrumb_labels(),
            "address": if self.address_editing {
                self.address_draft.clone()
            } else {
                self.location.display().to_owned()
            },
            "addressError": self
                .address_error
                .map(|key| self.catalogs.resolve(key.as_str(), &[])),
            "editing": self.address_editing,
            "columns": self
                .columns
                .iter()
                .map(|column| column.label.as_str())
                .collect::<Vec<_>>(),
            "sort": {
                "field": self.sort.intent().map(|intent| sort_field_key(intent.field)),
                "direction": self
                    .sort
                    .intent()
                    .map(|intent| sort_direction_key(intent.direction)),
                "aria": self
                    .columns
                    .iter()
                    .map(|column| {
                        self.sort_labels.aria_label(
                            &column.label,
                            self.sort.column_state(column.sort_field),
                        )
                    })
                    .collect::<Vec<_>>(),
                "columnStates": self
                    .columns
                    .iter()
                    .map(|column| {
                        column_sort_state_key(self.sort.column_state(column.sort_field))
                    })
                    .collect::<Vec<_>>(),
            },
            "listWindow": {
                "start": self.window.start(),
                "names": self.window_names_sample(),
                "files": self.window_files_sample(),
            },
            "selection": {
                "rows": self.visible_selected_rows(),
                "focusedRow": self.focused_row,
                "selectAll": self.selection.is_select_all(),
            },
            "status": self.status_text(),
            "menu": {
                "open": self.open_menu.is_some(),
                "target": self
                    .open_menu
                    .as_ref()
                    .map(|(_, plan)| plan.target.probe_key()),
                "commands": self
                    .open_menu
                    .as_ref()
                    .map(|(_, plan)| plan.probe_keys())
                    .unwrap_or_default(),
                "disabled": self
                    .open_menu
                    .as_ref()
                    .map(|(_, plan)| {
                        plan.disabled
                            .iter()
                            .map(|command| command.probe_key())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
                "lastCommand": self.last_menu_command,
            },
            "inlineEdit": {
                "active": self.inline_edit.is_some(),
                "error": self
                    .edit_error
                    .map(|key| self.catalogs.resolve(key.as_str(), &[])),
                "lastCommit": self.last_edit_commit,
                "stashed": self.edit_stash.is_some(),
            },
            "confirm": {
                "open": self.confirm.is_some(),
                "count": self.confirm.as_ref().map(|state| state.count),
                "preview": self
                    .confirm
                    .as_ref()
                    .map(|state| state.preview.clone())
                    .unwrap_or_default(),
                "title": self
                    .confirm
                    .as_ref()
                    .map(|_| self.catalogs.resolve("confirm.permanent_delete_title", &[])),
                "dangerLabel": self.confirm.as_ref().map(|state| {
                    self.catalogs.resolve(
                        "action.permanent_delete_count",
                        &[("count", &state.count.to_string())],
                    )
                }),
                "decision": self
                    .confirm
                    .as_ref()
                    .and_then(|state| state.decision.map(ConfirmDecision::probe_key)),
                "lastDecision": self.last_confirm,
            },
            "conflict": {
                "open": self.conflict.is_some(),
                "name": self.conflict.as_ref().map(|state| state.name().to_owned()),
                "undoable": self.conflict.as_ref().map(|state| state.undoable()),
                "batch": self.conflict.as_ref().map(|state| state.batch),
                "targetBadges": self.conflict_badges(false),
                "incomingBadges": self.conflict_badges(true),
                "replaceLabel": self.conflict.as_ref().map(|state| {
                    self.catalogs.resolve(
                        if state.undoable() { "conflict.replace" } else { "conflict.replace_permanent" },
                        &[],
                    )
                }),
                "cancelLabel": self.conflict.as_ref().map(|state| {
                    self.catalogs.resolve(
                        if state.batch { "conflict.cancel_remaining" } else { "conflict.cancel" },
                        &[],
                    )
                }),
                "decision": self
                    .conflict
                    .as_ref()
                    .and_then(|state| state.resolution.map(ConflictResolution::probe_key)),
                "lastDecision": self.last_conflict,
            },
            "lastLoad": self.navigation.last_page_observation().map(|observation| {
                serde_json::json!({
                    "durationMs": observation.duration_ms,
                    "total": observation.total,
                })
            }),
            "delete": {
                "last": self.last_delete,
                "pending": self.pending_delete.len(),
                "busy": self.delete_busy,
            },
            "clipboard": {
                "count": self.clipboard.entries().len(),
                "cut": self.clipboard.intent() == Some(ClipboardIntent::Cut),
                "canPaste": self.clipboard.can_paste(),
            },
            "paste": {
                "last": self.last_paste,
                "busy": self.paste_busy,
                "progress": self.paste_progress_snapshot(),
            },
            "cards": self.cards_probe(),
            "summary": self.summary_probe(),
            "undo": {
                "last": self.last_undo,
                "depth": self.ops.undo_depth(),
                "busy": self.undo_busy,
            },
            "opError": self
                .op_error
                .map(|key| self.catalogs.resolve(key.as_str(), &[])),
        })
    }

    /// Whether a page for the current location has been applied, with the total
    /// it reported and the enumeration observation behind it (when the port
    /// keeps one). Test-control actions poll this while waiting for a load.
    pub(crate) fn load_state(&self) -> (bool, usize, Option<PageObservation>) {
        let observation = self.navigation.last_page_observation();
        (self.loaded_once, self.window.total(), observation)
    }

    /// Whether no page request is in flight, no page error is unresolved and
    /// no staged delete or undo outcome still awaits its consuming frame.
    ///
    /// `wait-loaded` combines this with `load_state` so a sort-triggered resort
    /// (which keeps the previous rows on screen while reloading) is awaited
    /// until the new order is applied rather than returning on stale rows,
    /// and so a probe can wait out the delete and undo runs.
    pub(crate) fn page_request_idle(&self) -> bool {
        self.pending.is_none()
            && self.failed.is_none()
            && !self.delete_busy
            && self.staged_delete.is_none()
            && !self.undo_busy
            && self.staged_undo.is_none()
            && !self.paste_busy
            && self.staged_paste.is_none()
    }

    /// Snapshot of the loaded page window used by host tests.
    #[cfg(test)]
    pub(crate) fn loaded_window_for_test(&self) -> (Option<usize>, usize, usize) {
        (
            self.window.snapshot().map(|snapshot| snapshot.0 as usize),
            self.window.start(),
            self.window.end(),
        )
    }

    /// Explicit sort intent currently declared by the page.
    #[cfg(test)]
    pub(crate) fn sort_intent_for_test(&self) -> Option<SortIntent> {
        self.sort.intent()
    }

    /// Up to `PROBE_NAME_SAMPLE` leading entry names of the loaded page window.
    ///
    /// Probe snapshots use it to assert ordering without exposing paths.
    fn window_names_sample(&self) -> Vec<String> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                winds_core::contract::EntryRow::Data(entry) => Some(entry.name.as_str().to_owned()),
                winds_core::contract::EntryRow::GroupHeader(_) => None,
            })
            .take(PROBE_NAME_SAMPLE)
            .collect()
    }

    /// Up to `PROBE_FILE_SAMPLE` file entry names from the loaded window.
    ///
    /// Directories group first in `winds-core` sort order, so listing a few file
    /// names lets probe steps observe sort changes inside large directories.
    fn window_files_sample(&self) -> Vec<String> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                winds_core::contract::EntryRow::Data(entry)
                    if entry.kind == winds_core::contract::EntryKind::File =>
                {
                    Some(entry.name.as_str().to_owned())
                }
                _ => None,
            })
            .take(PROBE_FILE_SAMPLE)
            .collect()
    }

    /// Absolute row indexes of selected data rows in the current visible page window.
    fn visible_selected_rows(&self) -> Vec<usize> {
        self.window
            .rows()
            .iter()
            .enumerate()
            .filter_map(|(offset, row)| match row {
                EntryRow::Data(entry) if self.selection.is_selected(&entry.id) => {
                    Some(self.window.start() + offset)
                }
                _ => None,
            })
            .collect()
    }

    /// Logical identifiers of data rows in the current visible page window.
    fn visible_entry_ids(&self) -> Vec<EntryId> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                EntryRow::Data(entry) => Some(entry.id.clone()),
                EntryRow::GroupHeader(_) => None,
            })
            .collect()
    }

    /// Logical identifier at an absolute snapshot row index when loaded.
    fn entry_id_at(&self, row: usize) -> Option<EntryId> {
        match self.window.row(row) {
            Some(EntryRow::Data(entry)) => Some(entry.id.clone()),
            _ => None,
        }
    }

    /// Names of rows currently held in the bounded visible page window.
    #[cfg(test)]
    pub(crate) fn loaded_names_for_test(&self) -> Vec<String> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                winds_core::contract::EntryRow::Data(entry) => Some(entry.name.as_str().to_owned()),
                winds_core::contract::EntryRow::GroupHeader(_) => None,
            })
            .collect()
    }

    /// Moves the virtual list scroll offset without dispatching a wheel event.
    ///
    /// Headless tests drive the page with it; the experience probe drives the
    /// real list on its scroll scenario the same way.
    pub(crate) fn scroll_to(&self, scroll_y: f32) {
        let handle = &self.scroll.0.borrow().base_handle;
        handle.set_offset(point(px(0.0), px(-scroll_y)));
    }

    /// Total rows and row height of the loaded list, for the probe's scroll math.
    pub(crate) fn list_geometry(&self) -> (usize, f32) {
        (self.window.total(), self.palette.row_h)
    }

    /// Breadcrumb labels shown for the current location, starting with This PC.
    fn breadcrumb_labels(&self) -> Vec<String> {
        let mut labels = Vec::with_capacity(self.location.segments().len() + 1);
        labels.push(self.this_pc.clone());
        labels.extend(
            self.location
                .segments()
                .iter()
                .map(|segment| segment.label().to_owned()),
        );
        labels
    }

    fn status_text(&self) -> String {
        let base = self.catalogs.resolve(
            "status.item_count",
            &[("count", &self.window.total().to_string())],
        );
        match self.op_error {
            Some(key) => format!("{base}    {}", self.catalogs.resolve(key.as_str(), &[])),
            None => base,
        }
    }

    /// Switches to `location` and starts loading its first page.
    fn enter_location(
        &mut self,
        location: AddressLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.navigate(location.target().clone());
        self.address_editing = false;
        self.address_error = None;
        self.reset_inline_edit_state();
        self.reset_async_op_state();
        self.address_draft = location.display().to_owned();
        let display = location.display().to_owned();
        self.address
            .update(cx, |state, cx| state.set_value(display, window, cx));
        self.location = location;
        self.epoch = self.epoch.wrapping_add(1);
        // Every location the page enters after the one it was built with is a
        // folder switch; the first window is stamped by the probe driver, which
        // owns the moment the product started waiting for it. The navigation
        // supersedes any outstanding page fill: its rows never show.
        if let Some(recorder) = &self.experience {
            recorder.cancel(PAGE_FILL);
            recorder.begin(SWITCH);
        }
        self.pending = None;
        self.loaded_once = false;
        self.failed = None;
        self.failed_range = None;
        self.window = Rc::new(PageWindow::empty());
        self.selection.clear();
        self.focused_row = None;
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.0), px(0.0)));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Records `location` in the history and navigates to it.
    fn go_to(&mut self, location: AddressLocation, window: &mut Window, cx: &mut Context<Self>) {
        self.history.push(location.clone());
        self.enter_location(location, window, cx);
    }

    /// Enters address editing showing the current normalized path text.
    fn begin_address_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.address_editing {
            return;
        }
        self.address_editing = true;
        self.address_error = None;
        self.address_draft = self.location.display().to_owned();
        let display = self.address_draft.clone();
        self.address.update(cx, |state, cx| {
            state.set_value(display, window, cx);
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        cx.notify();
    }

    /// Leaves address editing without navigating.
    fn cancel_address_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.address_editing {
            return;
        }
        self.address_editing = false;
        self.address_error = None;
        self.address_draft = self.location.display().to_owned();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Resolves the edited address text and navigates, or reports the rejection.
    fn commit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.address_editing {
            return;
        }
        let input = self.address.read(cx).value().to_string();
        match self.navigation.resolve_address(&input) {
            Ok(location) => {
                self.address_error = None;
                if location.target() == self.location.target() {
                    self.address_draft = location.display().to_owned();
                    let display = location.display().to_owned();
                    self.address
                        .update(cx, |state, cx| state.set_value(display, window, cx));
                    self.location = location;
                    self.address_editing = false;
                    window.focus(&self.focus, cx);
                    cx.notify();
                } else {
                    self.go_to(location, window, cx);
                }
            }
            Err(error) => {
                self.address_error = Some(error.user_summary().key());
                cx.notify();
            }
        }
    }

    fn on_address_event(&mut self, event: InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                if self.address_editing {
                    self.address_draft = self.address.read(cx).value().to_string();
                    if self.address_error.take().is_some() {
                        cx.notify();
                    }
                }
            }
            InputEvent::PressEnter { secondary, shift } => {
                if !secondary && !shift {
                    self.commit_address(window, cx);
                }
            }
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let bound = keys::command_for_keystroke(&event.keystroke);
        if self.inline_edit.is_some() {
            // The editor's focused input consumes text keys first; the page
            // only intercepts the chords that must not leak into the list.
            match bound {
                Some(CommandIntent::CancelOrClearSelection) => {
                    self.cancel_inline_edit(window, cx);
                    cx.stop_propagation();
                }
                Some(CommandIntent::FocusAddressBar | CommandIntent::Rename) => {
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if bound == Some(CommandIntent::CancelOrClearSelection) && self.edit_stash.is_some() {
            // Escape over a stashed blur failure removes the placeholder.
            self.edit_stash = None;
            self.edit_error = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.address_editing {
            match bound {
                Some(CommandIntent::FocusAddressBar) => {
                    self.begin_address_edit(window, cx);
                    cx.stop_propagation();
                }
                Some(CommandIntent::CancelOrClearSelection) => {
                    self.cancel_address_edit(window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        // Tab cycling inside the panel is handled by the presentation root's
        // focus trap; only Escape needs the page's explicit close path.
        if self.summary_open
            && event.keystroke.key.as_str() == "escape"
            && self.summary_panel_focused(window, cx)
        {
            self.close_summary_panel(window, cx);
            cx.stop_propagation();
            return;
        }
        let modifiers = keys::logical_modifiers(&event.keystroke.modifiers);
        let intent = bound.or_else(|| keys::navigation_command_for_keystroke(&event.keystroke));
        match intent {
            Some(CommandIntent::FocusAddressBar) => {
                self.begin_address_edit(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::NavigateBack) => {
                self.navigate_back(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::NavigateForward) => {
                self.navigate_forward(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::NavigateToParent) => {
                self.navigate_parent(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::SelectAll) => {
                self.selection.select_all();
                cx.notify();
                cx.stop_propagation();
            }
            Some(CommandIntent::CancelOrClearSelection) => {
                self.selection.clear();
                self.focused_row = None;
                cx.notify();
                cx.stop_propagation();
            }
            Some(CommandIntent::OpenSelected) => {
                self.open_selected(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::Rename) => {
                self.begin_inline_rename(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::DeleteSelected) => {
                self.begin_delete(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::PermanentDeleteSelected) => {
                self.begin_permanent_delete(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::UndoLast) => {
                self.begin_undo(window, cx);
                cx.stop_propagation();
            }
            Some(CommandIntent::CopySelected) => {
                self.begin_copy();
                cx.stop_propagation();
            }
            Some(CommandIntent::CutSelected) => {
                self.begin_cut();
                cx.stop_propagation();
            }
            Some(CommandIntent::Paste) => {
                self.begin_paste(window, cx);
                cx.stop_propagation();
            }
            Some(intent) if is_navigation_intent(intent) => {
                self.move_focus(intent, modifiers, window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn on_row_clicked(
        &mut self,
        row: usize,
        modifiers: LogicalModifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.entry_id_at(row) else {
            return;
        };
        let visible_ids = self.visible_entry_ids();
        if modifiers.shift {
            self.selection.extend_range(&visible_ids, id);
        } else if modifiers.ctrl {
            self.selection.toggle_one(id);
        } else {
            self.selection.select_one(id);
        }
        self.focused_row = Some(row);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Moves the focused row with the keyboard, following the target into an
    /// unloaded page when needed and extending from the anchor while Shift is held.
    fn move_focus(
        &mut self,
        intent: CommandIntent,
        modifiers: LogicalModifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total = self.window.total();
        if total == 0 {
            return;
        }
        let row_height = self.palette.row_h;
        let list_height = (f32::from(window.viewport_size().height) - LIST_CHROME_H).max(0.0);
        let page_size = (list_height / row_height).ceil().max(1.0) as usize;
        let Some(target_row) = navigation_target(intent, self.focused_row, total, page_size) else {
            return;
        };
        let current_scroll = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let viewport = visible_rows(current_scroll, list_height, row_height, total);
        let follow_y = match scroll_follow(target_row, viewport) {
            ScrollFollow::None => None,
            ScrollFollow::ScrollUp { target_row } => Some(target_row as f32 * row_height),
            ScrollFollow::ScrollDown { target_row } => {
                Some(((target_row + 1) as f32 * row_height - list_height).max(0.0))
            }
        };
        if let Some(follow_y) = follow_y {
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-follow_y)));
        }
        self.focused_row = Some(target_row);
        if let Some(id) = self.entry_id_at(target_row) {
            if modifiers.shift {
                let visible_ids = self.visible_entry_ids();
                self.selection.extend_range(&visible_ids, id);
            } else {
                self.selection.select_one(id);
            }
        } else if !modifiers.shift {
            self.selection.clear();
        }
        cx.notify();
    }

    /// Enters the focused directory entry, if any, without building paths in the view layer.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.focused_row.or_else(|| {
            self.window
                .rows()
                .iter()
                .position(|row| matches!(row, EntryRow::Data(_)))
                .map(|offset| self.window.start() + offset)
        });
        let Some(EntryRow::Data(entry)) = row.and_then(|row| self.window.row(row)) else {
            return;
        };
        if entry.kind != EntryKind::Directory {
            return;
        }
        let name = entry.name.as_str().to_owned();
        match self
            .navigation
            .resolve_child_directory(self.location.target(), &name)
        {
            Ok(location) => {
                self.address_error = None;
                self.go_to(location, window, cx);
            }
            Err(error) => {
                self.address_error = Some(error.user_summary().key());
                cx.notify();
            }
        }
    }

    /// Resolves a pending keyboard focus once its page has arrived.
    fn sync_focus_after_load(&mut self) {
        let Some(row) = self.focused_row else {
            return;
        };
        if self.selection.focus().is_some() {
            if let Some(offset) = self.window.rows().iter().position(|entry| match entry {
                EntryRow::Data(data) => self.selection.focus() == Some(&data.id),
                EntryRow::GroupHeader(_) => false,
            }) {
                self.focused_row = Some(self.window.start() + offset);
            }
        } else if let Some(id) = self.entry_id_at(row) {
            self.selection.select_one(id);
        }
    }

    fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(location) = self.history.back().cloned() {
            self.enter_location(location, window, cx);
        }
    }

    fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(location) = self.history.forward().cloned() {
            self.enter_location(location, window, cx);
        }
    }

    fn navigate_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent_index) = self.location.segments().len().checked_sub(2) else {
            return;
        };
        if let Some(parent) = self.location.segment_location(parent_index) {
            self.go_to(parent, window, cx);
        }
    }

    fn select_crumb(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(location) = self.location.segment_location(index) else {
            return;
        };
        if location.target() == self.location.target() {
            return;
        }
        self.go_to(location, window, cx);
    }

    /// Cycles the sort intent for `field` and re-requests the first page.
    ///
    /// Explicit intents keep the current snapshot cursor so `winds-core`
    /// re-sorts the snapshot keys without rescanning. Clearing the intent
    /// drops the cursor (`sort=None` over a snapshot would otherwise keep that
    /// snapshot's sort) so core builds its `DEFAULT_SORT` snapshot. The old
    /// window stays visible until the response applies; its epoch is stale,
    /// so any in-flight response from before the click is discarded.
    fn on_sort_column_clicked(&mut self, field: SortField, cx: &mut Context<Self>) {
        self.sort.click(field);
        self.selection.clear();
        self.focused_row = None;
        self.reset_inline_edit_state();
        let target = self.sort.page_target(self.window.snapshot());
        self.epoch = self.epoch.wrapping_add(1);
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.0), px(0.0)));
        self.failed = None;
        self.failed_range = None;
        self.pending = None;
        self.request_page_with(
            PageRange {
                start: target.start as usize,
                page_size: LIST_PAGE_SIZE,
            },
            target.snapshot,
            target.sort,
            cx,
        );
        cx.notify();
    }

    fn render_address_region(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = &self.palette;
        let children = if self.address_editing {
            let mut children = vec![
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        Input::new(&self.address)
                            .id(regions::ADDRESS_INPUT_ID)
                            .aria_label(self.address_label.clone())
                            .appearance(false)
                            .bordered(false)
                            .text_color(palette.fg)
                            .h_full(),
                    )
                    .into_any_element(),
            ];
            if let Some(error) = self.address_error_element(palette) {
                children.push(error);
            }
            children
        } else {
            let total = self.location.segments().len();
            let mut crumbs = div()
                .id(regions::BREADCRUMB_ID)
                .test_support()
                .flex()
                .items_center()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(regions::breadcrumb_item(palette, &self.this_pc, false));
            for (index, segment) in self.location.segments().iter().enumerate() {
                crumbs = crumbs
                    .child(regions::breadcrumb_separator(
                        palette,
                        &self.breadcrumb_separator,
                    ))
                    .child(
                        regions::breadcrumb_item(palette, segment.label(), index + 1 == total)
                            .id(("crumb", index))
                            .test_support()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_crumb(index, window, cx);
                            })),
                    );
            }
            let mut children = vec![
                crumbs.into_any_element(),
                div()
                    .id(regions::ADDRESS_EDIT_ZONE_ID)
                    .test_support()
                    .flex_none()
                    .w(px(ADDRESS_EDIT_ZONE_W))
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_address_edit(window, cx);
                    }))
                    .into_any_element(),
            ];
            if let Some(error) = self.address_error_element(palette) {
                children.push(error);
            }
            children
        };
        regions::render_address_region(
            palette,
            &self.fonts,
            regions::render_address_bar(palette, children),
        )
    }

    fn address_error_element(&self, palette: &Palette) -> Option<AnyElement> {
        let key = self.address_error?;
        let message = self.catalogs.resolve(key.as_str(), &[]);
        Some(
            div()
                .id(regions::ADDRESS_ERROR_ID)
                .test_support()
                .flex_none()
                .whitespace_nowrap()
                .text_color(palette.fg_muted)
                .child(message)
                .into_any_element(),
        )
    }

    /// Issues the initial page request or the next page for the scrolled range.
    fn ensure_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if !self.loaded_once {
            if self.failed.is_none() {
                self.request_page(
                    PageRange {
                        start: 0,
                        page_size: LIST_PAGE_SIZE,
                    },
                    cx,
                );
            }
            return;
        }
        let total = self.window.total();
        if total == 0 {
            return;
        }
        let viewport_height = f32::from(window.viewport_size().height);
        let list_height = (viewport_height - LIST_CHROME_H).max(0.0);
        let scroll_y = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let visible = visible_rows(scroll_y, list_height, self.palette.row_h, total);
        let Some(range) = self.window.request_for_visible(visible, LIST_PAGE_SIZE) else {
            return;
        };
        if self.failed.is_some() && self.failed_range == Some(range) {
            return;
        }
        self.failed = None;
        self.failed_range = None;
        if let Some(recorder) = &self.experience {
            recorder.begin(PAGE_FILL);
        }
        self.request_page(range, cx);
    }

    fn request_page(&mut self, range: PageRange, cx: &mut Context<Self>) {
        self.request_page_with(range, self.window.snapshot(), self.sort.intent(), cx);
    }

    fn request_page_with(
        &mut self,
        range: PageRange,
        snapshot: Option<SnapshotId>,
        sort: Option<SortIntent>,
        cx: &mut Context<Self>,
    ) {
        let request = PageRequest {
            target: self.location.target().clone(),
            start: range.start as u64,
            page_size: range.page_size,
            snapshot,
            sort,
            filter: FilterIntent::None,
        };
        self.pending = Some(range);
        let epoch = self.epoch;
        let navigation = Rc::clone(&self.navigation);
        cx.spawn(async move |this, cx| {
            let result = navigation.load_page(request).await;
            let _ = this.update(cx, |page, cx| {
                page.finish_page_load(epoch, range, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_page_load(
        &mut self,
        epoch: u64,
        range: PageRange,
        result: Result<PageLoad, winds_app::ports::directory::DirectoryError>,
        cx: &mut Context<Self>,
    ) {
        if epoch != self.epoch {
            return;
        }
        self.pending = None;
        match result {
            Ok(PageLoad::Page(page)) => {
                let mut window = PageWindow::empty();
                let valid = window.apply(&page);
                self.window = Rc::new(window);
                self.loaded_once = true;
                self.failed = None;
                self.failed_range = None;
                // The applied result is on screen from the next built frame:
                // that moment is what every open wall-clock wait was for.
                if let Some(recorder) = &self.experience {
                    recorder.mark_ready();
                }
                self.sync_focus_after_load();
                if !valid {
                    self.request_page(
                        PageRange {
                            start: 0,
                            page_size: LIST_PAGE_SIZE,
                        },
                        cx,
                    );
                }
            }
            Ok(PageLoad::Cancelled) => {}
            Err(error) => {
                self.failed = Some(error.user_summary().key());
                self.failed_range = Some(range);
            }
        }
    }

    /// The context menu plan for the current selection state (WND-137): the
    /// target kind follows the selection count and entry kinds, the delete
    /// grade follows the medium of the current directory, and
    /// `shift_variant` marks the Shift+right-click menu.
    fn context_menu_plan(&self, shift_variant: bool) -> ContextMenuPlan {
        let selected = self.visible_selected_rows();
        let delete = match self.ops.medium_of(self.location.target()) {
            Some(MediaKind::Fixed) => DeleteGrade::RecycleBin,
            _ => DeleteGrade::PermanentOnly,
        };
        ContextMenuPlan::for_target(
            self.menu_target_kind(&selected),
            delete,
            shift_variant,
            self.clipboard.can_paste(),
            self.ops.undo_depth() > 0,
        )
    }

    /// Classifies the selection into the menu target kind (WND-137): a
    /// single selected directory is the folder model, every other single
    /// selection is the file model, and the count decides the multi-open
    /// gating.
    fn menu_target_kind(&self, selected_rows: &[usize]) -> MenuTargetKind {
        menu_target_kind_for(&self.window, selected_rows)
    }

    /// Opens the context menu anchored at `position` and installs the
    /// dismiss subscription that clears it again.
    fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        shift_variant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_menu.is_some() {
            return;
        }
        let plan = self.context_menu_plan(shift_variant);
        let menu = plan.build_menu(&self.catalogs, self.focus.clone(), window, cx);
        menu.update(cx, |menu, cx| menu.focus_handle(cx).focus(window, cx));
        let page = cx.entity().downgrade();
        window
            .subscribe(&menu, cx, move |_, _: &gpui::DismissEvent, window, cx| {
                if let Some(page) = page.upgrade() {
                    page.update(cx, |page, cx| {
                        page.open_menu = None;
                        cx.notify();
                    });
                }
                window.refresh();
            })
            .detach();
        self.open_menu = Some((menu, plan));
        self.menu_position = position;
        cx.notify();
    }

    /// Right click on a row or the list background: open the menu for the
    /// current selection state. The Shift modifier at dispatch time selects
    /// the Shift variant with permanent delete (pointer-only per the design;
    /// the Shift+F10 chord never opens it).
    fn on_row_context_menu(
        &mut self,
        position: &Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shift_variant = window.modifiers().shift;
        self.open_context_menu(*position, shift_variant, window, cx);
    }

    /// Shift+F10 opens the menu of the current selection at the pointer.
    fn on_show_context_menu(
        &mut self,
        _: &ShowContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = window.mouse_position();
        self.open_context_menu(position, false, window, cx);
    }

    /// Menu commands dispatch into the page's action path. Refresh stays
    /// record-only until its consuming ticket lands; delete follows the
    /// medium policy (WND-141): fixed disks recycle directly, other media
    /// raise the permanent-delete strong confirm (WND-138) whose allow
    /// decision consumes the pending entries; undo, rename, create and open
    /// act immediately.
    fn on_menu_command(
        &mut self,
        command: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_menu_command = Some(command.probe_key());
        match command {
            MenuCommand::OpenEntry => self.open_selected(window, cx),
            MenuCommand::RenameEntry => self.begin_inline_rename(window, cx),
            MenuCommand::NewFolder => self.begin_create(EditOrigin::NewFolder, window, cx),
            MenuCommand::NewFile => self.begin_create(EditOrigin::NewFile, window, cx),
            MenuCommand::DeleteEntry => self.begin_delete(window, cx),
            MenuCommand::PermanentDeleteEntry => self.begin_permanent_delete(window, cx),
            MenuCommand::UndoEntry => self.begin_undo(window, cx),
            MenuCommand::CopyEntry => self.begin_copy(),
            MenuCommand::CutEntry => self.begin_cut(),
            MenuCommand::PasteEntry => self.begin_paste(window, cx),
            MenuCommand::SelectAll => {
                self.selection.select_all();
            }
            MenuCommand::Refresh => {}
        }
        cx.notify();
    }

    /// Collects the selected entries of the loaded page window as delete
    /// targets: their logical identities plus the page-row names that bridge
    /// to the path engine.
    fn selected_delete_targets(&self) -> Vec<DeleteTarget> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                EntryRow::Data(entry) if self.selection.is_selected(&entry.id) => {
                    Some(DeleteTarget {
                        name: entry.name.as_str().to_owned(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Deletes the selected entries through the medium policy (WND-141).
    ///
    /// Fixed-medium entries recycle directly; removable, network and unknown
    /// media are refused by the engine with the irreversibility error, which
    /// raises the strong confirm here. No entry is deleted without that
    /// confirmation when its medium has no recycle bin.
    fn begin_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.delete_busy
            || self.undo_busy
            || self.paste_busy
            || self.confirm.is_some()
            || self.conflict.is_some()
        {
            return;
        }
        let targets = self.selected_delete_targets();
        if targets.is_empty() {
            return;
        }
        self.op_error = None;
        self.clear_summary_state();
        self.spawn_delete_run(targets, false, window, cx);
    }

    /// Opens the strong confirm for the selected entries (Shift+Delete).
    ///
    /// The gate deletes nothing itself: an allow hands the pending entries
    /// to the permanent-delete run; a deny — cancel button, Escape or the
    /// close button — leaves everything untouched.
    fn begin_permanent_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.is_some()
            || self.conflict.is_some()
            || self.delete_busy
            || self.undo_busy
            || self.paste_busy
        {
            return;
        }
        let targets = self.selected_delete_targets();
        if targets.is_empty() {
            return;
        }
        self.op_error = None;
        self.open_delete_confirm(targets, window, cx);
    }

    /// Runs one delete pass on the background executor (ADR-0007).
    ///
    /// The run is one user operation: the use case deletes every target and
    /// merges the per-entry transactions into a single multi-step transaction
    /// in the window's undo scope (ADR-0004); permanent deletes carry no
    /// transaction and never enter the stack. The batch lands in
    /// [`Self::staged_delete`] for the next frame's window context.
    fn spawn_delete_run(
        &mut self,
        targets: Vec<DeleteTarget>,
        allow_permanent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_summary_state();
        self.delete_busy = true;
        let parent = self.location.target().clone();
        let ops = Rc::clone(&self.ops);
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let names: Vec<String> = targets.iter().map(|target| target.name.clone()).collect();
            let outcomes = ops.delete_entries(&parent, names, allow_permanent).await;
            let results: Vec<_> = targets
                .into_iter()
                .zip(outcomes)
                .map(|(target, (_, result))| (target, result))
                .collect();
            let _ = this.update(cx, |page, cx| {
                // A navigation while the run was in flight owns the page
                // now; its state was already reset and the outcomes stale.
                if page.epoch == epoch {
                    page.staged_delete = Some(StagedDelete {
                        results,
                        allow_permanent,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
        window.refresh();
    }

    /// Applies the staged delete outcomes: irreversible refusals raise the
    /// strong confirm, successes reload the page so the list reflects the
    /// deletions, and failures surface their redacted reason.
    fn consume_staged_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(staged) = self.staged_delete.take() else {
            return;
        };
        self.delete_busy = false;
        let mut irreversible: Vec<DeleteTarget> = Vec::new();
        let mut deleted = false;
        let mut deleted_count = 0usize;
        let mut any_undoable = false;
        let mut any_degraded = false;
        let mut failures: Vec<(String, MessageKey)> = Vec::new();
        for (target, result) in staged.results {
            match result {
                Ok(record) => {
                    deleted = true;
                    deleted_count += 1;
                    any_undoable |= record.undoable;
                    any_degraded |= record.degraded;
                    self.last_delete = Some(if record.undoable {
                        "recycled"
                    } else {
                        "permanent"
                    });
                }
                Err(OperationsPortError::Core(OperationsError::Irreversible { .. }))
                    if !staged.allow_permanent =>
                {
                    irreversible.push(target);
                }
                Err(error) => {
                    failures.push((target.name.clone(), error.message_key()));
                    self.last_delete = Some("failed");
                }
            }
        }
        // Entries the run actually deleted stay reflected on the page even
        // when other entries raised the gate or failed, and a failure keeps
        // its redacted reason: the gate only handles the refused entries.
        if deleted {
            self.reload_current_page(window, cx);
        }
        if let Some((_, key)) = failures.first() {
            self.op_error = Some(*key);
        }
        // A clean delete run ends in a success card: undoable after a
        // recycle-bin delete, plain after a confirmed permanent delete.
        // Partial runs and failures stay out of the corner and surface
        // through the status summary instead.
        let clean_run = deleted && failures.is_empty() && irreversible.is_empty();
        if !irreversible.is_empty() {
            self.last_delete = Some("gate");
            self.open_delete_confirm(irreversible, window, cx);
        }
        if clean_run {
            let id = self.cards.add_success(
                CardKind::Delete,
                deleted_count as u64,
                any_undoable,
                std::time::Instant::now(),
            );
            self.card_focuses
                .insert(id, cx.focus_handle().tab_stop(true));
        }
        if let Some(summary) = summary::OperationSummary::from_delete_run(
            deleted_count,
            any_degraded,
            failures,
            staged.allow_permanent,
        ) {
            self.install_summary(summary, window, cx);
        }
        cx.notify();
    }

    /// Opens the permanent-delete strong confirm for `targets` and queues
    /// them as the pending deletion an allow decision consumes.
    fn open_delete_confirm(
        &mut self,
        targets: Vec<DeleteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm.is_some() || self.conflict.is_some() {
            return;
        }
        let count = targets.len();
        let preview: Vec<String> = targets
            .iter()
            .map(|target| target.name.clone())
            .take(CONFIRM_PREVIEW_LIMIT)
            .collect();
        let more = (count > CONFIRM_PREVIEW_LIMIT).then(|| {
            self.catalogs.resolve(
                "confirm.permanent_delete_more",
                &[("count", &(count - CONFIRM_PREVIEW_LIMIT).to_string())],
            )
        });
        let texts = dialogs::PermanentDeleteTexts {
            title: self.catalogs.resolve("confirm.permanent_delete_title", &[]),
            description: self.catalogs.resolve("confirm.permanent_delete_desc", &[]),
            cancel: self.catalogs.resolve("dialog.cancel", &[]),
            danger: self.catalogs.resolve(
                "action.permanent_delete_count",
                &[("count", &count.to_string())],
            ),
            more,
        };
        let cancel_focus = cx.focus_handle();
        let page = cx.entity().downgrade();
        let decision_page = page.clone();
        let closed_page = page.clone();
        dialogs::open_permanent_delete_confirm(
            texts,
            preview.clone(),
            cancel_focus.clone(),
            Rc::new(move |decision: ConfirmDecision, cx: &mut gpui::App| {
                // A failed update means the page entity is gone with the
                // window; there is no state left to record a decision on.
                let _ =
                    decision_page.update(cx, |page, cx| page.record_confirm_decision(decision, cx));
            }),
            Rc::new(move |window: &mut gpui::Window, cx: &mut gpui::App| {
                let page = closed_page.clone();
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.finish_confirm(window, cx));
                });
            }),
            window,
            cx,
        );
        self.pending_delete = targets;
        self.confirm = Some(ConfirmState {
            count,
            preview,
            decision: None,
        });
        cx.notify();
    }

    /// Records the decision the strong confirm returned and exposes it to
    /// probes. The dialog stays open until the library closes it.
    fn record_confirm_decision(&mut self, decision: ConfirmDecision, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.confirm {
            state.decision = Some(decision);
        }
        self.last_confirm = Some(decision.probe_key());
        cx.notify();
    }

    /// Marks the strong confirm closed: the gate state clears, focus returns
    /// to the page, and an allow decision starts the confirmed permanent
    /// delete of the pending entries.
    fn finish_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.confirm.take() {
            // A close path that never dispatched a decision still denies:
            // the gate must never leave a stale allow from an earlier
            // opening behind for the delete wiring to consume.
            if state.decision.is_none() {
                self.last_confirm = Some(ConfirmDecision::Deny.probe_key());
            }
            let allowed = state.decision == Some(ConfirmDecision::Allow);
            let pending = std::mem::take(&mut self.pending_delete);
            if allowed && !pending.is_empty() {
                self.spawn_delete_run(pending, true, window, cx);
            }
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Badge probe keys of one side of the open conflict comparison: the
    /// "newer" and "larger" badges the pure comparison derived.
    fn conflict_badges(&self, incoming: bool) -> Vec<&'static str> {
        let Some(state) = &self.conflict else {
            return Vec::new();
        };
        let (target, incoming_card) = dialogs::conflict::conflict_cards(&state.info);
        let card = if incoming { incoming_card } else { target };
        let mut badges = Vec::new();
        if card.newer {
            badges.push("newer");
        }
        if card.larger {
            badges.push("larger");
        }
        badges
    }

    /// Opens the overwrite-conflict decision dialog for `info` (WND-142).
    ///
    /// A dialog that is already open (strong confirm or conflict) keeps the
    /// page from stacking a second one; the caller re-asks on its next
    /// conflict. The dialog only decides: a paste conflict wiring consumes
    /// the resolution through the recorded probe state and its own callback.
    pub(crate) fn open_conflict_dialog(
        &mut self,
        info: &ConflictInfo,
        batch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm.is_some() || self.conflict.is_some() {
            return;
        }
        let model = ConflictDialogModel::new(info, batch, |key| self.catalogs.resolve(key, &[]));
        let page = cx.entity().downgrade();
        let resolution_page = page.clone();
        let closed_page = page.clone();
        let dialog_id = dialogs::conflict::open_conflict_dialog(
            model,
            self.palette.clone(),
            self.fonts.clone(),
            Rc::new(move |resolution, cx: &mut gpui::App| {
                // A failed update means the page entity is gone with the
                // window; there is no state left to record a resolution on.
                let _ = resolution_page.update(cx, |page, cx| {
                    page.record_conflict_resolution(resolution, cx)
                });
            }),
            Rc::new(
                move |id: DialogId, window: &mut gpui::Window, cx: &mut gpui::App| {
                    let page = closed_page.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = page.update(cx, |page, cx| page.finish_conflict(id, window, cx));
                    });
                },
            ),
            window,
            cx,
        );
        self.conflict = Some(ConflictState {
            dialog_id,
            info: info.clone(),
            batch,
            resolution: None,
        });
        cx.notify();
    }

    /// Records the resolution the conflict dialog returned and exposes it
    /// to probes. The dialog stays open until the library closes it.
    fn record_conflict_resolution(
        &mut self,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = &mut self.conflict {
            state.resolution = Some(resolution);
        }
        self.last_conflict = Some(resolution.probe_key());
        cx.notify();
    }

    /// Marks the conflict dialog closed: the state clears and focus returns
    /// to the page. A close path that never resolved (close icon, backdrop)
    /// records the same safe cancel as the cancel button, so no opening
    /// leaves a stale resolution behind for a paste conflict wiring to
    /// consume.
    fn finish_conflict(
        &mut self,
        dialog_id: DialogId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A deferred close from an earlier opening must not clear the state
        // of a newer conflict dialog.
        if self
            .conflict
            .as_ref()
            .is_some_and(|state| state.dialog_id == dialog_id)
            && let Some(state) = self.conflict.take()
        {
            if state.resolution.is_none() {
                self.last_conflict = Some(
                    ConflictResolution {
                        choice: ConflictChoice::Cancel,
                        apply_to_all: false,
                    }
                    .probe_key(),
                );
            }
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Rolls the newest undoable operation back through the use case.
    ///
    /// The rollback runs on the background executor (ADR-0007); the outcome
    /// lands in [`Self::staged_undo`] for the next frame's window context.
    fn begin_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While the strong confirm is open an undo must not race the pending
        // decision: a rollback under an open gate could resurrect an entry
        // the confirm is about to purge permanently.
        if self.undo_busy
            || self.delete_busy
            || self.paste_busy
            || self.confirm.is_some()
            || self.conflict.is_some()
        {
            return;
        }
        self.op_error = None;
        self.clear_summary_state();
        self.undo_busy = true;
        let ops = Rc::clone(&self.ops);
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let outcome = ops.undo_entry().await;
            let _ = this.update(cx, |page, cx| {
                if page.epoch == epoch {
                    page.staged_undo = Some(outcome);
                    cx.notify();
                }
            });
        })
        .detach();
        window.refresh();
    }

    /// Applies the staged undo outcome: any rollback that touched the
    /// filesystem reloads the page, skipped entries and failures surface
    /// their redacted reasons.
    fn consume_staged_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.staged_undo.take() else {
            return;
        };
        self.undo_busy = false;
        match result {
            Some(Ok(record)) => {
                if let Some(skip) = record.skipped.first() {
                    self.last_undo = Some("partial");
                    self.op_error = Some(skip.reason);
                } else {
                    self.last_undo = Some("done");
                }
                let conflict_names = record
                    .conflict_renames
                    .iter()
                    .map(|rename| rename.name.as_str().to_owned())
                    .collect();
                let skipped = record
                    .skipped
                    .iter()
                    .map(|skip| (skip.entry_id.clone(), skip.reason))
                    .collect();
                let names = self.known_entry_names();
                let name_of = |id: &EntryId| {
                    names
                        .iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, name)| name.clone())
                };
                if let Some(summary) = summary::OperationSummary::from_undo(
                    record.rolled_back.len(),
                    conflict_names,
                    skipped,
                    &name_of,
                ) {
                    self.install_summary(summary, window, cx);
                }
                self.reload_current_page(window, cx);
            }
            Some(Err(error)) => {
                self.last_undo = Some("failed");
                self.op_error = Some(error.message_key());
            }
            None => {
                self.last_undo = Some("empty");
            }
        }
        cx.notify();
    }

    /// Collects the selected entries of the loaded page window as clipboard
    /// entries: their snapshot identifiers plus the page-row names that
    /// bridge to the path engine. No path string is stored.
    fn selected_clipboard_entries(&self) -> Vec<ClipboardEntry> {
        self.window
            .rows()
            .iter()
            .filter_map(|row| match row {
                EntryRow::Data(entry) if self.selection.is_selected(&entry.id) => {
                    Some(ClipboardEntry {
                        entry_id: entry.id.clone(),
                        name: entry.name.clone(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Display names the loaded page window and retained clipboard know
    /// for logical entry ids. Summary detail rows resolve through this table
    /// so the view never leaves its visible page window.
    fn known_entry_names(&self) -> Vec<(EntryId, String)> {
        self.clipboard
            .entries()
            .iter()
            .map(|entry| (entry.entry_id.clone(), entry.name.as_str().to_owned()))
            .chain(self.window.rows().iter().filter_map(|row| match row {
                EntryRow::Data(entry) => Some((entry.id.clone(), entry.name.as_str().to_owned())),
                _ => None,
            }))
            .collect()
    }

    /// Copies the selected entries into the window clipboard.
    fn begin_copy(&mut self) {
        let entries = self.selected_clipboard_entries();
        self.clipboard.copy(self.location.target().clone(), entries);
    }

    /// Cuts the selected entries into the window clipboard; the cut intent
    /// survives navigation and clears only on a successful paste.
    fn begin_cut(&mut self) {
        let entries = self.selected_clipboard_entries();
        self.clipboard.cut(self.location.target().clone(), entries);
    }

    /// Pastes the clipboard content into the current directory through the
    /// transfer port.
    ///
    /// The cut intent chooses move over copy; a move within one volume is a
    /// rename and a cross-volume move degrades to copy plus delete in
    /// `winds-core` (ADR-0004). Destination-name conflicts take the
    /// keep-both auto-rename policy, so the run never replaces an occupant
    /// and never needs the overwrite confirmation. Cancellation and
    /// progress reach the page through the shared cancel token and the
    /// progress snapshot; the outcome lands in
    /// [`Self::consume_staged_paste`] on a later frame.
    fn begin_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.paste_busy
            || self.delete_busy
            || self.undo_busy
            || self.confirm.is_some()
            || self.conflict.is_some()
        {
            return;
        }
        if !self.clipboard.can_paste() {
            return;
        }
        let source = match self.clipboard.source() {
            Some(source) => source.clone(),
            None => return,
        };
        let intent = match self.clipboard.intent() {
            Some(ClipboardIntent::Cut) => PasteIntent::Move,
            _ => PasteIntent::Copy,
        };
        let request = BatchTransferRequest {
            sources: self
                .clipboard
                .entries()
                .iter()
                .map(|entry| BatchTransferSource {
                    parent: source.clone(),
                    entry_id: entry.entry_id.clone(),
                    name: entry.name.as_str().to_owned(),
                })
                .collect(),
            dest_parent: self.location.target().clone(),
            intent,
            allow_permanent_overwrite: false,
        };
        self.clear_summary_state();
        self.spawn_paste_request(request, window, cx);
    }

    /// Runs one paste batch on the background executor: creates the progress
    /// card and cancel token, then hands the request to the transfer port.
    /// Shared by the normal paste and the summary panel's failed-source retry.
    fn spawn_paste_request(
        &mut self,
        request: BatchTransferRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = CancelToken::new();
        self.paste_cancel = Some(cancel.clone());
        let card_kind = match request.intent {
            PasteIntent::Move => CardKind::PasteMove,
            PasteIntent::Copy => CardKind::PasteCopy,
        };
        let card_id = self
            .cards
            .begin_paste(card_kind, request.sources.len() as u64);
        self.card_focuses
            .insert(card_id, cx.focus_handle().tab_stop(true));
        self.paste_card = Some(card_id);
        let progress = Arc::new(Mutex::new(None));
        self.paste_progress = Arc::clone(&progress);
        self.op_error = None;
        self.paste_busy = true;
        let ops = Rc::clone(&self.ops);
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let outcome = ops
                .paste_batch(
                    request,
                    cancel,
                    move |snapshot: TransferProgress| {
                        *progress
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
                    },
                    // Destination-name conflicts keep both entries: the pasted
                    // entry takes the smallest free suffix and the run never
                    // destroys data it was not asked to destroy.
                    |_info: &winds_app::usecases::entry_ops::ConflictInfo| CollisionDecision {
                        action: CollisionAnswer::KeepBoth,
                        apply_to_remaining: true,
                    },
                )
                .await;
            let _ = this.update(cx, |page, cx| {
                // A navigation while the run was in flight owns the page
                // now; its state was already reset and the outcome is stale.
                if page.epoch == epoch {
                    page.staged_paste = Some(outcome);
                    cx.notify();
                }
            });
        })
        .detach();
        window.refresh();
    }

    /// Applies the staged paste outcome: a fully successful cut clears the
    /// clipboard, a cancelled or failed run keeps it so the move can be
    /// retried; any run that touched the filesystem reloads the page.
    fn consume_staged_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.staged_paste.take() else {
            return;
        };
        self.paste_busy = false;
        self.paste_cancel = None;
        let now = std::time::Instant::now();
        match result {
            Ok(record) => {
                let failures = !record.failures.is_empty()
                    || !record.skipped.is_empty()
                    || record.cancelled_unprocessed > 0;
                self.last_paste = Some(if failures { "partial" } else { "done" });
                if let Some(id) = self.paste_card.take() {
                    self.card_focuses.remove(&id);
                    if failures || record.undo_degraded {
                        // Partial failures, cancelled runs and undo
                        // degradation never linger in the corner; their
                        // terminal state belongs to the status summary
                        // (WND-133).
                        self.cards.drop_card(id);
                    } else {
                        self.cards.finish_running(id, record.undoable, now);
                    }
                }
                if let Some(failure) = record.failures.first() {
                    self.op_error = Some(failure.1);
                }
                // Build the retry intent before paste_finished clears a cut
                // clipboard; names resolve only from the loaded window and
                // the retained clipboard.
                let names = self.known_entry_names();
                let name_of = |id: &EntryId| {
                    names
                        .iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, name)| name.clone())
                };
                let retry = self.clipboard.source().and_then(|_| {
                    let retry_names: Vec<String> = record
                        .failures
                        .iter()
                        .filter_map(|(id, _)| name_of(id))
                        .collect();
                    (!retry_names.is_empty()).then(|| summary::RetryIntent::Paste {
                        names: retry_names,
                        intent: match self.clipboard.intent() {
                            Some(ClipboardIntent::Cut) => PasteIntent::Move,
                            _ => PasteIntent::Copy,
                        },
                    })
                });
                if let Some(summary) =
                    summary::OperationSummary::from_paste_run(&record, &name_of, retry)
                {
                    self.install_summary(summary, window, cx);
                }
                self.clipboard.paste_finished(!failures);
                self.reload_current_page(window, cx);
            }
            Err(error) => {
                if let Some(id) = self.paste_card.take() {
                    self.card_focuses.remove(&id);
                    self.cards.drop_card(id);
                }
                let cancelled = matches!(
                    error,
                    OperationsPortError::CancelledBeforeStart
                        | OperationsPortError::Core(OperationsError::Cancelled { .. })
                );
                self.last_paste = Some(if cancelled { "cancelled" } else { "failed" });
                self.op_error = Some(error.message_key());
                self.install_summary(
                    summary::OperationSummary::whole_run_error(error.message_key(), cancelled),
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Drops every async-operation state when the page moves to another
    /// epoch: staged delete, undo and paste outcomes, in-flight flags, the
    /// pending deletion behind a confirm that no longer applies, and the
    /// running paste whose transfer stops at its next cancellation point.
    fn reset_async_op_state(&mut self) {
        self.pending_delete = Vec::new();
        self.delete_busy = false;
        self.staged_delete = None;
        self.undo_busy = false;
        self.staged_undo = None;
        if let Some(cancel) = self.paste_cancel.take() {
            cancel.cancel();
        }
        self.paste_busy = false;
        self.staged_paste = None;
        self.op_error = None;
        // Cards of the old epoch never outlive their directory; the undo
        // stack keeps the transactions reachable through the menu command.
        self.cards.clear();
        self.paste_card = None;
        self.card_focuses.clear();
        self.clear_summary_state();
        self.notice_open = false;
        self.notice_decision = None;
    }

    /// Starts the inline rename editor on the focused or selected row.
    fn begin_inline_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.is_some()
            || self.edit_ready.is_some()
            || self.staged_edit.is_some()
            || self.edit_busy
        {
            return;
        }
        let row = self
            .focused_row
            .or_else(|| self.visible_selected_rows().first().copied());
        let Some(EntryRow::Data(entry)) = row.and_then(|row| self.window.row(row)) else {
            return;
        };
        self.open_editor_for_entry(
            entry.id.clone(),
            entry.name.as_str().to_owned(),
            entry.name.as_str().to_owned(),
            EditOrigin::Rename,
            window,
            cx,
        );
    }

    /// Creates a new entry with the localized default name; the editor opens
    /// on its row once the reload brings it in.
    fn begin_create(&mut self, origin: EditOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.is_some()
            || self.edit_ready.is_some()
            || self.staged_edit.is_some()
            || self.edit_busy
        {
            return;
        }
        let default_name = self.catalogs.resolve(origin.default_name_key(), &[]);
        let parent = self.location.target().clone();
        let ops = Rc::clone(&self.ops);
        let epoch = self.epoch;
        self.edit_busy = true;
        cx.spawn(async move |this, cx| {
            let result = match origin {
                EditOrigin::NewFolder => ops.create_folder(&parent, &default_name).await,
                EditOrigin::NewFile => ops.create_file(&parent, &default_name).await,
                EditOrigin::Rename => unreachable!("create never runs with a rename origin"),
            };
            let _ = this.update(cx, |page, cx| {
                // A navigation while the create was in flight owns the page
                // now; its state was already reset and the outcome is stale.
                if page.epoch == epoch {
                    page.staged_edit = Some(StagedEditOutcome {
                        origin,
                        rename: None,
                        blur_draft: None,
                        result,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
        window.refresh();
    }

    /// Builds the editor input for one entry, takes the editing focus and
    /// installs the submit subscription. `row_name` is the name a commit
    /// addresses the entry through; `initial` is the draft it starts with.
    fn open_editor_for_entry(
        &mut self,
        target: EntryId,
        row_name: String,
        initial: String,
        origin: EditOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(initial.to_owned(), window, cx);
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |_this, _state, event: &InputEvent, window, cx| {
                let event = event.clone();
                cx.defer_in(window, move |this, window, cx| {
                    this.on_edit_input_event(event, window, cx);
                });
            },
        );
        self._subscriptions.push(subscription);
        self.edit_error = None;
        self.inline_edit = Some(InlineEditState {
            input,
            target,
            row_name,
            origin,
            draft_version: 0,
        });
        cx.notify();
    }

    /// Handles the editor input's change, submit and blur events.
    fn on_edit_input_event(
        &mut self,
        event: InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                // The draft moved on: any error shown for an older draft is
                // obsolete, and the revision the next commit submits with.
                if let Some(edit) = &mut self.inline_edit {
                    edit.draft_version += 1;
                }
                if self.edit_error.take().is_some() {
                    cx.notify();
                }
            }
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => self.commit_inline_edit(window, cx),
            InputEvent::Blur => self.on_edit_blur(window, cx),
            _ => {}
        }
    }

    /// Blur of the editor input (WND-136): an unchanged or empty draft
    /// cancels the edit without touching anything; a non-empty change tries
    /// to commit without taking the focus back. The editor closes either
    /// way — the focus already belongs to whatever the user clicked, and a
    /// failed blur commit keeps its draft in the stash instead of forcing
    /// the editor open again.
    fn on_edit_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.inline_edit.as_ref() else {
            return;
        };
        let draft = edit.input.read(cx).value().to_string();
        if edit.row_name == draft || draft.trim().is_empty() {
            // A quiet cancel: the focus already belongs to whatever the
            // user clicked, so it is left where it is.
            self.inline_edit = None;
            self.edit_error = None;
            cx.notify();
            return;
        }
        // Capture everything the commit needs before the editor leaves.
        let target = edit.target.clone();
        let row_name = edit.row_name.clone();
        let origin = edit.origin;
        if self.edit_busy || self.staged_edit.is_some() {
            // A commit from this editor is already in flight: keep the last
            // typed draft for its outcome and stay out of the way.
            self.pending_blur_draft = Some(draft);
            self.inline_edit = None;
            self.edit_error = None;
            cx.notify();
            return;
        }
        self.inline_edit = None;
        self.edit_error = None;
        self.spawn_inline_rename(target, row_name, draft, origin, None, window, cx);
    }

    /// Reads the draft name and hands the mutation to the use case; the
    /// outcome lands in [`Self::consume_staged_edit`] on a later frame. An
    /// empty draft never reaches the engine: the immediate redacted hint
    /// keeps the editor, its draft and its focus in place.
    fn commit_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.inline_edit.as_ref() else {
            return;
        };
        if self.staged_edit.is_some() || self.edit_busy {
            return;
        }
        let name = edit.input.read(cx).value().to_string();
        if name.trim().is_empty() {
            self.edit_error = Some(MessageKey::PATHS_INVALID_ENTRY_NAME);
            cx.notify();
            return;
        }
        let target = edit.target.clone();
        let row_name = edit.row_name.clone();
        let origin = edit.origin;
        let version = edit.draft_version;
        self.spawn_inline_rename(target, row_name, name, origin, Some(version), window, cx);
    }

    /// Spawns one rename request on the background executor (ADR-0007).
    ///
    /// The outcome is staged with the editor context the submit captured so
    /// a response arriving after the editor closed still knows which entry
    /// and draft it belongs to.
    #[allow(clippy::too_many_arguments)]
    fn spawn_inline_rename(
        &mut self,
        target: EntryId,
        row_name: String,
        new_name: String,
        origin: EditOrigin,
        version: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_busy = true;
        let parent = self.location.target().clone();
        let ops = Rc::clone(&self.ops);
        let epoch = self.epoch;
        cx.spawn(async move |this, cx| {
            let result = ops.rename_entry(&parent, &row_name, &new_name).await;
            let _ = this.update(cx, |page, cx| {
                // A navigation while the rename was in flight owns the page
                // now; its state was already reset and the outcome is stale.
                if page.epoch == epoch {
                    page.staged_edit = Some(StagedEditOutcome {
                        origin,
                        rename: Some(RenameCommitContext {
                            target,
                            row_name,
                            submitted_name: new_name,
                            version,
                        }),
                        blur_draft: page.pending_blur_draft.take(),
                        result,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
        window.refresh();
    }

    /// Drops every inline-editor state when the page moves to another epoch
    /// (navigation or a sort re-request): the open editor, a pending
    /// post-create opening, a staged outcome, the in-flight flag, the
    /// stashed blur draft and its pending capture.
    fn reset_inline_edit_state(&mut self) {
        self.inline_edit = None;
        self.edit_ready = None;
        self.staged_edit = None;
        self.edit_busy = false;
        self.edit_error = None;
        self.edit_stash = None;
        self.pending_blur_draft = None;
    }

    /// Leaves the editor without committing; focus returns to the list.
    fn cancel_inline_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_edit.is_none() {
            return;
        }
        self.inline_edit = None;
        self.edit_error = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Defers the staged mutation result, the delete and undo outcomes and
    /// the post-create editor opening into window-backed callbacks, so async
    /// completions never need a window handle of their own.
    fn pump_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.staged_edit.is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.consume_staged_edit(window, cx);
            });
        }
        if self.staged_delete.is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.consume_staged_delete(window, cx);
            });
        }
        if self.staged_undo.is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.consume_staged_undo(window, cx);
            });
        }
        if self.staged_paste.is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.consume_staged_paste(window, cx);
            });
        }
        // The post-create reload must have filled the rows before its entry
        // can be found; a pending fill re-queues the opening on the next frame.
        if self.edit_ready.is_some() && self.pending.is_none() {
            cx.defer_in(window, |this, window, cx| {
                this.open_ready_editor(window, cx);
            });
        }
    }

    /// Absolute row index carrying `target`, if the loaded page window shows it.
    fn row_of_entry(&self, target: &EntryId) -> Option<usize> {
        for (offset, row) in self.window.rows().iter().enumerate() {
            if let EntryRow::Data(data) = row
                && &data.id == target
            {
                return Some(self.window.start() + offset);
            }
        }
        None
    }

    /// Applies the staged mutation outcome (WND-136): a success closes the
    /// editor and reloads the page (a create also queues its editor for the
    /// reloaded row); a failure keeps an open editor with its draft and
    /// shows the redacted reason in the bubble below it, and when the
    /// editor already left through a blur the draft is stashed behind the
    /// non-modal continue-edit action instead. A rename outcome whose draft
    /// revision has moved on since the submit is stale and is dropped
    /// without touching the newer draft.
    fn consume_staged_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(outcome) = self.staged_edit.take() else {
            return;
        };
        self.edit_busy = false;
        let Some(rename) = outcome.rename else {
            // A create outcome: no editor is open while it runs, so no
            // draft revision guards it.
            match outcome.result {
                Ok(mutation) => {
                    self.edit_error = None;
                    self.last_edit_commit = Some(outcome.origin.probe_key());
                    self.edit_ready = Some(EditReady {
                        name: mutation.name.as_str().to_owned(),
                        origin: outcome.origin,
                        misses: 0,
                    });
                    if mutation.degraded {
                        self.install_summary(
                            summary::OperationSummary::degraded_mutation(),
                            window,
                            cx,
                        );
                    }
                    self.reload_current_page(window, cx);
                }
                Err(error) => {
                    self.edit_error = Some(error.message_key());
                }
            }
            cx.notify();
            return;
        };
        let stale = self.inline_edit.as_ref().is_some_and(|edit| {
            rename
                .version
                .is_some_and(|version| edit.draft_version != version)
        });
        if stale {
            // The user kept typing after the submit: the response belongs
            // to an older draft and must not close the editor, surface an
            // error into it, or reload over the row being edited.
            return;
        }
        match outcome.result {
            Ok(mutation) => {
                self.edit_error = None;
                self.edit_stash = None;
                self.last_edit_commit = Some(outcome.origin.probe_key());
                if mutation.degraded {
                    self.install_summary(
                        summary::OperationSummary::degraded_mutation(),
                        window,
                        cx,
                    );
                }
                if self.inline_edit.take().is_some() {
                    // The editor was still open: return focus to the list.
                    window.focus(&self.focus, cx);
                }
                // A blur commit closes the editor before its outcome; the
                // focus already belongs to whatever the user clicked.
                self.reload_current_page(window, cx);
            }
            Err(error) => {
                let key = error.message_key();
                if self.inline_edit.is_some() {
                    // Enter failure: the editor keeps its focus and draft,
                    // the bubble under it carries the reason, and any input
                    // change clears the message again.
                    self.edit_error = Some(key);
                } else {
                    // Blur failure: no focus steal, no modal. The row still
                    // shows the original value and the last typed draft
                    // waits in the stash for the continue-edit action.
                    self.edit_stash = Some(EditDraftStash {
                        origin: outcome.origin,
                        target: rename.target,
                        row_name: rename.row_name,
                        draft: outcome.blur_draft.unwrap_or(rename.submitted_name),
                    });
                    self.edit_error = Some(key);
                }
            }
        }
        cx.notify();
    }

    /// Restores the stashed draft of a failed blur commit into a reopened
    /// editor on the same entry. A stash whose entry no longer shows is
    /// dropped: there is no row left to anchor the editor to.
    fn resume_stashed_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stash) = self.edit_stash.take() else {
            return;
        };
        self.edit_error = None;
        if self.row_of_entry(&stash.target).is_some() {
            self.open_editor_for_entry(
                stash.target,
                stash.row_name,
                stash.draft,
                stash.origin,
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// Opens the editor on the created entry once the reload shows its row.
    fn open_ready_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ready) = self.edit_ready.take() else {
            return;
        };
        if self.inline_edit.is_some() {
            return;
        }
        let mut found = None;
        for (offset, row) in self.window.rows().iter().enumerate() {
            if let EntryRow::Data(data) = row
                && data.name.as_str() == ready.name
            {
                found = Some((self.window.start() + offset, data.id.clone()));
                break;
            }
        }
        let Some((row, entry_id)) = found else {
            // The reload may not have filled the page yet; a bounded wait
            // keeps a created entry outside the loaded window from blocking
            // later renames and creates forever.
            if self.failed.is_none() && ready.misses < MAX_EDIT_READY_MISSES {
                self.edit_ready = Some(EditReady {
                    misses: ready.misses + 1,
                    ..ready
                });
            }
            return;
        };
        let Some(EntryRow::Data(entry)) = self.window.row(row) else {
            return;
        };
        self.selection.select_one(entry_id.clone());
        self.focused_row = Some(row);
        self.open_editor_for_entry(
            entry_id,
            entry.name.as_str().to_owned(),
            entry.name.as_str().to_owned(),
            ready.origin,
            window,
            cx,
        );
    }

    /// Re-enumerates the current location's page without navigation, so
    /// on-disk mutations from the editor show up. The fresh request carries
    /// no snapshot, which forces the engine past any unchanged short-cut.
    fn reload_current_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.failed = None;
        self.failed_range = None;
        let total = self.window.total();
        let range = if total == 0 {
            PageRange {
                start: 0,
                page_size: LIST_PAGE_SIZE,
            }
        } else {
            let viewport_height = f32::from(window.viewport_size().height);
            let list_height = (viewport_height - LIST_CHROME_H).max(0.0);
            let scroll_y = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
            let visible = visible_rows(scroll_y, list_height, self.palette.row_h, total);
            self.window
                .request_for_visible(visible, LIST_PAGE_SIZE)
                .unwrap_or(PageRange {
                    start: 0,
                    page_size: LIST_PAGE_SIZE,
                })
        };
        self.request_page_with(range, None, self.sort.intent(), cx);
    }

    fn render_body(
        &self,
        on_row_click: RowClickHandler,
        on_row_menu: RowMenuHandler,
        edit_cell: Option<(usize, Entity<InputState>)>,
        edit_error: Option<String>,
    ) -> AnyElement {
        if let Some(key) = self.failed {
            let message = self.catalogs.resolve(key.as_str(), &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        if !self.loaded_once || (self.window.total() == 0 && self.pending.is_some()) {
            let message = self.catalogs.resolve("list.loading", &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        if self.window.total() == 0 {
            let message = self.catalogs.resolve("list.empty", &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        tables::render_virtual_list(
            Rc::clone(&self.window),
            Rc::new(self.visible_selected_rows()),
            self.focused_row,
            &self.scroll,
            &self.palette,
            &self.fonts,
            &self.type_labels,
            on_row_click,
            on_row_menu,
            edit_cell,
            edit_error,
        )
    }

    /// The non-interactive bubble below the editor, when the last inline
    /// edit was rejected: the redacted reason, plus the continue-edit
    /// action while a blur failure holds a stashed draft. The bubble
    /// anchors to the edited row's bottom edge and flips above the row near
    /// the client area's bottom edge; without a visible row it sits above
    /// the list body's bottom edge.
    fn edit_bubble_element(
        &self,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.edit_error?;
        let message = self.catalogs.resolve(key.as_str(), &[]);
        let continue_label = self
            .edit_stash
            .is_some()
            .then(|| self.catalogs.resolve("action.continue_edit", &[]));
        let on_continue: Option<regions::EditContinueHandler> =
            self.edit_stash.is_some().then(|| {
                Rc::new(cx.listener(|this, _, window, cx| {
                    this.resume_stashed_edit(window, cx);
                })) as regions::EditContinueHandler
            });

        // The row the rejection belongs to: the open editor's target, or
        // the entry whose row still shows the original value.
        let anchor_row = self
            .inline_edit
            .as_ref()
            .and_then(|edit| self.row_of_entry(&edit.target))
            .or_else(|| {
                self.edit_stash
                    .as_ref()
                    .and_then(|stash| self.row_of_entry(&stash.target))
            });
        let body_height = (viewport_height - regions::LIST_CHROME_H).max(0.0);
        let row_height = self.palette.row_h;
        let scroll_y = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let top = match anchor_row {
            Some(row) => {
                let editor_top = row as f32 * row_height - scroll_y;
                let editor_bottom = editor_top + row_height;
                winds_view_logic::bubble::bubble_anchor(
                    editor_top,
                    editor_bottom,
                    body_height,
                    regions::EDIT_BUBBLE_H,
                    6.0,
                )
                .top
            }
            None => (body_height - regions::EDIT_BUBBLE_H).max(0.0),
        };
        Some(regions::render_edit_bubble(
            &self.palette,
            &self.fonts,
            message,
            continue_label,
            on_continue,
            top,
            regions::EDIT_BUBBLE_LEFT_X,
        ))
    }
}

impl<P: DirectoryPort + 'static> Render for ProductPage<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_page(window, cx);
        self.pump_deferred(window, cx);
        let on_row_click: RowClickHandler = Rc::new(cx.listener(
            |this, (row, modifiers): &(usize, LogicalModifiers), gpui_window, cx| {
                this.on_row_clicked(*row, *modifiers, gpui_window, cx);
            },
        ));
        let on_row_menu: RowMenuHandler = Rc::new(cx.listener(
            |this, position: &Point<Pixels>, gpui_window, cx| {
                this.on_row_context_menu(position, gpui_window, cx);
            },
        ));
        let edit_cell = self.inline_edit.as_ref().and_then(|edit| {
            self.row_of_entry(&edit.target)
                .map(|row| (row, edit.input.clone()))
        });
        // The rejection rides with the focused input as its accessible
        // label while the editor is open; the bubble node carries it
        // visually and for assistive tech.
        let edit_error = self
            .inline_edit
            .is_some()
            .then(|| {
                self.edit_error
                    .map(|key| self.catalogs.resolve(key.as_str(), &[]))
            })
            .flatten();
        let viewport_height = f32::from(window.viewport_size().height);
        let bubble = self.edit_bubble_element(viewport_height, cx);
        // The card group keeps one animation frame loop alive only while a
        // card is on screen; once the group empties the loop stops.
        let cards_need_frames = self.pump_cards(window, cx);
        let summary_need_frames = self.pump_summary(window, cx);
        // The listeners borrow the id by reference; the card handlers hand
        // it over by value, so a thin adapter bridges the two shapes.
        let on_card_cancel: CardHandler = {
            let listener =
                cx.listener(|this, id: &u64, window, cx| this.on_card_cancel(*id, window, cx));
            Rc::new(move |id, window: &mut Window, cx: &mut App| listener(&id, window, cx))
        };
        let on_card_undo: CardHandler = {
            let listener =
                cx.listener(|this, id: &u64, window, cx| this.on_card_undo(*id, window, cx));
            Rc::new(move |id, window: &mut Window, cx: &mut App| listener(&id, window, cx))
        };
        let on_card_close: CardHandler = {
            let listener =
                cx.listener(|this, id: &u64, window, cx| this.on_card_close(*id, window, cx));
            Rc::new(move |id, window: &mut Window, cx: &mut App| listener(&id, window, cx))
        };
        let on_fold_clicked: CardHandler = {
            let listener =
                cx.listener(|this, id: &u64, window, cx| this.on_fold_clicked(*id, window, cx));
            Rc::new(move |id, window: &mut Window, cx: &mut App| listener(&id, window, cx))
        };
        let on_card_hover: cards::CardHoverHandler = {
            let listener = cx.listener(|this, (id, hovered): &(u64, bool), window, cx| {
                this.on_card_hover(*id, hovered, window, cx)
            });
            Rc::new(move |id, hovered, window: &mut Window, cx: &mut App| {
                listener(&(id, hovered), window, cx)
            })
        };
        // Build summary handlers before taking immutable borrows of the
        // reminder and summary state for the overlay elements.
        let on_reminder_view_listener =
            cx.listener(|this, _: &gpui::ClickEvent, window, cx| this.on_reminder_view(window, cx));
        let on_reminder_view: summary::SlotToggleHandler =
            Rc::new(move |event, window, cx| on_reminder_view_listener(event, window, cx));
        let on_reminder_active_listener = cx.listener(|this, active: &bool, window, cx| {
            this.on_reminder_active(active, window, cx)
        });
        let on_reminder_active: summary::ReminderActiveHandler =
            Rc::new(move |active, window, cx| on_reminder_active_listener(&active, window, cx));
        let extra_top = self.reminder.as_ref().and_then(|(state, focus)| {
            let summary = self.summary.as_ref()?;
            Some(summary::render_reminder_card(
                &self.palette,
                &self.fonts,
                summary::slot_text(&self.catalogs, summary),
                self.catalogs.resolve("summary.action.view_details", &[]),
                state,
                Instant::now(),
                cx.reduce_motion(),
                focus,
                on_reminder_view.clone(),
                on_reminder_active.clone(),
            ))
        });
        let cards_overlay = cards::render_card_group(
            &self.palette,
            &self.fonts,
            &self.catalogs,
            &self.card_texts(),
            &self.cards,
            &self.card_focuses,
            std::time::Instant::now(),
            cx.reduce_motion(),
            self.palette.status_h + cards::CARD_MARGIN,
            on_card_cancel,
            on_card_undo,
            on_card_close,
            on_fold_clicked,
            on_card_hover,
            extra_top,
        );
        let on_summary_toggle_listener = cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
            this.toggle_summary_panel(window, cx)
        });
        let on_summary_toggle: summary::SlotToggleHandler =
            Rc::new(move |event, window, cx| on_summary_toggle_listener(event, window, cx));
        let summary_slot = self.summary.as_ref().map(|summary| {
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx: &mut App| {
                    cx.stop_propagation()
                })
                .child(summary::render_summary_slot(
                    &self.palette,
                    &self.fonts,
                    &self.catalogs,
                    summary,
                    self.summary_open,
                    &self.summary_focus,
                    on_summary_toggle.clone(),
                ))
                .into_any_element()
        });
        let summary_panel = if self.summary_open {
            self.summary.as_ref().map(|summary| {
                let now = Instant::now();
                let entrance = self
                    .summary_opened_at
                    .map(|opened_at| {
                        if cx.reduce_motion() {
                            1.0
                        } else {
                            (now.duration_since(opened_at).as_secs_f32()
                                / summary::SUMMARY_FADE.as_secs_f32())
                            .min(1.0)
                        }
                    })
                    .unwrap_or(1.0);
                let on_close_listener =
                    cx.listener(|this, _: &(), window, cx| this.close_summary_panel(window, cx));
                let on_close: summary::SummaryHandler =
                    Rc::new(move |window, cx| on_close_listener(&(), window, cx));
                let on_retry_listener =
                    cx.listener(|this, _: &(), window, cx| this.on_summary_retry(window, cx));
                let on_retry: summary::SummaryHandler =
                    Rc::new(move |window, cx| on_retry_listener(&(), window, cx));
                let on_row_listener =
                    cx.listener(|this, (group, row): &(usize, usize), window, cx| {
                        this.on_summary_row(*group, *row, window, cx)
                    });
                let on_row: summary::SummaryRowHandler = Rc::new(move |group, row, window, cx| {
                    on_row_listener(&(group, row), window, cx)
                });
                summary::render_summary_panel(
                    &self.palette,
                    &self.fonts,
                    &self.catalogs,
                    summary,
                    window.viewport_size(),
                    &self.summary_panel_focus,
                    &self.summary_retry_focus,
                    &self.summary_close_focus,
                    entrance,
                    on_close,
                    on_retry,
                    on_row,
                )
            })
        } else {
            None
        };
        let ops_slot = self.render_ops_button(cx);
        let body = div()
            .size_full()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_row_context_menu(&event.position, window, cx);
                }),
            )
            .child(self.render_body(on_row_click, on_row_menu, edit_cell, edit_error))
            .into_any_element();
        let address = self.render_address_region(cx);
        let status = self.status_text();
        let menu_overlay = self
            .open_menu
            .as_ref()
            .map(|(menu, _)| menus::menu_overlay(menu.clone(), self.menu_position));
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(self.palette.canvas)
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if this.summary_open {
                        this.close_summary_panel(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(Self::on_show_context_menu))
            .on_action(cx.listener(|this, _: &menus::MenuOpenEntry, window, cx| {
                this.on_menu_command(MenuCommand::OpenEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuRenameEntry, window, cx| {
                this.on_menu_command(MenuCommand::RenameEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuDeleteEntry, window, cx| {
                this.on_menu_command(MenuCommand::DeleteEntry, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &menus::MenuDeleteEntryPermanent, window, cx| {
                    this.on_menu_command(MenuCommand::PermanentDeleteEntry, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &menus::MenuNewFolder, window, cx| {
                this.on_menu_command(MenuCommand::NewFolder, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuNewFile, window, cx| {
                this.on_menu_command(MenuCommand::NewFile, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuRefresh, window, cx| {
                this.on_menu_command(MenuCommand::Refresh, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuUndoEntry, window, cx| {
                this.on_menu_command(MenuCommand::UndoEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuCopyEntry, window, cx| {
                this.on_menu_command(MenuCommand::CopyEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuCutEntry, window, cx| {
                this.on_menu_command(MenuCommand::CutEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuPasteEntry, window, cx| {
                this.on_menu_command(MenuCommand::PasteEntry, window, cx);
            }))
            .on_action(cx.listener(|this, _: &menus::MenuSelectAll, window, cx| {
                this.on_menu_command(MenuCommand::SelectAll, window, cx);
            }))
            .child(address)
            .child(regions::render_list_region(
                &self.palette,
                &self.fonts,
                &self.columns,
                &self.sort_labels,
                HeaderSortState {
                    intent: self.sort.intent(),
                },
                cx.listener(|this, field: &SortField, _window, cx| {
                    this.on_sort_column_clicked(*field, cx);
                }),
                body,
                bubble,
            ))
            .child(regions::render_status_bar(
                &self.palette,
                &self.fonts,
                &status,
                ops_slot,
                summary_slot,
            ))
            .on_key_down(cx.listener(Self::on_key_down))
            .children(menu_overlay)
            .children(cards_overlay)
            .children(summary_panel);
        if cards_need_frames || summary_need_frames {
            window.request_animation_frame();
        }
        root
    }
}

/// Classifies a selection's absolute row numbers into the menu target kind
/// (WND-137).
///
/// `visible_selected_rows` carries absolute snapshot row numbers, so the
/// single-selection branch resolves the row through the window's
/// absolute-index accessor — indexing the page slice directly would read the
/// row `start()` positions further into the page and misclassify scrolled
/// selections.
fn menu_target_kind_for(window: &PageWindow, selected_rows: &[usize]) -> MenuTargetKind {
    match selected_rows.len() {
        0 => MenuTargetKind::Background,
        1 => {
            let folder = window.row(selected_rows[0]).is_some_and(
                |row| matches!(row, EntryRow::Data(entry) if entry.kind == EntryKind::Directory),
            );
            if folder {
                MenuTargetKind::SingleFolder
            } else {
                MenuTargetKind::SingleFile
            }
        }
        count if count <= OPEN_SELECTION_LIMIT => MenuTargetKind::MultiWithinOpenLimit,
        _ => MenuTargetKind::MultiOverOpenLimit,
    }
}

#[cfg(test)]
mod cards_tests;
#[cfg(test)]
mod delete_undo_tests;
#[cfg(test)]
mod inline_edit_tests;
#[cfg(test)]
mod menu_target_tests;
#[cfg(test)]
mod paste_tests;
#[cfg(test)]
mod summary_tests;
