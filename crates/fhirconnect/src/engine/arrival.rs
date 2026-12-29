// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FHIR elements whose content stands in the composition a run built.
//!
//! [`crate::engine::outcome::Outcome::reads`] lists what a mapping read. An
//! element that was read may still leave nothing behind, because its code had
//! no translation or a later occurrence took its place, so a caller that must
//! not lose a value asks for its [`Arrival`]. No specification governs the
//! record: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::paths::FlatId;

use crate::engine::outcome::Location;
use crate::engine::shared::At;
use crate::engine::shared::Joined;
use crate::engine::shared::ListPlace;
use crate::engine::shared::Shared;
use crate::engine::shared::Split;
use crate::engine::shared::Step;
use crate::engine::shared::Stored;
use crate::engine::shared::alone;
use crate::engine::shared::given;
use crate::tree::Occurrence;

/// One node instance of a composition a run wrote.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    node: FlatId,
    positions: Vec<RmPosition>,
}

impl Place {
    /// Creates the place of the instance `positions` names of `node`, one
    /// position for each repeating node down to it.
    pub(super) const fn new(node: FlatId, positions: Vec<RmPosition>) -> Self {
        Self { node, positions }
    }

    /// Returns the template node.
    #[must_use]
    pub const fn node(&self) -> &FlatId {
        &self.node
    }

    /// Returns its instance, one position for each repeating node down to it.
    #[must_use]
    pub fn positions(&self) -> &[RmPosition] {
        &self.positions
    }
}

/// One FHIR element that a written value of the composition came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    reference: Option<String>,
    location: Location,
    places: Vec<Place>,
}

impl Arrival {
    /// Returns the arrival of the element at `path` of the mapped resource.
    #[cfg(test)]
    pub(crate) fn of_own(path: &str) -> Self {
        Self {
            reference: None,
            location: Location::default().with_fhir(path),
            places: Vec::new(),
        }
    }

    /// Returns the arrival of the element at `path` of the resource the run reached through
    /// `reference`.
    #[cfg(test)]
    pub(crate) fn of_another(reference: &str, path: &str) -> Self {
        Self {
            reference: Some(reference.to_owned()),
            ..Self::of_own(path)
        }
    }

    /// Returns the arrival of the same element, found at `location`.
    #[must_use]
    pub(crate) fn at(self, location: Location) -> Self {
        Self { location, ..self }
    }

    /// Returns the literal reference the run reached the element's resource
    /// through, as the document wrote it; `None` for an element of the
    /// resource the run mapped.
    #[must_use]
    pub fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }

    /// Returns where the element is in its resource.
    #[must_use]
    pub const fn location(&self) -> &Location {
        &self.location
    }

    /// Returns each place of the composition that holds something of the
    /// element.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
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

/// A resource the run reached through a reference and wrote into a node of its
/// own, with where that node is in the composition the run built.
///
/// A caller that has to find the resource again in a later version of the
/// composition marks this node. No specification governs it: our own design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    reference: String,
    pointer: String,
}

impl Reached {
    /// Creates the place at `pointer` of the resource `reference` names.
    pub(super) const fn new(reference: String, pointer: String) -> Self {
        Self { reference, pointer }
    }

    /// Returns the literal reference, as the document wrote it.
    #[must_use]
    pub fn reference(&self) -> &str {
        &self.reference
    }

    /// Returns the JSON pointer (RFC 6901) of the node in the composition the run
    /// built.
    #[must_use]
    pub fn pointer(&self) -> &str {
        &self.pointer
    }
}

/// The instance of a repeating node a reference was entered at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entered {
    /// The literal reference.
    pub(super) reference: String,
    /// The repeating node.
    pub(super) node: FlatId,
    /// Its instance, one position for each repeating node down to it.
    pub(super) positions: Vec<RmPosition>,
}

/// What a run has read so far, and which of it is being written now.
#[derive(Debug, Default)]
pub(super) struct Arrivals {
    /// Every element read, with the mapping that read it.
    read: Vec<(Writer, Arrival)>,
    /// The elements the values stored now come from.
    now: Vec<usize>,
    /// The elements that reached an attribute no template node holds, each with
    /// the node the attribute belongs to, if one does.
    kept: Vec<(usize, Option<Place>)>,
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
    pub(super) fn share(&mut self, name: &str, entries: Vec<(Occurrence, At)>, place: ListPlace) {
        let (occurrences, paths): (Vec<Occurrence>, Vec<At>) = entries.into_iter().unzip();
        self.shared.push(Shared {
            outer: self.steps.clone(),
            entries: occurrences
                .iter()
                .map(|occurrence| (String::from(name), occurrence.indices().to_vec()))
                .collect(),
            paths,
            place,
        });
    }

    /// Says that one value at `place` is made of the entries at `paths`.
    pub(super) fn join(&mut self, paths: Vec<At>, place: ListPlace) {
        self.joined.push(Joined { paths, place });
    }

    /// Returns the entries of `shared` that gave the elements `from`.
    fn entries(&self, shared: &Shared, from: &[usize]) -> BTreeSet<usize> {
        from.iter()
            .filter_map(|&read| self.read.get(read))
            .filter_map(|(writer, _)| shared.entry_of(&writer.steps))
            .collect()
    }

    /// Whether an entry of a list whose entries share a place gave one of the
    /// elements `from`.
    pub(super) fn is_shared(&self, from: &[usize]) -> bool {
        self.shared
            .iter()
            .any(|shared| !self.entries(shared, from).is_empty())
    }

    /// Returns which of `written` have to go so that no place several entries
    /// share leaves a value of one beside a value of another, wherever the two
    /// stand. The elements of those are displaced ([`Self::held`]). `same` says
    /// whether two of `written`, by their index, hold one value at one node.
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
            let entries = |index: usize| {
                written
                    .get(index)
                    .filter(|_| !gone.contains(&index))
                    .map_or_default(|value| self.entries(shared, value.from))
            };
            let given = given(written, &entries, same);
            let (at, held): (Vec<usize>, Vec<BTreeSet<usize>>) = given.loose.into_iter().unzip();
            if shared.splits(&self.joined, &held, &given.instances) {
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
                places: Vec::new(),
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

    /// Whether the element read as `at` lies in the resource the run maps, and
    /// in none it reached through a reference.
    pub(super) fn of_the_root(&self, at: usize) -> bool {
        self.read
            .get(at)
            .is_some_and(|(_, arrival)| arrival.reference.is_none())
    }

    /// Returns the elements the values stored now come from.
    pub(super) fn now(&self) -> Vec<usize> {
        self.now.clone()
    }

    /// Keeps the elements named now, whatever is stored later, as an attribute
    /// of the node at `place`, `None` where no node holds the value as it is.
    pub(super) fn keep(&mut self, place: Option<&Place>) {
        self.kept
            .extend(self.now.iter().map(|&at| (at, place.cloned())));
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

    /// Returns each element that `written` or a kept attribute holds, with every
    /// place that holds it, and each whose value another one took the place of,
    /// both in the order the run read them.
    pub(super) fn held(
        self,
        written: impl Iterator<Item = (usize, Place)>,
    ) -> (Vec<Arrival>, Vec<Arrival>) {
        let mut places: BTreeMap<usize, BTreeSet<Place>> = BTreeMap::new();
        let written = written.map(|(at, place)| (at, Some(place)));
        for (at, place) in self.kept.into_iter().chain(written) {
            places.entry(at).or_default().extend(place);
        }
        let displaced: BTreeSet<usize> = self.displaced.into_iter().collect();
        let (mut arrived, mut lost) = (Vec::new(), Vec::new());
        for (at, (_, arrival)) in self.read.into_iter().enumerate() {
            if let Some(places) = places.remove(&at) {
                let places = places.into_iter().collect();
                arrived.push(Arrival { places, ..arrival });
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
    use openehr_mapping_core::index::paths::FlatId;

    use super::Arrivals;
    use super::Place;
    use super::Stored;
    use crate::engine::outcome::Location;
    use crate::engine::shared::ListPlace;
    use crate::tree::Occurrence;

    /// The one instance of `node`.
    fn place(node: &str) -> Place {
        Place::new(FlatId::new(node), Vec::new())
    }

    /// The paths of what `arrivals` holds once `written` was stored.
    fn paths(arrivals: Arrivals, written: &[usize]) -> Vec<String> {
        let (held, _) = arrivals.held(written.iter().map(|&at| (at, place("report/result"))));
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
        let (held, lost) = arrivals.held(from.into_iter().map(|at| (at, place("report/result"))));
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

    /// Writes two entries of one list, each a time and a value in an instance of
    /// a repeating node, and settles them. `times` says where the time of each
    /// stands that is stored, `None` for one that is not.
    fn with_instances(times: [Option<&[RmPosition]>; 2]) -> Result<usize, super::Split> {
        let entry = |index: usize| Occurrence::new(vec![index]);
        let mut arrivals = Arrivals::default();
        let at = |index: usize| (None, format!("DiagnosticReport.result[{index}]"));
        arrivals.share(
            "entries",
            vec![(entry(0), at(0)), (entry(1), at(1))],
            ListPlace::default(),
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
        let (first, second) = ([RmPosition::first()], [second_instance()]);
        let mut written = vec![at_place(&first, &from[1]), at_place(&second, &from[3])];
        for (time, from) in times.iter().zip([&from[0], &from[2]]) {
            written.extend(time.map(|positions| at_place(positions, from)));
        }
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
        let place: &[RmPosition] = &[];
        for times in [[None, Some(place)], [Some(place), None]] {
            let split = with_instances(times).expect_err("a time stands beside another's value");
            assert_eq!(
                split.elements,
                "DiagnosticReport.result[0] and DiagnosticReport.result[1]"
            );
        }
    }

    #[test]
    fn several_resources_keep_their_own_instances() {
        // The panels of a report: each is an event with its own time.
        let (first, second) = ([RmPosition::first()], [second_instance()]);
        assert_eq!(with_instances([Some(&first), Some(&second)]), Ok(0));
        assert_eq!(with_instances([None, None]), Ok(0));
    }

    #[test]
    fn a_time_in_the_instance_of_another_entry_is_refused() {
        // Two studies that write into one event: it is of neither alone.
        let first = [RmPosition::first()];
        assert!(with_instances([None, Some(&first)]).is_err());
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
            ListPlace::default(),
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
        let (held, lost) = arrivals.held(stays.map(|at| (at, place("order/dosage"))));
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

    #[test]
    fn an_element_stored_twice_arrives_once_with_both_places() {
        let mut arrivals = Arrivals::default();
        arrivals.begin(
            "time",
            (&Occurrence::new(Vec::new()), &[]),
            None,
            Location::default().with_fhir("Observation.effective"),
        );
        arrivals.keep(Some(&place("report/context")));
        let now = arrivals.now();
        let (held, _) = arrivals.held(now.into_iter().map(|at| (at, place("report/result/time"))));
        let places: Vec<&[Place]> = held.iter().map(super::Arrival::places).collect();
        assert_eq!(
            places,
            [[place("report/context"), place("report/result/time")]]
        );
    }
}
