// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The largest FLAT composition an operation takes.
//!
//! A FLAT key names one occurrence of each of its segments, and an index leaves an empty
//! place for each occurrence before it that the document does not give. The Simplified
//! Formats (`master04-basic_concepts.adoc` §Instance Indexing) give such a place no
//! meaning and do not forbid it. No specification sets a limit: our own design.

use std::collections::BTreeMap;

use crate::operations::error::OperationError;

/// The most nodes one document has, its empty places included.
pub const MAX_NODES: usize = 250_000;

/// The most segments one key names.
pub const MAX_SEGMENTS: usize = 128;

/// Refuses a document whose `keys` stand for more than `nodes` nodes, or one of which
/// names more than [`MAX_SEGMENTS`] segments.
///
/// An index that is no number counts as none: the reader of the document refuses it.
///
/// # Errors
///
/// Returns [`OperationError::FlatSize`] for such a document.
pub(super) fn check<'a>(
    keys: impl Iterator<Item = &'a str>,
    nodes: usize,
) -> Result<(), OperationError> {
    // The occurrences of each child, by the part of the key that names it.
    let mut children: BTreeMap<&str, usize> = BTreeMap::new();
    let mut left = nodes;
    for key in keys {
        let path = key.split_once('|').map_or(key, |(path, _)| path);
        let mut end = 0_usize;
        for (at, segment) in path.split('/').enumerate() {
            let (name, index) = segment.split_once(':').unwrap_or((segment, "0"));
            let occurrences = index.parse::<usize>().unwrap_or(0).saturating_add(1);
            let named = path.get(..end.saturating_add(name.len())).unwrap_or(path);
            let held = children.entry(named).or_default();
            let made = occurrences.saturating_sub(*held);
            *held = occurrences.max(*held);
            left = left
                .checked_sub(made)
                .filter(|_| at < MAX_SEGMENTS)
                .ok_or(OperationError::FlatSize { nodes })?;
            end = end.saturating_add(segment.len()).saturating_add(1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::MAX_SEGMENTS;
    use super::check;
    use crate::operations::error::OperationError;

    /// The root, three places of `a` and its `x`, and two places of `b`.
    const KEYS: [&str; 4] = [
        "root/a:2/x|value",
        "root/a:2/x|code",
        "root/b:1",
        "root/b:0",
    ];

    #[test]
    fn a_document_counts_each_place_once() {
        assert!(check(KEYS.into_iter(), 7).is_ok());
        assert!(matches!(
            check(KEYS.into_iter(), 6),
            Err(OperationError::FlatSize { nodes: 6 })
        ));
    }

    #[test]
    fn a_key_names_a_limited_number_of_segments() {
        let most = vec!["a"; MAX_SEGMENTS].join("/");
        assert!(check(std::iter::once(most.as_str()), 1_000).is_ok());
        let more = format!("{most}/a");
        assert!(matches!(
            check(std::iter::once(more.as_str()), 1_000),
            Err(OperationError::FlatSize { .. })
        ));
    }
}
