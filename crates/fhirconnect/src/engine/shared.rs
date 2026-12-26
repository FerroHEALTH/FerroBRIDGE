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
//! composition to refuse it.
//!
//! One rule covers every list. All the values of its entries are compared,
//! wherever they stand: a study writes its start into the event and its
//! identifier into the protocol. An instance of a repeating node that one entry
//! gave alone counts as one, such as a route, and it does not say which entry
//! gave it. So the entries stay apart only where each gave instances of one
//! repeating node and nothing beside them, such as the panels of a report, each
//! an event. No specification governs the record: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::paths::FlatId;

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
    pub(super) place: ListPlace,
}

/// A place that several entries of a list would have to share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Split {
    /// The mapping that binds the entries, by its name.
    pub(super) mapping: String,
    /// Where the entries stand in FHIR.
    pub(super) elements: String,
    /// The path of the node they share.
    pub(super) node: String,
}

/// One value of the composition, and where it came from.
#[derive(Debug, Clone)]
pub(super) struct Stored<'run> {
    /// The instance of each repeating node down to the value.
    pub(super) positions: &'run [RmPosition],
    /// Those repeating nodes, outermost first, named for a value of a list whose
    /// entries share a place alone.
    pub(super) axes: Vec<FlatId>,
    /// The elements it came from.
    pub(super) from: &'run [usize],
}

/// The instance of each repeating node down to a value, outermost first.
type Chain<'run> = Vec<(Option<&'run str>, RmPosition)>;

/// What the entries of a list gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Given {
    /// Each value outside an instance of one entry alone, by its index, with the
    /// entries that gave it.
    pub(super) loose: Vec<(usize, BTreeSet<usize>)>,
    /// Each instance of a repeating node that one entry gave alone.
    pub(super) instances: Vec<Instance>,
}

/// The entries that gave one instance of a repeating node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Instance {
    /// The repeating node.
    axis: Option<FlatId>,
    /// The entries, those that gave an equal instance included.
    entries: BTreeSet<usize>,
}

/// An element of FHIR: the reference its resource was reached through, and its path.
pub(super) type At = (Option<String>, String);

/// A place of the composition: a node of the template and the instance of each
/// repeating node above it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ListPlace {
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
    pub(super) place: ListPlace,
}

impl Shared {
    /// Returns the entry a value belongs to that was written under `steps`,
    /// `None` for a value of something else.
    pub(super) fn entry_of(&self, steps: &[Step]) -> Option<usize> {
        let step = steps.strip_prefix(self.outer.as_slice())?.first()?;
        self.entries.iter().position(|entry| entry == step)
    }

    /// Returns the entry whose mapping encloses the one that wrote under
    /// `steps`, `None` for a value that is the whole entry.
    pub(super) fn entry_around(&self, steps: &[Step]) -> Option<usize> {
        let inside = steps.len() > self.outer.len().saturating_add(1);
        self.entry_of(steps).filter(|_| inside)
    }

    /// Returns what a refusal names of this place.
    pub(super) fn split(&self) -> Split {
        let paths: Vec<&str> = self.paths.iter().map(|(_, path)| path.as_str()).collect();
        Split {
            mapping: self
                .entries
                .first()
                .map_or_default(|(name, _)| name.clone()),
            elements: paths.join(" and "),
            node: self.place.node.clone().unwrap_or_default(),
        }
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

    /// Returns whether the place says something of one entry beside something of
    /// another that cannot be taken out: one of `joined` holds several entries
    /// while a value is not of all of them, or an instance of a repeating node
    /// stands beside a value of another entry.
    ///
    /// `held` names the entries that gave each value outside an instance of one
    /// entry alone, and `instances` those of each such instance. Instances of one
    /// node alone are a list, and mix nothing.
    pub(super) fn splits(
        &self,
        joined: &[Joined],
        held: &[BTreeSet<usize>],
        instances: &[Instance],
    ) -> bool {
        let all: Vec<BTreeSet<usize>> = held
            .iter()
            .chain(instances.iter().map(|instance| &instance.entries))
            .cloned()
            .collect();
        let mixed = instances.first().is_some_and(|first| {
            !held.is_empty() || instances.iter().any(|other| other.axis != first.axis)
        });
        (mixed && alone(&all).is_some())
            || joined
                .iter()
                .map(|joined| self.joined_in(joined))
                .any(|of| of.len() > 1 && all.iter().any(|entries| !entries.is_superset(&of)))
    }
}

/// Returns what the entries of a list gave in `written`, wherever it stands.
///
/// `entries` names the entries that gave the value at an index of `written`,
/// none for a value of something else. An instance of a repeating node is of one
/// entry alone when one entry gave everything the list gave in it, so the event
/// two studies both write into is none, while each panel's own event is one.
///
/// Two entries that agree give two equal instances, each of which is then of
/// both. `same` says whether two of `written` hold one value at one node.
pub(super) fn given(
    written: &[Stored<'_>],
    entries: &dyn Fn(usize) -> BTreeSet<usize>,
    same: &dyn Fn(usize, usize) -> bool,
) -> Given {
    let values: Vec<(usize, Chain<'_>, BTreeSet<usize>)> = written
        .iter()
        .enumerate()
        .map(|(index, value)| (index, chain(value), entries(index)))
        .filter(|(_, _, of)| !of.is_empty())
        .collect();
    let mut common: BTreeMap<Chain<'_>, BTreeSet<usize>> = BTreeMap::new();
    for (_, chain, of) in &values {
        for instance in prefixes(chain) {
            common
                .entry(instance.to_vec())
                .and_modify(|held| held.retain(|entry| of.contains(entry)))
                .or_insert_with(|| of.clone());
        }
    }
    let mut loose = Vec::new();
    let mut inside: BTreeMap<Chain<'_>, Vec<(usize, Chain<'_>)>> = BTreeMap::new();
    for (index, chain, of) in &values {
        let own = prefixes(chain)
            .find(|&instance| common.get(instance).is_some_and(|held| !held.is_empty()));
        if let Some(instance) = own {
            let rest = chain.get(instance.len()..).unwrap_or_default();
            inside
                .entry(instance.to_vec())
                .or_default()
                .push((*index, rest.to_vec()));
        } else {
            loose.push((*index, of.clone()));
        }
    }
    let axis = |instance: &Chain<'_>| instance.last().and_then(|&(axis, _)| axis.map(FlatId::new));
    let equal = |one: &[(usize, Chain<'_>)], other: &[(usize, Chain<'_>)]| {
        one.len() == other.len()
            && one.iter().all(|&(value, ref rest)| {
                other
                    .iter()
                    .any(|&(held, ref place)| same(value, held) && rest == place)
            })
    };
    let instances = inside
        .iter()
        .map(|(instance, values)| Instance {
            axis: axis(instance),
            entries: inside
                .iter()
                .filter(|&(other, held)| axis(other) == axis(instance) && equal(values, held))
                .filter_map(|(other, _)| common.get(other))
                .flatten()
                .copied()
                .collect(),
        })
        .collect();
    Given { loose, instances }
}

/// Returns the instance of each repeating node down to `value`.
fn chain<'run>(value: &'run Stored<'_>) -> Chain<'run> {
    value
        .positions
        .iter()
        .enumerate()
        .map(|(depth, &at)| (value.axes.get(depth).map(FlatId::as_str), at))
        .collect()
}

/// Returns each instance `chain` passes through, the outermost first.
fn prefixes<'a, 'run>(
    chain: &'a [(Option<&'run str>, RmPosition)],
) -> impl Iterator<Item = &'a [(Option<&'run str>, RmPosition)]> {
    (1..=chain.len()).filter_map(|depth| chain.get(..depth))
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

    use super::FlatId;
    use super::Instance;
    use super::Joined;
    use super::ListPlace;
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
    fn place(node: &str) -> ListPlace {
        ListPlace {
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

    /// An instance of the repeating node `axis` that `entries` gave.
    fn instance(axis: &str, entries: &[usize]) -> Instance {
        Instance {
            axis: Some(FlatId::new(axis)),
            entries: entries.iter().copied().collect(),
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
        assert!(dosages().splits(&joined, &held(&[&[0]]), &[]));
        assert!(dosages().splits(&joined, &held(&[&[1]]), &[]));
        assert!(
            !dosages().splits(&joined, &held(&[&[0, 1]]), &[]),
            "one route"
        );
        assert!(!dosages().splits(&joined, &[], &[]), "words alone");
    }

    #[test]
    fn a_route_below_the_place_counts_beside_the_words_of_a_dosage() {
        let joined = [words("/description[at0002]/items[at0009]")];
        let route = |entries: &[usize]| [instance("order/route", entries)];
        for entry in [0, 1] {
            assert!(dosages().splits(&joined, &[], &route(&[entry])));
        }
        assert!(!dosages().splits(&joined, &[], &route(&[0, 1])));
        assert!(dosages().splits(&[], &held(&[&[1]]), &route(&[0])));
        assert!(dosages().splits(&[], &held(&[&[0]]), &route(&[1])));
        assert!(!dosages().splits(&[], &held(&[&[0]]), &route(&[0])));
    }

    #[test]
    fn instances_of_one_repeating_node_are_a_list_and_of_two_are_not() {
        let comments = [
            instance("analyte/comment", &[0]),
            instance("analyte/comment", &[1]),
        ];
        assert!(!dosages().splits(&[], &[], &comments));
        let two = [instance("order/route", &[0]), instance("order/site", &[1])];
        assert!(dosages().splits(&[], &[], &two));
    }

    #[test]
    fn a_text_outside_the_place_says_nothing_about_it() {
        for node in [
            "/description[at0002]",
            "/description[at0002]9/items[at0009]",
        ] {
            assert!(
                !dosages().splits(&[words(node)], &held(&[&[0]]), &[]),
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
