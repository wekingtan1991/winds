//! File operations, paginated enumeration, and undo semantics.
//! Paths are assembled only inside this crate.

pub mod batch;
pub mod contract;
pub mod diagnostics;
pub mod listing;
pub mod operations;
pub mod paths;
pub mod undo;
pub mod watch;

/// Maximum number of entries returned by one page.
pub const MAX_PAGE_SIZE: usize = 500;

#[cfg(test)]
mod tests {
    use super::MAX_PAGE_SIZE;

    #[test]
    fn page_size_matches_fixture_baseline() {
        assert_eq!(MAX_PAGE_SIZE, 500);
    }
}
