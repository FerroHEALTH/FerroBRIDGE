// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A create of a patient whom somebody else than this server stored.
//!
//! A CDR that hears of a patient from the patient index stores a `PERSON` with their
//! numbers before anybody registers them here. So before the create of a patient this
//! server has not recorded, it asks the CDR for a person with the number ([`find`]). One
//! that says nothing but numbers is the patient, and the create is stored over them
//! ([`joined`]). One that says who they are is answered as every patient who is stored
//! already, since a number can be typed wrongly. Without a query for a number and its system
//! the CDR cannot be asked, and the patient is stored. No specification governs this: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "a party is openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use http::StatusCode;
use openehr_mapping_core::party::CanonicalParty;
use serde_json::Value;

use super::provision::PATIENT;
use super::{Call, Fetched, Held, write};
use crate::cdr::CdrClient;
use crate::facade::handlers::search::party::conditional::{Known, known_by_number};
use crate::facade::handlers::write::store_refusal;
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::party;
use crate::facade::programs::Loaded;
use crate::facade::reply::{self, Refusal};
use crate::identity::person::Person;
use crate::identity::store::{Store, StoreError};

/// The members of a `PERSON` that say which one it is and nothing of the person.
const FRAME: [&str; 7] = [
    "_type",
    "name",
    "uid",
    "archetype_node_id",
    "archetype_details",
    "details",
    "identities",
];

/// Whom the CDR holds with the number of a patient.
pub(super) enum Found {
    /// Nobody, or it cannot be asked.
    Nobody,
    /// A person who says nothing but numbers.
    Numbered(Box<Held>),
    /// A person of this id who says who they are.
    Named(String),
}

/// Asks the CDR through `client` for the person with the number of `person`, whom
/// `document` describes, and records one who says who they are in `store`.
///
/// # Errors
///
/// Returns a `409` when several have the number, when one may have it whom this server
/// cannot give, and when the one who has it is somebody else to the patient index, and the
/// refusal of a question the CDR did not answer.
pub(super) async fn find(
    call: Call<'_>,
    client: &CdrClient,
    store: &dyn Store,
    (person, document): (&Person, &fhir_types::codec::Value),
) -> Result<Found, Refusal> {
    let party = match known_by_number(call, client, PATIENT, document).await? {
        Known::Unasked | Known::Nobody => return Ok(Found::Nobody),
        Known::One(party) => party,
        Known::Several(parties) => {
            tracing::warn!(persons = ?parties, "the CDR holds several persons with the number of one patient, so a create of that patient is refused: compare them and keep one");
            return Err(several(&parties));
        }
        Known::Unclear(why) => {
            tracing::warn!(
                left_out = why.len(),
                "the CDR may hold a patient whom this server cannot give, so a create of that patient is refused"
            );
            return Err(unclear(why));
        }
        Known::Refused(refused) => return Err(refused),
    };
    let (demographic, class) = party::reach(client, call.loaded)?;
    let held = match party::fetch(demographic, class, &party).await? {
        Fetched::Held(held) => held,
        // It went after the query named it, so the next create asks again.
        Fetched::Deleted | Fetched::Absent(_) => return Err(gone()),
    };
    let recorded = store.person_of_party(&party).await;
    let recorded = recorded.map_err(|error| store_refusal(&error))?;
    let is_somebody_else = recorded.is_some_and(|recorded| !person.holds(&recorded))
        || is_of_another_pseudonym(&held.value, person);
    if is_somebody_else {
        tracing::warn!(person = %party, "the CDR holds a person with the number of a patient under another pseudonym, so a create of that patient is refused: ask the patient index whose number it is");
        return Err(somebody_else(&party));
    }
    if says_numbers_alone(&held.value) {
        party::unbound(call.cx.facade, PATIENT, &held.value)?;
        return Ok(Found::Numbered(Box::new(held)));
    }
    match store.record_party(&party, person.current()).await {
        // Another create asked too and recorded the person first.
        Ok(()) | Err(StoreError::Taken { .. }) => Ok(Found::Named(party)),
        Err(error) => Err(store_refusal(&error)),
    }
}

/// Returns `built`, the party of a create, with what `held` holds beside it: each number, and
/// the reference to a health record.
///
/// `held` says nothing but numbers ([`says_numbers_alone`]), so nothing else of it can go.
///
/// # Errors
///
/// Returns the refusal of a party its definition does not admit.
pub(super) fn joined(
    loaded: &Loaded,
    held: &Held,
    built: &CanonicalParty,
) -> Result<CanonicalParty, Refusal> {
    let uid = held.version.versioned_object_id();
    let mut party = write::sourced(loaded, built, uid.value())?.value().clone();
    keep(&held.value, &mut party);
    loaded
        .index()
        .accept_party(&party)
        .map_err(|error| Refusal::from(write::unbuilt(error)))
}

/// Puts each item of the `details` of `held` that `party` does not hold into it.
fn keep(held: &Value, party: &mut Value) {
    let Some(details) = held.get("details") else {
        return;
    };
    let given = numbers(party.get("details").unwrap_or(&Value::Null));
    let is_given = |item: &&Value| numbers(item).iter().all(|number| given.contains(number));
    let kept: Vec<Value> = items(held)
        .iter()
        .filter(|item| !is_given(item))
        .cloned()
        .collect();
    let slot = party.pointer_mut("/details/items");
    if let Some(items) = slot.and_then(Value::as_array_mut) {
        items.extend(kept);
    } else if let Some(members) = party.as_object_mut() {
        members.insert(String::from("details"), details.clone());
    }
}

/// Returns the items of the `details` of `party`.
fn items(party: &Value) -> &[Value] {
    let items = party.pointer("/details/items").and_then(Value::as_array);
    items.map_or(&[], Vec::as_slice)
}

/// One number: the node it stands in, who gave it out and the number.
type Number<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>);

/// Returns each number in `value`.
fn numbers(value: &Value) -> Vec<Number<'_>> {
    let mut found = Vec::new();
    for element in elements(value) {
        let text = |path: &str| element.pointer(path).and_then(Value::as_str);
        if text("/value/_type") == Some("DV_IDENTIFIER") {
            found.push((
                text("/archetype_node_id"),
                text("/value/issuer"),
                text("/value/id"),
            ));
        }
    }
    found
}

/// Returns each `ELEMENT` in `value`.
fn elements(value: &Value) -> Vec<&Value> {
    match value {
        Value::Object(members) if members.get("_type") == Some(&Value::from("ELEMENT")) => {
            vec![value]
        }
        Value::Object(members) => members.values().flat_map(elements).collect(),
        Value::Array(items) => items.iter().flat_map(elements).collect(),
        _ => Vec::new(),
    }
}

/// Whether the `PERSON` `party` holds numbers and nothing that says who has them.
fn says_numbers_alone(party: &Value) -> bool {
    let is_empty = |value: &Value| match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    let is_frame = party.as_object().is_some_and(|members| {
        members
            .iter()
            .all(|(name, value)| FRAME.contains(&name.as_str()) || is_empty(value))
    });
    let details = party.get("details").unwrap_or(&Value::Null);
    is_frame
        && elements(party.get("identities").unwrap_or(&Value::Null)).is_empty()
        && elements(details).len() == numbers(details).len()
}

/// Whether the `PERSON` `party` names a health record under a pseudonym of the domain of
/// `person`, and none of `person`'s.
fn is_of_another_pseudonym(party: &Value, person: &Person) -> bool {
    let records: Vec<Number<'_>> = items(party)
        .iter()
        .filter(|item| party::names_a_record(item))
        .flat_map(numbers)
        .filter(|(_, issuer, _)| *issuer == Some(person.current().namespace()))
        .collect();
    let is_theirs = |(_, _, id): &Number<'_>| {
        person
            .pseudonyms()
            .any(|pseudonym| *id == Some(pseudonym.id()))
    };
    !records.is_empty() && !records.iter().any(is_theirs)
}

/// Returns the refusal of a create of a patient whose number `parties` have.
fn several(parties: &[String]) -> Refusal {
    let named: Vec<String> = (parties.iter())
        .map(|party| format!("{PATIENT}/{party}"))
        .collect();
    reply::refusal(
        StatusCode::CONFLICT,
        Issue::error(IssueType::MultipleMatches).diagnosing(format!(
            "the CDR holds {} persons with this number, {}, so this server cannot tell whom this is about, and nothing is stored. Whoever runs the CDR compares them and keeps one. Then send this again",
            parties.len(),
            named.join(" and ")
        )),
    )
}

/// Returns the refusal of a create of a patient whom the CDR may hold, with `why` this
/// server cannot give them.
fn unclear(why: Vec<Issue>) -> Refusal {
    let mut issues = vec![Issue::error(IssueType::Conflict).diagnosing(
        "the CDR may hold a person with this number already, and this server cannot give them, so nothing is stored",
    )];
    issues.extend(why);
    reply::refusals(StatusCode::CONFLICT, &issues, &[])
}

/// Returns the refusal of a create of a patient whose number stands with `party`, another
/// person to the patient index.
fn somebody_else(party: &str) -> Refusal {
    reply::refusal(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(format!(
            "the CDR holds this number with {PATIENT}/{party}, who is somebody else to the patient index, so nothing is stored. Ask whoever runs the patient index whose number it is"
        )),
    )
}

/// Returns the refusal of a create whose patient went from the CDR while it ran.
fn gone() -> Refusal {
    reply::refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        Issue::error(IssueType::Transient).diagnosing(
            "the person with this number went from the CDR while this ran, so nothing is stored: send this again",
        ),
    )
}
