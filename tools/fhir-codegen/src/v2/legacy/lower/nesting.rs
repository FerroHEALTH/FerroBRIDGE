// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The group each element of a structure sits in, read from the row ids.
//!
//! The abstract message syntax writes a structure as segments between
//! brackets (HL7 v2.5.1 §2.12), and the export numbers its lines: the row ids
//! of `elements.json` skip one number for each closing bracket. For many
//! structures the export then names a parent that the syntax had closed, so
//! `ORU_R01` of 2.4 holds its orders in the visit, where HL7 v2.4 §7.3.1 places
//! them after the patient. The skipped ids give the group back.
//!
//! A choice writes brackets and bars of its own, so the rule reads no
//! structure that holds one. No specification governs the export: our own
//! reading, held by the list of the structures it changes
//! ([`LegacyDefect::UnclosedGroup`](crate::v2::legacy::lower::LegacyDefect)).

use std::collections::{BTreeMap, BTreeSet};

use crate::v2::legacy::source::{ElementRow, GroupRow, VersionTables};

/// The structures whose rows name a parent the abstract syntax had closed, by
/// the file and the structure.
// NOTE: ORU_R01 at 2.4 holds its orders in the visit, against HL7 v2.4 §7.3.1; an export defect
// to report (FerroBRIDGE #3114).
pub(super) const UNCLOSED: &[&str] = &[
    "2.3.1/elements.json#CSU_C09",
    "2.3.1/elements.json#MFR_M01",
    "2.3.1/elements.json#OMD_O01",
    "2.3.1/elements.json#OMN_O01",
    "2.3.1/elements.json#OMS_O01",
    "2.3.1/elements.json#ORD_O02",
    "2.3.1/elements.json#ORN_O02",
    "2.3.1/elements.json#ORS_O02",
    "2.3.1/elements.json#PEX_P07",
    "2.3.1/elements.json#RDO_O01",
    "2.3.1/elements.json#RPA_I08",
    "2.3.1/elements.json#RRO_O02",
    "2.3.1/elements.json#SIU_S12",
    "2.3.1/elements.json#SRM_S01",
    "2.3.1/elements.json#SRR_S01",
    "2.3/elements.json#ORN_O02",
    "2.3/elements.json#RRO_O02",
    "2.4/elements.json#ADR_A19",
    "2.4/elements.json#ADT_A01",
    "2.4/elements.json#ADT_A03",
    "2.4/elements.json#ADT_A05",
    "2.4/elements.json#ADT_A06",
    "2.4/elements.json#DFT_P11",
    "2.4/elements.json#EAN_U09",
    "2.4/elements.json#EAR_U08",
    "2.4/elements.json#MFR_M01",
    "2.4/elements.json#NMD_N02",
    "2.4/elements.json#NMQ_N01",
    "2.4/elements.json#OMD_O03",
    "2.4/elements.json#OMG_O19",
    "2.4/elements.json#OML_O21",
    "2.4/elements.json#OMN_O07",
    "2.4/elements.json#OMP_O09",
    "2.4/elements.json#OMS_O05",
    "2.4/elements.json#ORD_O04",
    "2.4/elements.json#ORF_R04",
    "2.4/elements.json#ORG_O20",
    "2.4/elements.json#ORL_O22",
    "2.4/elements.json#ORN_O08",
    "2.4/elements.json#ORP_O10",
    "2.4/elements.json#ORS_O06",
    "2.4/elements.json#ORU_R01",
    "2.4/elements.json#OUL_R21",
    "2.4/elements.json#PEX_P07",
    "2.4/elements.json#QBP_K13",
    "2.4/elements.json#QBP_Q13",
    "2.4/elements.json#RAR_RAR",
    "2.4/elements.json#RAS_O17",
    "2.4/elements.json#RCI_I05",
    "2.4/elements.json#RCL_I06",
    "2.4/elements.json#RDE_O11",
    "2.4/elements.json#RDR_RDR",
    "2.4/elements.json#RDS_O13",
    "2.4/elements.json#RER_RER",
    "2.4/elements.json#RGR_RGR",
    "2.4/elements.json#RGV_O15",
    "2.4/elements.json#ROR_ROR",
    "2.4/elements.json#RPA_I08",
    "2.4/elements.json#RPI_I01",
    "2.4/elements.json#RPI_I04",
    "2.4/elements.json#RPL_I02",
    "2.4/elements.json#RPR_I03",
    "2.4/elements.json#RQC_I05",
    "2.4/elements.json#RQI_I01",
    "2.4/elements.json#RQP_I04",
    "2.4/elements.json#RRA_O18",
    "2.4/elements.json#RRD_O14",
    "2.4/elements.json#RRE_O12",
    "2.4/elements.json#RRG_O16",
    "2.4/elements.json#RSP_K13",
    "2.4/elements.json#RSP_K21",
    "2.4/elements.json#RSP_K22",
    "2.4/elements.json#RSP_K25",
    "2.4/elements.json#RSP_Z82",
    "2.4/elements.json#RSP_Z86",
    "2.4/elements.json#RSP_Z88",
    "2.4/elements.json#RSP_Z90",
    "2.4/elements.json#RTB_K13",
    "2.4/elements.json#RTB_Q13",
    "2.4/elements.json#RTB_Z74",
    "2.4/elements.json#SRM_S01",
    "2.4/elements.json#SRR_S01",
    "2.4/elements.json#SSU_U03",
    "2.4/elements.json#SUR_P09",
    "2.5.1/elements.json#OUL_R21",
    "2.5/elements.json#CSU_C09",
    "2.5/elements.json#ORF_R04",
    "2.5/elements.json#OUL_R21",
    "2.5/elements.json#OUL_R22",
    "2.5/elements.json#OUL_R23",
    "2.5/elements.json#OUL_R24",
    "2.5/elements.json#QBP_K13",
    "2.5/elements.json#SUR_P09",
    "2.7/elements.json#OUL_R24",
];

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
