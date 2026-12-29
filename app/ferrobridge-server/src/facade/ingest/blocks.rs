// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The events of a culture that stand beside that of the report: one for each organism with
//! its antibiotics, and one for results whose organism nobody named.
//!
//! A message that changes a part of a report says of each result where it goes, and a
//! result whose place is not known goes nowhere: an antibiotic never stands in the event of
//! an organism it was not tested for. No specification governs it: our own design (#3228).

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::nodes::{node_id, take, uid};
use super::remarks::REMARK;
use crate::hl7v2::absent;
use crate::hl7v2::blocks::{TAKEN_BACK, is_number, is_of_no_organism, words_of_number};
use crate::hl7v2::groups::is_answer;

/// The archetype of a laboratory report.
const REPORT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";

/// The archetype of one result of it.
const RESULT: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The name of the event of one organism, as the shipped mapping writes it.
const OF_ONE: &str = "Result with results of its own";

/// The name of the event of results whose organism nobody named.
const OF_NOBODY: &str = "Panel of results";

/// The name of the test of an event (at0005 "Test name" of the report).
const TEST: &str = "at0005";

/// The name of the test of a result (at0024 "Analyte name").
const NAME: &str = "at0024";

/// The value of a result (at0001 "Analyte result").
const VALUE: &str = "at0001";

/// What a reader judges the value by (at0004 "Reference range guidance").
const JUDGED: &str = "at0004";

/// The comment of a result.
pub(super) const COMMENT: &str = "at0003";

/// What stands in the event of an organism whose name changed.
pub(crate) const RENAMED: &str = "FerroBRIDGE: the laboratory changed the name of this organism after these results and did not send them again. Ask the laboratory whether they hold for the organism that is named now.";

/// Where a result of a message goes in the report that stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Place {
    /// Where the one it takes the place of stands, and a new one beside the results of no
    /// organism.
    #[default]
    Stays,
    /// Behind the results with these `uid`s, in their event.
    Beside(Vec<String>),
    /// In an event of its own, with the others its message puts beside it.
    Block,
}

/// An event of the message without its results.
#[derive(Debug)]
pub(super) struct Shell {
    /// The event.
    event: Value,
    /// The `uid` of each of its results.
    results: BTreeSet<String>,
}

/// Returns the events of the report in `value`, the first one it holds.
fn events(value: &mut Value) -> Option<&mut Vec<Value>> {
    match value {
        Value::Array(items) => items.iter_mut().find_map(events),
        Value::Object(_) if node_id(value) == Some(REPORT) => {
            value.pointer_mut("/data/events")?.as_array_mut()
        }
        Value::Object(members) => members.values_mut().find_map(events),
        _ => None,
    }
}

/// Returns the name of the event or element `node`.
fn name(node: &Value) -> Option<&str> {
    node.pointer("/name/value")?.as_str()
}

/// Returns what `event` holds.
fn items(event: &mut Value) -> Option<&mut Vec<Value>> {
    event.pointer_mut("/data/items")?.as_array_mut()
}

/// Returns the results `event` holds.
fn results(event: &Value) -> impl Iterator<Item = &Value> {
    let held = event.pointer("/data/items").and_then(Value::as_array);
    let held = held.into_iter().flatten();
    held.filter(|item| node_id(item) == Some(RESULT))
}

/// Takes the events that stand beside that of the report out of `composition`.
pub(super) fn lift(composition: &mut Value) -> Vec<Value> {
    let is_block = |event: &mut Value| matches!(name(event), Some(OF_ONE | OF_NOBODY));
    events(composition).map_or_else(Vec::new, |events| {
        events.extract_if(.., |event| is_block(event)).collect()
    })
}

/// Puts `blocks` that hold a result behind the event of the report in `composition`, and
/// returns whether it has a place for them.
pub(super) fn put_back(composition: &mut Value, mut blocks: Vec<Value>) -> bool {
    blocks.retain(|event| results(event).next().is_some());
    if blocks.is_empty() {
        return true;
    }
    events(composition).is_some_and(|events| {
        events.extend(blocks);
        true
    })
}

/// Takes the results `sent` out of `events`, those of a message, into `nodes`.
pub(super) fn emptied(
    events: Vec<Value>,
    sent: &BTreeSet<&str>,
    nodes: &mut BTreeMap<String, Value>,
) -> Vec<Shell> {
    let shell = |mut event: Value| {
        let mut own = BTreeMap::new();
        take(&mut event, sent, &mut own);
        let results = own.keys().cloned().collect();
        nodes.extend(own);
        Shell { event, results }
    };
    events.into_iter().map(shell).collect()
}

/// Puts `added` behind the last result of the event of the report in `composition`, and
/// returns whether it has a place for them.
pub(super) fn add_to_report(composition: &mut Value, added: Vec<Value>) -> bool {
    let event = events(composition).and_then(|events| events.first_mut());
    event.and_then(items).is_some_and(|items| {
        items.extend(added);
        true
    })
}

/// Puts `added` behind the last of the results `near` in the one of `blocks` that holds
/// them, and returns whether one does.
pub(super) fn add_beside(blocks: &mut [Value], near: &[String], added: Vec<Value>) -> bool {
    let is_near = |item: &Value| uid(item).is_some_and(|uid| near.iter().any(|one| one == uid));
    for items in blocks.iter_mut().filter_map(items) {
        if let Some(last) = items.iter().rposition(is_near) {
            let behind = last.saturating_add(1);
            items.splice(behind..behind, added);
            return true;
        }
    }
    false
}

/// Returns the events that hold `sent`, new results with the `uid` of each: that of the
/// message for those it puts together, and one like those that stand in `blocks` for an
/// organism that comes alone. `None` when nothing says how such an event is made.
pub(super) fn made(
    shells: &[Shell],
    sent: Vec<(String, Value)>,
    blocks: &[Value],
) -> Option<Vec<Value>> {
    let mut made: BTreeMap<usize, Value> = BTreeMap::new();
    let mut alone = Vec::new();
    for (uid, node) in sent {
        let shell = shells.iter().position(|one| one.results.contains(&uid));
        if let Some(place) = shell {
            let event = made.entry(place).or_insert_with(|| {
                shells
                    .get(place)
                    .map_or(Value::Null, |shell| shell.event.clone())
            });
            items(event)?.push(node);
        } else {
            alone.push(like(blocks.first()?, node)?);
        }
    }
    Some(made.into_values().chain(alone).collect())
}

/// Returns an event as `block` for the organism `node` alone.
fn like(block: &Value, node: Value) -> Option<Value> {
    let mut event = block.clone();
    rename(&mut event, OF_ONE);
    let test = value_of(&node, NAME).cloned();
    let items = items(&mut event)?;
    items.retain(|item| !matches!(node_id(item), Some(RESULT | REMARK)));
    let named = items.iter_mut().find(|item| node_id(item) == Some(TEST));
    if let (Some(Value::Object(named)), Some(test)) = (named, test) {
        named.insert(String::from("value"), test);
    }
    items.push(node);
    Some(event)
}

/// Gives `event` the name `name`.
fn rename(event: &mut Value, name: &str) {
    if let Some(held) = event.pointer_mut("/name") {
        *held = json!({"_type": "DV_TEXT", "value": name});
    }
}

/// Returns the value of the element `id` of `node`.
fn value_of<'v>(node: &'v Value, id: &str) -> Option<&'v Value> {
    let items = node.get("items")?.as_array()?;
    items
        .iter()
        .find(|item| node_id(item) == Some(id))?
        .get("value")
}

/// Returns what tells the test of the result `node`: its code with the system of it, whatever the
/// laboratory calls it, and its words only without one.
pub(super) fn test_of(node: &Value) -> Option<[&str; 2]> {
    let test = value_of(node, NAME)?;
    let said = |at: &str| test.pointer(at)?.as_str();
    let code = said("/defining_code/terminology_id/value").zip(said("/defining_code/code_string"));
    let words = || Some(["", said("/value")?]);
    code.map(|(system, code)| [system, code]).or_else(words)
}

/// Returns whether one of the results of `event` has one of `uids`.
pub(super) fn holds(event: &Value, uids: &[String]) -> bool {
    results(event).any(|item| uid(item).is_some_and(|uid| uids.iter().any(|one| one == uid)))
}

/// Has `event`, whose organism the laboratory took back, say that at each of its results,
/// with the test of the event of the report in `composition`.
pub(super) fn close(event: &mut Value, composition: &mut Value) {
    rename(event, OF_NOBODY);
    let report = events(composition).and_then(|events| events.first_mut());
    let held = report.and_then(items);
    let test = held.and_then(|items| {
        let named = items.iter().find(|item| node_id(item) == Some(TEST))?;
        named.get("value").cloned()
    });
    let Some(items) = items(event) else {
        return;
    };
    for item in items {
        if node_id(item) == Some(RESULT) {
            say(item, TAKEN_BACK);
        } else if node_id(item) == Some(TEST)
            && let (Value::Object(named), Some(test)) = (item, &test)
        {
            named.insert(String::from("value"), test.clone());
        }
    }
}

/// Has `event` say that its organism has another name than when its results came.
pub(super) fn note_renamed(event: &mut Value) {
    let Some(items) = items(event) else {
        return;
    };
    let mut remarks = items.iter().filter(|item| node_id(item) == Some(REMARK));
    if !remarks.any(|item| text(item) == Some(RENAMED)) {
        items.push(comment(REMARK, RENAMED));
    }
}

/// Returns the text of the element `item`.
fn text(item: &Value) -> Option<&str> {
    item.pointer("/value/value")?.as_str()
}

/// Returns the comment `id` that says `words`.
fn comment(id: &str, words: &str) -> Value {
    json!({
        "_type": "ELEMENT",
        "archetype_node_id": id,
        "name": {"_type": "DV_TEXT", "value": "Comment"},
        "value": {"_type": "DV_TEXT", "value": words},
    })
}

/// Has the result `node` say `words` about its organism, unless it says that already.
fn say(node: &mut Value, words: &str) {
    if comments(node).any(|line| line == words) {
        return;
    }
    if let Some(Value::Array(items)) = node.get_mut("items") {
        items.push(comment(COMMENT, words));
    }
}

/// Returns each line of the comments of the result `node`.
fn comments(node: &Value) -> impl Iterator<Item = &str> {
    let items = node.get("items").and_then(Value::as_array);
    let comments = items.into_iter().flatten();
    let comments = comments.filter(|item| node_id(item) == Some(COMMENT));
    comments.filter_map(text).flat_map(str::lines)
}

/// Returns each line of the comments of the result `node` that the laboratory sent, without
/// what the bridge says of its organism.
pub(super) fn sent_comments(node: &Value) -> impl Iterator<Item = &str> {
    comments(node).filter(|line| !is_of_no_organism(line) && !is_number(line))
}

/// Returns the organism that `event` is of, the value of its first result, `None` for any other
/// node.
pub(super) fn organism_of(event: &Value) -> Option<&Value> {
    let is_of_one = name(event) == Some(OF_ONE);
    is_of_one.then(|| value_of(results(event).next()?, VALUE))?
}

/// Has `node`, which takes the place of `stood` and says nothing of its organism or not its
/// sub-ID, say what that said.
pub(super) fn keep_words(node: &mut Value, stood: &Value) {
    for is_kept in [is_of_no_organism, is_number] {
        if !comments(node).any(is_kept) {
            for words in comments(stood).filter(|line| is_kept(line)) {
                say(node, words);
            }
        }
    }
}

/// Has the new result `node` say its sub-ID `id` when `standing` holds another result of its
/// test, such as a second organism, by which an antibiogram in an order of its own names it.
pub(super) fn number(node: &mut Value, id: &str, standing: &Value) {
    let is_beside = test_of(node).is_some_and(|test| names(standing, test));
    if is_beside && !comments(node).any(is_of_no_organism) {
        say(node, &words_of_number(id));
    }
}

/// Whether `value` holds a result of the test `test`, as [`test_of`] tells it.
fn names(value: &Value, test: [&str; 2]) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|item| names(item, test)),
        Value::Object(_) if node_id(value) == Some(RESULT) => test_of(value) == Some(test),
        Value::Object(members) => members.values().any(|member| names(member, test)),
        _ => false,
    }
}

/// Whether the result `node` answers an antibiotic.
fn answers(node: &Value) -> bool {
    [VALUE, JUDGED].into_iter().any(|id| {
        let text = value_of(node, id).and_then(|value| value.get("value")?.as_str());
        text.is_some_and(is_answer)
    })
}

/// Whether the result `node` can be the name of an organism: a code or words.
fn is_subject(node: &Value) -> bool {
    let value = value_of(node, VALUE);
    let text = value.and_then(|value| value.get("value")?.as_str());
    !answers(node) && text.is_some_and(|text| !absent::is_number(text))
}

/// What a message adds to a report, for [`misreads`].
#[derive(Debug, Clone, Copy)]
pub(super) struct Added<'a> {
    /// Whether it brings an event of its own.
    pub(super) is_block: bool,
    /// Whether it adds a result to the event of the report.
    pub(super) is_own: bool,
    /// The `uid` of the first line of each result of the report.
    pub(super) firsts: &'a BTreeSet<String>,
}

/// Whether an antibiotic in the event of the report in `composition` would read as one of
/// each organism, since the message `added` another.
pub(super) fn misreads(composition: &mut Value, added: Added<'_>) -> bool {
    let Some(event) = events(composition).and_then(|events| events.first()) else {
        return false;
    };
    if !results(event).any(answers) {
        return false;
    }
    let mut tests = BTreeSet::new();
    let mut subjects = results(event)
        .filter(|node| is_subject(node) && uid(node).is_some_and(|uid| added.firsts.contains(uid)));
    let mut is_twice = || subjects.any(|node| !tests.insert(test_of(node)));
    added.is_block || (added.is_own && is_twice())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::{Value, json};

    use super::{
        Added, OF_NOBODY, OF_ONE, REPORT, RESULT, add_beside, close, comments, emptied, keep_words,
        lift, made, misreads, number, put_back, results, say,
    };
    use crate::facade::ingest::nodes::uid;

    /// The result `uid` of `test` with `value`.
    fn result(uid: &str, test: &str, value: &str) -> Value {
        json!({"_type": "CLUSTER", "archetype_node_id": RESULT, "uid": {"value": uid}, "items": [
            {"_type": "ELEMENT", "archetype_node_id": "at0024", "value": {"value": test}},
            {"_type": "ELEMENT", "archetype_node_id": "at0001", "value": {"value": value}},
        ]})
    }

    /// The result `uid` with `value` of the test `code` of `system`, which the laboratory calls
    /// `words`.
    fn coded(uid: &str, [system, code, words]: [&str; 3], value: &str) -> Value {
        let mut node = result(uid, words, value);
        node["items"][0]["value"]["defining_code"] =
            json!({"terminology_id": {"value": system}, "code_string": code});
        node
    }

    /// The event `name` with `held`.
    fn event(name: &str, held: &[Value]) -> Value {
        let mut items = vec![json!({"archetype_node_id": "at0005", "value": {"value": name}})];
        items.extend_from_slice(held);
        json!({"archetype_node_id": "at0002", "name": {"value": name}, "data": {"items": items}})
    }

    /// A composition with `events`.
    fn composition(events: &[Value]) -> Value {
        json!({"content": [{"archetype_node_id": REPORT, "data": {"events": events}}]})
    }

    /// The `uid` of each result of `event`.
    fn uids(event: &Value) -> Vec<&str> {
        results(event).filter_map(uid).collect()
    }

    #[test]
    fn a_later_antibiotic_stands_behind_its_own_organism() {
        let mut blocks = vec![
            event(OF_ONE, &[result("a", "org", "A"), result("b", "cip", "S")]),
            event(OF_ONE, &[result("c", "org", "B"), result("d", "cip", "R")]),
        ];
        let added = vec![result("e", "oxa", "R")];
        assert!(add_beside(&mut blocks, &["c".into(), "d".into()], added));
        let held: Vec<_> = blocks.iter().map(uids).collect();
        assert_eq!(vec![vec!["a", "b"], vec!["c", "d", "e"]], held);
    }

    #[test]
    fn an_antibiotic_of_no_known_organism_has_no_place() {
        let mut blocks = vec![event(OF_ONE, &[result("a", "org", "A")])];
        let before = blocks.clone();
        let added = vec![result("e", "oxa", "R")];
        assert!(!add_beside(&mut blocks, &["z".into()], added));
        assert_eq!(before, blocks);
    }

    #[test]
    fn an_event_without_a_result_goes() {
        let own = event("Any event", &[]);
        let block = event(OF_ONE, &[result("a", "org", "A")]);
        let mut value = composition(&[own.clone(), block.clone(), event(OF_ONE, &[])]);
        let blocks = lift(&mut value);
        assert_eq!(composition(std::slice::from_ref(&own)), value);
        assert!(put_back(&mut value, blocks));
        assert_eq!(composition(&[own, block]), value);
    }

    #[test]
    fn a_second_organism_alone_has_an_event_like_the_first() {
        let block = event(OF_ONE, &[result("a", "org", "A"), result("b", "cip", "S")]);
        let sent = vec![(String::from("c"), result("c", "org", "B"))];
        let made = made(&[], sent, std::slice::from_ref(&block)).expect("it has an event");
        let [new] = made.as_slice() else {
            panic!("one event: {made:?}");
        };
        assert_eq!(vec!["c"], uids(new));
        assert_eq!(
            Some("org"),
            new["data"]["items"][0]["value"]["value"].as_str()
        );
    }

    #[test]
    fn the_antibiotics_of_an_organism_that_is_taken_back_say_so_each() {
        let mut own = composition(&[event("Any event", &[])]);
        let mut block = event(OF_ONE, &[result("b", "cip", "S"), result("c", "oxa", "R")]);
        close(&mut block, &mut own);
        assert_eq!(OF_NOBODY, block["name"]["value"]);
        assert_eq!("Any event", block["data"]["items"][0]["value"]["value"]);
        for one in results(&block) {
            assert!(one.to_string().contains("took back the organism"), "{one}");
        }
    }

    #[test]
    fn a_corrected_organism_keeps_the_sub_id_beside_it() {
        let number = "FerroBRIDGE: sent with the sub-ID 2.";
        let mut stood = result("a", "org", "A");
        say(&mut stood, number);
        let mut node = result("b", "org", "B");
        keep_words(&mut node, &stood);
        keep_words(&mut node, &stood);
        assert_eq!(vec![number], comments(&node).collect::<Vec<_>>());
    }

    #[test]
    fn a_second_organism_that_comes_later_says_its_sub_id() {
        let standing = composition(&[event("Any event", &[result("a", "org", "A")])]);
        for (test, words) in [
            ("org", vec!["FerroBRIDGE: sent with the sub-ID 2."]),
            ("stain", Vec::new()),
        ] {
            let mut node = result("b", test, "B");
            number(&mut node, "2", &standing);
            assert_eq!(words, comments(&node).collect::<Vec<_>>(), "{test}");
        }
    }

    #[test]
    fn a_test_is_told_by_its_code_and_not_by_what_the_laboratory_calls_it() {
        let first = coded("a", ["LOINC", "600-7", "Organism"], "A");
        let standing = composition(&[event("Any event", &[first])]);
        let number_two = "FerroBRIDGE: sent with the sub-ID 2.";
        for (test, words) in [
            (["LOINC", "600-7", "Micro-organism"], vec![number_two]),
            (["LOINC", "664-3", "Organism"], Vec::new()),
            (["local", "600-7", "Organism"], Vec::new()),
        ] {
            let mut node = coded("b", test, "B");
            number(&mut node, "2", &standing);
            assert_eq!(words, comments(&node).collect::<Vec<_>>(), "{test:?}");
        }
    }

    #[test]
    fn a_second_organism_under_another_name_of_the_test_is_a_second_one() {
        let held = [
            coded("a", ["LOINC", "600-7", "Organism"], "A"),
            result("b", "cip", "S"),
            coded("c", ["LOINC", "600-7", "Micro-organism"], "B"),
        ];
        let added = Added {
            is_block: false,
            is_own: true,
            firsts: &["a", "b", "c"].map(String::from).into(),
        };
        let mut culture = composition(&[event("Any event", &held)]);
        assert!(misreads(&mut culture, added));
    }

    #[test]
    fn an_answer_beside_no_organism_refuses_a_second_one() {
        let firsts: BTreeSet<String> = ["a", "b", "c"].map(String::from).into();
        let of = |held: &[Value], is_block: bool| {
            let added = Added {
                is_block,
                is_own: !is_block,
                firsts: &firsts,
            };
            misreads(&mut composition(&[event("Any event", held)]), added)
        };
        let (organism, answer) = (result("a", "org", "A"), result("b", "cip", "S"));
        let one = [organism.clone(), answer.clone()];
        assert!(!of(&one, false), "one organism with its antibiotic");
        assert!(of(&one, true), "another one in an event of its own");
        let two = [organism.clone(), answer, result("c", "org", "B")];
        assert!(of(&two, false), "another one in the list");
        let lines = [
            organism,
            result("b", "cip", "S"),
            result("x", "org", "more"),
        ];
        assert!(!of(&lines, false), "a further line of one text");
        assert!(!of(&[result("a", "org", "A")], true), "no antibiotic");
    }

    #[test]
    fn the_results_of_a_message_leave_their_events_as_they_were_sent() {
        let events = vec![event(
            OF_ONE,
            &[result("a", "org", "A"), result("b", "cip", "S")],
        )];
        let mut nodes = BTreeMap::new();
        let shells = emptied(events, &BTreeSet::from(["a", "b"]), &mut nodes);
        let sent: Vec<(String, Value)> = nodes.into_iter().collect();
        let made = made(&shells, sent, &[]).expect("it has its event");
        assert_eq!(
            vec![vec!["a", "b"]],
            made.iter().map(uids).collect::<Vec<_>>()
        );
    }
}
