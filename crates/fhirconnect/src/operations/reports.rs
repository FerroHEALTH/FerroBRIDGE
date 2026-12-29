// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The one report of a received laboratory document of HL7 Europe, with every
//! result its sections name.
//!
//! "A Laboratory Report is always represented by one and only one
//! `DiagnosticReport`", and the report names the `Composition`, the design of R5
//! that the guide takes over ahead (HL7 Europe Laboratory Report 2.1.0, Design
//! choices, <https://hl7.eu/fhir/laboratory/design-choice.html>). So the report
//! is named by a section, by the extension the guide keeps for R4, or by its own
//! reference to the `Composition`, and [`join`] lists it in a section for the
//! mapping to find.
//!
//! The guide has its author record the results in the sections and in the report
//! alike. One that a section names and the report does not is listed in the
//! report too, and one that is still in no report is told. No specification governs what
//! a reader does with documents that differ in it: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::engine::bundle::Entry;
use crate::engine::bundle::resolve;
use crate::engine::kept::settled::member;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::engine::traverse::error::EngineError;
use crate::engine::unlinked::Unlinked;
use crate::operations::consistent;
use crate::operations::error::OperationError;
use crate::operations::subjects::name_of;

/// The profile of the report of such a document.
pub(super) const LAB_REPORT: &str =
    "http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab";

/// The profile of the `Composition` of such a document.
pub(super) const COMPOSITION: &str =
    "http://hl7.eu/fhir/laboratory/StructureDefinition/Composition-eu-lab";

/// The extension of the `Composition` that names the report.
const REPORT_OF: &str =
    "http://hl7.eu/fhir/extensions/StructureDefinition/composition-diagnosticReportReference";

/// The extension of the report that names the `Composition`.
const COMPOSITION_OF: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.composition";

/// The type of a report.
const REPORT: &str = "DiagnosticReport";

/// The type of a result.
const RESULT: &str = "Observation";

/// Lists the one report of the document in a section of the `Composition` at
/// `at`, and in the report each result that only a section names.
///
/// What was sent keeps its place, since both are added behind it. The answer
/// tells each result of the document that no linked report has then, each report that
/// is not linked, and the status and the time that the record does not hold
/// ([`consistent`]). A section that names a report `entries` do not hold gets nothing
/// added, since what is missing can belong to that one, and the run tells it.
///
/// # Errors
///
/// Returns [`OperationError::NoReport`] when no report is linked to the
/// `Composition`, [`OperationError::SeveralReports`] when one is that differs from
/// those the sections name, several are and no section names them, or their statuses
/// differ, and
/// [`OperationError::ReportNotHeld`] when the extension names one that `entries`
/// do not hold, and the errors of [`times`].
pub(super) fn join(entries: &mut [Entry], at: usize) -> Result<Vec<Warning>, OperationError> {
    let Some((address, composition)) = entries.get(at) else {
        return Ok(Vec::new());
    };
    let mut listed = Vec::new();
    in_sections(composition, &mut listed);
    let listed: Vec<Listed> = listed
        .into_iter()
        .filter_map(|reference| {
            let literal = literal(reference)?;
            Some(Listed {
                literal: String::from(literal),
                names_a_report: names_a_report(reference, literal),
                at: one(entries, address.as_deref(), literal),
            })
        })
        .collect();
    let in_a_section = of_type(entries, &listed, REPORT);
    if listed
        .iter()
        .any(|one| one.at.is_none() && one.names_a_report)
    {
        if in_a_section.is_empty() {
            return Ok(Vec::new());
        }
        let held = with_members(entries, &results_of(entries, &in_a_section));
        let mut told = unlinked(entries, &in_a_section, &held);
        told.extend(consistent::status(entries, &in_a_section, at)?);
        told.extend(times(entries, &in_a_section, &[])?);
        return Ok(told);
    }
    let mut linked = BTreeSet::new();
    for literal in extensions(composition, REPORT_OF) {
        let report = one(entries, address.as_deref(), literal)
            .filter(|&at| is(entries, at, REPORT))
            .ok_or_else(|| OperationError::ReportNotHeld {
                reference: String::from(literal),
            })?;
        linked.insert(report);
    }
    linked.extend((0..entries.len()).filter(|&report| names_the_composition(entries, report, at)));
    let others = linked.iter().any(|report| !in_a_section.contains(report));
    linked.extend(&in_a_section);
    let reports: Vec<usize> = linked.into_iter().collect();
    if others && reports.len() > 1 {
        return Err(OperationError::SeveralReports {
            reports: reports.iter().map(|&at| name_of(entries, at)).collect(),
        });
    }
    if reports.is_empty() {
        // The run names the entry that the Bundle does not hold, which says more.
        if listed.iter().any(|one| one.at.is_none()) {
            return Ok(Vec::new());
        }
        return Err(OperationError::NoReport);
    }
    let results = of_type(entries, &listed, RESULT);
    let mut held = with_members(entries, &results_of(entries, &reports));
    // Nothing says which of several reports a result belongs to that none of them lists.
    let added = match *reports.as_slice() {
        [_] => {
            let others: Vec<usize> = (0..entries.len())
                .filter(|at| is(entries, *at, REPORT) && !reports.contains(at))
                .collect();
            let of_others = with_members(entries, &results_of(entries, &others));
            unlisted(entries, &results, (&held, &of_others))
        }
        _ => Vec::new(),
    };
    held.extend(with_members(entries, &added));
    let mut told = unlinked(entries, &reports, &held);
    told.extend(consistent::status(entries, &reports, at)?);
    told.extend(times(entries, &reports, &added)?);
    let added: Vec<Value> = added
        .iter()
        .filter_map(|&result| listed.iter().find(|one| one.at == Some(result)))
        .map(|one| reference_to(&one.literal))
        .collect();
    if let [report] = *reports.as_slice() {
        let name = reference_to(&name_of(entries, report));
        if let Some((_, resource)) = entries.get_mut(report) {
            append(resource, "result", added);
        }
        if in_a_section.is_empty()
            && let Some((_, composition)) = entries.get_mut(at)
        {
            list_in_a_section(composition, name);
        }
    }
    Ok(told)
}

/// One reference of a section.
struct Listed {
    /// The reference as it was sent.
    literal: String,
    /// Whether it says itself that it names a report.
    names_a_report: bool,
    /// The place of the one entry it names.
    at: Option<usize>,
}

/// Collects each reference that a section of `holder` lists, at any depth.
fn in_sections<'a>(holder: &'a Value, found: &mut Vec<&'a Value>) {
    for section in items(holder, "section") {
        found.extend(items(section, "entry"));
        in_sections(section, found);
    }
}

/// Returns the list `resource` holds under `name`.
fn items<'a>(resource: &'a Value, name: &str) -> &'a [Value] {
    resource
        .get(name)
        .and_then(Value::as_array)
        .unwrap_or_default()
}

/// Returns the literal reference of the `Reference` `held`.
fn literal(held: &Value) -> Option<&str> {
    held.get("reference").and_then(Value::as_str)
}

/// Whether `reference`, whose literal is `literal`, says that it names a report:
/// by its `type`, or by the type in its address.
fn names_a_report(reference: &Value, literal: &str) -> bool {
    let address = literal.split("/_history/").next().unwrap_or(literal);
    reference.get("type").and_then(Value::as_str) == Some(REPORT)
        || address.rsplit('/').nth(1) == Some(REPORT)
}

/// Returns the reference in each extension `url` of `resource`.
fn extensions<'a>(resource: &'a Value, url: &str) -> Vec<&'a str> {
    items(resource, "extension")
        .iter()
        .filter(|extension| extension.get("url").and_then(Value::as_str) == Some(url))
        .filter_map(|extension| literal(extension.get("valueReference")?))
        .collect()
}

/// Whether the entry at `at` is a report that names the `Composition` at
/// `composition`.
fn names_the_composition(entries: &[Entry], at: usize, composition: usize) -> bool {
    is(entries, at, REPORT)
        && entries.get(at).is_some_and(|(address, resource)| {
            extensions(resource, COMPOSITION_OF)
                .into_iter()
                .any(|literal| one(entries, address.as_deref(), literal) == Some(composition))
        })
}

/// Returns the place of the one entry that `literal`, written in the entry at
/// `address`, names.
fn one(entries: &[Entry], address: Option<&str>, literal: &str) -> Option<usize> {
    match *resolve(entries, address, literal).as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// Whether the entry at `at` is a resource of the type `kind`.
fn is(entries: &[Entry], at: usize, kind: &str) -> bool {
    entries
        .get(at)
        .and_then(|(_, resource)| resource.get("resourceType"))
        .and_then(Value::as_str)
        == Some(kind)
}

/// Whether the result at `at` has members: such a panel is an event of its own, with
/// its own time.
fn is_a_panel(entries: &[Entry], at: usize) -> bool {
    entries
        .get(at)
        .is_some_and(|(_, result)| !items(result, "hasMember").is_empty())
}

/// Returns each entry of the type `kind` that `listed` names, once.
fn of_type(entries: &[Entry], listed: &[Listed], kind: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for at in listed.iter().filter_map(|one| one.at) {
        if is(entries, at, kind) && !found.contains(&at) {
            found.push(at);
        }
    }
    found
}

/// Returns each entry that the list `name` of the one at `at` names.
fn listed_in(entries: &[Entry], at: usize, name: &str) -> Vec<usize> {
    let Some((address, resource)) = entries.get(at) else {
        return Vec::new();
    };
    items(resource, name)
        .iter()
        .filter_map(|held| one(entries, address.as_deref(), literal(held)?))
        .collect()
}

/// Returns each entry that one of `reports` lists as its result.
fn results_of(entries: &[Entry], reports: &[usize]) -> Vec<usize> {
    reports
        .iter()
        .flat_map(|&report| listed_in(entries, report, "result"))
        .collect()
}

/// Tells each report that is none of `reports`, and each result that is not in `held`,
/// what these hold.
fn unlinked(entries: &[Entry], reports: &[usize], held: &BTreeSet<usize>) -> Vec<Warning> {
    let mut told = Vec::new();
    for at in 0..entries.len() {
        let name = name_of(entries, at);
        let (entry, kind) = if is(entries, at, REPORT) && !reports.contains(&at) {
            (Unlinked::Report { name }, REPORT)
        } else if is(entries, at, RESULT) && !held.contains(&at) {
            (Unlinked::Result { name }, RESULT)
        } else {
            continue;
        };
        told.push(Warning::new(
            Loss::Unlinked(entry),
            Location::default().with_fhir(kind),
        ));
    }
    told
}

/// Gives each of `reports` the time of the results in its own event, `added` among
/// them, and each panel that of its members, and tells each time that the record does
/// not hold ([`consistent::time`], [`consistent::panel`]).
///
/// The run checks the panels of a report that states no time.
///
/// # Errors
///
/// Returns [`OperationError::Mapping`] for a member of a panel that would get the time
/// of another result.
pub(super) fn times(
    entries: &mut [Entry],
    reports: &[usize],
    added: &[usize],
) -> Result<Vec<Warning>, OperationError> {
    let mut told = Vec::new();
    match each_time(entries, reports, added, &mut told) {
        Ok(()) => Ok(told),
        Err(source) => Err(OperationError::Mapping {
            source: Box::new(source),
            warnings: told,
        }),
    }
}

/// Does what [`times`] does, and adds what is told to `told`.
///
/// # Errors
///
/// Returns the errors of [`consistent::panel`].
pub(super) fn each_time(
    entries: &mut [Entry],
    reports: &[usize],
    added: &[usize],
    told: &mut Vec<Warning>,
) -> Result<(), EngineError> {
    for &report in reports {
        let (panels, in_its_event): (Vec<usize>, Vec<usize>) = listed_in(entries, report, "result")
            .into_iter()
            .chain(added.iter().copied())
            .filter(|&at| is(entries, at, RESULT))
            .partition(|&at| is_a_panel(entries, at));
        told.extend(consistent::time(entries, report, &in_its_event));
        told.extend(consistent::periods(entries, report, &in_its_event));
        let states_a_time = entries
            .get(report)
            .is_some_and(|(_, report)| member(report, "effective").is_some());
        for panel in panels.into_iter().filter(|_| states_a_time) {
            let members = listed_in(entries, panel, "hasMember");
            told.extend(consistent::panel(entries, panel, &members)?);
            told.extend(consistent::periods(entries, panel, &members));
        }
    }
    Ok(())
}

/// Returns `results` with the members of each, at any depth.
fn with_members(entries: &[Entry], results: &[usize]) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let mut open = results.to_vec();
    while let Some(at) = open.pop() {
        if found.insert(at) {
            open.extend(listed_in(entries, at, "hasMember"));
        }
    }
    found
}

/// Returns each of `results` that `held` does not hold, a member of another one
/// of them by that one alone.
///
/// One that is in `of_others`, or has a member there, belongs to a report that is not
/// linked, and never comes under the status and the conclusion of this one.
fn unlisted(
    entries: &[Entry],
    results: &[usize],
    (held, of_others): (&BTreeSet<usize>, &BTreeSet<usize>),
) -> Vec<usize> {
    let missing: Vec<usize> = results
        .iter()
        .copied()
        .filter(|at| !held.contains(at))
        .filter(|&at| with_members(entries, &[at]).is_disjoint(of_others))
        .collect();
    let is_a_member = |at: usize| {
        missing
            .iter()
            .any(|&panel| panel != at && with_members(entries, &[panel]).contains(&at))
    };
    let mut added: Vec<usize> = missing
        .iter()
        .copied()
        .filter(|&at| !is_a_member(at))
        .collect();
    // Panels that are each other's member are in none of them, and are lost for no reader.
    for &at in &missing {
        if !with_members(entries, &added).contains(&at) {
            added.push(at);
        }
    }
    added
}

/// Returns a `Reference` to `literal`.
fn reference_to(literal: &str) -> Value {
    let mut reference = Object::new();
    reference.insert(
        String::from("reference"),
        Value::String(String::from(literal)),
    );
    Value::Object(reference)
}

/// Adds `values` behind the list `resource` holds under `name`.
fn append(resource: &mut Value, name: &str, values: Vec<Value>) {
    let Value::Object(ref mut members) = *resource else {
        return;
    };
    if values.is_empty() {
        return;
    }
    let mut held = items(&Value::Object(members.clone()), name).to_vec();
    held.extend(values);
    members.insert(String::from(name), Value::Array(held));
}

/// Lists `report` behind the entries of the first section of `composition`, or in
/// a section of its own when it has none.
fn list_in_a_section(composition: &mut Value, report: Value) {
    let mut sections = items(composition, "section").to_vec();
    if sections.is_empty() {
        sections.push(Value::Object(Object::new()));
    }
    if let Some(first) = sections.first_mut() {
        append(first, "entry", vec![report]);
    }
    if let Value::Object(ref mut members) = *composition {
        members.insert(String::from("section"), Value::Array(sections));
    }
}
