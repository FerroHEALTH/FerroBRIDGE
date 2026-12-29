// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message that repeats a report would change in it, and what of the
//! message the record would not hold.
//!
//! The composition the message makes is laid over the one that stands and the
//! two are compared, so no list of the fields that count has to be kept. What
//! is new is taken in, and what stands is never replaced without a correction.
//! What the record then does not hold is told by its name. No specification
//! governs what a receiver does with a repeat: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is compared as the canonical JSON it is committed in"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::Value as Fhir;
use fhirconnect::engine::library::request::reads_standing;
use fhirconnect::engine::origin::OriginalContent;
use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;

use super::arrived::Arrived;
use super::entries::{Resolve, Resolved};
use super::files::Told;
use super::nodes::{self, node_id};
use super::observers::{is_named_in, observer_of};
use super::refusal::store_refusal;
use super::remarks::{Remarked, archetype_of, became, is_remark, stands};
use super::transaction::committable;
use super::{Ingest, Mapped, Provenance, Refused, UnmappedEntries};
use crate::identity::subject::Subject;

/// The member that holds the identifier the bridge gave a node, which says
/// where a result stands and nothing of it.
const NODE: &str = "uid";

/// The member of the audit that names the message itself (MSH-10) and the
/// fields the engine filled in. The numbers of its orders are in another one.
const MESSAGE: &str = "feeder_system_item_ids";

/// The member of the audit that says what the bridge itself did with the
/// message: when it handled it, and what it filled in.
const HANDLED: &str = "feeder_system_audit";

/// The attribute that says who wrote a composition.
const COMPOSER: &str = "composer";

/// The member that says where a composition came from.
const AUDIT: &str = "feeder_audit";

/// What one entry of a message would do to the composition it is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Compared {
    /// Whether the composition would say anything else than it does.
    pub changes: bool,
    /// The name of each thing the message says that the composition would not.
    pub unkept: BTreeSet<String>,
    /// The name of each thing the message says that the composition does not
    /// say as it stands.
    pub new: BTreeSet<String>,
    /// Whether the composition says what the message says and nothing else, who
    /// wrote it and what it keeps as it was sent aside.
    pub same: bool,
    /// What becomes of the remarks on the report that stand.
    pub remarked: Option<Remarked>,
    /// Whether the stated author of what stands is not the one of the composition, since who
    /// ordered the test fills in (`authored`).
    pub gives_way: bool,
    /// What the message leaves apart between the files of the report and its results.
    pub files: Option<Told>,
    /// What the composition that stands keeps as it was sent.
    pub original: Option<OriginalContent>,
}

/// Returns what `said`, the composition a message makes, does to `standing`
/// when it becomes `merged`.
///
/// Three things belong to the message and are never told as left out: the
/// identifiers of the bridge's own nodes ([`NODE`]), the number of the message
/// ([`MESSAGE`]) and `instant`, the time the engine filled in where the message
/// gives none.
pub(super) fn compared(
    (standing, merged): (&Value, &Value),
    said: &Value,
    instant: &str,
) -> Compared {
    let (stood, told) = (Stated::of(standing), Stated::of(said));
    // NOTE: no specification governs this: our own design; a value that was filled in and is
    // stated now is a change, also when it is the same one.
    let changes = !alike(standing, merged) || !alike(stood.value(), Stated::of(merged).value());
    // A time that was filled in says nothing, so two that differ are no difference.
    let same = {
        let (stood, told) = (content(stood.value()), content(told.value()));
        let apart = |one: &Leaves<'_>, other: &Leaves<'_>| {
            one.iter()
                .any(|(leaf, name)| name != COMPOSER && !other.contains_key(leaf))
        };
        !apart(&stood, &told) && !apart(&told, &stood)
    };
    let remarked = became(standing, merged, said);
    let is_stated = |one: &Stated<'_>| one.value().get(COMPOSER).is_some();
    let gives_way = is_stated(&stood) && !is_stated(&Stated::of(merged)) && !is_by_its_system(said);
    let names_nobody = told.value().get(COMPOSER).is_none() && is_by_its_system(said);
    // Who reported a result of the message stands with that one.
    let author = told.value().get(COMPOSER);
    let author = author.filter(|author| is_named_in(said, author));
    let said = leaves(said);
    let beside = |held: &Value| -> BTreeSet<String> {
        let is_held = author.is_some_and(|author| is_named_in(held, author));
        let held = leaves(held);
        said.iter()
            .filter(|(leaf, _)| leaf.1 != instant && !held.contains_key(*leaf))
            .filter(|(_, name)| !(names_nobody || is_held) || *name != COMPOSER)
            .map(|(_, name)| name.clone())
            .collect()
    };
    let new = beside(standing);
    let unkept = if changes { beside(merged) } else { new.clone() };
    Compared {
        changes,
        unkept,
        new,
        same,
        remarked,
        gives_way,
        files: None,
        original: original(standing),
    }
}

/// Whether the composer of `said` is the system the message came from, which fills in for one
/// that the message does not name, so it is nothing the message says.
pub(super) fn is_by_its_system(said: &Value) -> bool {
    let composer = said.pointer("/composer/name").and_then(Value::as_str);
    let system = said.pointer("/feeder_audit/originating_system_audit/system_id");
    composer.is_some() && composer == system.and_then(Value::as_str)
}

/// Returns what `composition` keeps as it was sent, the `DV_PARSABLE` of its
/// `FEEDER_AUDIT.original_content`.
fn original(composition: &Value) -> Option<OriginalContent> {
    let kept = composition.get(AUDIT)?.get("original_content")?;
    let text = |member: &str| kept.get(member)?.as_str().map(str::to_owned);
    Some(OriginalContent {
        text: text("value")?,
        formalism: text("formalism")?,
    })
}

/// Whether a member called `name` says what the composition holds, and not what
/// names its nodes and its message.
fn is_content(name: &str) -> bool {
    name != NODE && name != AUDIT
}

/// Whether `one` and `other` hold the same content ([`is_content`]), each result of the same
/// observer.
fn alike(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let content = |members: &serde_json::Map<String, Value>| {
                members.keys().filter(|name| is_content(name)).count()
            };
            content(one) == content(other)
                && (one.iter().filter(|(name, _)| is_content(name)))
                    .all(|(name, held)| other.get(name).is_some_and(|other| alike(held, other)))
                && match (observer_of(one), observer_of(other)) {
                    (Some(one), Some(other)) => alike(one, other),
                    (one, other) => one.is_none() && other.is_none(),
                }
        }
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(one, other)| alike(one, other))
        }
        _ => one == other,
    }
}

/// A thing a composition says: where, by the attributes and the node ids that
/// lead there, and what.
type Leaf<'v> = (String, Cow<'v, str>);

/// The things a composition says, each with the name it is told by.
type Leaves<'v> = BTreeMap<Leaf<'v>, String>;

/// Returns each thing `composition` says, with the name it is told by.
fn leaves(composition: &Value) -> Leaves<'_> {
    let mut found = BTreeMap::new();
    gather(composition, (String::new(), ""), ("", true), &mut found);
    found
}

/// Returns what [`leaves`] returns, of the content alone ([`is_content`]).
fn content(composition: &Value) -> Leaves<'_> {
    let mut found = BTreeMap::new();
    gather(composition, (String::new(), ""), ("", false), &mut found);
    found
}

/// Adds what `value` says to `found`. It is told by `name`, and `archetype` is
/// the one it stands in. The audits are part of it when it is `audited`.
fn gather<'v>(
    value: &'v Value,
    (path, name): (String, &str),
    (archetype, audited): (&str, bool),
    found: &mut Leaves<'v>,
) {
    match value {
        Value::Object(members) => {
            let id = node_id(value);
            let is_root = path.is_empty();
            let mut place = path;
            if let Some(id) = id {
                place.extend(["[", id, "]"]);
            }
            let archetype = archetype_of(value, archetype);
            let element = id.filter(|_| is_element(value));
            let element = element.map(|id| format!("{id} of {archetype}"));
            for (member, held) in members {
                // The audit of a node, and these two in that of the composition, say when the bridge
                // handled the message and what it filled in.
                let filled = member == AUDIT && (!audited || !is_root)
                    || name == HANDLED && matches!(member.as_str(), "time" | "other_details");
                if member == NODE || member == MESSAGE || filled {
                    continue;
                }
                let name = element.as_deref().unwrap_or_else(|| told_by(member, name));
                gather(
                    held,
                    ([&place, "/", member].concat(), name),
                    (archetype, audited),
                    found,
                );
            }
        }
        Value::Array(items) => {
            for item in items {
                gather(item, (path.clone(), name), (archetype, audited), found);
            }
        }
        Value::Null => {}
        Value::String(text) => {
            found.insert((path, Cow::Borrowed(text)), name.to_owned());
        }
        single => {
            found.insert((path, Cow::Owned(single.to_string())), name.to_owned());
        }
    }
}

/// Whether `value` is an `ELEMENT`, the node that holds one value.
fn is_element(value: &Value) -> bool {
    value.get("_type").and_then(Value::as_str) == Some("ELEMENT")
}

/// Returns the name what stands under `member` outside an `ELEMENT` is told by:
/// an attribute of the reference model, such as `health_care_facility`, and
/// `outer`, the one above it, unless that only holds others.
///
/// No name is a value of the message, so none says anything of a patient.
fn told_by<'n>(member: &'n str, outer: &'n str) -> &'n str {
    match outer {
        "" | "context" | "content" | "data" | "events" | "items" | "protocol" | "state" | AUDIT => {
            member
        }
        _ => outer,
    }
}

/// Returns `said` without each `ELEMENT` that `standing` holds once already, so
/// that what is laid over `standing` adds to it and replaces nothing. A remark on the report
/// stays unless `standing` has its lines. Both are in the archetype `outer`.
pub(super) fn additions(standing: &Value, said: &Value, outer: &str) -> Value {
    let (Value::Object(old), Value::Object(new)) = (standing, said) else {
        return said.clone();
    };
    let archetype = archetype_of(standing, outer);
    new.iter()
        .map(|(name, value)| {
            let kept = match (old.get(name), value) {
                (Some(Value::Array(stood)), Value::Array(told)) => told
                    .iter()
                    .filter_map(|item| addition(stood, item, archetype))
                    .collect(),
                (Some(stood), told) => additions(stood, told, archetype),
                (None, told) => told.clone(),
            };
            (name.clone(), kept)
        })
        .collect::<serde_json::Map<String, Value>>()
        .into()
}

/// Returns what the node `told` adds to the list `stood`, `None` for an
/// `ELEMENT` that has its like there. Both are in `archetype`.
fn addition(stood: &[Value], told: &Value, archetype: &str) -> Option<Value> {
    if is_remark(archetype, told) {
        return (!stands(stood, told)).then(|| told.clone());
    }
    let mut alike = stood.iter().filter(|item| node_id(item) == node_id(told));
    let Some(first) = alike.next() else {
        return Some(told.clone());
    };
    if is_element(told) {
        return None;
    }
    Some(if alike.next().is_some() {
        told.clone()
    } else {
        additions(first, told, archetype)
    })
}

/// The resolution of a comparison, which asks nobody: the patient of what
/// stands was asked for before.
pub(super) struct Asked;

#[async_trait::async_trait]
impl Resolve for Asked {
    type Person = ();

    async fn resolve(&self, _: &Ingest<'_>, _: Subject) -> Result<Resolved<()>, Refused> {
        Ok(Resolved {
            person: (),
            number: None,
        })
    }
}

impl Ingest<'_> {
    /// Returns what each entry of `bundle` that changes a part of a composition
    /// ([`Ingest::with_results`]) would do to it, by its position, writing
    /// nothing. A Bundle a delivery refuses for itself has none. With it comes what
    /// [`Ingest::arrivals`] says of the Bundle, when this mapped it whole.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a composition that cannot be read or does not
    /// hold a result where it was stored.
    pub async fn compare(
        &self,
        bundle: &Fhir,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
    ) -> Result<(BTreeMap<usize, Compared>, Option<Arrived>), Refused> {
        let entries = bundle
            .get("entry")
            .and_then(Fhir::as_array)
            .unwrap_or_default();
        if self.updates.is_empty() {
            return Ok((BTreeMap::new(), None));
        }
        let mut partition = self
            .map_entries(entries, unmapped, provenance, &Asked)
            .await;
        // NOTE: no specification governs this: our own design; the delivery that follows maps the
        // same Bundle and refuses it with every reason.
        if committable(&mut partition, provenance, (entries, &self.matched)).is_err() {
            return Ok((BTreeMap::new(), None));
        }
        let arrived = self
            .maps_as_new(&partition.mapped)
            .then(|| Arrived::of(&partition.mapped, entries, &BTreeSet::new()));
        nodes::mark_each(
            self.store,
            provenance,
            (entries, &self.attributions),
            &mut partition.mapped,
        )?;
        // A merged patient has two records, and what repeats a report of the one changes nothing
        // beside a change to the other.
        let mut ehrs = BTreeSet::new();
        for update in self.updates.values() {
            let ehr = update.binding.ehr(&update.id);
            ehrs.insert(ehr.map_err(|error| store_refusal(&error))?);
        }
        let mut found = BTreeMap::new();
        for ehr_id in ehrs {
            let stands_there = |entry: &mut Mapped| {
                let update = self.updates.get(&entry.position);
                update.is_some_and(|update| update.binding.ehr_id == ehr_id.as_str())
            };
            let mut here: Vec<Mapped> = partition.mapped.extract_if(.., stands_there).collect();
            let targets = self.targets(&here);
            self.preceding(&ehr_id, &mut here, &targets, provenance)
                .await?;
            found.extend(
                here.into_iter()
                    .filter_map(|entry| Some((entry.position, entry.compared?))),
            );
        }
        Ok((found, arrived))
    }

    /// Whether this ingest maps every entry of its Bundle, `mapped`, as at its first
    /// delivery: it passes over none, and no mapping reads what stands.
    fn maps_as_new(&self, mapped: &[Mapped]) -> bool {
        self.matched.is_empty()
            && !mapped.iter().any(|entry| {
                self.updates.contains_key(&entry.position)
                    && reads_standing(entry.program.program())
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{additions, compared};

    /// An `ELEMENT` holding `value`.
    fn element(id: &str, value: &str) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": id, "value": {"value": value}})
    }

    /// A composition of the message `number` at `facility`, holding `items`.
    fn composition(number: &str, facility: &str, items: &[Value]) -> Value {
        json!({
            "_type": "COMPOSITION",
            "archetype_node_id": "openEHR-EHR-COMPOSITION.report.v1",
            "uid": {"value": number},
            "context": {
                "start_time": {"value": "now"},
                "health_care_facility": {"name": facility},
            },
            "feeder_audit": {
                "originating_system_item_ids": [{"id": "FILL-1"}],
                "feeder_system_item_ids": [{"id": number}],
            },
            "content": [{
                "_type": "OBSERVATION",
                "archetype_node_id": "openEHR-EHR-OBSERVATION.result.v1",
                "items": items,
            }],
        })
    }

    /// The names of what `said` says that `standing` does not.
    fn unkept(standing: &Value, said: &Value) -> Vec<String> {
        let found = compared((standing, standing), said, "now");
        assert!(!found.changes);
        found.unkept.into_iter().collect()
    }

    #[test]
    fn the_same_report_under_another_message_number_leaves_nothing_out() {
        let stands = composition("ORU-1", "WARD-1", &[element("at0005", "5.4")]);
        let said = composition("ORU-2", "WARD-1", &[element("at0005", "5.4")]);
        assert_eq!(Vec::<String>::new(), unkept(&stands, &said));
    }

    #[test]
    fn what_the_record_does_not_hold_is_named_by_its_attribute() {
        let stands = composition("ORU-1", "WARD-1", &[element("at0005", "5.4")]);
        let moved = composition("ORU-2", "WARD-2", &[element("at0005", "5.4")]);
        assert_eq!(vec!["health_care_facility"], unkept(&stands, &moved));
        let said = composition("ORU-2", "WARD-1", &[element("at0005", "9.1")]);
        assert_eq!(
            vec!["at0005 of openEHR-EHR-OBSERVATION.result.v1"],
            unkept(&stands, &said)
        );
        let mut placed = composition("ORU-2", "WARD-1", &[element("at0005", "5.4")]);
        placed["feeder_audit"]["originating_system_item_ids"] = json!([{"id": "PLAC-1"}]);
        assert_eq!(
            vec!["originating_system_item_ids"],
            unkept(&stands, &placed),
            "the number of an order is no number of the message"
        );
    }

    #[test]
    fn the_time_the_bridge_filled_in_is_never_told_as_left_out() {
        let mut stands = composition("ORU-1", "WARD-1", &[element("at0005", "5.4")]);
        let mut said = composition("ORU-2", "WARD-1", &[element("at0005", "5.4")]);
        for (one, time) in [(&mut stands, "09:00"), (&mut said, "10:00")] {
            one["feeder_audit"]["feeder_system_audit"] = json!({
                "time": {"value": time},
                "other_details": {"items": [{"value": {"value": time}}]}
            });
        }
        assert_eq!(Vec::<String>::new(), unkept(&stands, &said));
    }

    #[test]
    fn the_system_that_fills_in_for_a_clinician_is_never_told_as_left_out() {
        let by = |number: &str, composer: &str, is_stated: bool| {
            let mut one = composition(number, "WARD-1", &[element("at0005", "5.4")]);
            one["composer"] = json!({"_type": "PARTY_IDENTIFIED", "name": composer});
            one["feeder_audit"]["originating_system_audit"] = json!({"system_id": "LAB"});
            if !is_stated {
                one["feeder_audit"]["feeder_system_item_ids"] =
                    json!([{"id": "/composer", "type": "defaulted"}]);
            }
            one
        };
        let stands = by("ORU-1", "Dana Doctor", false);
        assert_eq!(
            Vec::<String>::new(),
            unkept(&stands, &by("ORU-2", "LAB", false)),
            "the message names nobody"
        );
        assert_eq!(
            vec!["composer"],
            unkept(&stands, &by("ORU-2", "Eva Doctor", false)),
            "the message names another person"
        );
    }

    #[test]
    fn a_node_with_another_identifier_is_no_change_and_a_new_value_is_one() {
        let stands = composition("ORU-1", "WARD-1", &[element("at0005", "5.4")]);
        let again = composition("ORU-2", "WARD-1", &[element("at0005", "5.4")]);
        assert!(!compared((&stands, &again), &again, "now").changes);
        let more = composition(
            "ORU-2",
            "WARD-1",
            &[element("at0005", "5.4"), element("at0057", "normal")],
        );
        let found = compared((&stands, &more), &more, "now");
        assert!(found.changes);
        assert!(found.unkept.is_empty(), "{found:?}");
    }

    #[test]
    fn a_filled_value_that_is_stated_now_is_a_change_though_it_is_the_same() {
        let said = composition("ORU-2", "WARD-1", &[element("at0005", "5.4")]);
        let mut stands = said.clone();
        stands["feeder_audit"]["feeder_system_item_ids"] =
            json!([{"id": "/context/start_time", "type": "defaulted"}]);
        assert!(compared((&stands, &said), &said, "now").changes);
        assert!(!compared((&stands, &stands), &said, "now").changes);
    }

    #[test]
    fn what_a_composition_keeps_as_it_was_sent_is_told_apart() {
        let mut stands = composition("VXU-1", "WARD-1", &[]);
        let said = stands.clone();
        assert_eq!(None, compared((&stands, &said), &said, "now").original);
        stands["feeder_audit"]["original_content"] =
            json!({"_type": "DV_PARSABLE", "value": "OBX|1|TX", "formalism": "er7"});
        let found = compared((&stands, &said), &said, "now");
        assert!(found.same);
        let kept = found.original.expect("it keeps a text");
        assert_eq!(("OBX|1|TX", "er7"), (&*kept.text, &*kept.formalism));
    }

    #[test]
    fn only_what_has_no_like_adds_to_a_report() {
        let stands = composition("ORU-1", "WARD-1", &[element("at0073", "corrected")]);
        let said = composition(
            "ORU-2",
            "WARD-1",
            &[element("at0073", "final"), element("at0057", "normal")],
        );
        let added = additions(&stands, &said, "");
        assert_eq!(
            json!([element("at0057", "normal")]),
            added["content"][0]["items"],
            "a repeat takes no corrected report back to final"
        );
    }
}
