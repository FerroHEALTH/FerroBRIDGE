// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status and the time that a laboratory report of HL7 Europe, or its document,
//! states twice.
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
use crate::engine::kept::settled::alike;
use crate::engine::kept::settled::member;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::results::is_one_time;
use crate::operations::error::OperationError;
use crate::operations::subjects::name_of;

/// The element of a result that states its time.
const TIME_OF_A_RESULT: &str = "Observation.effective";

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
    if times.iter().flatten().all(|time| is_one_time(time, stated)) {
        return None;
    }
    let shared = shared(&times).map(str::to_owned);
    restate(entries, report, shared).then(|| not_stored("DiagnosticReport.effective"))
}

/// Tells the time of each of `results` that is no moment, such as the period of a
/// collection, when the event has the one that the report or the panel at `holder`
/// states.
pub(super) fn periods(entries: &[Entry], holder: usize, results: &[usize]) -> Vec<Warning> {
    let stated = |at: usize| member(&entries.get(at)?.1, "effective");
    let Some((_, held)) = stated(holder) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|&at| stated(at))
        .filter(|&(name, time)| name != TIME && !alike(time, held))
        .map(|_| not_stored(TIME_OF_A_RESULT))
        .collect()
}

/// Gives the panel at `panel` the time of its `members`, which stand in its event, and
/// tells the time it states.
///
/// A panel with a value has the time of that value, as an organism does, so members of
/// another one have no place beside it.
///
/// # Errors
///
/// Returns [`EngineError::TimeOfAnother`] for a member that states no time beside one
/// that states another time than the panel, and [`EngineError::TimesDiffer`] for a
/// member that would get the time of another one or of the panel.
pub(super) fn panel(
    entries: &mut [Entry],
    panel: usize,
    members: &[usize],
) -> Result<Option<Warning>, EngineError> {
    let stated = text(entries, panel, TIME);
    let times: Vec<Option<&str>> = members.iter().map(|&at| text(entries, at, TIME)).collect();
    let is_the_same = |time: &str| stated.is_some_and(|stated| is_one_time(time, stated));
    let is_another = |time: Option<&str>| time.is_some_and(|time| !is_the_same(time));
    let Some(other) = times.iter().copied().position(is_another) else {
        return Ok(None);
    };
    let has = |name: &str| {
        entries
            .get(panel)
            .is_some_and(|(_, panel)| member(panel, name).is_some())
    };
    let (has_a_value, told) = (has("value"), has("effective"));
    if let Some(shared) = shared(&times).filter(|_| !has_a_value) {
        let shared = Some(shared.to_owned());
        let given = restate(entries, panel, shared);
        return Ok((given && told).then(|| not_stored(TIME_OF_A_RESULT)));
    }
    let name = |place: usize| {
        members
            .get(place)
            .map_or_else(String::new, |&at| name_of(entries, at))
    };
    Err(match times.iter().position(Option::is_none) {
        Some(untimed) => EngineError::TimeOfAnother {
            result: name(untimed),
        },
        None => EngineError::TimesDiffer {
            result: name(other),
            other: name_of(entries, panel),
        },
    })
}

/// Returns the one time that each of `times` is.
fn shared<'a>(times: &[Option<&'a str>]) -> Option<&'a str> {
    let first = times.first().copied().flatten()?;
    times
        .iter()
        .all(|time| time.is_some_and(|time| is_one_time(time, first)))
        .then_some(first)
}

/// Gives the entry at `at` the moment `time`, or none, in place of the one it states.
/// Returns whether it has one then.
fn restate(entries: &mut [Entry], at: usize, time: Option<String>) -> bool {
    let Some((_, resource)) = entries.get_mut(at) else {
        return false;
    };
    let held = member(resource, "effective").map(|(name, _)| name.to_owned());
    let Value::Object(members) = resource else {
        return false;
    };
    if let Some(held) = held {
        members.remove(&held);
    }
    let Some(time) = time else {
        return false;
    };
    members.insert(String::from(TIME), Value::String(time));
    true
}

/// Tells that the record does not hold the element at `path`.
fn not_stored(path: &str) -> Warning {
    Warning::new(Loss::NotStored, Location::default().with_fhir(path))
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
