// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A laboratory report that is written as a resource, with its results contained in it or
//! behind its references, and no Bundle around them.
//!
//! The results stand in one event of the record, which has one time. So the report gets the time
//! that its results state, as one of a Bundle does ([`super::consistent`]). No specification
//! governs what becomes of two times that contradict each other: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;

use crate::engine::bundle::Entry;
use crate::engine::outcome::Warning;
use crate::engine::seam::ReferenceSource;
use crate::engine::traverse::error::EngineError;
use crate::operations::reports;
use crate::resolve::program::Program;
use crate::resolve::program::binding::ResourceType;

/// What a contained resource is addressed by while its times are compared. R4 names it by a
/// fragment, which is no address of an entry.
const CONTAINED: &str = "urn:contained:";

/// The lists by which a report and a panel name their results.
const LISTS: [&str; 2] = ["result", "hasMember"];

/// The type of a result.
const RESULT: &str = "Observation";

/// Returns the laboratory report `document` with the time of its results in place of another one.
///
/// With it comes each time it states that the record does not hold. `None` for a resource that
/// `program` maps to no report of HL7 Europe, and for a report whose results state no other time.
///
/// `references` answers each result that `document` does not contain.
///
/// # Errors
///
/// Returns [`EngineError::TimeOfAnother`] and [`EngineError::TimesDiffer`] for a result that would
/// get the time of another one. That is also the answer for a panel `document` does not contain,
/// since its time is not changed here.
pub fn at_the_time_of_its_results(
    program: &Program,
    document: &Value,
    references: &dyn ReferenceSource,
) -> Result<Option<(Value, Vec<Warning>)>, EngineError> {
    if program.profile().url().as_str() != reports::LAB_REPORT {
        return Ok(None);
    }
    let held = document.get("contained").and_then(Value::as_array);
    let held = held.unwrap_or_default();
    let mut entries: Vec<Entry> = vec![(None, addressed(document))];
    entries.extend(held.iter().map(|one| {
        let id = one.get("id").and_then(Value::as_str);
        (id.map(|id| format!("{CONTAINED}{id}")), addressed(one))
    }));
    let own = entries.len();
    let mut at = 0;
    while at < entries.len() {
        for literal in missing(&entries, at) {
            // NOTE: no specification governs this: our own design; the run names a reference that is
            // not answered, which says more than its missing time.
            let found = references.fetch(&literal, &ResourceType::new(RESULT));
            let found = found.ok().flatten().unwrap_or(Value::Null);
            entries.push((Some(literal), found));
        }
        at += 1;
    }
    let before = entries.clone();
    let mut told = Vec::new();
    reports::each_time(&mut entries, &[0], &[], &mut told)?;
    let changed: Vec<usize> = (0..entries.len())
        .filter(|&at| entries.get(at) != before.get(at))
        .collect();
    if let Some(apart) = changed.iter().find(|&&at| at >= own) {
        let name = entries.get(*apart).and_then(|(name, _)| name.clone());
        return Err(EngineError::TimesDiffer {
            result: String::from("Observation.hasMember"),
            other: name.unwrap_or_default(),
        });
    }
    if changed.is_empty() {
        return Ok((!told.is_empty()).then(|| (document.clone(), told)));
    }
    let time = |at: usize, of: &Value| timed(of, entries.get(at).map(|(_, one)| one));
    let mut report = time(0, document);
    if let Value::Object(members) = &mut report
        && !held.is_empty()
    {
        let held = (1..).zip(held).map(|(at, one)| time(at, one)).collect();
        members.insert(String::from("contained"), Value::Array(held));
    }
    Ok(Some((report, told)))
}

/// Returns each result that the entry at `at` lists and `entries` do not hold.
fn missing(entries: &[Entry], at: usize) -> BTreeSet<String> {
    let resource = entries.get(at).map(|(_, resource)| resource);
    let lists = LISTS
        .iter()
        .filter_map(|list| resource?.get(list)?.as_array());
    let literals = lists
        .flatten()
        .filter_map(|one| one.get("reference")?.as_str());
    let is_held = |literal: &&str| {
        let mut names = entries.iter().filter_map(|(name, _)| name.as_deref());
        literal.starts_with(CONTAINED) || names.any(|name| name == *literal)
    };
    let missing = literals.filter(|literal| !is_held(literal));
    missing.map(str::to_owned).collect()
}

/// Returns `resource` with each contained result it lists named by its address.
fn addressed(resource: &Value) -> Value {
    let mut resource = resource.clone();
    let Value::Object(members) = &mut resource else {
        return resource;
    };
    for list in LISTS {
        let Some(items) = members.get(list).and_then(Value::as_array) else {
            continue;
        };
        let items = items.iter().map(|item| {
            let mut item = item.clone();
            let id = item.get("reference").and_then(Value::as_str);
            let id = id.and_then(|literal| literal.strip_prefix('#'));
            let address = id.map(|id| Value::String(format!("{CONTAINED}{id}")));
            if let (Some(address), Value::Object(reference)) = (address, &mut item) {
                reference.insert(String::from("reference"), address);
            }
            item
        });
        let items = Value::Array(items.collect());
        members.insert(String::from(list), items);
    }
    resource
}

/// Returns `resource` with the time that `other`, the same one, states.
fn timed(resource: &Value, other: Option<&Value>) -> Value {
    let mut resource = resource.clone();
    let is_time = |name: &str| name.trim_start_matches('_').starts_with("effective");
    if let (Value::Object(members), Some(Value::Object(other))) = (&mut resource, other) {
        members.retain(|name, _| !is_time(name));
        for (name, time) in other {
            if is_time(name) {
                members.insert(name.to_owned(), time.clone());
            }
        }
    }
    resource
}
