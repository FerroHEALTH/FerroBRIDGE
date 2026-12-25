// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of a FHIR list that end in one place of the composition.
//!
//! FHIRconnect maps the last entry of a list whose place holds one
//! (`recurrence/TransformingList.adoc`). A place is more than one value: a
//! dosage is its words, its route and its start. So a value of an earlier entry
//! never stands beside a value of the last one: "1 tablet, oral" and "apply at
//! night" are not "apply at night, oral". The values that say less than the last
//! entry does are taken out and named as displaced, for a caller that stores the
//! composition to refuse it. No specification governs the record: our own
//! design.

use std::collections::BTreeSet;

use openehr_mapping_core::composition::RmPosition;

use crate::engine::kept::covers;

/// A mapping, by its name, and the occurrence of its input it runs for.
pub(super) type Step = (String, Vec<usize>);

/// Several entries of one list that a mapping writes into one place.
#[derive(Debug, Clone)]
pub(super) struct Shared {
    /// The mappings that enclose the one that binds the entries.
    pub(super) outer: Vec<Step>,
    /// The mapping that binds the entries, with the occurrence of each.
    pub(super) entries: Vec<Step>,
    /// Where each entry stands in FHIR.
    pub(super) paths: Vec<At>,
    /// The place they are written into.
    pub(super) place: Place,
}

/// An element of FHIR: the reference its resource was reached through, and its path.
pub(super) type At = (Option<String>, String);

/// A place of the composition: a node of the template and the instance of each
/// repeating node above it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Place {
    /// The path of the node, `None` for a mapping that names none.
    pub(super) node: Option<String>,
    /// The instance of each repeating node, outermost first.
    pub(super) positions: Vec<RmPosition>,
}

/// One value made of several entries of a list, such as the words of every
/// dose step in one text.
#[derive(Debug, Clone)]
pub(super) struct Joined {
    /// Where each entry stands in FHIR.
    pub(super) paths: Vec<At>,
    /// The place of the value.
    pub(super) place: Place,
}

impl Shared {
    /// Returns the entry a value belongs to that was written under `steps`,
    /// `None` for a value of something else.
    pub(super) fn entry_of(&self, steps: &[Step]) -> Option<usize> {
        let step = steps.strip_prefix(self.outer.as_slice())?.first()?;
        self.entries.iter().position(|entry| entry == step)
    }

    /// Returns the entries `joined` is made of, when it stands inside this
    /// place.
    fn joined_in(&self, joined: &Joined) -> BTreeSet<usize> {
        let inside = self.place.positions == joined.place.positions
            && self
                .place
                .node
                .as_deref()
                .zip(joined.place.node.as_deref())
                .and_then(|(outer, inner)| inner.strip_prefix(outer))
                .is_some_and(|rest| rest.starts_with('/'));
        if !inside {
            return BTreeSet::new();
        }
        self.paths
            .iter()
            .enumerate()
            .filter(|&(_, (reference, path))| {
                joined
                    .paths
                    .iter()
                    .any(|(other, element)| other == reference && covers(path, element))
            })
            .map(|(entry, _)| entry)
            .collect()
    }

    /// Returns whether one of `joined` holds several entries of this place
    /// while a value of `held` is not of all of them, `held` naming the entries
    /// that gave each value.
    pub(super) fn splits(&self, joined: &[Joined], held: &[BTreeSet<usize>]) -> bool {
        joined
            .iter()
            .map(|joined| self.joined_in(joined))
            .any(|all| all.len() > 1 && held.iter().any(|of| !of.is_superset(&all)))
    }
}

/// Returns the entry whose values alone may stay, `None` when nothing has to
/// go: one entry gave every value of `held`, or no entry gave any.
///
/// An equal value of two entries is of both, so two entries that agree in all
/// they say keep it.
pub(super) fn alone(held: &[BTreeSet<usize>]) -> Option<usize> {
    let mut rest = held.iter();
    let first = rest.next()?.clone();
    let common = rest.fold(first, |common, of| {
        common.intersection(of).copied().collect()
    });
    if !common.is_empty() {
        return None;
    }
    held.iter().flatten().max().copied()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::Joined;
    use super::Place;
    use super::Shared;
    use super::alone;

    /// The entries that gave each value of a place.
    fn held(values: &[&[usize]]) -> Vec<BTreeSet<usize>> {
        values
            .iter()
            .map(|of| of.iter().copied().collect())
            .collect()
    }

    /// The place `node`, which no repeating node holds.
    fn place(node: &str) -> Place {
        Place {
            node: Some(String::from(node)),
            positions: Vec::new(),
        }
    }

    /// Two dosages that share the directions of an order.
    fn dosages() -> Shared {
        Shared {
            outer: vec![(String::from("order"), Vec::new())],
            entries: vec![
                (String::from("dosage"), vec![0]),
                (String::from("dosage"), vec![1]),
            ],
            paths: vec![
                (None, String::from("MedicationStatement.dosage[0]")),
                (None, String::from("MedicationStatement.dosage[1]")),
            ],
            place: place("/description[at0002]"),
        }
    }

    /// The words of both dosages in one text at `node`.
    fn words(node: &str) -> Joined {
        Joined {
            paths: vec![
                (None, String::from("MedicationStatement.dosage[0].text")),
                (None, String::from("MedicationStatement.dosage[1].text")),
            ],
            place: place(node),
        }
    }

    #[test]
    fn a_value_of_the_first_entry_never_stays_beside_one_of_the_last() {
        assert_eq!(alone(&held(&[&[0], &[1]])), Some(1));
        assert_eq!(alone(&held(&[&[1], &[0]])), Some(1));
        assert_eq!(alone(&held(&[&[0, 1], &[0], &[1]])), Some(1));
    }

    #[test]
    fn values_one_entry_gave_all_stay() {
        assert_eq!(alone(&held(&[])), None);
        assert_eq!(alone(&held(&[&[0], &[0]])), None);
        assert_eq!(alone(&held(&[&[0, 1], &[1]])), None);
        assert_eq!(alone(&held(&[&[0, 1], &[0, 1]])), None);
    }

    #[test]
    fn a_route_of_one_dosage_never_stands_beside_the_words_of_both() {
        let joined = [words("/description[at0002]/items[at0009]")];
        assert!(dosages().splits(&joined, &held(&[&[0]])));
        assert!(dosages().splits(&joined, &held(&[&[1]])));
        assert!(!dosages().splits(&joined, &held(&[&[0, 1]])), "one route");
        assert!(!dosages().splits(&joined, &[]), "words alone");
    }

    #[test]
    fn a_text_outside_the_place_says_nothing_about_it() {
        for node in [
            "/description[at0002]",
            "/description[at0002]9/items[at0009]",
        ] {
            assert!(
                !dosages().splits(&[words(node)], &held(&[&[0]])),
                "{node} is not inside"
            );
        }
    }

    #[test]
    fn a_value_belongs_to_the_entry_whose_mapping_encloses_it() {
        let order = (String::from("order"), Vec::new());
        let route = (String::from("route"), vec![1]);
        let second = (String::from("dosage"), vec![1]);
        assert_eq!(
            dosages().entry_of(&[order.clone(), second.clone(), route.clone()]),
            Some(1)
        );
        assert_eq!(dosages().entry_of(&[order, route]), None);
        assert_eq!(dosages().entry_of(&[second]), None);
    }
}
