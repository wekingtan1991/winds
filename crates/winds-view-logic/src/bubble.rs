//! Anchor math for the inline-edit rejection bubble (file-operations-ui
//! design: the bubble floats right below the editor and flips above it when
//! it would leave the client area).

/// Vertical placement of a bubble anchored to an editor row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BubbleAnchor {
    /// Top edge of the bubble, in pixels from the top of the list body.
    pub top: f32,
    /// Whether the bubble sits above the editor (flipped near the client
    /// area's bottom edge).
    pub above: bool,
}

/// Places a bubble of `bubble_height` against an editor row spanning
/// `[editor_top, editor_bottom]` inside a list body of `body_height`,
/// separated by `gap`. The bubble floats below the row and flips above it
/// when it would exceed the body's bottom edge; a row that leaves no room
/// on either side keeps the bubble clamped below the row.
pub fn bubble_anchor(
    editor_top: f32,
    editor_bottom: f32,
    body_height: f32,
    bubble_height: f32,
    gap: f32,
) -> BubbleAnchor {
    let below = editor_bottom + gap;
    if below + bubble_height <= body_height {
        return BubbleAnchor {
            top: below,
            above: false,
        };
    }
    let above = editor_top - gap - bubble_height;
    if above >= 0.0 {
        return BubbleAnchor {
            top: above,
            above: true,
        };
    }
    BubbleAnchor {
        top: below.min(body_height.max(0.0)),
        above: false,
    }
}

#[cfg(test)]
mod tests {
    use super::bubble_anchor;

    #[test]
    fn the_bubble_floats_below_the_editor_when_it_fits() {
        let anchor = bubble_anchor(100.0, 128.0, 600.0, 28.0, 6.0);
        assert_eq!(anchor.top, 134.0);
        assert!(!anchor.above);
    }

    #[test]
    fn the_bubble_flips_above_the_editor_near_the_bottom_edge() {
        let anchor = bubble_anchor(500.0, 528.0, 560.0, 28.0, 6.0);
        assert_eq!(anchor.top, 466.0);
        assert!(anchor.above);
    }

    #[test]
    fn a_row_without_room_on_either_side_clamps_below() {
        let anchor = bubble_anchor(6.0, 34.0, 44.0, 28.0, 6.0);
        assert_eq!(anchor.top, 40.0);
        assert!(!anchor.above);
    }

    #[test]
    fn a_zero_height_body_clamps_to_its_top_edge() {
        let anchor = bubble_anchor(0.0, 28.0, 0.0, 28.0, 6.0);
        assert_eq!(anchor.top, 0.0);
        assert!(!anchor.above);
    }
}
