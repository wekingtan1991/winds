//! The visible window of rows held by the view layer.

/// Half-open range `[start, end)` of rows currently materialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleRange {
    /// First row of the window, inclusive.
    pub start: usize,
    /// One past the last row of the window.
    pub end: usize,
}

impl VisibleRange {
    /// Clamp a requested range to `[0, total]`, preserving row order.
    pub fn clamp(start: usize, end: usize, total: usize) -> Self {
        let start = start.min(total);
        let end = end.clamp(start, total);
        Self { start, end }
    }
}

#[cfg(test)]
mod tests {
    use super::VisibleRange;

    #[test]
    fn clamp_keeps_the_visible_window_inside_total() {
        assert_eq!(
            VisibleRange::clamp(3, 9, 5),
            VisibleRange { start: 3, end: 5 }
        );
        assert_eq!(
            VisibleRange::clamp(7, 9, 5),
            VisibleRange { start: 5, end: 5 }
        );
        assert_eq!(
            VisibleRange::clamp(2, 1, 5),
            VisibleRange { start: 2, end: 2 }
        );
    }
}
