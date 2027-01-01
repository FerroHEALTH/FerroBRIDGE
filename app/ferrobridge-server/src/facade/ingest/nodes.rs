// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The node of a composition that holds one result of a message, and what
//! takes its place when the result is corrected.
//!
//! A report is one composition with all its results, and a laboratory corrects
//! one of them. So each result's node carries a `uid` ("Optional globally
//! unique object identifier for root points of archetyped structures", RM
//! Common IM, `LOCATABLE.uid`), and a later message finds the node by it,
//! wherever it stands by then. No specification governs how one result of a
//! report is replaced: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::{BTreeMap, BTreeSet};

use fhirconnect::engine::arrival::Reached;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::keep_composer;
use openehr_mapping_core::composition::filled::keep_filled_times;
use serde_json::Value;

use super::binding::strict_read;
use super::blocks::{self, Added, Place, Shell};
use super::in_error;
use super::judged;
use super::observers;
use super::plan::Mapped;
use super::remarks::{archetype_of, is_remark, stands};
use super::standing::additions;
use super::{Cause, Provenance, Refused};
use crate::facade::engine::Attribution;
use crate::facade::outcome::{Issue, IssueType};
use crate::identity::message::{MessageKey, own_uid};
use crate::identity::store::Store;

/// What a message names for what each of its resources becomes, by the `fullUrl`.
pub(super) type Attributions = BTreeMap<String, Attribution>;

/// The resource type a result travels as.
pub(super) const RESULT: &str = "Observation";

/// What the digest a node's `uid` is made of is taken for.
const PURPOSE: &str = "result.node";

/// The comment of a result.
// NOTE: openEHR CLUSTER.laboratory_test_analyte.v1, at0003 "Comment" occurs 0..*, and the method
// and the other plain texts beside the value occur 0..1.
const COMMENT: &str = "at0003";

/// What a message does to one composition an earlier one was stored as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Correction {
    /// Whether it corrects a result that was final.
    pub corrects: bool,
    /// What of the composition the message changes, `None` when it holds the
    /// whole of it.
    pub part: Option<Part>,
}

/// The part of a composition a message changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// The `uid` of each node that holds a result as it stands, by result.
    pub nodes: Vec<Vec<String>>,
    /// The results of the message that change it.
    pub changes: Vec<Change>,
    /// Whether what the message says of the report itself takes the place of
    /// what stands, as a correction does. It only adds to it otherwise.
    pub restates: bool,
    /// The `uid` of each result that stays while its organism is taken back.
    pub closing: Vec<String>,
    /// The `uid` of each organism that has another name now, while its results were not sent
    /// again.
    pub renamed: Vec<String>,
}

/// One result of a message and the one it takes the place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The `uid` of each node of the result that stands, empty for a new one.
    pub standing: Vec<String>,
    /// The `fullUrl` of each `Observation` of the message.
    pub sent: Vec<String>,
    /// What it keeps of what stands beside the value of that result.
    pub keeps: Keeps,
    /// Where it goes.
    pub place: Place,
    /// Its sub-ID when it is a new code or name, which it says when the report has another
    /// result of its test.
    pub number: Option<String>,
}

/// What a new result keeps of what stands beside the value of the one it takes the place of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeps {
    /// Nothing.
    Nothing,
    /// The texts, such as a comment.
    Texts,
    /// The texts, and the flag and the reference range it has none of itself.
    All,
    /// All but the value: the result stays itself, as one entered in error ([`in_error`]).
    InError,
}

/// Gives the node of each result in each of `mapped` a `uid` ([`mark`]).
///
/// # Errors
///
/// Returns the refusal of [`mark`].
pub(super) fn mark_each(
    store: &dyn Store,
    provenance: &Provenance,
    (entries, attributions): (&[fhir_types::codec::Value], &Attributions),
    mapped: &mut [Mapped],
) -> Result<(), Refused> {
    mapped
        .iter_mut()
        .try_for_each(|entry| mark(store, provenance, (entries, attributions), entry))
}

/// Gives the node of each result in `mapped`, an entry of a message, a `uid`.
/// `entries` are those of the Bundle.
///
/// The `uid` is made of the message's key and the place of its entry, so a
/// message sent again gives the same.
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
fn mark(
    store: &dyn Store,
    provenance: &Provenance,
    (entries, attributions): (&[fhir_types::codec::Value], &Attributions),
    mapped: &mut Mapped,
) -> Result<(), Refused> {
    let Provenance::Message { ref key, .. } = *provenance else {
        return Ok(());
    };
    let results = mapped
        .reached
        .iter()
        .filter_map(|reached| {
            let position = result_at(entries, reached.reference())?;
            let uid = uid_of(store, key, position);
            Some((reached.reference().to_owned(), uid))
        })
        .collect();
    stamp(mapped, results, attributions)
}

/// Whether the resource `reached` names has a node of its own in the composition of `mapped`,
/// which says who is responsible for it.
pub(super) fn holds_node(mapped: &Mapped, reached: &Reached) -> bool {
    let value = mapped.built.value();
    let node = value.pointer(reached.pointer());
    node.is_some_and(Value::is_object) && value.pointer(observers::SYSTEM).is_some()
}

/// Gives the node of each of `results`, the `fullUrl` of a result with its
/// `uid`, that `uid` and the observer `attributions` has for it, and keeps those that have a node
/// in [`Mapped::nodes`].
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
pub(super) fn stamp(
    mapped: &mut Mapped,
    results: Vec<(String, String)>,
    attributions: &Attributions,
) -> Result<(), Refused> {
    let mut value = mapped.built.value().clone();
    let system = value.pointer(observers::SYSTEM).cloned();
    let mut nodes = Vec::with_capacity(results.len());
    for (reference, uid) in results {
        let place = mapped
            .reached
            .iter()
            .find(|reached| reached.reference() == reference)
            .and_then(|reached| value.pointer_mut(reached.pointer()));
        if let Some(Value::Object(node)) = place {
            node.insert(
                String::from("uid"),
                serde_json::json!({"_type": "HIER_OBJECT_ID", "value": uid}),
            );
            let named = attributions.get(&reference);
            let observer = named.and_then(|named| named.observer.as_ref());
            if let Some((observer, system)) = observer.zip(system.as_ref()) {
                node.insert(
                    String::from(observers::AUDIT),
                    observers::audit(observer, system),
                );
            }
            nodes.push((reference, uid));
        }
    }
    if nodes.is_empty() {
        mapped.nodes = nodes;
        return Ok(());
    }
    let marked =
        CanonicalComposition::new(value, mapped.built.template_id(), mapped.built.generation());
    *mapped.composition = strict_read(&marked)?;
    mapped.built = marked;
    mapped.nodes = nodes;
    Ok(())
}

/// Returns the place among `entries` of the result at `full_url`.
fn result_at(entries: &[fhir_types::codec::Value], full_url: &str) -> Option<usize> {
    entries.iter().position(|entry| {
        entry
            .get("fullUrl")
            .and_then(fhir_types::codec::Value::as_str)
            == Some(full_url)
            && entry
                .get("resource")
                .and_then(|resource| resource.get("resourceType"))
                .and_then(fhir_types::codec::Value::as_str)
                == Some(RESULT)
    })
}

/// Returns the `uid` of the node of the result at `position` of the message
/// `key` names.
fn uid_of(store: &dyn Store, key: &MessageKey, position: usize) -> String {
    own_uid(store, PURPOSE, &key.entry(position).storage_key())
}

/// Returns `standing` with what `mapped` says in it: each change of `part` in
/// the place of the result it names, a new one where its [`Place`] says, and what the
/// message says of the report itself ([`overlaid`]). Its `FEEDER_AUDIT` names the
/// message that changed it.
///
/// # Errors
///
/// Returns a `409` with [`Cause::ResultUnclear`] when `standing` does not hold
/// a result where the bridge left it, or the message's own is in no node of its
/// own, and one with [`Cause::OrganismUnclear`] when an antibiotic would read as one of an
/// organism it was not tested for.
pub(super) fn corrected(
    standing: &CanonicalComposition,
    mapped: &Mapped,
    part: &Part,
) -> Result<CanonicalComposition, Refused> {
    let sent: BTreeSet<&str> = mapped.nodes.iter().map(|(_, uid)| uid.as_str()).collect();
    let mut said = mapped.built.value().clone();
    let mut nodes = BTreeMap::new();
    // Each event but that of the report stands apart, so what the message says of the report
    // meets that one alone.
    let shells = blocks::emptied(blocks::lift(&mut said), &sent, &mut nodes);
    take(&mut said, &sent, &mut nodes);
    let mut stands = standing.value().clone();
    let events = blocks::lift(&mut stands);
    let goes = Goes::of(standing.value(), (mapped, part), nodes);
    let goes = goes.ok_or_else(|| unclear(&mapped.full_url))?;
    if !part.restates {
        said = additions(&stands, &said, "");
    }
    let mut merged = overlaid(&stands, &said, "");
    let firsts = firsts(mapped, part);
    match goes.done(&mut merged, (events, &shells), (part, &firsts)) {
        Done::Whole => {}
        Done::Unplaced => return Err(unclear(&mapped.full_url)),
        Done::Misread => {
            let refused = of_another_organism(&mapped.full_url);
            let version = uid(standing.value()).unwrap_or_default();
            return Err(refused.with_standing(&mapped.full_url, version));
        }
    }
    if let Some(members) = merged.as_object_mut() {
        members.remove("uid");
        if let Some(audit) = mapped.built.value().get("feeder_audit") {
            members.insert(String::from("feeder_audit"), audit.clone());
        }
    }
    // Neither has a node id, so `overlaid` left the standing start and composer.
    keep_filled_times(standing.value(), mapped.built.value(), &mut merged);
    keep_composer(standing.value(), mapped.built.value(), &mut merged);
    mapped.program.index().accept(merged).map_err(|error| {
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::Processing)
                .diagnosing(ferrohealth_server::run::chain(&error))
                .at(mapped.full_url.clone()),
        )
    })
}

/// Where each result of a message goes.
#[derive(Debug, Default)]
struct Goes<'p> {
    /// What takes the place of a result, and what joins the event of the report.
    edits: Edits,
    /// What stands behind other results, with the `uid`s of those.
    beside: Vec<(&'p [String], Vec<Value>)>,
    /// What stands in an event of its own, each with its `uid`.
    apart: Vec<(String, Value)>,
}

/// What became of the results of a message.
enum Done {
    /// Each is in its place.
    Whole,
    /// The composition does not hold a result where the bridge left it.
    Unplaced,
    /// An antibiotic would read as one of an organism it was not tested for.
    Misread,
}

impl<'p> Goes<'p> {
    /// Returns where each result of `part` goes, whose `nodes` the message `mapped` brings
    /// to `standing`; `None` when it does not bring one.
    fn of(
        standing: &Value,
        (mapped, part): (&Mapped, &'p Part),
        mut nodes: BTreeMap<String, Value>,
    ) -> Option<Self> {
        let mut goes = Self::default();
        goes.edits.nodes = part.nodes.iter().flatten().cloned().collect();
        let changed = part.changes.iter();
        let wanted: BTreeSet<&str> = changed
            .flat_map(|change| change.standing.iter().map(String::as_str))
            .collect();
        let mut stood = BTreeMap::new();
        take(&mut standing.clone(), &wanted, &mut stood);
        for change in &part.changes {
            if change.keeps == Keeps::InError {
                for uid in &change.standing {
                    let marked = in_error::marked(stood.get(uid)?)?;
                    goes.edits.replaced.insert(uid.clone(), vec![marked]);
                }
                continue;
            }
            let taken: Option<Vec<(String, Value)>> = change
                .sent
                .iter()
                .map(|url| {
                    let (_, uid) = mapped.nodes.iter().find(|(from, _)| from == url)?;
                    nodes.remove(uid).map(|node| (uid.clone(), node))
                })
                .collect();
            let mut taken = taken?;
            if let Some((_, node)) = taken.first_mut() {
                for old in change.standing.iter().filter_map(|uid| stood.get(uid)) {
                    match change.keeps {
                        Keeps::Nothing | Keeps::InError => {}
                        Keeps::Texts => keep_texts(node, old),
                        Keeps::All => {
                            let left = judged::keep(node, old);
                            keep_texts(node, &left);
                        }
                    }
                    if change.place == Place::Stays {
                        blocks::keep_words(node, old);
                    }
                }
                if let Some(id) = &change.number {
                    blocks::number(node, id, standing);
                }
            }
            goes.put(change, taken);
        }
        Some(goes)
    }

    /// Takes in where the results `taken` of `change` go.
    fn put(&mut self, change: &'p Change, taken: Vec<(String, Value)>) {
        let replaced = &mut self.edits.replaced;
        replaced.extend(change.standing.iter().map(|uid| (uid.clone(), Vec::new())));
        if change.place == Place::Block {
            self.apart.extend(taken);
            return;
        }
        let taken = taken.into_iter().map(|(_, node)| node).collect();
        match (&change.place, change.standing.first()) {
            (Place::Beside(near), _) => self.beside.push((near, taken)),
            (_, Some(first)) => {
                replaced.insert(first.clone(), taken);
            }
            (_, None) => self.edits.added.extend(taken),
        }
    }

    /// Puts each result in its place: in the event of the report in `merged`, in one of the
    /// `events` that stand beside it, or in one of the `shells` of the message. `firsts` are
    /// the first lines of the results the report has then.
    fn done(
        self,
        merged: &mut Value,
        (mut events, shells): (Vec<Value>, &[Shell]),
        (part, firsts): (&Part, &BTreeSet<String>),
    ) -> Done {
        let (is_block, is_own) = (!self.apart.is_empty(), !self.edits.added.is_empty());
        let Some(made) = blocks::made(shells, self.apart, &events) else {
            return Done::Unplaced;
        };
        let of = |uids: &[String]| {
            let events = events.iter();
            events
                .map(|event| blocks::holds(event, uids))
                .collect::<Vec<_>>()
        };
        let (closing, renamed) = (of(&part.closing), of(&part.renamed));
        // Each goes right behind what stands, so the last one goes first.
        let mut beside = self.beside.into_iter().rev();
        let mut is_placed =
            beside.all(|(near, added)| blocks::add_beside(&mut events, near, added));
        let mut edits = self.edits;
        let places = edits.replaced.len();
        let mut found = edits.apply(merged);
        // A report whose results all stand in events of their own has none to stand behind.
        let added = std::mem::take(&mut edits.added);
        if !added.is_empty() {
            is_placed &= !events.is_empty() && blocks::add_to_report(merged, added);
        }
        found += events
            .iter_mut()
            .map(|event| edits.apply(event))
            .sum::<usize>();
        // What came to one of them says the same as what stood there.
        let changed = events.iter_mut().zip(closing.into_iter().zip(renamed));
        for (event, (is_closing, is_renamed)) in changed {
            if is_closing {
                blocks::close(event, merged);
            }
            if is_renamed {
                blocks::note_renamed(event);
            }
        }
        let added = Added {
            is_block,
            is_own,
            firsts,
        };
        if blocks::misreads(merged, added) {
            return Done::Misread;
        }
        events.extend(made);
        if found == places && blocks::put_back(merged, events) && is_placed {
            Done::Whole
        } else {
            Done::Unplaced
        }
    }
}

/// Returns the `uid` of the first line of each result of the report once `part` is done to it.
fn firsts(mapped: &Mapped, part: &Part) -> BTreeSet<String> {
    let sent = |change: &Change| {
        let url = change.sent.first()?;
        let (_, uid) = mapped.nodes.iter().find(|(from, _)| from == url)?;
        Some(uid.clone())
    };
    let stood = part.nodes.iter().filter_map(|nodes| nodes.first().cloned());
    stood.chain(part.changes.iter().filter_map(sent)).collect()
}

/// Adds to `node`, a result, each plain text of `stood`, the one it takes the place
/// of, that it does not say itself.
///
/// A comment stands beside another one, unless that has its lines. Any other text of the
/// result is one, so the one of `node` holds.
fn keep_texts(node: &mut Value, stood: &Value) {
    let (Some(Value::Array(items)), Some(Value::Array(old))) =
        (node.get_mut("items"), stood.get("items"))
    else {
        return;
    };
    let named = |item: &Value| item.pointer("/name/value").cloned();
    let text = |item: &Value| Some(item.pointer("/value/value")?.as_str()?.to_owned());
    for item in old {
        if item.pointer("/value/_type").and_then(Value::as_str) != Some("DV_TEXT") {
            continue;
        }
        let mut alike = items
            .iter()
            .filter(|one| node_id(one) == node_id(item) && named(one) == named(item));
        let is_said = if node_id(item) == Some(COMMENT) {
            alike.any(|one| {
                let both = text(one).zip(text(item));
                both.is_some_and(|(one, item)| says(&one, &item))
            })
        } else {
            alike.next().is_some()
        };
        if !is_said {
            items.push(item.clone());
        }
    }
}

/// Whether the comment `held` has the lines of `words`, one after the other.
#[must_use]
pub(crate) fn says(held: &str, words: &str) -> bool {
    let held: Vec<&str> = held.split('\n').collect();
    let words: Vec<&str> = words.split('\n').collect();
    held.windows(words.len()).any(|lines| lines == words)
}

/// The refusal of a correction whose place in the record is not certain.
fn unclear(full_url: &str) -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict)
            .diagnosing("the composition does not hold the result where it was stored")
            .at(full_url),
    )
    .with_cause(Cause::ResultUnclear)
}

/// The refusal of a result after which an antibiotic of one organism would read as one of
/// another as well.
fn of_another_organism(full_url: &str) -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict)
            .diagnosing("an antibiotic result of the report would read as one of another organism")
            .at(full_url),
    )
    .with_cause(Cause::OrganismUnclear)
}

/// Returns the `uid` of the node `value`.
pub(super) fn uid(value: &Value) -> Option<&str> {
    value.get("uid")?.get("value")?.as_str()
}

/// Takes each node of `wanted` out of the lists below `value` into `taken`, by
/// its `uid`.
pub(super) fn take(
    value: &mut Value,
    wanted: &BTreeSet<&str>,
    taken: &mut BTreeMap<String, Value>,
) {
    match value {
        Value::Array(items) => {
            let mut kept = Vec::with_capacity(items.len());
            for mut item in std::mem::take(items) {
                if let Some(found) = uid(&item).filter(|uid| wanted.contains(uid)) {
                    taken.insert(found.to_owned(), item);
                } else {
                    take(&mut item, wanted, taken);
                    kept.push(item);
                }
            }
            *items = kept;
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                take(member, wanted, taken);
            }
        }
        _ => {}
    }
}

/// What is done to the lists of a composition.
#[derive(Debug, Default)]
struct Edits {
    /// The nodes that hold a result as it stands.
    nodes: BTreeSet<String>,
    /// What takes the place of the node with a `uid`; nothing for one that
    /// goes.
    replaced: BTreeMap<String, Vec<Value>>,
    /// The new results, which stand after the last one of the report.
    added: Vec<Value>,
}

impl Edits {
    /// Does the edits below `value`, and returns how many nodes were found.
    fn apply(&mut self, value: &mut Value) -> usize {
        match value {
            Value::Array(items) => {
                let mut found = 0;
                let mut edited = Vec::with_capacity(items.len());
                let mut last = None;
                for mut item in std::mem::take(items) {
                    let held = uid(&item)
                        .filter(|uid| self.nodes.contains(*uid))
                        .map(str::to_owned);
                    if let Some(new) = held.as_ref().and_then(|uid| self.replaced.remove(uid)) {
                        found += 1;
                        edited.extend(new);
                    } else {
                        if held.is_none() {
                            found += self.apply(&mut item);
                        }
                        edited.push(item);
                    }
                    if held.is_some() {
                        last = Some(edited.len());
                    }
                }
                if let Some(last) = last {
                    edited.splice(last..last, std::mem::take(&mut self.added));
                }
                *items = edited;
                found
            }
            Value::Object(members) => members.values_mut().map(|member| self.apply(member)).sum(),
            _ => 0,
        }
    }
}

/// Returns `standing` with what `said`, a message about a part of it, states of
/// the report.
///
/// An `ELEMENT` that both hold once is taken from `said`, such as the status,
/// and one that `standing` lacks is added. Everything else stays: the times, the
/// specimens and each further node that stands hold for the other results too,
/// and a time the message does not name is one the engine filled in. A remark on
/// the report joins the ones that stand. Both are in the archetype `outer`.
fn overlaid(standing: &Value, said: &Value, outer: &str) -> Value {
    let (Value::Object(old), Value::Object(new)) = (standing, said) else {
        return standing.clone();
    };
    if node_id(standing).is_none() || node_id(standing) != node_id(said) {
        return standing.clone();
    }
    let archetype = archetype_of(standing, outer);
    let mut merged = old.clone();
    for (name, value) in new {
        let taken = match (old.get(name), value) {
            (Some(Value::Array(stood)), Value::Array(told)) => {
                Value::Array(lists(stood, told, archetype))
            }
            (Some(stood), told) => overlaid(stood, told, archetype),
            (None, Value::Array(told)) if told.iter().all(|item| node_id(item).is_some()) => {
                value.clone()
            }
            (None, _) => continue,
        };
        merged.insert(name.clone(), taken);
    }
    Value::Object(merged)
}

/// Returns the archetype node id of `value`, when it is a node.
pub(super) fn node_id(value: &Value) -> Option<&str> {
    value.get("archetype_node_id")?.as_str()
}

/// Returns the list `old` with what `new` states of the report in it, both in `archetype`.
fn lists(old: &[Value], new: &[Value], archetype: &str) -> Vec<Value> {
    let alike = |list: &[Value], node: &Value| {
        list.iter()
            .filter(|item| node_id(item) == node_id(node))
            .count()
    };
    let element = |node: &Value| node.get("_type").and_then(Value::as_str) == Some("ELEMENT");
    let cluster = |node: &Value| node.get("_type").and_then(Value::as_str) == Some("CLUSTER");
    let mut merged = old.to_vec();
    for told in new {
        if node_id(told).is_none() {
            continue;
        }
        if is_remark(archetype, told) {
            if !stands(&merged, told) {
                merged.push(told.clone());
            }
            continue;
        }
        let once = alike(old, told) == 1 && alike(new, told) == 1;
        let new_one = element(told) && !merged.contains(told);
        let stood = merged
            .iter_mut()
            .find(|item| node_id(item) == node_id(told));
        match stood {
            None => merged.push(told.clone()),
            Some(stood) if once && element(told) => *stood = told.clone(),
            Some(stood) if once && !cluster(told) => *stood = overlaid(stood, told, archetype),
            Some(_) if new_one => merged.push(told.clone()),
            Some(_) => {}
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::{Value, json};

    use super::{Edits, keep_texts, overlaid, says, take};

    /// The node of a result with the `uid`, holding `value`.
    fn result(uid: &str, value: &str) -> Value {
        json!({"_type": "CLUSTER", "archetype_node_id": "analyte",
            "uid": {"value": uid}, "items": [element("at0001", value)]})
    }

    /// An `ELEMENT` holding `value`.
    fn element(id: &str, value: &str) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": id, "value": {"value": value}})
    }

    /// A report of `items`.
    fn report(items: &[Value]) -> Value {
        json!({"_type": "ITEM_TREE", "archetype_node_id": "at0003", "items": items})
    }

    /// Edits of a report whose nodes are `nodes`.
    fn edits(nodes: &[&str]) -> Edits {
        Edits {
            nodes: nodes.iter().map(|uid| (*uid).to_owned()).collect(),
            ..Edits::default()
        }
    }

    #[test]
    fn one_result_takes_the_place_of_another_and_the_rest_stays() {
        let mut value = report(&[
            element("at0005", "panel"),
            result("a", "5.4"),
            result("b", "140"),
            element("at0073", "final"),
        ]);
        let mut edits = edits(&["a", "b"]);
        edits
            .replaced
            .insert(String::from("a"), vec![result("c", "4.5")]);
        assert_eq!(1, edits.apply(&mut value));
        assert_eq!(
            report(&[
                element("at0005", "panel"),
                result("c", "4.5"),
                result("b", "140"),
                element("at0073", "final"),
            ]),
            value
        );
    }

    #[test]
    fn a_result_of_several_nodes_is_replaced_as_a_unit() {
        let mut value = report(&[result("a", "1"), result("b", "2"), result("c", "3")]);
        let mut edits = edits(&["a", "b", "c"]);
        edits
            .replaced
            .insert(String::from("a"), vec![result("d", "4")]);
        edits.replaced.insert(String::from("b"), Vec::new());
        assert_eq!(2, edits.apply(&mut value));
        assert_eq!(report(&[result("d", "4"), result("c", "3")]), value);
    }

    #[test]
    fn a_new_result_stands_after_the_last_one() {
        let mut value = report(&[
            result("a", "5.4"),
            result("b", "140"),
            element("at0073", "final"),
        ]);
        let mut edits = edits(&["a", "b"]);
        edits.added.push(result("c", "4.5"));
        assert_eq!(0, edits.apply(&mut value));
        assert!(edits.added.is_empty(), "it has a place");
        assert_eq!(
            report(&[
                result("a", "5.4"),
                result("b", "140"),
                result("c", "4.5"),
                element("at0073", "final"),
            ]),
            value
        );
    }

    #[test]
    fn a_result_that_gives_none_keeps_the_texts_beside_the_old_one() {
        let text = |id: &str, name: &str, value: &str| {
            json!({"_type": "ELEMENT", "archetype_node_id": id, "name": {"value": name},
                "value": {"_type": "DV_TEXT", "value": value}})
        };
        let status = |code: &str| {
            json!({"_type": "ELEMENT", "archetype_node_id": "at0005", "name": {"value": "Status"},
                "value": {"_type": "DV_CODED_TEXT", "value": code}})
        };
        let comment = |value: &str| text("at0003", "Comment", value);
        let (method, other) = (text("at0028", "M", "one"), text("at0028", "M", "two"));
        let old = report(&[status("Final"), comment("first"), method.clone()]);
        for (said, kept) in [
            (vec![], vec![comment("first"), method.clone()]),
            (vec![comment("first")], vec![comment("first"), method]),
            (
                vec![comment("second"), other.clone()],
                vec![comment("second"), other.clone(), comment("first")],
            ),
            (
                vec![comment("first\nsecond"), other.clone()],
                vec![comment("first\nsecond"), other],
            ),
        ] {
            let of = |texts: Vec<Value>| {
                let items: Vec<Value> = [status("Cancelled")].into_iter().chain(texts).collect();
                report(&items)
            };
            let mut node = of(said);
            keep_texts(&mut node, &old);
            assert_eq!(of(kept), node);
        }
    }

    #[test]
    fn a_comment_says_whole_lines_and_no_part_of_one() {
        assert!(says("One\nTwo\nThree", "Two\nThree"));
        assert!(says("One", "One"));
        assert!(!says("One\nTwo", "Tw"));
        assert!(!says("One", "One\nTwo"));
    }

    #[test]
    fn a_result_that_is_not_there_is_not_found() {
        let mut value = report(&[result("a", "5.4")]);
        let mut edits = edits(&["b"]);
        edits.replaced.insert(String::from("b"), Vec::new());
        edits.added.push(result("c", "1"));
        assert_eq!(0, edits.apply(&mut value));
        assert_eq!(1, edits.added.len(), "a new one has no place either");
    }

    #[test]
    fn what_the_message_says_of_the_report_takes_the_place_of_what_stood() {
        let standing = report(&[
            element("at0005", "panel"),
            result("a", "5.4"),
            element("at0057", "a conclusion"),
            element("at0073", "final"),
        ]);
        let mut said = report(&[
            element("at0005", "panel"),
            result("b", "4.5"),
            element("at0073", "corrected"),
            element("at0075", "issued"),
        ]);
        let mut taken = BTreeMap::new();
        take(&mut said, &BTreeSet::from(["b"]), &mut taken);
        assert_eq!(1, taken.len(), "the result is taken out");
        assert_eq!(
            report(&[
                element("at0005", "panel"),
                result("a", "5.4"),
                element("at0057", "a conclusion"),
                element("at0073", "corrected"),
                element("at0075", "issued"),
            ]),
            overlaid(&standing, &said, "")
        );
    }

    #[test]
    fn the_specimen_and_the_times_that_stand_are_never_changed_by_a_part() {
        let specimen = |id: &str| {
            json!({"_type": "CLUSTER", "archetype_node_id": "specimen",
                "items": [element("at0088", id)]})
        };
        let event = |time: &str, items: &[Value]| {
            json!({"_type": "POINT_EVENT", "archetype_node_id": "at0002",
                "time": {"value": time}, "data": report(items)})
        };
        let standing = event(
            "08:00",
            &[specimen("A"), specimen("B"), element("at0073", "final")],
        );
        for told in [
            vec![specimen("B")],
            vec![specimen("A"), specimen("B")],
            vec![],
        ] {
            let mut items = told.clone();
            items.push(element("at0073", "corrected"));
            assert_eq!(
                event(
                    "08:00",
                    &[specimen("A"), specimen("B"), element("at0073", "corrected")]
                ),
                overlaid(&standing, &event("12:00", &items), ""),
                "{told:?}"
            );
        }
    }

    #[test]
    fn an_element_is_taken_whole() {
        let absent = json!({"_type": "ELEMENT", "archetype_node_id": "at0001",
            "null_flavour": {"value": "unknown"}});
        let valued = element("at0001", "5.4");
        assert_eq!(
            report(std::slice::from_ref(&valued)),
            overlaid(
                &report(&[absent]),
                &report(std::slice::from_ref(&valued)),
                ""
            )
        );
    }
}
