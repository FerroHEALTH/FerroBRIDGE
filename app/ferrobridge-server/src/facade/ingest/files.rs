// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The files of a laboratory report that stand while a result beside them changes.
//!
//! A file, such as the report as a PDF, shows the results as they were when it was made,
//! and nobody reads what it holds. So one that keeps its bytes while a result of its report
//! changes says so in its title, which each reader of the record and of FHIR sees. A new
//! file brings its own title. No specification governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeSet;

use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::{Value, json};

use super::Refused;
use super::binding::{canonical_of, strict_read};
use super::blocks::{COMMENT, organism_of, sent_comments, test_of};
use super::nodes::{node_id, uid};
use super::observers::observer_of;
use super::plan::Mapped;
use super::standing::compared;

/// The archetype of one result of a report.
pub(super) const RESULT: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The archetype of the file a result can be.
pub(super) const FILE: &str = "openEHR-EHR-CLUSTER.media_file.v1";

/// The title of a file, which FHIR shows as `Attachment.title`.
const TITLE: &str = "at0005";

/// The status of a result and its time, which a file does not come to be wrong by.
// NOTE: openEHR-EHR-CLUSTER.laboratory_test_analyte.v1, at0005 "Result status" and at0006
// "Result status time".
const OF_THE_STATUS: [&str; 2] = ["at0005", "at0006"];

/// What the title of a file begins with that stood before a result beside it changed.
///
/// The meaning comes first, since a list cuts a long title short.
pub(crate) const EARLIER: &str = "OLDER THAN THE RESULTS (FerroBRIDGE)";

/// What a message leaves apart between the files of a report and its other results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apart {
    /// A result changes and a file stands as it was.
    File,
    /// A file takes the place of another, and the message says nothing of the results that
    /// stand beside it.
    Results,
}

/// What of a message leaves a file and the results of its report apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// Which of the two stands as it was.
    pub apart: Apart,
    /// The `fullUrl` of each result of the message that changes the report, none when the
    /// message only takes results away.
    pub changed: Vec<String>,
}

/// Notes in `entry` what it changes of `before` when its composition becomes `spliced`,
/// and returns that composition with each file that a change overtakes marked in its title.
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
pub(super) fn settled(
    before: &CanonicalComposition,
    spliced: CanonicalComposition,
    entry: &mut Mapped,
) -> Result<CanonicalComposition, Refused> {
    let mut after = canonical_of(&strict_read(&spliced)?, &entry.built)?;
    let mut said = canonical_of(&entry.composition, &entry.built)?;
    let (overtaken, told) = overtaken(before.value(), after.value(), said.value());
    let settled = if overtaken.is_empty() {
        spliced
    } else {
        after = marked(&after, &overtaken);
        said = marked(&said, &overtaken);
        after.clone()
    };
    let mut found = compared(
        (before.value(), after.value()),
        said.value(),
        &entry.instant,
    );
    found.files = told.map(|(apart, uids)| Told {
        apart,
        changed: urls(entry, &uids),
    });
    entry.compared = Some(found);
    Ok(settled)
}

/// Returns the `fullUrl` of each result of `entry` whose node has one of `uids`.
fn urls(entry: &Mapped, uids: &BTreeSet<String>) -> Vec<String> {
    let nodes = entry.nodes.iter().filter(|(_, uid)| uids.contains(uid));
    nodes.map(|(url, _)| url.clone()).collect()
}

/// Returns the data of each file of `after` that shows the report as it was `before`, and
/// what the sender is told of a change that leaves the two apart, with the `uid` of each
/// node that changed. `said` is what the message alone says.
fn overtaken(
    before: &Value,
    after: &Value,
    said: &Value,
) -> (BTreeSet<String>, Option<(Apart, BTreeSet<String>)>) {
    let [before, after, said] = [before, after, said].map(Results::of);
    let stood: BTreeSet<&str> = before.files.iter().map(|(data, _)| *data).collect();
    let stands: BTreeSet<&str> = after.files.iter().map(|(data, _)| *data).collect();
    let kept: BTreeSet<&str> = stood.intersection(&stands).copied().collect();
    let brought = after.beyond(&before);
    let uids = brought.iter().filter_map(|one| uid(one.node));
    let changed: BTreeSet<String> = uids.map(str::to_owned).collect();
    let is_changed = !brought.is_empty() || !before.beyond(&after).is_empty();
    if is_changed {
        let told = (!kept.is_empty()).then_some((Apart::File, changed));
        return (kept.into_iter().map(str::to_owned).collect(), told);
    }
    let is_marked = |node: &Value| title(node).is_some_and(|title| title.starts_with(EARLIER));
    let marked = before.files.iter().filter(|(_, node)| is_marked(node));
    let marked = marked.filter(|(data, _)| kept.contains(data));
    let marked = marked.map(|(data, _)| (*data).to_owned()).collect();
    let new = after.files.iter().filter(|(data, _)| !stood.contains(data));
    let new = new.filter_map(|(_, node)| uid(node));
    let new: BTreeSet<String> = new.map(str::to_owned).collect();
    let is_replaced = stood.iter().any(|data| !stands.contains(data));
    let is_alone = said.values.is_empty() && !after.values.is_empty();
    let told = (is_replaced && is_alone && !new.is_empty()).then_some((Apart::Results, new));
    (marked, told)
}

/// Whether `after` has a result, or a file, that `before` does not. Another status alone makes
/// none.
pub(super) fn brings_a_value(before: &Value, after: &Value) -> bool {
    let [before, after] = [before, after].map(Results::of);
    let stood: BTreeSet<&str> = before.files.iter().map(|(data, _)| *data).collect();
    !after.beyond(&before).is_empty() || after.files.iter().any(|(data, _)| !stood.contains(data))
}

/// Returns each result of `after`, and each file, with the one of `before` that it is
/// (`Results::paired`).
///
/// Where one says the same as several that name different observers, and there are not as many of
/// them as before, nobody can tell which of them it is, so it has none, unless its `uid` says so.
pub(super) fn said_before<'a>(before: &'a Value, after: &'a Value) -> Vec<(&'a Value, &'a Value)> {
    let [before, after] = [before, after].map(Results::of);
    let is_told_apart = |one: &Held<'a>, stood: &Held<'a>| {
        let alike = |of: &[Held<'a>]| of.iter().filter(|held| one.says(held)).count();
        let mut observers = (before.values.iter())
            .filter(|held| one.says(held))
            .map(Held::observer);
        let first = observers.next();
        one.is_own(stood)
            || alike(&before.values) == alike(&after.values)
            || observers.all(|observer| Some(observer) == first)
    };
    let values = (after.values.iter().zip(after.paired(&before)))
        .filter_map(|(one, stood)| Some((one, stood?)))
        .filter(|(one, stood)| is_told_apart(one, stood))
        .map(|(one, stood)| (one.node, stood.node));
    let mut files = before.files.clone();
    let of_a_file = |(data, node): &(&str, &'a Value)| {
        let place = files.iter().position(|(stood, _)| stood == data)?;
        Some((*node, files.remove(place).1))
    };
    let mut said: Vec<_> = values.collect();
    said.extend(after.files.iter().filter_map(of_a_file));
    said
}

/// Returns each result of `after`, no file, that takes the place of one of `before`, with that one
/// and whether it says something else: the one it is (`Results::paired`), or else the first that
/// went and is of the same analyte.
pub(super) fn follows<'a>(
    before: &'a Value,
    after: &'a Value,
) -> Vec<(&'a Value, &'a Value, bool)> {
    let [before, after] = [before, after].map(Results::of);
    let mut gone = before.beyond(&after);
    let of_one_analyte = |one: &Held<'a>, stood: &Held<'a>| {
        !one.is_apart(stood)
            && test_of(one.node).is_some_and(|test| test_of(stood.node) == Some(test))
    };
    let mut found = Vec::new();
    for (one, stood) in after.values.iter().zip(after.paired(&before)) {
        if let Some(stood) = stood {
            found.push((one.node, stood.node, false));
        } else if let Some(place) = gone.iter().position(|stood| of_one_analyte(one, stood)) {
            found.push((one.node, gone.remove(place).node, true));
        }
    }
    found
}

/// Returns the node of each result below `value`, and of each file.
pub(super) fn results_in(value: &Value) -> Vec<&Value> {
    let found = Results::of(value);
    let files = found.files.iter().map(|(_, node)| *node);
    found
        .values
        .iter()
        .map(|one| one.node)
        .chain(files)
        .collect()
}

/// A result that is no file, where it stands.
struct Held<'v> {
    /// The node of it.
    node: &'v Value,
    /// The organism in whose event it stands, `None` for a result of no known one.
    organism: Option<&'v Value>,
}

impl Held<'_> {
    /// Whether the two are of two organisms.
    fn is_apart(&self, other: &Self) -> bool {
        (self.organism.zip(other.organism)).is_some_and(|(one, two)| one != two)
    }

    /// Whether it says what `other` does, its status aside, and of no other organism.
    fn says(&self, other: &Self) -> bool {
        !self.is_apart(other) && content(self.node) == content(other.node)
    }

    /// Whether it is the node `other` is, by its `uid`.
    fn is_own(&self, other: &Self) -> bool {
        uid(self.node).is_some_and(|own| uid(other.node) == Some(own))
    }

    /// Returns who it names as its observer.
    fn observer(&self) -> Option<&Value> {
        observer_of(self.node.as_object()?)
    }
}

/// The results of a composition.
#[derive(Default)]
struct Results<'v> {
    /// Each that is a file, with its data.
    files: Vec<(&'v str, &'v Value)>,
    /// Every other one.
    values: Vec<Held<'v>>,
}

impl<'v> Results<'v> {
    /// Returns the results of `composition`.
    fn of(composition: &'v Value) -> Self {
        let mut found = Self::default();
        found.gather(composition, None);
        found
    }

    /// Adds each result below `value`, which stands in the event of `organism`.
    fn gather(&mut self, value: &'v Value, organism: Option<&'v Value>) {
        if node_id(value) == Some(RESULT) {
            match data(value) {
                Some(data) => self.files.push((data, value)),
                None => self.values.push(Held {
                    node: value,
                    organism,
                }),
            }
            return;
        }
        let organism = organism.or_else(|| organism_of(value));
        match value {
            Value::Array(items) => items.iter().for_each(|item| self.gather(item, organism)),
            Value::Object(members) => members
                .values()
                .for_each(|member| self.gather(member, organism)),
            _ => {}
        }
    }

    /// Returns the result of `other` that each of its results is, in their order: the one that says
    /// the same, `None` for a new one.
    ///
    /// Two organisms can have one answer to one antibiotic, so a result of `other` that stands
    /// here too is no earlier form of another one, and each is the earlier form of one alone. Of
    /// several it is the one with the same `uid`, or else with the same organism and the observer
    /// it names, or else with the same organism, or else the first.
    fn paired<'o, 'w>(&self, other: &'o Results<'w>) -> Vec<Option<&'o Held<'w>>> {
        let stands: BTreeSet<&str> = self.values.iter().filter_map(|one| uid(one.node)).collect();
        // From the nearest on: the node itself, one of the organism with the observer it names, one of
        // the organism, any other. One that stands here too under its own `uid` is nobody else's.
        let distance = |one: &Held<'v>, stood: &Held<'w>| {
            let is_free = uid(stood.node).is_none_or(|uid| !stands.contains(uid));
            let is_named = one.observer().is_some() && one.observer() == stood.observer();
            match (is_free, one.organism == stood.organism) {
                _ if one.is_own(stood) => Some(0),
                (false, _) => None,
                (true, true) if is_named => Some(1),
                (true, true) => Some(2),
                (true, false) => Some(3),
            }
        };
        let mut left: Vec<&'o Held<'w>> = other.values.iter().collect();
        let mut found = vec![None; self.values.len()];
        for reach in 0..=3 {
            for (one, place) in self.values.iter().zip(&mut found) {
                if place.is_none() {
                    let is_it =
                        |stood: &&Held<'w>| distance(one, stood) == Some(reach) && one.says(stood);
                    let there = left.iter().position(is_it);
                    *place = there.map(|there| left.remove(there));
                }
            }
        }
        found
    }

    /// Returns each of its results that `other` does not hold (`paired`).
    fn beyond(&self, other: &Results<'_>) -> Vec<&Held<'v>> {
        let paired = self.values.iter().zip(self.paired(other));
        let new = paired.filter(|(_, stood)| stood.is_none());
        new.map(|(one, _)| one).collect()
    }
}

/// Returns what the node `result` holds but for its status, and the lines of its comment that
/// the bridge did not write about its organism.
fn content(result: &Value) -> (Vec<&Value>, Vec<&str>) {
    let items = result.get("items").and_then(Value::as_array);
    let is_apart = |item: &&Value| {
        node_id(item).is_some_and(|id| id == COMMENT || OF_THE_STATUS.contains(&id))
    };
    let items = items.into_iter().flatten();
    let items = items.filter(|item| !is_apart(item)).collect();
    (items, sent_comments(result).collect())
}

/// Returns the items of the file the node `result` holds, `None` for any other result.
fn file(result: &Value) -> Option<&Vec<Value>> {
    let mut items = result.get("items")?.as_array()?.iter();
    let file = items.find(|item| node_id(item) == Some(FILE))?;
    file.get("items")?.as_array()
}

/// Returns the data of the file the node `result` holds.
fn data(result: &Value) -> Option<&str> {
    let mut items = file(result)?.iter();
    items.find_map(|item| item.pointer("/value/data")?.as_str())
}

/// Returns the title of the file the node `result` holds.
fn title(result: &Value) -> Option<&str> {
    let mut items = file(result)?.iter();
    let title = items.find(|item| node_id(item) == Some(TITLE))?;
    title.pointer("/value/value")?.as_str()
}

/// Returns `composition` with each file whose data are in `overtaken` marked in its title.
fn marked(
    composition: &CanonicalComposition,
    overtaken: &BTreeSet<String>,
) -> CanonicalComposition {
    let mut value = composition.value().clone();
    mark(&mut value, overtaken);
    CanonicalComposition::new(value, composition.template_id(), composition.generation())
}

/// Marks each file below `value` whose data are in `overtaken`.
fn mark(value: &mut Value, overtaken: &BTreeSet<String>) {
    let is_overtaken =
        node_id(value) == Some(RESULT) && data(value).is_some_and(|data| overtaken.contains(data));
    if is_overtaken {
        let items = value.get_mut("items").and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if node_id(item) == Some(FILE)
                && let Some(items) = item.get_mut("items").and_then(Value::as_array_mut)
            {
                mark_title(items);
            }
        }
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| mark(item, overtaken)),
        Value::Object(members) => members
            .values_mut()
            .for_each(|member| mark(member, overtaken)),
        _ => {}
    }
}

/// Marks the title among `items`, those of a file, or gives it one that is the mark alone.
fn mark_title(items: &mut Vec<Value>) {
    let title = items.iter_mut().find(|item| node_id(item) == Some(TITLE));
    let Some(title) = title else {
        items.push(json!({
            "_type": "ELEMENT",
            "archetype_node_id": TITLE,
            "name": {"_type": "DV_TEXT", "value": "Description"},
            "value": {"_type": "DV_TEXT", "value": EARLIER},
        }));
        return;
    };
    if let Some(Value::String(words)) = title.pointer_mut("/value/value")
        && !words.starts_with(EARLIER)
    {
        *words = format!("{EARLIER}: {words}");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::{Value, json};

    use super::{Apart, EARLIER, FILE, RESULT, TITLE, brings_a_value, mark, overtaken, title};

    /// A result named `uid` with the value and the status given.
    fn result(uid: &str, value: &str, status: &str) -> Value {
        json!({"archetype_node_id": RESULT, "uid": {"value": uid}, "items": [
            {"archetype_node_id": "at0001", "value": {"value": value}},
            {"archetype_node_id": "at0005", "value": {"value": status}}]})
    }

    /// A result named `uid` that is the file of `data` with a title.
    fn file(uid: &str, data: &str, title: &str) -> Value {
        json!({"archetype_node_id": RESULT, "uid": {"value": uid}, "items": [
            {"archetype_node_id": FILE, "items": [
                {"archetype_node_id": "at0001", "value": {"data": data}},
                {"archetype_node_id": TITLE, "value": {"value": title}}]}]})
    }

    /// The files that are overtaken, and what is told with the nodes that changed.
    fn found(
        before: &[Value],
        after: &[Value],
        said: &[Value],
    ) -> (Vec<String>, Option<(Apart, Vec<String>)>) {
        let (files, told) = overtaken(&json!(before), &json!(after), &json!(said));
        let told = told.map(|(apart, uids)| (apart, uids.into_iter().collect()));
        (files.into_iter().collect(), told)
    }

    /// The event of the organism `name` with `answers`, each a `uid` and its answer.
    fn culture(name: &str, answers: &[(&str, &str)]) -> Value {
        let mut items = vec![result(name, name, "Final")];
        items.extend(
            answers
                .iter()
                .map(|(uid, answer)| result(uid, answer, "Final")),
        );
        json!({"name": {"value": "Result with results of its own"}, "data": {"items": items}})
    }

    #[test]
    fn an_answer_that_another_organism_has_already_is_a_new_value() {
        let before = json!([culture("A", &[("a", "S")]), culture("B", &[("b", "R")])]);
        let after = json!([culture("A", &[("a", "S")]), culture("B", &[("c", "S")])]);
        assert!(brings_a_value(&before, &after), "corrected");
        let swapped = json!([culture("A", &[("c", "R")]), culture("B", &[("d", "S")])]);
        assert!(brings_a_value(&before, &swapped), "both corrected");
        let again = json!([culture("A", &[("c", "S")]), culture("B", &[("d", "R")])]);
        assert!(!brings_a_value(&before, &again), "sent again");
    }

    #[test]
    fn an_answer_that_a_second_isolate_of_one_name_gets_is_a_new_value() {
        let of =
            |[one, two]: [(&str, &str); 2]| json!([culture("A", &[one]), culture("A", &[two])]);
        let before = of([("a", "S"), ("b", "R")]);
        let both = of([("c", "S"), ("d", "S")]);
        assert!(brings_a_value(&before, &both), "one of them had it");
        let again = of([("c", "S"), ("d", "R")]);
        assert!(!brings_a_value(&before, &again), "sent again");
    }

    #[test]
    fn what_the_bridge_says_of_an_organism_is_no_new_value() {
        let stood = result("b", "S", "Final");
        let mut after = stood.clone();
        let words = |text: &str| json!({"archetype_node_id": "at0003", "value": {"value": text}});
        if let Some(items) = after["items"].as_array_mut() {
            items.push(words("FerroBRIDGE: sent with the sub-ID 2."));
        }
        assert!(!brings_a_value(&json!([stood]), &json!([after])));
        if let Some(items) = after["items"].as_array_mut() {
            items.push(words("haemolytic"));
        }
        assert!(
            brings_a_value(&json!([stood]), &json!([after])),
            "the laboratory's own"
        );
    }

    #[test]
    fn a_file_that_stays_while_a_result_changes_is_overtaken() {
        let pdf = file("p", "AA==", "Report");
        let old = result("k", "5.4", "Final");
        let new = result("n", "4.5", "Corrected");
        let one = vec![String::from("AA==")];
        let changed = Some((Apart::File, vec![String::from("n")]));
        assert_eq!(
            (one.clone(), changed),
            found(
                &[old.clone(), pdf.clone()],
                &[new.clone(), pdf.clone()],
                std::slice::from_ref(&new)
            ),
            "corrected"
        );
        assert_eq!(
            (one, Some((Apart::File, vec![]))),
            found(&[old, pdf.clone()], std::slice::from_ref(&pdf), &[]),
            "taken back"
        );
    }

    #[test]
    fn a_new_file_or_another_status_overtakes_nothing() {
        let pdf = file("p", "AA==", "Report");
        let newer = file("q", "AQ==", "Report");
        let old = result("k", "5.4", "Preliminary");
        let same = result("n", "5.4", "Final");
        let new = result("n", "4.5", "Corrected");
        let both = [new, newer];
        assert_eq!(
            (vec![], None),
            found(&[old.clone(), pdf.clone()], &both, &both)
        );
        let after = [same, pdf.clone()];
        assert_eq!((vec![], None), found(&[old, pdf], &after, &after));
    }

    #[test]
    fn a_file_replaced_alone_is_told_and_marks_nothing() {
        let value = result("k", "5.4", "Final");
        let (old, new) = (file("p", "AA==", "Report"), file("q", "AQ==", "Report"));
        let told = Some((Apart::Results, vec![String::from("q")]));
        assert_eq!(
            (vec![], told),
            found(
                &[value.clone(), old],
                &[value, new.clone()],
                std::slice::from_ref(&new)
            )
        );
    }

    #[test]
    fn a_mark_stays_with_its_bytes_and_stands_once() {
        let mut stood = file("p", "AA==", "Report");
        let files = BTreeSet::from([String::from("AA==")]);
        mark(&mut stood, &files);
        mark(&mut stood, &files);
        let marked = format!("{EARLIER}: Report");
        assert_eq!(Some(marked.as_str()), title(&stood));
        let again = [file("q", "AA==", "Report")];
        assert_eq!(
            (vec![String::from("AA==")], None),
            found(&[stood], &again, &again)
        );
    }
}
