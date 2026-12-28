// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status and the time that a laboratory document of HL7 Europe states twice.
//!
//! "The status of the laboratory report is recorded in the
//! `DiagnosticReport.status`", and the guide pairs each status with one of the
//! `Composition` (Laboratory Report 2.1.0, Managing statuses,
//! <https://hl7.eu/fhir/laboratory/status-mgmt.html>). The record has one status and
//! one time for the document, its report and the results in the event of that report.
//! No specification governs what a reader does with two that contradict each other:
//! our own design.

use fhir_types::codec::Value;

use crate::engine::bundle::Entry;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::operations::error::OperationError;
use crate::operations::subjects::name_of;

/// The member that states a status.
const STATUS: &str = "status";

/// The member that states a time.
const TIME: &str = "effectiveDateTime";

/// Gives the report at `report` the time of `results`, those that stand in its
/// event, and tells the time it states.
///
/// The time of a result is the one its value is of, and it wins from the time of the
/// report, as OBX-14 of an HL7 v2 message does. Results of several times leave the
/// report without one: the run refuses them, since one would get the time of another.
pub(super) fn time(entries: &mut [Entry], report: usize, results: &[usize]) -> Option<Warning> {
    let stated = text(entries, report, TIME)?;
    let times: Vec<Option<&str>> = results.iter().map(|&at| text(entries, at, TIME)).collect();
    if times.iter().flatten().all(|time| *time == stated) {
        return None;
    }
    let first = times.first().copied().flatten();
    let shared = first
        .filter(|_| times.iter().all(|time| *time == first))
        .map(str::to_owned);
    let (_, resource) = entries.get_mut(report)?;
    let Value::Object(ref mut members) = *resource else {
        return None;
    };
    members.remove(TIME);
    members.insert(String::from(TIME), Value::String(shared?));
    Some(Warning::new(
        Loss::NotStored,
        Location::default().with_fhir("DiagnosticReport.effective"),
    ))
}

/// Gives the `Composition` at `at` the status the record holds, and tells the other
/// one when the guide does not pair the two.
///
/// It is the status of the report, or that of the document where it claims less.
///
/// # Errors
///
/// Returns [`OperationError::SeveralReports`] when `reports` have several statuses.
pub(super) fn status(
    entries: &mut [Entry],
    reports: &[usize],
    at: usize,
) -> Result<Option<Warning>, OperationError> {
    let mut statuses: Vec<&str> = reports
        .iter()
        .filter_map(|&report| text(entries, report, STATUS))
        .collect();
    statuses.dedup();
    let report = match *statuses.as_slice() {
        [] => return Ok(None),
        [status] => status.to_owned(),
        _ => {
            return Err(OperationError::SeveralReports {
                reports: reports.iter().map(|&at| name_of(entries, at)).collect(),
            });
        }
    };
    let Some(document) = text(entries, at, STATUS).map(str::to_owned) else {
        return Ok(None);
    };
    let contradict = !are_a_pair(&report, &document);
    let lost = if claims(&report) <= claims(&document) {
        if let Some((_, Value::Object(members))) = entries.get_mut(at) {
            members.insert(String::from(STATUS), Value::String(report));
        }
        "Composition.status"
    } else {
        "DiagnosticReport.status"
    };
    let location = Location::default().with_fhir(lost);
    Ok(contradict.then(|| Warning::new(Loss::Contradicted, location)))
}

/// Holds the report at `report`, which a run maps, to the status of the document it stands in,
/// the first of `entries` (R4 `bdl-11`).
///
/// The record has one place for both. A document that claims less gives the report its
/// status, so a withdrawn or an early document is never stored as a final report. The answer
/// tells of the one that the record does not hold.
///
/// # Errors
///
/// The errors of [`status`].
pub(super) fn with_the_document(
    entries: &mut [Entry],
    report: usize,
) -> Result<Option<Warning>, OperationError> {
    const DOCUMENT: usize = 0;
    if text(entries, DOCUMENT, "resourceType") != Some("Composition") {
        return Ok(None);
    }
    let told = status(entries, &[report], DOCUMENT)?;
    let is_overruled = told
        .as_ref()
        .is_some_and(|warning| warning.location().fhir() == Some("DiagnosticReport.status"));
    if is_overruled
        && let Some(document) = text(entries, DOCUMENT, STATUS).map(str::to_owned)
        && let Some((_, Value::Object(members))) = entries.get_mut(report)
    {
        members.insert(String::from(STATUS), Value::String(document));
    }
    Ok(told)
}

/// How much `status`, one of a report or of a `Composition`, claims about the
/// results.
fn claims(status: &str) -> usize {
    match status {
        "entered-in-error" => 0,
        "cancelled" => 1,
        "registered" => 2,
        "unknown" => 3,
        "partial" | "preliminary" => 4,
        // A changed report that reads as a first one hides that an earlier one was wrong.
        "amended" | "corrected" | "appended" => 5,
        _ => 6,
    }
}

/// Whether the guide pairs the status `report` with the status `document`, for R4.
fn are_a_pair(report: &str, document: &str) -> bool {
    match report {
        "registered" | "partial" | "preliminary" => document == "preliminary",
        "amended" | "corrected" | "appended" => document == "amended",
        "final" | "cancelled" => document == "final",
        "entered-in-error" => document == "entered-in-error",
        "unknown" => document != "entered-in-error",
        _ => true,
    }
}

/// Returns the string that the entry at `at` holds under `name`.
fn text<'a>(entries: &'a [Entry], at: usize, name: &str) -> Option<&'a str> {
    entries.get(at)?.1.get(name)?.as_str()
}
