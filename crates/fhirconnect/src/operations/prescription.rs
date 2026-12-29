// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The requests of one prescription of several medicines, stored as the orders of one entry.
//!
//! HL7 Europe MPD 1.0.0 gives the lines of a prescription one `groupIdentifier`, and joins them
//! by a `RequestGroup` where they belong together (examples 100A, 200A and 300A). CKM
//! `INSTRUCTION.medication_order.v3` holds them: "Multiple orders can be represented as separate
//! activities within this single archetype instance". So each request is mapped by itself and
//! becomes one activity. What stands once in the composition, such as the prescriber and the
//! time, has to be the same for each. The archetype identifies the whole order alone, so the
//! number of one line is left out and named as not stored. No specification says how a
//! prescription becomes a composition: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::resource::Resource;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::engine::bundle::Entry;
use crate::engine::bundle::resolve;
use crate::engine::kept::codes::is_assumed;
use crate::engine::kept::turned::Turned;
use crate::operations::contract::ToOpenehrRequest;
use crate::operations::contract::ToOpenehrResponse;
use crate::operations::error::OperationError;
use crate::operations::error::PrescriptionError;
use crate::operations::run::Transformed;
use crate::resolve::program::Program;

/// The type of a line of a prescription.
const REQUEST: &str = "MedicationRequest";

/// The type of the resource that joins the lines.
const GROUP: &str = "RequestGroup";

/// The intent of a request that is a part of a group.
// NOTE: R4 valueset-medicationrequest-intent, `option`: "The request represents a component or
// option for a RequestGroup that establishes timing, conditionality and/or other constraints among
// a set of requests." Such a request is no order by itself.
const PART: &str = "option";

/// The members of an action that change nothing of the request it names.
///
/// Each other one says when, whether or in place of what a request holds (R4
/// `RequestGroup.action`), such as `relatedAction` and `selectionBehavior`.
const PLAIN: [&str; 11] = [
    "code",
    "description",
    "documentation",
    "extension",
    "id",
    "participant",
    "prefix",
    "priority",
    "resource",
    "textEquivalent",
    "title",
];

/// The members of a group that no reader may ignore (R4 `extensibility.html` §2.4.1.2 and
/// `resource.html`, `implicitRules`).
const MODIFIERS: [&str; 2] = ["modifierExtension", "implicitRules"];

/// The lines of one prescription, each to be mapped by itself.
#[derive(Debug)]
pub(super) struct Lines {
    /// The place of each line among the entries.
    places: Vec<usize>,
    /// The Bundle, each line with the intent of its group.
    bundle: Bundle,
    /// The name of the entry of each line that has no id, which tells its elements from those of
    /// another one.
    names: Vec<Option<String>>,
}

/// Returns the lines of the prescription that `entries`, those of the Bundle of `request`, hold,
/// `None` for a Bundle that `program` maps as it stands.
///
/// # Errors
///
/// Returns [`OperationError::Turned`] for a group that says more of its requests than that they
/// belong together, [`PrescriptionError::NotHeld`] for one that names a request the Bundle
/// does not hold, and [`OperationError::SeveralSubjectResources`] for requests that are not of
/// one prescription.
pub(super) fn lines(
    program: &Program,
    entries: &[Entry],
    request: &ToOpenehrRequest,
) -> Result<Option<Lines>, OperationError> {
    let is_of = |kind: &str| {
        let kind = kind.to_owned();
        move |entry: &Entry| text(&entry.1, "resourceType") == Some(kind.as_str())
    };
    let places = at(entries, is_of(REQUEST));
    if request.focus().is_some()
        || program.resource().as_str() != REQUEST
        || program.hierarchy().is_none()
        || places.is_empty()
    {
        return Ok(None);
    }
    let mut groups = Vec::new();
    for place in at(entries, is_of(GROUP)) {
        let listed = listed(entries, place)?;
        if places.iter().any(|line| listed.contains(line)) {
            groups.push((place, listed));
        }
    }
    let group_of = |line: usize| groups.iter().find(|(_, listed)| listed.contains(&line));
    let is_part = |line: &usize| {
        let intent = entries
            .get(*line)
            .and_then(|(_, held)| text(held, "intent"));
        intent == Some(PART)
    };
    if places.len() == 1 && !places.iter().any(is_part) {
        return Ok(None);
    }
    for &(place, _) in &groups {
        plain(entries, place)?;
    }
    if places.len() > 1 && !are_of_one(entries, &places, &groups) {
        return Err(OperationError::SeveralSubjectResources {
            resource: String::from(REQUEST),
            count: places.len(),
        });
    }
    let intent = |line: usize| {
        let (group, _) = group_of(line).filter(|_| is_part(&line))?;
        text(&entries.get(*group)?.1, "intent").map(Code::from)
    };
    let mut bundle = request.bundle().clone();
    let held = bundle.entry.iter_mut().filter(|one| one.resource.is_some());
    for (place, entry) in held.enumerate() {
        let Some(Resource::MedicationRequest(line)) = entry.resource.as_mut() else {
            continue;
        };
        if let Some(intent) = intent(place) {
            line.intent = intent;
        }
        if places.len() > 1 {
            line.identifier.clear();
        }
    }
    let is_named = |line: &usize| {
        let named = entries.get(*line);
        named.is_some_and(|(full_url, held)| full_url.is_some() || held.get("id").is_some())
    };
    if let Some(&line) = places.iter().find(|line| !is_named(line)) {
        return Err(PrescriptionError::Unnamed {
            place: in_bundle(request.bundle(), line),
        }
        .into());
    }
    let name = |line: &usize| {
        let (full_url, held) = entries.get(*line)?;
        full_url.clone().filter(|_| held.get("id").is_none())
    };
    Ok(Some(Lines {
        names: places.iter().map(name).collect(),
        places,
        bundle,
    }))
}

/// Returns the places of the `entries` that `is_it` holds for.
fn at(entries: &[Entry], is_it: impl Fn(&Entry) -> bool) -> Vec<usize> {
    let places = entries.iter().enumerate().filter(|(_, entry)| is_it(entry));
    places.map(|(place, _)| place).collect()
}

/// Returns the text of the member `name` of `held`.
fn text<'a>(held: &'a Value, name: &str) -> Option<&'a str> {
    held.get(name)?.as_str()
}

/// Returns the place of each entry that the group at `place` of `entries` lists.
///
/// # Errors
///
/// Returns [`PrescriptionError::NotHeld`] for an action whose resource is no entry.
fn listed(entries: &[Entry], place: usize) -> Result<Vec<usize>, OperationError> {
    let mut found = Vec::new();
    let Some((full_url, group)) = entries.get(place) else {
        return Ok(found);
    };
    for (index, action) in actions(group).iter().enumerate() {
        let Some(resource) = action.get("resource") else {
            continue;
        };
        let named =
            text(resource, "reference").map(|one| resolve(entries, full_url.as_deref(), one));
        let [one] = named.unwrap_or_default()[..] else {
            return Err(PrescriptionError::NotHeld {
                path: format!("{GROUP}.action[{index}].resource"),
            }
            .into());
        };
        found.push(one);
    }
    Ok(found)
}

/// Returns the actions of `group`.
fn actions(group: &Value) -> &[Value] {
    let actions = group.get("action").and_then(Value::as_array);
    actions.unwrap_or_default()
}

/// Checks that the group at `place` of `entries` orders its requests and says nothing of them but
/// that they belong together.
///
/// # Errors
///
/// Returns [`OperationError::Turned`] naming each element that says more.
fn plain(entries: &[Entry], place: usize) -> Result<(), OperationError> {
    let Some((_, group)) = entries.get(place) else {
        return Ok(());
    };
    let mut said: Vec<String> = Vec::new();
    for member in ["status", "intent"] {
        // The codes that a request itself may have here are those of its group.
        let is_order = text(group, member)
            .is_some_and(|code| is_assumed(&format!("{REQUEST}.{member}"), code));
        if !is_order {
            said.push(format!("{GROUP}.{member}"));
        }
    }
    let modifiers = MODIFIERS.iter().filter(|name| group.get(name).is_some());
    said.extend(modifiers.map(|name| format!("{GROUP}.{name}")));
    for (index, action) in actions(group).iter().enumerate() {
        let members = action.as_object().into_iter().flatten();
        let more = members.filter(|(name, _)| !PLAIN.contains(&name.trim_start_matches('_')));
        said.extend(more.map(|(name, _)| format!("{GROUP}.action[{index}].{name}")));
    }
    if said.is_empty() {
        return Ok(());
    }
    Err(OperationError::Turned {
        turned: (said.into_iter())
            .map(|path| Turned::new(None, path))
            .collect(),
        warnings: Vec::new(),
    })
}

/// Whether the requests at `places` of `entries` are lines of one prescription: one of `groups`
/// lists each of them, or they share one `groupIdentifier`.
// NOTE: MPD 1.0.0 MedicationRequest-eu-mpd, `groupIdentifier`: "Prescription this is part of."
fn are_of_one(entries: &[Entry], places: &[usize], groups: &[(usize, Vec<usize>)]) -> bool {
    let is_listed =
        |(_, listed): &(usize, Vec<usize>)| places.iter().all(|place| listed.contains(place));
    let number = |place: &usize| {
        let number = entries.get(*place)?.1.get("groupIdentifier")?;
        text(number, "value").map(|value| (text(number, "system"), value))
    };
    let mut numbers = places.iter().map(number);
    let first = numbers.next().flatten();
    groups.iter().any(is_listed) || first.is_some() && numbers.all(|other| other == first)
}

impl Lines {
    /// Maps each line with `run`, and returns the one composition of them all with what each run
    /// told, `index` being the template and `request` the call.
    ///
    /// # Errors
    ///
    /// Returns [`PrescriptionError::Refused`] when a line is refused, so nothing of the prescription
    /// is stored without it, and [`PrescriptionError::Differ`] when two lines state another value
    /// for what the composition holds once.
    pub(super) fn joined(
        self,
        (index, request): (&WebTemplateIndex, &ToOpenehrRequest),
        run: impl Fn(&ToOpenehrRequest) -> Result<Transformed<ToOpenehrResponse>, OperationError>,
    ) -> Result<(CanonicalComposition, Transformed<ToOpenehrResponse>), OperationError> {
        let mut joined: Option<(serde_json::Value, Transformed<ToOpenehrResponse>)> = None;
        for (&place, name) in self.places.iter().zip(&self.names) {
            let mut one = ToOpenehrRequest::new(self.bundle.clone()).with_focus(place);
            if let Some(template) = request.template_id() {
                one = one.with_template_id(template.clone());
            }
            let mut mapped = run(&one).map_err(|source| PrescriptionError::Refused {
                place: in_bundle(&self.bundle, place),
                source: Box::new(source),
            })?;
            if let Some(name) = name {
                mapped.name_elements(name);
            }
            let composition: serde_json::Value =
                serde_json::from_str(mapped.response().composition())
                    .map_err(|source| PrescriptionError::Unreadable { source })?;
            joined = Some(match joined {
                None => (composition, mapped),
                Some((mut whole, mut before)) => {
                    add(&mut whole, composition)?;
                    before.add(mapped);
                    (whole, before)
                }
            });
        }
        let (composition, whole) =
            joined.ok_or_else(|| OperationError::SeveralSubjectResources {
                resource: String::from(REQUEST),
                count: 0,
            })?;
        let composition =
            (index.accept(composition)).map_err(|source| OperationError::Serialization {
                source: Box::new(source),
            })?;
        Ok((composition, whole))
    }
}

/// Returns the place in `Bundle.entry` of the entry at `place` of those of `bundle` that hold a
/// resource.
fn in_bundle(bundle: &Bundle, place: usize) -> usize {
    let held = bundle.entry.iter().enumerate();
    (held
        .filter(|(_, entry)| entry.resource.is_some())
        .nth(place))
    .map_or(place, |(at, _)| at)
}

/// What a composition holds once, each with the element of a request that it comes from.
const ONCE: [(&str, &str); 4] = [
    ("composer", "MedicationRequest.requester"),
    ("content", "MedicationRequest.groupIdentifier"),
    ("context", "MedicationRequest.authoredOn"),
    ("language", "MedicationRequest.language"),
];

/// Adds the order of the composition `other` to the entry of `whole`, and the resource it came
/// from to the audit.
///
/// # Errors
///
/// Returns [`PrescriptionError::Differ`] when the two differ in anything else.
fn add(whole: &mut serde_json::Value, mut other: serde_json::Value) -> Result<(), OperationError> {
    let mut taken = Vec::new();
    for list in LISTS {
        let mine = whole.pointer_mut(list).map(serde_json::Value::take);
        let its = other.pointer_mut(list).map(serde_json::Value::take);
        taken.push((list, mine, its));
    }
    let empty = serde_json::Map::new();
    let (mine, its) = (
        whole.as_object().unwrap_or(&empty),
        other.as_object().unwrap_or(&empty),
    );
    let names: BTreeSet<&String> = mine.keys().chain(its.keys()).collect();
    let differing: Vec<String> = (names.into_iter())
        .filter(|name| mine.get(*name) != its.get(*name))
        .map(|name| {
            let once = ONCE.iter().find(|(member, _)| member == name);
            once.map_or_else(
                || format!("COMPOSITION.{name}"),
                |(_, element)| (*element).to_owned(),
            )
        })
        .collect();
    if !differing.is_empty() {
        return Err(PrescriptionError::Differ { differing }.into());
    }
    for (list, mine, its) in taken {
        let items = [mine, its]
            .into_iter()
            .flatten()
            .flat_map(|held| match held {
                serde_json::Value::Array(items) => items,
                other => vec![other],
            });
        if let Some(place) = whole.pointer_mut(list) {
            *place = serde_json::Value::Array(items.collect());
        }
    }
    Ok(())
}

/// The lists of a composition that each line adds to: the orders of its one entry, and the
/// resources it came from.
const LISTS: [&str; 2] = [
    "/content/0/activities",
    "/feeder_audit/originating_system_item_ids",
];
