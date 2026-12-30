// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who is responsible for each result of a report.
//!
//! A version has one composer, and a report has all its results in one entry, whose `provider` is
//! one too (openEHR RM EHR IM, `COMPOSITION` and `ENTRY`). Its results can have an observer each
//! (HL7 v2.5.1 §7.4.2.16). So the node of a result says who that was in its own `FEEDER_AUDIT`:
//! "Optional provider(s) who created, committed, forwarded or otherwise handled the item" (RM
//! Common IM, `FEEDER_AUDIT_DETAILS.provider`). A read gives it as `Observation.performer`. That
//! the observer stands there is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::{Json, Path, Value as FhirValue};
use fhir_types::r4::reference::Reference;
use fhirconnect::engine::family::party_identified;
use fhirconnect::engine::lens::Lens;
use fhirconnect::engine::lens::party::PartyLens;
use fhirconnect::engine::origin::Party;
use fhirconnect::engine::outcome::{Loss, Outcome};
use fhirconnect::engine::seam::ReferenceSource;
use fhirconnect::resolve::program::binding::ResourceType;
use openehr_its::json::to_canonical_value;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use serde_json::{Map, Value, json};

use super::Refused;
use super::arrived::OBSERVER;
use super::binding::{canonical_of, strict_read};
use super::files::{follows, results_in, said_before};
use super::nodes::{RESULT, uid};
use super::replace::shows_observers;
use crate::facade::programs::Loaded;

/// The member of a node that says where it came from.
pub(super) const AUDIT: &str = "feeder_audit";

/// The system a composition or a node of it originated in.
pub(super) const SYSTEM: &str = "/feeder_audit/originating_system_audit/system_id";

/// Who handled a node there.
const PROVIDER: &str = "/originating_system_audit/provider";

/// The system a node came from, in its audit.
const ORIGIN: &str = "/originating_system_audit/system_id";

/// The type under which the audit of a result lists who handled it ([`PROVIDER`]) when an update
/// brought the result and named nobody.
///
/// Another application can leave the provider out as well, and what its audits mean is not known. No
/// specification governs the spelling: our own design.
const UNSTATED: &str = "unstated";

/// Returns the audit of a result that `observer` is responsible for and that came from `system`.
pub(super) fn audit(observer: &Party, system: &Value) -> Value {
    audit_of(&party_identified(observer), system)
}

/// Returns the audit of a node that `observer` handled in `system`.
fn audit_of(observer: &PartyIdentified, system: &Value) -> Value {
    json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS",
            "system_id": system,
            "provider": to_canonical_value(observer),
        },
    })
}

/// Returns the audit of a result that came from `system`, which named nobody for it.
fn unobserved(system: &Value) -> Value {
    json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": system},
        "feeder_system_item_ids": [
            {"_type": "DV_IDENTIFIER", "id": PROVIDER, "type": UNSTATED}
        ],
    })
}

/// Whether an update brought the result `node` and named nobody for it.
pub(super) fn is_unobserved(node: &Value) -> bool {
    let items = node
        .get(AUDIT)
        .and_then(|audit| audit.get("feeder_system_item_ids"));
    let mut items = items.and_then(Value::as_array).into_iter().flatten();
    items.any(|item| item["type"] == UNSTATED && item["id"] == PROVIDER)
}

/// Returns the system that the audit of the result `node` says it came from.
pub(super) fn origin_of(node: &Value) -> Option<&Value> {
    node.get(AUDIT)?.pointer(ORIGIN)
}

/// Returns `built`, what `program` made of `document`, with the performer that each result in it
/// states: the first one with a name or a number, in the node of that result.
///
/// A performer that only refers to another resource says neither, and a program that gives no
/// observer back stores none, so both stay among what the client is told. `references` answers a
/// result `document` does not contain.
// NOTE: R4 Observation.performer: "Who was responsible for asserting the observed value as
// "true"". `FEEDER_AUDIT_DETAILS.provider` holds one, as for a repeated OBX-16.
pub(super) fn stated(
    program: &Loaded,
    (document, references): (&FhirValue, &dyn ReferenceSource),
    built: Outcome<CanonicalComposition>,
) -> Outcome<CanonicalComposition> {
    let mut named: Vec<(String, String, Performer)> = Vec::new();
    for reached in built.reached() {
        if let Some(performer) = performer_of(document, references, reached.reference()) {
            let place = (reached.reference().to_owned(), reached.pointer().to_owned());
            named.push((place.0, place.1, performer));
        }
    }
    if named.is_empty() {
        return built;
    }
    let shows = shows_observers(program);
    let mut value = built.value().value().clone();
    let Some(system) = value.pointer(SYSTEM).cloned() else {
        return built;
    };
    let mut elements = Vec::new();
    for (reference, pointer, performer) in named {
        let node = value.pointer_mut(&pointer).and_then(Value::as_object_mut);
        let is_shown = |node: &&mut Map<String, Value>| {
            let id = node.get("archetype_node_id").and_then(Value::as_str);
            id.is_some_and(&shows)
        };
        if let Some(node) = node.filter(is_shown) {
            node.insert(String::from(AUDIT), audit_of(&performer.party, &system));
            let paths = performer.paths.into_iter();
            elements.extend(paths.map(|path| (reference.clone(), path)));
        }
    }
    let whole = built.value();
    let whole = CanonicalComposition::new(value, whole.template_id(), whole.generation());
    built.completed(whole, elements)
}

/// Who a result states as its performer.
struct Performer {
    /// The name and the number.
    party: PartyIdentified,
    /// The elements of the result that say so.
    paths: Vec<String>,
}

/// Returns the first performer with a name or a number of the result behind `reference`.
fn performer_of(
    document: &FhirValue,
    references: &dyn ReferenceSource,
    reference: &str,
) -> Option<Performer> {
    let contained = document.get("contained").and_then(FhirValue::as_array);
    let is_named = |one: &&FhirValue| {
        let id = one.get("id").and_then(FhirValue::as_str);
        id.is_some_and(|id| reference.strip_prefix('#') == Some(id))
    };
    let held = contained.and_then(|held| held.iter().find(is_named));
    // NOTE: no specification governs this: our own design; the run read this result from the same
    // source, so one it does not answer now is no result.
    let fetched = || references.fetch(reference, &ResourceType::new(RESULT)).ok();
    let result = match held {
        Some(held) => Cow::Borrowed(held),
        None => Cow::Owned(fetched().flatten()?),
    };
    let is_result = result.get("resourceType").and_then(FhirValue::as_str) == Some(RESULT);
    let performers = result.get("performer").and_then(FhirValue::as_array);
    let mut performers = performers.filter(|_| is_result)?.iter().enumerate();
    performers.find_map(|(index, one)| {
        let FhirValue::Object(members) = one else {
            return None;
        };
        // NOTE: no specification governs this: our own design; a performer that does not read, or
        // whose number has no value, stays among what the client is told is not stored.
        let one = Reference::from_json(members, &mut Path::root("Reference")).ok()?;
        let party = PartyLens.put(&one, None).ok()?;
        let said = [
            ("display", party.name.is_some()),
            ("identifier", party.identifiers.is_some()),
        ];
        let paths: Vec<String> = (said.into_iter().filter(|(_, is_said)| *is_said))
            .map(|(member, _)| format!("{OBSERVER}[{index}].{member}"))
            .collect();
        (!paths.is_empty()).then_some(Performer {
            party: PartyIdentified::PartyIdentified(party),
            paths,
        })
    })
}

/// Returns the observer the node with `members` names. The audit of a composition is about the
/// message.
pub(super) fn observer_of(members: &Map<String, Value>) -> Option<&Value> {
    let is_whole = members.get("_type").and_then(Value::as_str) == Some("COMPOSITION");
    let audit = members.get(AUDIT).filter(|_| !is_whole)?;
    audit.pointer(PROVIDER).filter(|party| !party.is_null())
}

/// Returns each observer that a node below `value` names, in their order.
pub(super) fn named_below(value: &Value) -> Vec<&Value> {
    match value {
        Value::Object(members) => {
            let own = observer_of(members).into_iter();
            own.chain(members.values().flat_map(named_below)).collect()
        }
        Value::Array(items) => items.iter().flat_map(named_below).collect(),
        _ => Vec::new(),
    }
}

/// Whether `one` and `other` are one party, by the name and the numbers.
pub(super) fn is_party(one: &Value, other: &Value) -> bool {
    let of = |party: &Value, member: &str| party.get(member).cloned().unwrap_or_default();
    ["name", "identifiers"]
        .iter()
        .all(|member| of(one, member) == of(other, member))
}

/// Whether a node below `value` names `party` as its observer, by the name and, where `party` has
/// some, the numbers.
pub(super) fn is_named_in(value: &Value, party: &Value) -> bool {
    let has_numbers = party.get("identifiers").is_some_and(|held| !held.is_null());
    named_below(value).into_iter().any(|observer| {
        is_party(observer, party) || (!has_numbers && observer.get("name") == party.get("name"))
    })
}

/// Returns `next`, the version a message makes after `before`, with the observer of each result
/// that says what it said before and that the message names nobody for.
///
/// An empty OBX-16 states nothing (HL7 v2.5.1 §2.5.3), so who reported the value still did. A
/// result with another value has the observer of its own message, or none. One that an
/// update left without an observer has none still. `said` is what the message alone says.
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
pub(super) fn kept(
    before: &CanonicalComposition,
    next: CanonicalComposition,
    said: &CanonicalComposition,
) -> Result<CanonicalComposition, Refused> {
    let has_none = |node: &Value| {
        node.as_object()
            .is_some_and(|node| observer_of(node).is_none())
    };
    // What stands was read from the repository, so the next version is compared as it reads there.
    let read = canonical_of(&strict_read(&next)?, said)?;
    let mut audits: BTreeMap<String, Value> = BTreeMap::new();
    for (node, stood) in said_before(before.value(), read.value()) {
        let audit = stood.as_object().filter(|_| has_none(node));
        let audit = audit.filter(|held| observer_of(held).is_some() || is_unobserved(stood));
        if let Some((uid, audit)) = uid(node).zip(audit.and_then(|stood| stood.get(AUDIT))) {
            audits.insert(uid.to_owned(), audit.clone());
        }
    }
    if audits.is_empty() {
        return Ok(next);
    }
    let mut value = next.value().clone();
    put(&mut value, &audits);
    Ok(CanonicalComposition::new(
        value,
        next.template_id(),
        next.generation(),
    ))
}

/// Gives each result in `item`, an entry as an update from `system` sends it, the observer it has in
/// `stood`, the same entry as it stands, when it says what it said and names nobody or that same one.
///
/// The client did not touch that result, so who reported it still did, in the system it came from.
/// Any other result that names nobody, in an entry whose results have an observer, says so in its
/// audit: the composer can be the observer of the value before, and is not taken for that of this one
/// (`providers`).
pub(super) fn untouched(stood: &Value, item: &mut Value, system: Option<&Value>) {
    let observer = |node: &Value| node.as_object().and_then(observer_of).cloned();
    let is_told = |node: &Value| observer(node).is_some() || is_unobserved(node);
    let said = said_before(stood, item);
    let mut audits: Vec<(String, Value)> = Vec::new();
    for (node, held) in &said {
        let is_other = observer(node)
            .is_some_and(|own| observer(held).is_none_or(|held| !is_party(&own, &held)));
        if is_told(held) && !is_other {
            audits.extend(pointer_to(item, node).zip(held.get(AUDIT).cloned()));
        }
    }
    let is_said = |node: &Value| said.iter().any(|(known, _)| std::ptr::eq(*known, node));
    if let Some(system) = system
        && results_in(stood).into_iter().any(is_told)
    {
        for node in results_in(item) {
            if observer(node).is_none() && !is_said(node) {
                audits.extend(pointer_to(item, node).map(|at| (at, unobserved(system))));
            }
        }
    }
    for (pointer, audit) in audits {
        if let Some(Value::Object(node)) = item.pointer_mut(&pointer) {
            node.insert(String::from(AUDIT), audit);
        }
    }
}

/// Returns what is told of the observers of `item`, an entry as an update leaves it, where `stood`
/// is the same entry as it stood: once that a changed result names nobody where it had somebody,
/// and once that it names who stood with the value before.
pub(super) fn told(stood: &Value, item: &Value) -> BTreeSet<Loss> {
    let names = |node: &Value| node.as_object().and_then(observer_of).cloned();
    let of = |(now, before, is_changed): (&Value, &Value, bool)| {
        let before = names(before)?;
        match names(now) {
            None => Some(Loss::ChangedResult { is_sent: false }),
            Some(now) => (is_changed && is_party(&now, &before))
                .then_some(Loss::ChangedResult { is_sent: true }),
        }
    };
    follows(stood, item).into_iter().filter_map(of).collect()
}

/// Returns the JSON pointer of `node`, a value in `within`.
pub(super) fn pointer_to(within: &Value, node: &Value) -> Option<String> {
    if std::ptr::eq(within, node) {
        return Some(String::new());
    }
    let below = |step: &str, member: &Value| Some(format!("/{step}{}", pointer_to(member, node)?));
    match within {
        Value::Object(members) => (members.iter()).find_map(|(name, member)| below(name, member)),
        Value::Array(items) => {
            let mut items = items.iter().enumerate();
            items.find_map(|(place, item)| below(&place.to_string(), item))
        }
        _ => None,
    }
}

/// Gives each node below `value` the one of `audits` that has its `uid`.
fn put(value: &mut Value, audits: &BTreeMap<String, Value>) {
    let audit = uid(value).and_then(|uid| audits.get(uid)).cloned();
    match value {
        Value::Object(members) => {
            for member in members.values_mut() {
                put(member, audits);
            }
            if let Some(audit) = audit {
                members.insert(String::from(AUDIT), audit);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| put(item, audits)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use fhirconnect::engine::origin::{ItemId, Party};
    use serde_json::{Value, json};

    use super::{audit, is_named_in, observer_of};

    /// The invented observer `name` with a number.
    fn observer(name: &str) -> Party {
        Party {
            name: Some(name.to_owned()),
            identifiers: vec![ItemId {
                id: format!("{name}-1"),
                kind: String::from("XCN"),
                issuer: Some(String::from("NORTHLAB")),
            }],
        }
    }

    #[test]
    fn a_result_names_its_own_observer_and_a_composition_names_none() {
        let own = audit(&observer("Omar"), &json!("LAB"));
        let of = |class: &str| json!({"_type": class, "feeder_audit": own});
        let name = |node: &Value| {
            let observer = observer_of(node.as_object()?)?;
            observer["name"].as_str().map(str::to_owned)
        };
        assert_eq!(Some(String::from("Omar")), name(&of("CLUSTER")));
        assert_eq!(
            None,
            name(&of("COMPOSITION")),
            "that audit is of the message"
        );
    }

    #[test]
    fn an_observer_is_found_by_the_name_and_the_number() {
        let held = |name: &str| {
            let own = audit(&observer(name), &json!("LAB"));
            json!({"_type": "COMPOSITION", "content": [{"_type": "CLUSTER", "feeder_audit": own}]})
        };
        let omar =
            held("Omar")["content"][0]["feeder_audit"]["originating_system_audit"]["provider"]
                .clone();
        assert!(is_named_in(&held("Omar"), &omar));
        assert!(!is_named_in(&held("Olga"), &omar));
        let mut another = omar;
        another["identifiers"][0]["id"] = json!("OBS-9");
        assert!(
            !is_named_in(&held("Omar"), &another),
            "one with another number"
        );
    }
}
