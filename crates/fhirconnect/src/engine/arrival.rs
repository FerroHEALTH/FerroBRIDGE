// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FHIR elements whose content stands in the composition a run built.
//!
//! [`crate::engine::outcome::Outcome::reads`] lists what a mapping read. An
//! element that was read may still leave nothing behind, because its code had
//! no translation or a later occurrence took its place, so a caller that must
//! not lose a value asks for its [`Arrival`]. No specification governs the
//! record: our own design.

use std::collections::BTreeSet;

use openehr_mapping_core::composition::RmPosition;

use crate::engine::outcome::Location;
use crate::engine::shared::At;
use crate::engine::shared::Joined;
use crate::engine::shared::Place;
use crate::engine::shared::Shared;
use crate::engine::shared::Split;
use crate::engine::shared::Step;
use crate::engine::shared::Stored;
use crate::engine::shared::alone;
use crate::engine::shared::below;
use crate::tree::Occurrence;

/// One FHIR element that a written value of the composition came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    reference: Option<String>,
    location: Location,
}

impl Arrival {
    /// Returns the literal reference the run reached the element's resource
    /// through, as the document wrote it; `None` for an element of the
    /// resource the run mapped.
    #[must_use]
    pub fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }

    /// Returns where the element is, and the openEHR node it went to.
    #[must_use]
    pub const fn location(&self) -> &Location {
        &self.location
    }
}

/// Which mapping writes a value, and for which occurrence of its input.
#[derive(Debug, Clone, Default)]
struct Writer {
    /// The mappings that enclose the write, outermost first, the one that
    /// writes last.
    steps: Vec<Step>,
    /// The element of a list of the openEHR value it writes.
    elements: Vec<RmPosition>,
}

impl Writer {
    /// Whether `self` writes for another entry of a list than `earlier` did:
    /// one mapping encloses both, at two occurrences of its input.
    fn is_another_entry(&self, earlier: &Self) -> bool {
        self.elements == earlier.elements
            && self
                .steps
                .iter()
                .zip(&earlier.steps)
                .find(|(new, old)| new != old)
                .is_some_and(|((new, _), (old, _))| new == old)
    }

    /// Whether `self` is the write `earlier` was, made again.
    fn is_again(&self, earlier: &Self) -> bool {
        self.elements == earlier.elements && self.steps.last() == earlier.steps.last()
    }
}

/// What a run has read so far, and which of it is being written now.
#[derive(Debug, Default)]
pub(super) struct Arrivals {
    /// Every element read, with the mapping that read it.
    read: Vec<(Writer, Arrival)>,
    /// The elements the values stored now come from.
    now: Vec<usize>,
    /// The elements that reached an attribute no template node holds.
    kept: Vec<usize>,
    /// The elements that were stored as a whole value, each at its place.
    whole: Vec<usize>,
    /// The elements whose value another one took the place of.
    displaced: Vec<usize>,
    /// Each of those, with an element that took its place.
    overtaken: Vec<(usize, usize)>,
    /// The mappings that enclose what runs now, outermost first.
    steps: Vec<Step>,
    /// The places several entries of a list were written into.
    shared: Vec<Shared>,
    /// The values that were made of several entries of a list.
    joined: Vec<Joined>,
}

impl Arrivals {
    /// Says that what runs until the matching [`Self::leave`] runs under the
    /// mapping `name`, for the occurrence `occurrence` of its input.
    pub(super) fn enter(&mut self, name: &str, occurrence: &Occurrence) {
        self.steps
            .push((String::from(name), occurrence.indices().to_vec()));
    }

    /// Says that the mapping entered last ran.
    pub(super) fn leave(&mut self) {
        self.steps.pop();
    }

    /// Says that the mapping `name` writes each of `entries`, an occurrence of
    /// its input with where it stands in FHIR, into the one `place`.
    ///
    /// `repeats` says whether that place includes the repeating nodes below it
    /// ([`Shared::repeats`]).
    pub(super) fn share(
        &mut self,
        name: &str,
        entries: Vec<(Occurrence, At)>,
        (place, repeats): (Place, bool),
    ) {
        let (occurrences, paths): (Vec<Occurrence>, Vec<At>) = entries.into_iter().unzip();
        self.shared.push(Shared {
            outer: self.steps.clone(),
            entries: occurrences
                .iter()
                .map(|occurrence| (String::from(name), occurrence.indices().to_vec()))
                .collect(),
            paths,
            place,
            repeats,
        });
    }

    /// Says that one value at `place` is made of the entries at `paths`.
    pub(super) fn join(&mut self, paths: Vec<At>, place: Place) {
        self.joined.push(Joined { paths, place });
    }

    /// Returns the entries of `shared` that gave the elements `from`.
    fn entries(&self, shared: &Shared, from: &[usize]) -> BTreeSet<usize> {
        from.iter()
            .filter_map(|&read| self.read.get(read))
            .filter_map(|(writer, _)| shared.entry_of(&writer.steps))
            .collect()
    }

    /// Whether a value at `positions` that the elements `from` gave stands in a
    /// repeating node below a place several entries share.
    pub(super) fn is_below(&self, positions: &[RmPosition], from: &[usize]) -> bool {
        self.shared.iter().any(|shared| {
            shared.repeats
                && positions.len() > shared.place.positions.len()
                && positions.starts_with(&shared.place.positions)
                && !self.entries(shared, from).is_empty()
        })
    }

    /// Returns which of `written` have to go so that no place several entries
    /// share holds a value of one beside a value of another. The elements of
    /// those are displaced ([`Self::held`]). `same` says whether two of
    /// `written`, by their index, hold one value at one node.
    ///
    /// # Errors
    ///
    /// Returns the [`Split`] where a value made of several entries stands beside
    /// one that is not of them all, since neither says which entry it is of, and
    /// where an instance of a repeating node of one entry stands beside a value
    /// of another, since the instance does not say so either.
    pub(super) fn settle(
        &mut self,
        written: &[Stored<'_>],
        same: &dyn Fn(usize, usize) -> bool,
    ) -> Result<BTreeSet<usize>, Split> {
        let mut gone = BTreeSet::new();
        let mut overtaken = Vec::new();
        for shared in self.shared.iter().rev() {
            let (mut at, mut held) = (Vec::new(), Vec::new());
            for (index, value) in written.iter().enumerate() {
                if gone.contains(&index) || value.positions != shared.place.positions {
                    continue;
                }
                let entries = self.entries(shared, value.from);
                if !entries.is_empty() {
                    at.push(index);
                    held.push(entries);
                }
            }
            let below = if shared.repeats {
                let entries = |from: &[usize]| self.entries(shared, from);
                below(&shared.place, written, &entries, same)
            } else {
                Vec::new()
            };
            if shared.splits(&self.joined, &held, &below) {
                return Err(shared.split());
            }
            let Some(stays) = alone(&held) else {
                continue;
            };
            let kept = at.iter().filter_map(|&index| written.get(index));
            let kept = kept
                .flat_map(|value| value.from)
                .copied()
                .find(|&read| self.entries(shared, &[read]).contains(&stays));
            for (index, entries) in at.into_iter().zip(held) {
                if !entries.contains(&stays) {
                    gone.insert(index);
                    let lost = written.get(index).map_or_default(|value| value.from);
                    overtaken.extend(lost.iter().copied().zip(kept.into_iter().cycle()));
                }
            }
        }
        let lost = gone.iter().filter_map(|&index| written.get(index));
        self.displaced
            .extend(lost.flat_map(|value| value.from.iter().copied()));
        self.overtaken.append(&mut overtaken);
        Ok(gone)
    }

    /// Returns the [`Split`] of a place where a value inside one entry of a list
    /// gave way to a value of another entry, so that the first is lost in part
    /// or as a whole.
    ///
    /// A list of single values, such as the given names of one name, is no such
    /// entry.
    pub(super) fn lost_entry(&self) -> Option<Split> {
        let lost = |shared: &&Shared| {
            let entry = |at: usize| {
                let (writer, _) = self.read.get(at)?;
                shared.entry_around(&writer.steps)
            };
            self.overtaken.iter().any(|&(old, new)| {
                entry(old)
                    .zip(entry(new))
                    .is_some_and(|(old, new)| old != new)
            })
        };
        self.shared.iter().find(lost).map(Shared::split)
    }

    /// Returns the paths of the elements `of`, each once, as one text.
    pub(super) fn paths(&self, of: &[usize]) -> String {
        let paths: BTreeSet<&str> = of
            .iter()
            .filter_map(|&at| self.read.get(at))
            .filter_map(|(_, arrival)| arrival.location.fhir())
            .collect();
        paths.into_iter().collect::<Vec<_>>().join(" and ")
    }

    /// Says that what is stored next comes from the element at `location`,
    /// beside any other named since the last [`Self::end`]. The mapping `name`
    /// writes it for `occurrence` of its input into the list element `elements`.
    pub(super) fn begin(
        &mut self,
        name: &str,
        (occurrence, elements): (&Occurrence, &[RmPosition]),
        reference: Option<String>,
        location: Location,
    ) {
        self.now.push(self.read.len());
        let mut steps = self.steps.clone();
        steps.push((String::from(name), occurrence.indices().to_vec()));
        self.read.push((
            Writer {
                steps,
                elements: elements.to_vec(),
            },
            Arrival {
                reference,
                location,
            },
        ));
    }

    /// Says that the element named last is the member `member` of it alone.
    pub(super) fn narrow(&mut self, member: &str) {
        if let Some((_, arrival)) = self.read.last_mut()
            && let Some(path) = arrival
                .location
                .fhir()
                .map(|path| format!("{path}.{member}"))
        {
            arrival.location = arrival.location.clone().with_fhir(path);
        }
    }

    /// Says that what is stored next comes from none of the elements named.
    pub(super) fn end(&mut self) {
        self.now.clear();
    }

    /// Returns the elements the values stored now come from.
    pub(super) fn now(&self) -> Vec<usize> {
        self.now.clone()
    }

    /// Keeps the elements named now, whatever is stored later.
    pub(super) fn keep(&mut self) {
        self.kept.extend_from_slice(&self.now);
    }

    /// Says that the elements named now are stored as a `whole` value, or as
    /// part of one, and returns the elements of `earlier` that stay beside them
    /// at the same place. Each that does not is displaced ([`Self::displaced`]).
    ///
    /// Two mappings fill one value together, such as a number and its range,
    /// while another entry of a list replaces the one before it
    /// (`recurrence/TransformingList.adoc`), and so does a whole value where
    /// another whole one stood (`recurrence/Overwriting.adoc`).
    pub(super) fn stored(&mut self, whole: bool, earlier: &[usize]) -> Vec<usize> {
        if whole {
            self.whole.extend_from_slice(&self.now);
        }
        let writer = |at: usize| self.read.get(at).map(|(writer, _)| writer);
        let (stays, gone): (Vec<usize>, Vec<usize>) = earlier.iter().copied().partition(|&held| {
            let replaced = whole && self.whole.contains(&held);
            let again = self.now.iter().any(|&new| {
                writer(new)
                    .zip(writer(held))
                    .is_some_and(|(new, held)| new.is_again(held) || new.is_another_entry(held))
            });
            self.now.contains(&held) || !(replaced || again)
        });
        if let Some(&new) = self.now.first() {
            self.overtaken.extend(gone.iter().map(|&old| (old, new)));
        }
        self.displaced.extend(gone);
        stays
    }

    /// Whether what is named now is another entry of a list one of `earlier` is
    /// an entry of.
    pub(super) fn is_another_entry(&self, earlier: &[usize]) -> bool {
        let writer = |at: usize| self.read.get(at).map(|(writer, _)| writer);
        self.now.iter().any(|&new| {
            earlier.iter().any(|&held| {
                writer(new)
                    .zip(writer(held))
                    .is_some_and(|(new, held)| new.is_another_entry(held))
            })
        })
    }

    /// Returns each element that `written` or a kept attribute holds, and each
    /// whose value another one took the place of, both in the order the run read
    /// them.
    pub(super) fn held(self, written: impl Iterator<Item = usize>) -> (Vec<Arrival>, Vec<Arrival>) {
        let held: BTreeSet<usize> = self.kept.into_iter().chain(written).collect();
        let displaced: BTreeSet<usize> = self.displaced.into_iter().collect();
        let (mut arrived, mut lost) = (Vec::new(), Vec::new());
        for (at, (_, arrival)) in self.read.into_iter().enumerate() {
            if held.contains(&at) {
                arrived.push(arrival);
            } else if displaced.contains(&at) {
                lost.push(arrival);
            }
        }
        (arrived, lost)
    }
}

#[cfg(test)]
mod tests {
    use openehr_mapping_core::composition::FlatIndex;
    use openehr_mapping_core::composition::RmPosition;

    use super::Arrivals;
    use super::Stored;
    use crate::engine::outcome::Location;
    use crate::engine::shared::Place;
    use crate::tree::Occurrence;

    /// The paths of what `arrivals` holds once `written` was stored.
    fn paths(arrivals: Arrivals, written: &[usize]) -> Vec<String> {
        let (held, _) = arrivals.held(written.iter().copied());
        held.iter()
            .filter_map(|arrival| arrival.location().fhir().map(String::from))
            .collect()
    }

    /// Reads `path` through the mapping `writer`, stores it as a `whole` value
    /// or a part of one, and returns what the place holds with `earlier` there.
    ///
    /// The occurrence is the index the path ends on, `[n]` or `[n].name`.
    fn stored(
        arrivals: &mut Arrivals,
        (writer, path): (&str, &str),
        whole: bool,
        earlier: &[usize],
    ) -> Vec<usize> {
        let index: Option<usize> = path
            .split_once('[')
            .and_then(|(_, rest)| rest.split_once(']'))
            .and_then(|(index, _)| index.parse().ok());
        arrivals.begin(
            writer,
            (
                &Occurrence::new(index.map_or_default(|index| vec![index])),
                &[],
            ),
            None,
            Location::default().with_fhir(path),
        );
        let mut from = arrivals.now();
        from.extend(arrivals.stored(whole, earlier));
        arrivals.end();
        from
    }

    #[test]
    fn two_mappings_that_fill_one_value_both_arrive() {
        let mut arrivals = Arrivals::default();
        let value = stored(&mut arrivals, ("value", "Observation.value"), true, &[]);
        let both = stored(
            &mut arrivals,
            ("low", "Observation.referenceRange[0].low"),
            false,
            &value,
        );
        assert_eq!(
            paths(arrivals, &both),
            ["Observation.value", "Observation.referenceRange[0].low"]
        );
    }

    #[test]
    fn a_later_occurrence_of_one_mapping_leaves_the_earlier_one_out() {
        let mut arrivals = Arrivals::default();
        let first = stored(&mut arrivals, ("value", "Observation.note[0]"), true, &[]);
        let last = stored(
            &mut arrivals,
            ("value", "Observation.note[1]"),
            true,
            &first,
        );
        assert_eq!(paths(arrivals, &last), ["Observation.note[1]"]);
    }

    #[test]
    fn a_whole_value_of_another_mapping_leaves_the_one_it_replaces_out() {
        let mut arrivals = Arrivals::default();
        let value = stored(&mut arrivals, ("value", "Observation.value"), true, &[]);
        let part = stored(
            &mut arrivals,
            ("part", "Observation.component[0].value"),
            true,
            &value,
        );
        assert_eq!(paths(arrivals, &part), ["Observation.component[0].value"]);
    }

    #[test]
    fn the_parts_of_two_entries_of_a_list_are_never_one_value() {
        // Two reference ranges, the low of the first and the high of the second.
        let mut arrivals = Arrivals::default();
        let entry = |index: usize| Occurrence::new(vec![index]);
        arrivals.enter("range", &entry(0));
        let low = stored(
            &mut arrivals,
            ("low", "Observation.referenceRange[0].low"),
            false,
            &[],
        );
        arrivals.leave();
        arrivals.enter("range", &entry(1));
        arrivals.begin(
            "high",
            (&entry(1), &[]),
            None,
            Location::default().with_fhir("Observation.referenceRange[1].high"),
        );
        assert!(arrivals.is_another_entry(&low));
        let mut from = arrivals.now();
        from.extend(arrivals.stored(false, &low));
        arrivals.end();
        arrivals.leave();
        let (held, lost) = arrivals.held(from.into_iter());
        let paths = |of: &[super::Arrival]| -> Vec<String> {
            of.iter()
                .filter_map(|one| one.location().fhir().map(String::from))
                .collect()
        };
        assert_eq!(paths(&held), ["Observation.referenceRange[1].high"]);
        assert_eq!(paths(&lost), ["Observation.referenceRange[0].low"]);
    }

    /// A value at `positions` that the elements `from` gave.
    fn at_place<'run>(positions: &'run [RmPosition], from: &'run [usize]) -> Stored<'run> {
        Stored {
            positions,
            axes: Vec::new(),
            from,
        }
    }

    /// Writes two entries of one list, each a text and an instance of a
    /// repeating node, into the place both share, and settles them.
    /// `repeats` says whether the repeating node is part of the place.
    fn with_instances(repeats: bool) -> Result<usize, super::Split> {
        let entry = |index: usize| Occurrence::new(vec![index]);
        let mut arrivals = Arrivals::default();
        let at = |index: usize| (None, format!("DiagnosticReport.result[{index}]"));
        arrivals.share(
            "entries",
            vec![(entry(0), at(0)), (entry(1), at(1))],
            (Place::default(), repeats),
        );
        let mut from = Vec::new();
        for index in [0, 1] {
            arrivals.enter("entries", &entry(index));
            for member in ["time", "value"] {
                let path = format!("DiagnosticReport.result[{index}].{member}");
                arrivals.begin(
                    member,
                    (&entry(index), &[]),
                    None,
                    Location::default().with_fhir(path),
                );
                from.push(arrivals.now());
                arrivals.end();
            }
            arrivals.leave();
        }
        // Only the second entry's time stays at the place itself.
        let (first, second) = ([RmPosition::first()], [second_instance()]);
        let written = [
            at_place(&first, &from[1]),
            at_place(&[], &from[2]),
            at_place(&second, &from[3]),
        ];
        arrivals
            .settle(&written, &|_, _| false)
            .map(|gone| gone.len())
    }

    /// The second instance of a repeating node.
    fn second_instance() -> RmPosition {
        RmPosition::try_from(FlatIndex::new(1)).expect("a second instance is a position")
    }

    #[test]
    fn an_instance_of_one_entry_beside_a_value_of_another_is_refused() {
        let split = with_instances(true).expect_err("the first value is of another entry");
        assert_eq!(
            split.elements,
            "DiagnosticReport.result[0] and DiagnosticReport.result[1]"
        );
    }

    #[test]
    fn several_resources_keep_their_own_instances() {
        // The panels of a report: each member is an analyte of its own.
        assert_eq!(with_instances(false), Ok(0));
    }

    /// Writes `values`, each the entry of the list that gives it, by a mapping
    /// of its own into one place, and returns the paths that stay and those
    /// that are displaced.
    fn settled(values: &[(usize, &str)]) -> (Vec<String>, Vec<String>) {
        let entry = |index: usize| Occurrence::new(vec![index]);
        let mut arrivals = Arrivals::default();
        let at = |index: usize| (None, format!("MedicationStatement.dosage[{index}]"));
        arrivals.share(
            "dosage",
            vec![(entry(0), at(0)), (entry(1), at(1))],
            (Place::default(), true),
        );
        let mut written = Vec::new();
        for &(index, member) in values {
            arrivals.enter("dosage", &entry(index));
            let path = format!("MedicationStatement.dosage[{index}].{member}");
            arrivals.begin(
                member,
                (&entry(index), &[]),
                None,
                Location::default().with_fhir(path),
            );
            written.push(arrivals.now());
            arrivals.end();
            arrivals.leave();
        }
        let stored: Vec<Stored<'_>> = written.iter().map(|from| at_place(&[], from)).collect();
        let gone = arrivals
            .settle(&stored, &|_, _| false)
            .expect("no value is of both");
        let stays = written
            .iter()
            .enumerate()
            .filter(|(index, _)| !gone.contains(index))
            .flat_map(|(_, from)| from.iter().copied());
        let (held, lost) = arrivals.held(stays);
        let paths = |of: &[super::Arrival]| -> Vec<String> {
            of.iter()
                .filter_map(|one| one.location().fhir().map(String::from))
                .collect()
        };
        (paths(&held), paths(&lost))
    }

    #[test]
    fn a_route_of_the_first_dosage_goes_when_the_second_has_none() {
        let (held, lost) = settled(&[(0, "route"), (1, "text")]);
        assert_eq!(held, ["MedicationStatement.dosage[1].text"]);
        assert_eq!(lost, ["MedicationStatement.dosage[0].route"]);
    }

    #[test]
    fn a_dosage_that_gives_every_value_of_a_place_keeps_them() {
        let (held, lost) = settled(&[(0, "route"), (0, "text")]);
        assert_eq!(held.len(), 2, "{held:?}");
        assert!(lost.is_empty(), "{lost:?}");
    }

    #[test]
    fn an_element_that_was_read_and_stored_nowhere_does_not_arrive() {
        let mut arrivals = Arrivals::default();
        let _unstored = stored(&mut arrivals, ("value", "Observation.value"), true, &[]);
        assert_eq!(paths(arrivals, &[]), Vec::<String>::new());
    }
}
