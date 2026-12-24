// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The group each element of a structure sits in, read from the row ids.
//!
//! The abstract message syntax writes a structure as segments between
//! brackets (HL7 v2.5.1 §2.12), and the export numbers its lines: the row ids
//! of `elements.json` skip one number for each closing bracket. For many
//! structures the export then names a parent that the syntax had closed, so
//! ORU_R01 of 2.4 holds its orders in the visit, where HL7 v2.4 §7.3.1 places
//! them after the patient. The skipped ids give the group back.
//!
//! A choice writes brackets and bars of its own, so the rule reads no
//! structure that holds one. No specification governs the export: our own
//! reading, held by the list of the structures it changes
//! ([`LegacyDefect::UnclosedGroup`](crate::v2::legacy::lower::LegacyDefect)).

use std::collections::{BTreeMap, BTreeSet};

use crate::v2::legacy::source::{ElementRow, GroupRow, VersionTables};

/// The parents the row ids give, where they differ from the rows' own.
#[derive(Debug, Default)]
pub(super) struct Nesting<'a> {
    /// The group of each moved element, by row id.
    parents: BTreeMap<u64, u64>,
    /// The structures that hold a moved element.
    pub(super) structures: BTreeSet<&'a str>,
}

impl Nesting<'_> {
    /// Returns the group `element` sits in.
    pub(super) fn parent_of(&self, element: &ElementRow) -> u64 {
        self.parents
            .get(&element.id)
            .copied()
            .unwrap_or(element.parent_id)
    }
}

/// Returns the nesting of every structure of `version` the rule reads.
pub(super) fn nesting<'a>(
    version: &'a VersionTables,
    groups: &BTreeMap<u64, &'a GroupRow>,
) -> Nesting<'a> {
    let mut structures: BTreeMap<&str, Vec<&ElementRow>> = BTreeMap::new();
    for element in &version.elements {
        if let Some(parent) = groups.get(&element.parent_id) {
            structures
                .entry(parent.message_id.as_str())
                .or_default()
                .push(element);
        }
    }
    let choices: BTreeSet<&str> = version
        .groups
        .iter()
        .filter(|group| group.is_choice)
        .map(|group| group.message_id.as_str())
        .collect();
    let mut found = Nesting::default();
    for (structure, mut elements) in structures {
        if choices.contains(structure) {
            continue;
        }
        elements.sort_by_key(|element| element.id);
        let Some(moved) = moved(&elements) else {
            continue;
        };
        if !moved.is_empty() {
            found.structures.insert(structure);
            found.parents.extend(moved);
        }
    }
    found
}

/// Returns the elements of one structure, in row order, whose group the
/// skipped ids give otherwise, or `None` when the ids do not read as the
/// syntax: a group closed before its first element, or more groups closed
/// than are open.
fn moved(elements: &[&ElementRow]) -> Option<BTreeMap<u64, u64>> {
    let root = elements.first()?.parent_id;
    let mut open = vec![root];
    let mut previous: Option<&ElementRow> = None;
    let mut moved = BTreeMap::new();
    for element in elements {
        if let Some(before) = previous {
            let closed = element.id.checked_sub(before.id)?.checked_sub(1)?;
            if closed > 0 && before.group_id.is_some() {
                return None;
            }
            for _ in 0..closed {
                open.pop();
            }
        }
        let parent = *open.last()?;
        if parent != element.parent_id {
            moved.insert(element.id, parent);
        }
        open.extend(element.group_id);
        previous = Some(element);
    }
    Some(moved)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::moved;
    use crate::v2::legacy::source::ElementRow;

    /// An element `id` the rows place in `parent`, opening `group` when it
    /// places one.
    fn element(id: u64, parent: u64, group: Option<u64>) -> ElementRow {
        ElementRow {
            id,
            position: id,
            usage: String::from("R"),
            min: 1,
            max: String::from("1"),
            parent_id: parent,
            segment_id: group.is_none().then(|| String::from("OBX")),
            group_id: group,
        }
    }

    fn moves(rows: &[ElementRow]) -> Option<BTreeMap<u64, u64>> {
        moved(&rows.iter().collect::<Vec<_>>())
    }

    // The shape of ORU_R01 at 2.4: a patient (2) with a visit (3), then the orders (4).
    #[test]
    fn a_skipped_id_closes_a_group() {
        let rows = [
            element(10, 1, Some(2)),
            element(11, 2, None),
            element(12, 2, Some(3)),
            element(13, 3, None),
            element(16, 3, Some(4)),
            element(17, 4, None),
            element(19, 4, None),
        ];
        assert_eq!(moves(&rows), Some(BTreeMap::from([(16, 1), (19, 1)])));
    }

    #[test]
    fn a_tree_that_agrees_with_its_ids_stays() {
        let rows = [
            element(10, 1, Some(2)),
            element(11, 2, None),
            element(13, 1, None),
        ];
        assert_eq!(moves(&rows), Some(BTreeMap::new()));
    }

    #[test]
    fn ids_that_close_more_than_is_open_are_not_read() {
        assert_eq!(moves(&[element(10, 1, None), element(12, 1, None)]), None);
        assert_eq!(
            moves(&[element(10, 1, Some(2)), element(12, 2, None)]),
            None
        );
    }
}
