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

use std::collections::BTreeMap;

use fhirconnect::engine::family::party_identified;
use fhirconnect::engine::origin::Party;
use openehr_its::json::to_canonical_value;
use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::{Map, Value, json};

use super::Refused;
use super::binding::{canonical_of, strict_read};
use super::files::said_before;
use super::nodes::uid;

/// The member of a node that says where it came from.
pub(super) const AUDIT: &str = "feeder_audit";

/// The system a composition or a node of it originated in.
pub(super) const SYSTEM: &str = "/feeder_audit/originating_system_audit/system_id";

/// Who handled a node there.
const PROVIDER: &str = "/originating_system_audit/provider";

/// Returns the audit of a result that `observer` is responsible for and that came from `system`.
pub(super) fn audit(observer: &Party, system: &Value) -> Value {
    json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS",
            "system_id": system,
            "provider": to_canonical_value(&party_identified(observer)),
        },
    })
}

/// Returns the observer the node with `members` names. The audit of a composition is about the
/// message.
pub(super) fn observer_of(members: &Map<String, Value>) -> Option<&Value> {
    let is_whole = members.get("_type").and_then(Value::as_str) == Some("COMPOSITION");
    let audit = members.get(AUDIT).filter(|_| !is_whole)?;
    audit.pointer(PROVIDER).filter(|party| !party.is_null())
}

/// Whether a node below `value` names `party` as its observer, by the name and the numbers.
pub(super) fn is_named_in(value: &Value, party: &Value) -> bool {
    match value {
        Value::Object(members) => {
            let is_same = |observer: &Value| {
                let numbers = |of: &Value| of.get("identifiers").cloned().unwrap_or_default();
                observer.get("name") == party.get("name")
                    && (numbers(party).is_null() || numbers(observer) == numbers(party))
            };
            observer_of(members).is_some_and(is_same)
                || members.values().any(|member| is_named_in(member, party))
        }
        Value::Array(items) => items.iter().any(|item| is_named_in(item, party)),
        _ => false,
    }
}

/// Returns `next`, the version a message makes after `before`, with the observer of each result
/// that says what it said before and that the message names nobody for.
///
/// An empty OBX-16 states nothing (HL7 v2.5.1 §2.5.3), so who reported the value still did. A
/// result with another value has the observer of its own message, or none. `said` is what the
/// message alone says.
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
        let audit = audit.filter(|stood| observer_of(stood).is_some());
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

/// Gives each result in `item`, an entry as an update sends it, the observer it has in `stood`, the
/// same entry as it stands, when it says what it said and names nobody.
///
/// The client did not touch that result, so who reported it still did.
pub(super) fn untouched(stood: &Value, item: &mut Value) {
    let audits: Vec<(String, Value)> = said_before(stood, item)
        .into_iter()
        .filter(|(node, _)| {
            node.as_object()
                .is_some_and(|node| observer_of(node).is_none())
        })
        .filter_map(|(node, held)| {
            let held = held
                .as_object()
                .filter(|held| observer_of(held).is_some())?;
            Some((pointer_to(item, node)?, held.get(AUDIT)?.clone()))
        })
        .collect();
    for (pointer, audit) in audits {
        if let Some(Value::Object(node)) = item.pointer_mut(&pointer) {
            node.insert(String::from(AUDIT), audit);
        }
    }
}

/// Returns the JSON pointer of `node`, a value in `within`.
fn pointer_to(within: &Value, node: &Value) -> Option<String> {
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
