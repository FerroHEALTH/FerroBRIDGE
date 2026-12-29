// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The requests of one prescription of several medicines, stored as the orders of one entry.
//!
//! HL7 Europe MPD 1.0.0 gives the lines of a prescription one `groupIdentifier`, and joins them
//! by a `RequestGroup` where they belong together (examples 100A, 200A and 300A). CKM
//! `INSTRUCTION.medication_order.v3` holds them: "Multiple orders can be represented as separate
//! activities within this single archetype instance". So each request is mapped by itself and
//! becomes one activity. What stands once in the composition, such as the prescriber and the
//! time, has to be the same for each. What the group says of a line in words becomes a note of
//! its order. The archetype identifies the whole order alone, so the
//! number of one line is left out and named as not stored. No specification says how a
//! prescription becomes a composition: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhir_types::r4::annotation::Annotation;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::identifier::Identifier;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::Markdown;
use fhir_types::r4::resource::Resource;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::engine::bundle::Entry;
use crate::engine::bundle::resolve;
use crate::engine::kept::codes::is_assumed;
use crate::engine::kept::turned::Turned;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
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

/// The members of an action that say nothing of the request it names.
const PLAIN: [&str; 3] = ["id", "prefix", "resource"];

/// The members of an action that say something of its request in words, such as "only if the
/// cream does not help".
///
/// The order holds them as a note. Each other member says when, whether, by whom or in place of
/// what a request is carried out (R4 `RequestGroup.action`), such as `relatedAction`, and no
/// order has a place for it.
const WORDS: [&str; 3] = ["title", "description", "textEquivalent"];

/// The members of a group that may change what its requests say: those no reader may ignore (R4
/// `extensibility.html` §2.4.1.2 and `resource.html`, `implicitRules`), and an extension, which
/// says anything.
const MODIFIERS: [&str; 3] = ["modifierExtension", "implicitRules", "extension"];

/// A group of requests.
#[derive(Debug)]
struct Group {
    /// Its place among the entries.
    place: usize,
    /// The place of the entry each action names, `None` for an action in words alone.
    lines: Vec<Option<usize>>,
}

impl Group {
    /// Whether an action names the entry at `line`.
    fn lists(&self, line: usize) -> bool {
        self.lines.contains(&Some(line))
    }
}

/// What a group says of a request in words.
#[derive(Debug)]
struct Said {
    /// The element that says it.
    path: String,
    /// The words.
    words: String,
}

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
    /// What the groups say of each line in words, which its request has as notes.
    said: Vec<Vec<Said>>,
    /// The requests that the groups replace, which stay in the record.
    replaced: Vec<Warning>,
}

/// Returns the lines of the prescription that `entries`, those of the Bundle of `request`, hold,
/// `None` for a Bundle that `program` maps as it stands.
///
/// # Errors
///
/// Returns [`OperationError::Turned`] for a group that says more of its requests than that they
/// belong together and what an order can hold in words, [`PrescriptionError::NotHeld`] for one that names a request the Bundle
/// does not hold, [`PrescriptionError::Numbered`] for one that gives the prescription another
/// number than its request, and [`OperationError::SeveralSubjectResources`] for requests that are
/// not of one prescription.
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
        let group = listed(entries, place)?;
        if places.iter().any(|line| group.lists(*line)) {
            groups.push(group);
        }
    }
    let is_part = |line: &usize| {
        let intent = entries
            .get(*line)
            .and_then(|(_, held)| text(held, "intent"));
        intent == Some(PART)
    };
    if places.len() == 1 && groups.is_empty() && !places.iter().any(is_part) {
        return Ok(None);
    }
    for group in &groups {
        plain(entries, group)?;
    }
    if places.len() > 1 && !are_of_one(entries, &places, &groups) {
        return Err(OperationError::SeveralSubjectResources {
            resource: String::from(REQUEST),
            count: places.len(),
        });
    }
    let intent = |line: usize| {
        let group = (groups.iter()).find(|group| group.lists(line) && is_part(&line))?;
        text(&entries.get(group.place)?.1, "intent").map(Code::from)
    };
    let mut said = said_of(entries, &places, &groups);
    let mut numbers = BTreeMap::new();
    for &line in &places {
        if let Some(number) = number_of(request.bundle(), entries, &groups, line)? {
            numbers.insert(line, number);
        }
    }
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
        if let Some(number) = numbers.remove(&place) {
            line.group_identifier = Some(number);
        }
        // NOTE: R4 MedicationRequest.note: "Extra information about the prescription that could not
        // be conveyed by the other attributes."
        let notes = said.get(&place).into_iter().flatten();
        line.note.extend(notes.map(|one| Annotation {
            text: Markdown::from(one.words.as_str()),
            ..Annotation::default()
        }));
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
        said: (places.iter())
            .map(|line| said.remove(line).unwrap_or_default())
            .collect(),
        replaced: groups
            .iter()
            .flat_map(|group| replaced_by(entries, group.place))
            .collect(),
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

/// Returns the group at `place` of `entries` with the entries it lists.
///
/// # Errors
///
/// Returns [`PrescriptionError::NotHeld`] for an action whose resource is no entry.
fn listed(entries: &[Entry], place: usize) -> Result<Group, OperationError> {
    let mut lines = Vec::new();
    let Some((full_url, group)) = entries.get(place) else {
        return Ok(Group { place, lines });
    };
    for (index, action) in actions(group).iter().enumerate() {
        let Some(resource) = action.get("resource") else {
            lines.push(None);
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
        lines.push(Some(one));
    }
    Ok(Group { place, lines })
}

/// Returns what `groups` say in words of each line at `places` of `entries`: the notes of a group
/// and an action without a request concern each of its lines, another action the one it names.
fn said_of(entries: &[Entry], places: &[usize], groups: &[Group]) -> BTreeMap<usize, Vec<Said>> {
    let mut all: BTreeMap<usize, Vec<Said>> = BTreeMap::new();
    for &line in places {
        let said = all.entry(line).or_default();
        for group in groups.iter().filter(|group| group.lists(line)) {
            let Some((_, held)) = entries.get(group.place) else {
                continue;
            };
            let notes = held.get("note").and_then(Value::as_array);
            let mut found: Vec<(String, &str)> = (notes.unwrap_or_default().iter().enumerate())
                .filter_map(|(at, note)| Some((format!("note[{at}].text"), text(note, "text")?)))
                .collect();
            for (at, (action, named)) in actions(held).iter().zip(&group.lines).enumerate() {
                if named.is_none_or(|named| named == line) {
                    let words = WORDS
                        .iter()
                        .filter_map(|name| Some((name, text(action, name)?)));
                    found
                        .extend(words.map(|(name, words)| (format!("action[{at}].{name}"), words)));
                }
            }
            for (path, words) in found {
                if !said.iter().any(|one| one.words == words) {
                    said.push(Said {
                        path: format!("{GROUP}.{path}"),
                        words: words.to_owned(),
                    });
                }
            }
        }
    }
    all
}

/// Returns the number that `groups` give the prescription of the request at `line` of `entries`,
/// those of `bundle`, `None` when the request has it.
///
/// # Errors
///
/// Returns [`PrescriptionError::Numbered`] when the request has another one.
// NOTE: R4 RequestGroup.groupIdentifier: "A shared identifier common to all requests that were
// authorized more or less simultaneously by a single author, representing the identifier of the
// requisition, prescription or similar form".
fn number_of(
    bundle: &Bundle,
    entries: &[Entry],
    groups: &[Group],
    line: usize,
) -> Result<Option<Identifier>, OperationError> {
    let number = |place: usize| number_in(&entries.get(place)?.1);
    let own = number(line);
    for group in groups.iter().filter(|group| group.lists(line)) {
        let Some(given) = number(group.place) else {
            continue;
        };
        if own.is_some_and(|own| own != given) {
            return Err(PrescriptionError::Numbered {
                place: in_bundle(bundle, line),
            }
            .into());
        }
        if own.is_none() {
            let mut held = bundle.entry.iter().filter_map(|one| one.resource.as_ref());
            if let Some(Resource::RequestGroup(group)) = held.nth(group.place) {
                return Ok(group.group_identifier.clone());
            }
        }
    }
    Ok(None)
}

/// Returns the number of the prescription that `held` states, with its system.
fn number_in(held: &Value) -> Option<(Option<&str>, &str)> {
    let number = held.get("groupIdentifier")?;
    text(number, "value").map(|value| (text(number, "system"), value))
}

/// Returns the warning for each request that the group at `place` of `entries` replaces.
// NOTE: R4 RequestGroup.replaces: "Completed or terminated request(s) whose function is taken by
// this new request."
fn replaced_by(entries: &[Entry], place: usize) -> Vec<Warning> {
    let Some((full_url, group)) = entries.get(place) else {
        return Vec::new();
    };
    let replaced = group.get("replaces").and_then(Value::as_array);
    (0..replaced.unwrap_or_default().len())
        .map(|at| {
            let path = Location::default().with_fhir(format!("{GROUP}.replaces[{at}]"));
            let path = match (text(group, "id"), full_url) {
                (Some(id), _) => path.with_resource(format!("{GROUP}/{id}")),
                (None, Some(url)) => path.with_reference(url.clone()),
                (None, None) => path,
            };
            Warning::new(Loss::StillOrdered, path)
        })
        .collect()
}

/// Returns the actions of `group`.
fn actions(group: &Value) -> &[Value] {
    let actions = group.get("action").and_then(Value::as_array);
    actions.unwrap_or_default()
}

/// Checks that `group` of `entries` orders its requests and says nothing of them but that they
/// belong together, and what an order can hold in words.
///
/// # Errors
///
/// Returns [`OperationError::Turned`] naming each element that says more.
fn plain(entries: &[Entry], group: &Group) -> Result<(), OperationError> {
    let Some((_, group)) = entries.get(group.place) else {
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
        let more = members.filter(|(name, _)| {
            let name = name.as_str();
            !PLAIN.contains(&name) && !WORDS.contains(&name)
        });
        said.extend(more.map(|(name, _)| format!("{GROUP}.action[{index}].{name}")));
        let is_empty = |name: &str| action.get(name).is_none();
        if is_empty("resource") && WORDS.iter().all(|name| is_empty(name)) {
            said.push(format!("{GROUP}.action[{index}].resource"));
        }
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
fn are_of_one(entries: &[Entry], places: &[usize], groups: &[Group]) -> bool {
    let is_listed = |group: &Group| places.iter().all(|place| group.lists(*place));
    let number = |place: &usize| number_in(&entries.get(*place)?.1);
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
    /// is stored without it, [`OperationError::Turned`] when the order does not hold what the group
    /// says of it, and [`PrescriptionError::Differ`] when two lines state another value for what the
    /// composition holds once.
    pub(super) fn joined(
        self,
        (index, request): (&WebTemplateIndex, &ToOpenehrRequest),
        run: impl Fn(&ToOpenehrRequest) -> Result<Transformed<ToOpenehrResponse>, OperationError>,
    ) -> Result<(CanonicalComposition, Transformed<ToOpenehrResponse>), OperationError> {
        let mut joined: Option<(serde_json::Value, Transformed<ToOpenehrResponse>)> = None;
        let lines = self.places.iter().zip(&self.names).zip(&self.said);
        for ((&place, name), said) in lines {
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
            let unheld: Vec<Turned> = (said.iter())
                .filter(|one| {
                    let content = composition.get("content");
                    !content.is_some_and(|content| holds(content, &one.words))
                })
                .map(|one| Turned::new(None, one.path.clone()))
                .collect();
            if !unheld.is_empty() {
                return Err(OperationError::Turned {
                    turned: unheld,
                    warnings: Vec::new(),
                });
            }
            joined = Some(match joined {
                None => (composition, mapped),
                Some((mut whole, mut before)) => {
                    add(&mut whole, composition)?;
                    before.add(mapped);
                    (whole, before)
                }
            });
        }
        let (composition, mut whole) =
            joined.ok_or_else(|| OperationError::SeveralSubjectResources {
                resource: String::from(REQUEST),
                count: 0,
            })?;
        whole.tell(self.replaced);
        let composition =
            (index.accept(composition)).map_err(|source| OperationError::Serialization {
                source: Box::new(source),
            })?;
        Ok((composition, whole))
    }
}

/// Whether a text at or below `held` has `words` in it.
fn holds(held: &serde_json::Value, words: &str) -> bool {
    match held {
        serde_json::Value::String(text) => text.contains(words),
        serde_json::Value::Array(items) => items.iter().any(|item| holds(item, words)),
        serde_json::Value::Object(members) => members.values().any(|member| holds(member, words)),
        _ => false,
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
