//! Logical identifiers crossing the view boundary. No path strings live here.

/// Logical entry identifier supplied by the view layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryId(pub String);

/// Watch target declared by the view layer; path resolution stays in `winds-core`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirTarget(pub EntryId);

#[cfg(test)]
mod tests {
    use super::{DirTarget, EntryId};

    #[test]
    fn dir_target_carries_only_a_logical_id() {
        let target = DirTarget(EntryId("root".to_owned()));
        assert_eq!(target.0.0, "root");
    }
}
