//! Overwrite-conflict dialog (WND-142): the in-operation decision for a
//! destination-name collision, built on the component library `Dialog`.
//!
//! The dialog only decides: it returns one of four intents (skip, keep both,
//! replace, cancel) plus the apply-to-all flag, and never transfers anything.
//! Paste wiring lands with its consuming ticket. Design rules come from
//! `docs/design/file-operations-ui.md`: 560px width, two equal neutral
//! cards side by side (no colored border pre-selecting a side), role label,
//! file name with a file icon, newer/larger badges derived from a pure
//! comparison, and monospaced size/time. An undoable overwrite shows a
//! plain primary button with the session-undo hint and takes the initial
//! focus; an irreversible one switches to the solid danger button and
//! forces the initial focus onto cancel. Escape, the close icon and the
//! cancel button all resolve to the same safe cancel intent.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    App, ElementId, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::*, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter, DialogId};
use winds_core::operations::ConflictInfo;

use super::super::tables::{format_size, format_timestamp};
use super::super::theme::{Fonts, Palette};

/// Width of the conflict dialog in logical pixels (design baseline).
const CONFLICT_WIDTH: f32 = 560.0;
/// Side length of the file icon drawn next to each card's name.
const ICON_SLOT: f32 = 16.0;

/// The intent the user chose inside the conflict dialog.
///
/// The probe key is locale-independent so tests and probe steps assert
/// decisions without knowing the UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    /// Skip the conflicting entry and continue the batch.
    Skip,
    /// Keep both entries; the pasted entry takes an incremental suffix.
    KeepBoth,
    /// Replace the occupant at the destination.
    Replace,
    /// Cancel: the undecided entry and every remaining one do not run.
    Cancel,
}

impl ConflictChoice {
    /// Stable probe key of the choice.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::KeepBoth => "keep_both",
            Self::Replace => "replace",
            Self::Cancel => "cancel",
        }
    }
}

/// One resolved conflict dialog: the chosen intent and whether it applies to
/// every later conflict of the same batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictResolution {
    /// The intent the user chose.
    pub choice: ConflictChoice,
    /// Whether the "apply to all remaining conflicts" box was checked.
    pub apply_to_all: bool,
}

impl ConflictResolution {
    /// Stable probe key of the resolution: the choice, plus `+all` when the
    /// apply-to-all box was checked.
    pub fn probe_key(self) -> String {
        let choice = self.choice.probe_key();
        if self.apply_to_all {
            format!("{choice}+all")
        } else {
            choice.to_owned()
        }
    }
}

/// What one comparison card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictCard {
    /// File name of the entry on this side.
    pub name: String,
    /// Formatted size of the entry; empty when unknown.
    pub size: String,
    /// Formatted modification time; empty when unknown.
    pub modified: String,
    /// Whether this side carries the "newer" badge.
    pub newer: bool,
    /// Whether this side carries the "larger" badge.
    pub larger: bool,
}

/// Which side of a comparison carries a difference badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Target,
    Incoming,
}

/// Which side is newer; `None` when either modification time is unknown or
/// both are equal, so no side gets a badge.
fn newer_side(occupant: Option<i64>, incoming: Option<i64>) -> Option<Side> {
    match (occupant, incoming) {
        (Some(occupant), Some(incoming)) if incoming != occupant => Some(if incoming > occupant {
            Side::Incoming
        } else {
            Side::Target
        }),
        _ => None,
    }
}

/// Which side is larger; `None` when either size is unknown or both are
/// equal.
fn larger_side(occupant: Option<u64>, incoming: Option<u64>) -> Option<Side> {
    match (occupant, incoming) {
        (Some(occupant), Some(incoming)) if incoming != occupant => Some(if incoming > occupant {
            Side::Incoming
        } else {
            Side::Target
        }),
        _ => None,
    }
}

fn unix_time(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

/// Builds the two comparison cards from the engine's conflict metadata: the
/// target (occupant) card first, the incoming card second. Sizes and times
/// reuse the list column formatting so the dialog never shows a second
/// number format.
pub fn conflict_cards(info: &ConflictInfo) -> (ConflictCard, ConflictCard) {
    let newer = newer_side(info.occupant.modified_unix, info.incoming.modified_unix);
    let larger = larger_side(info.occupant.size, info.incoming.size);
    let card = |size: Option<u64>, modified: Option<i64>, side: Side| ConflictCard {
        name: info.name.as_str().to_owned(),
        size: size.map(format_size).unwrap_or_default(),
        modified: format_timestamp(modified.map(unix_time)),
        newer: newer == Some(side),
        larger: larger == Some(side),
    };
    (
        card(
            info.occupant.size,
            info.occupant.modified_unix,
            Side::Target,
        ),
        card(
            info.incoming.size,
            info.incoming.modified_unix,
            Side::Incoming,
        ),
    )
}

/// Every label the conflict dialog renders, resolved by the caller so this
/// module stays free of locale concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictTexts {
    /// Dialog title naming the collision.
    pub title: String,
    /// Label of the apply-to-all checkbox.
    pub apply_all: String,
    /// Role label of the target (occupant) card.
    pub role_target: String,
    /// Role label of the incoming card.
    pub role_incoming: String,
    /// Label of the "newer" badge.
    pub newer: String,
    /// Label of the "larger" badge.
    pub larger: String,
    /// Label of the skip button.
    pub skip: String,
    /// Label of the keep-both button.
    pub keep_both: String,
    /// Label of the replace button: "replace" when undoable, "permanently
    /// overwrite" otherwise.
    pub replace: String,
    /// Label of the cancel button: "cancel" for a single conflict, "cancel
    /// remaining" inside a batch.
    pub cancel: String,
    /// Hint explaining what the replace button keeps or gives up (session
    /// undo, or no recovery).
    pub replace_hint: String,
    /// Batch-only hint that already handled entries are not rolled back.
    pub cancel_hint: Option<String>,
}

/// Everything the conflict dialog renders plus its two behavior switches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictDialogModel {
    /// The target and incoming comparison cards.
    pub cards: (ConflictCard, ConflictCard),
    /// Resolved labels.
    pub texts: ConflictTexts,
    /// Whether the replace keeps the occupant restorable through the
    /// session staging area; picks primary vs danger and the initial focus.
    pub undoable: bool,
    /// Whether the conflict belongs to a batch paste.
    pub batch: bool,
}

impl ConflictDialogModel {
    /// Assembles the model from the engine's conflict metadata, the batch
    /// flag, and a label resolver over locale keys.
    pub fn new(info: &ConflictInfo, batch: bool, resolve: impl Fn(&str) -> String) -> Self {
        let undoable = info.overwrite_undoable;
        Self {
            cards: conflict_cards(info),
            texts: ConflictTexts {
                title: resolve("conflict.title"),
                apply_all: resolve("conflict.apply_all"),
                role_target: resolve("conflict.role_target"),
                role_incoming: resolve("conflict.role_incoming"),
                newer: resolve("conflict.badge_newer"),
                larger: resolve("conflict.badge_larger"),
                skip: resolve("conflict.skip"),
                keep_both: resolve("conflict.keep_both"),
                replace: resolve(if undoable {
                    "conflict.replace"
                } else {
                    "conflict.replace_permanent"
                }),
                cancel: resolve(if batch {
                    "conflict.cancel_remaining"
                } else {
                    "conflict.cancel"
                }),
                replace_hint: resolve(if undoable {
                    "conflict.replace_undoable_hint"
                } else {
                    "conflict.replace_permanent_hint"
                }),
                cancel_hint: batch.then(|| resolve("conflict.cancel_remaining_hint")),
            },
            undoable,
            batch,
        }
    }
}

/// Called once with the resolution, before the dialog closes.
pub type ResolutionHandler = Rc<dyn Fn(ConflictResolution, &mut App)>;

/// Called once when the dialog leaves the screen, carrying the opening's id.
pub type ClosedHandler = Rc<dyn Fn(DialogId, &mut Window, &mut App)>;

/// Resolves one decision and notifies the dialog's close path.
type DecisionCloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Opens the overwrite-conflict dialog on the window's dialog layer.
///
/// The initial focus lands on replace for an undoable overwrite and on
/// cancel otherwise; the builder focuses it exactly once on the first
/// render, so library rebuilds never steal focus back. The returned
/// [`DialogId`] lets the caller correlate later callbacks with this opening.
pub fn open_conflict_dialog(
    model: ConflictDialogModel,
    palette: Palette,
    fonts: Fonts,
    on_resolve: ResolutionHandler,
    on_closed: ClosedHandler,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let ConflictDialogModel {
        texts, undoable, ..
    } = &model;
    let undoable = *undoable;
    let initial_focus = Rc::new(Cell::new(true));
    let apply_all = Rc::new(Cell::new(false));
    // Escape and backdrop dismissal dispatch `on_cancel` and then `on_close`,
    // so the close notification is deduplicated per opening and carries that
    // opening's id to keep a stale close from clearing a newer dialog.
    let closed_once = Rc::new(Cell::new(false));
    let dialog_id = Rc::new(Cell::new(None::<DialogId>));
    let emit_closed = {
        let on_closed = Rc::clone(&on_closed);
        let closed_once = Rc::clone(&closed_once);
        let dialog_id = Rc::clone(&dialog_id);
        Rc::new(move |window: &mut Window, cx: &mut App| {
            if !closed_once.replace(true) {
                let id = dialog_id
                    .get()
                    .expect("dialog id is set before any close callback runs");
                on_closed(id, window, cx);
            }
        })
    };
    let replace_focus = cx.focus_handle();
    let cancel_focus = cx.focus_handle();
    let title = SharedString::from(texts.title.clone());
    let apply_all_label = SharedString::from(texts.apply_all.clone());
    let cancel_label = SharedString::from(texts.cancel.clone());
    let skip_label = SharedString::from(texts.skip.clone());
    let keep_both_label = SharedString::from(texts.keep_both.clone());
    let replace_label = SharedString::from(texts.replace.clone());
    let id = window.open_dialog(cx, move |dialog, window, cx| {
        // Focus lands exactly once on the first builder run: later runs are
        // layer rebuilds and must not pull focus away from the user.
        if initial_focus.replace(false) {
            if undoable {
                replace_focus.focus(window, cx);
            } else {
                cancel_focus.focus(window, cx);
            }
        }
        // Every decision button resolves once and reports the closed dialog
        // before the caller closes the dialog; the apply-to-all state
        // travels with the resolution.
        let decide = |choice: ConflictChoice| -> DecisionCloseHandler {
            let resolve = Rc::clone(&on_resolve);
            let closed = Rc::clone(&emit_closed);
            let apply_all = Rc::clone(&apply_all);
            Rc::new(move |window: &mut Window, cx: &mut App| {
                resolve(
                    ConflictResolution {
                        choice,
                        apply_to_all: apply_all.get(),
                    },
                    cx,
                );
                closed(window, cx);
            })
        };
        let closed = Rc::clone(&emit_closed);
        let escape = decide(ConflictChoice::Cancel);
        dialog
            .title(title.clone())
            .w(px(CONFLICT_WIDTH))
            .shadow_none()
            .entrance(DialogEntrance::Fade)
            // Enter never closes the dialog on its own: a decision needs an
            // explicit button so nothing is replaced by a stray key.
            .on_ok(|_, _, _| false)
            // Escape is the same safe cancel as the cancel button. The library
            // also invokes `on_close` on this path; `emit_closed` collapses
            // the two into one notification.
            .on_cancel(move |_, window, cx| {
                escape(window, cx);
                true
            })
            .on_close(move |_, window, cx| closed(window, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("conflict-cancel")
                            .label(cancel_label.clone())
                            .track_focus(&cancel_focus)
                            .on_click({
                                let decided = decide(ConflictChoice::Cancel);
                                move |_, window, cx| {
                                    decided(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child(
                        Button::new("conflict-skip")
                            .label(skip_label.clone())
                            .on_click({
                                let decided = decide(ConflictChoice::Skip);
                                move |_, window, cx| {
                                    decided(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child(
                        Button::new("conflict-keep-both")
                            .label(keep_both_label.clone())
                            .on_click({
                                let decided = decide(ConflictChoice::KeepBoth);
                                move |_, window, cx| {
                                    decided(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child({
                        let replace = Button::new("conflict-replace")
                            .label(replace_label.clone())
                            .track_focus(&replace_focus);
                        let replace = if undoable {
                            replace.primary()
                        } else {
                            replace.danger()
                        };
                        replace.on_click({
                            let decided = decide(ConflictChoice::Replace);
                            move |_, window, cx| {
                                decided(window, cx);
                                window.close_dialog(cx);
                            }
                        })
                    }),
            )
            .child(conflict_body(
                &model,
                Rc::clone(&apply_all),
                apply_all_label.clone(),
                &palette,
                &fonts,
            ))
    });
    dialog_id.set(Some(id));
    id
}

/// The dialog body: the two comparison cards, the apply-to-all checkbox and
/// the hints above the footer.
fn conflict_body(
    model: &ConflictDialogModel,
    apply_all: Rc<Cell<bool>>,
    apply_all_label: SharedString,
    palette: &Palette,
    fonts: &Fonts,
) -> impl IntoElement {
    let ConflictDialogModel {
        cards: (target, incoming),
        texts,
        undoable,
        batch,
    } = model;
    let mut body = div()
        .id("conflict-body")
        .test_support()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .id("conflict-cards")
                .test_support()
                .flex()
                .gap_3()
                .items_start()
                .child(conflict_card(
                    "conflict-card-target",
                    target,
                    &texts.role_target,
                    texts,
                    palette,
                    fonts,
                ))
                .child(conflict_card(
                    "conflict-card-incoming",
                    incoming,
                    &texts.role_incoming,
                    texts,
                    palette,
                    fonts,
                )),
        )
        .child(
            Checkbox::new("conflict-apply-all")
                .label(apply_all_label)
                .checked(apply_all.get())
                .on_click({
                    let apply_all = Rc::clone(&apply_all);
                    move |checked, window, _| {
                        // The checkbox is controlled: the owner writes the
                        // requested value and refreshes so the glyph follows.
                        apply_all.set(*checked);
                        window.refresh();
                    }
                }),
        );
    if *batch && let Some(hint) = &texts.cancel_hint {
        body = body.child(hint_line("conflict-cancel-hint", hint, palette.fg_muted));
    }
    body.child(hint_line(
        "conflict-replace-hint",
        &texts.replace_hint,
        if *undoable {
            palette.fg_muted
        } else {
            palette.danger
        },
    ))
}

/// One neutral comparison card: role label, name with the file icon, the
/// difference badges and the monospaced size/time line.
fn conflict_card(
    id: &'static str,
    card: &ConflictCard,
    role: &str,
    texts: &ConflictTexts,
    palette: &Palette,
    fonts: &Fonts,
) -> impl IntoElement {
    let mut badges = div()
        .id(part_id(id, "badges"))
        .test_support()
        .flex()
        .flex_wrap()
        .gap_2();
    if card.newer {
        badges = badges.child(badge(part_id(id, "newer"), &texts.newer, palette));
    }
    if card.larger {
        badges = badges.child(badge(part_id(id, "larger"), &texts.larger, palette));
    }
    let mut meta = card.size.clone();
    if !card.modified.is_empty() {
        if meta.is_empty() {
            meta = card.modified.clone();
        } else {
            meta.push_str(" · ");
            meta.push_str(&card.modified);
        }
    }
    let mut name = div().min_w_0().line_clamp(2).child(card.name.clone());
    if let Some(ui) = &fonts.ui {
        name = name.font_family(ui.clone());
    }
    let mut meta_line = div()
        .id(part_id(id, "meta"))
        .test_support()
        .text_xs()
        .text_color(palette.fg_muted)
        .child(meta);
    if let Some(mono) = &fonts.mono {
        meta_line = meta_line.font_family(mono.clone());
    }
    div()
        .id(id)
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .border_1()
        .border_color(palette.line)
        .rounded(px(palette.radius_ctl))
        .child(
            div()
                .id(part_id(id, "role"))
                .test_support()
                .text_xs()
                .text_color(palette.fg_muted)
                .child(role.to_owned()),
        )
        .child(
            div()
                .id(part_id(id, "name"))
                .test_support()
                .flex()
                .gap_2()
                .items_center()
                // A neutral file glyph: the conflict info carries no entry
                // kind, and the product has no icon set of its own yet.
                .child(
                    Icon::new(IconName::File)
                        .flex_none()
                        .size(px(ICON_SLOT))
                        .text_color(palette.fg_muted),
                )
                .child(name),
        )
        .child(badges)
        .child(meta_line)
}

/// The element id of one named part of a comparison card.
fn part_id(card: &'static str, part: &str) -> ElementId {
    ElementId::Name(format!("{card}-{part}").into())
}

/// A small text badge marking the newer or larger side.
fn badge(id: ElementId, label: &str, palette: &Palette) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .px_2()
        .py_1()
        .text_xs()
        .rounded(px(palette.radius_ctl))
        .border_1()
        .border_color(palette.line)
        .text_color(palette.fg)
        .child(label.to_owned())
}

fn hint_line(id: &'static str, text: &str, color: gpui::Hsla) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .text_xs()
        .text_color(color)
        .child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use winds_core::contract::EntryName;
    use winds_core::operations::{ConflictInfo, ConflictSide};

    use super::{ConflictChoice, ConflictResolution, conflict_cards};

    fn info(
        occupant_size: Option<u64>,
        occupant_modified: Option<i64>,
        incoming_size: Option<u64>,
        incoming_modified: Option<i64>,
    ) -> ConflictInfo {
        ConflictInfo {
            name: EntryName::new("报告.txt").expect("a valid entry name"),
            occupant: ConflictSide {
                size: occupant_size,
                modified_unix: occupant_modified,
            },
            incoming: ConflictSide {
                size: incoming_size,
                modified_unix: incoming_modified,
            },
            overwrite_undoable: true,
        }
    }

    #[test]
    fn badges_mark_the_newer_and_larger_sides_independently() {
        let (target, incoming) =
            conflict_cards(&info(Some(2048), Some(1_700), Some(4096), Some(1_800)));
        assert!(
            incoming.newer && incoming.larger,
            "the incoming side is newer and larger"
        );
        assert!(!target.newer && !target.larger);
        assert_eq!(incoming.size, "4.0 KB");
        assert_eq!(target.size, "2.0 KB");
        assert!(!incoming.modified.is_empty());

        let (target, incoming) =
            conflict_cards(&info(Some(4096), Some(1_800), Some(2048), Some(1_700)));
        assert!(
            target.newer && target.larger,
            "the target side can carry both badges"
        );
        assert!(!incoming.newer && !incoming.larger);

        // Newer but smaller: each badge follows its own comparison.
        let (target, incoming) =
            conflict_cards(&info(Some(4096), Some(1_700), Some(2048), Some(1_800)));
        assert!(incoming.newer && !incoming.larger);
        assert!(!target.newer && target.larger);
    }

    #[test]
    fn unknown_or_equal_metadata_yields_no_badge_and_no_text() {
        let (target, incoming) = conflict_cards(&info(None, None, Some(10), Some(5)));
        assert!(!target.newer && !target.larger && !incoming.newer && !incoming.larger);
        assert!(target.size.is_empty() && target.modified.is_empty());
        assert_eq!(incoming.size, "10 B");

        let (target, incoming) = conflict_cards(&info(Some(7), Some(9), Some(7), Some(9)));
        assert!(!target.newer && !target.larger && !incoming.newer && !incoming.larger);
    }

    #[test]
    fn resolutions_carry_the_choice_and_the_apply_to_all_flag() {
        let replace_all = ConflictResolution {
            choice: ConflictChoice::Replace,
            apply_to_all: true,
        };
        assert_eq!(replace_all.probe_key(), "replace+all");
        for choice in [
            ConflictChoice::Skip,
            ConflictChoice::KeepBoth,
            ConflictChoice::Replace,
        ] {
            assert_eq!(
                ConflictResolution {
                    choice,
                    apply_to_all: false
                }
                .probe_key(),
                choice.probe_key(),
            );
        }
        assert_eq!(
            ConflictResolution {
                choice: ConflictChoice::Cancel,
                apply_to_all: false
            }
            .probe_key(),
            "cancel"
        );
    }
}
