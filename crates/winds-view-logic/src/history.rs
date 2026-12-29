//! Linear back/forward navigation history (pure logic, no UI or I/O).

/// Back/forward history stack over visited locations.
///
/// Pushing a location after stepping back discards the forward branch, so the
/// stack always describes one linear trail. Entries are compared by value;
/// re-pushing the current location is a no-op so repeated navigation does not
/// grow the trail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationHistory<T> {
    entries: Vec<T>,
    current: Option<usize>,
}

impl<T> Default for NavigationHistory<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> NavigationHistory<T> {
    /// Creates an empty history.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            current: None,
        }
    }

    /// Returns the current location, or `None` when nothing was visited.
    #[must_use]
    pub fn current(&self) -> Option<&T> {
        self.current.and_then(|index| self.entries.get(index))
    }

    /// Number of visited locations currently kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no location has been visited.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether there is an earlier location to step back to.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.back_index().is_some()
    }

    /// Whether there is a later location to step forward to.
    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        self.forward_index().is_some()
    }

    fn back_index(&self) -> Option<usize> {
        self.current.and_then(|index| index.checked_sub(1))
    }

    fn forward_index(&self) -> Option<usize> {
        self.current.and_then(|index| {
            let next = index + 1;
            (next < self.entries.len()).then_some(next)
        })
    }
}

impl<T: PartialEq> NavigationHistory<T> {
    /// Records `location` as the current entry.
    ///
    /// Repeating the current location is a no-op; otherwise entries after the
    /// current position are dropped and the new location becomes current.
    pub fn push(&mut self, location: T) {
        if self.current().is_some_and(|current| *current == location) {
            return;
        }
        let keep = self.current.map_or(0, |index| index + 1);
        self.entries.truncate(keep);
        self.entries.push(location);
        self.current = Some(self.entries.len() - 1);
    }

    /// Steps to the previous entry and returns a reference to it.
    pub fn back(&mut self) -> Option<&T> {
        let index = self.back_index()?;
        self.current = Some(index);
        self.entries.get(index)
    }

    /// Steps to the next entry and returns a reference to it.
    pub fn forward(&mut self) -> Option<&T> {
        let index = self.forward_index()?;
        self.current = Some(index);
        self.entries.get(index)
    }
}

#[cfg(test)]
mod tests {
    use super::NavigationHistory;

    #[test]
    fn empty_history_has_no_current_and_cannot_move() {
        let mut history: NavigationHistory<&str> = NavigationHistory::new();
        assert_eq!(history.current(), None);
        assert_eq!(history.len(), 0);
        assert!(history.is_empty());
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());
        assert_eq!(history.back(), None);
        assert_eq!(history.forward(), None);
    }

    #[test]
    fn back_and_forward_walk_visited_locations_between_boundaries() {
        let mut history = NavigationHistory::new();
        history.push("root");
        history.push("docs");
        history.push("report");

        assert_eq!(history.len(), 3);
        assert_eq!(history.current(), Some(&"report"));
        assert!(history.can_go_back());
        assert!(!history.can_go_forward());

        assert_eq!(history.back(), Some(&"docs"));
        assert_eq!(history.current(), Some(&"docs"));
        assert!(history.can_go_back());
        assert!(history.can_go_forward());

        assert_eq!(history.back(), Some(&"root"));
        assert!(!history.can_go_back());
        assert_eq!(history.back(), None);
        assert_eq!(history.current(), Some(&"root"), "boundary keeps position");

        assert_eq!(history.forward(), Some(&"docs"));
        assert_eq!(history.forward(), Some(&"report"));
        assert!(!history.can_go_forward());
        assert_eq!(history.forward(), None);
        assert_eq!(history.current(), Some(&"report"));
    }

    #[test]
    fn pushing_after_stepping_back_discards_the_forward_branch() {
        let mut history = NavigationHistory::new();
        history.push("root");
        history.push("docs");
        history.push("report");
        assert_eq!(history.back(), Some(&"docs"));

        history.push("pictures");

        assert_eq!(history.len(), 3);
        assert_eq!(history.current(), Some(&"pictures"));
        assert!(!history.can_go_forward());
        assert_eq!(history.back(), Some(&"docs"));
        assert_eq!(history.back(), Some(&"root"));
        assert_eq!(history.forward(), Some(&"docs"));
        assert_eq!(history.forward(), Some(&"pictures"));
        assert_eq!(history.forward(), None);
    }

    #[test]
    fn pushing_the_current_location_again_is_a_no_op() {
        let mut history = NavigationHistory::new();
        history.push("root");
        history.push("root");
        assert_eq!(history.len(), 1);
        assert_eq!(history.current(), Some(&"root"));

        history.push("docs");
        history.back();
        history.push("root");
        assert_eq!(history.len(), 2, "repeating current entry keeps the trail");
        assert_eq!(history.current(), Some(&"root"));
        assert!(history.can_go_forward());
        assert_eq!(history.forward(), Some(&"docs"));
    }
}
