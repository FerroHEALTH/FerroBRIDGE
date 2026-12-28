// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results of a report that the composition would hold as good ones.
//!
//! An archetype such as the one of an electrocardiogram holds the values of a
//! report in one event, with one time and no status of each value. A result that
//! was withdrawn, that is of another time than its report, or that nobody verified
//! while a person concluded the report, would read back as a value like the others.
//! [`unfit`] names each one. A result whose status the composition holds, as a
//! laboratory result does, stands for itself and is never named. No specification
//! governs this: our own design.

use fhir_types::codec::Value;

use super::contained;
use super::local;
use super::paths_of;
use super::settled::agree;
use super::settled::member;
use super::turned::Turned;
use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;

/// The resource whose results share one event.
const REPORT: &str = "DiagnosticReport";

/// The start of the path of what a person concluded in a report, in words or in codes.
const CONCLUSION: &str = "DiagnosticReport.conclusion";

/// The element that says whether a result stands.
const STATUS: &str = "Observation.status";

/// The statuses of a report that takes its results back (R4 diagnostic-report-status).
const TAKEN_BACK: [&str; 2] = ["cancelled", "entered-in-error"];

/// The statuses of a result that a person verified (R4 observation-status).
const VERIFIED: [&str; 3] = ["final", "amended", "corrected"];

/// The status of a result that nobody verified yet.
const PRELIMINARY: &str = "preliminary";

/// Returns the element that makes each such result unfit for the event of its report.
///
/// It asks of `document`, the resource the run mapped, and of each entry of the
/// Bundle the run reached: `entry` answers it, with its place, for a literal
/// reference. `arrived` is what the composition holds and `reads` what a mapping
/// read, which a status its mapping always gives back is among.
#[must_use]
pub fn unfit<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    (arrived, reads): (&[Arrival], &[Location]),
) -> Vec<Turned> {
    let mut reports: Vec<(Option<&str>, &Value)> = vec![(None, document)];
    for literal in arrived.iter().filter_map(Arrival::reference) {
        if reports.iter().all(|(held, _)| *held != Some(literal))
            && let Some((_, resource)) = entry(literal)
        {
            reports.push((Some(literal), resource));
        }
    }
    let mut found = Vec::new();
    for (reference, report) in reports {
        if text(report, "resourceType") != Some(REPORT) {
            continue;
        }
        let concluded = paths_of(arrived, reference)
            .iter()
            .any(|path| path.starts_with(CONCLUSION));
        let results = report.get("result").and_then(Value::as_array);
        for literal in results
            .into_iter()
            .flatten()
            .filter_map(|result| text(result, "reference"))
        {
            let held = paths_of(arrived, Some(literal));
            if held.is_empty() || held.contains(&STATUS) {
                continue;
            }
            let (place, result) = match entry(literal) {
                Some((place, result)) => (Some(place), result),
                None => match contained(report)
                    .iter()
                    .find(|one| local(one).as_deref() == Some(literal))
                {
                    Some(result) => (None, result),
                    None => continue,
                },
            };
            if let Some(path) = against(result, report, concluded && !gives_back(result, reads)) {
                let one = Turned::new(place, path);
                if !found.contains(&one) {
                    found.push(one);
                }
            }
        }
    }
    found
}

/// Returns the element that speaks against storing `result` as a value of `report`.
///
/// `verified_alone` says that the values of the report are read as verified ones. A
/// result that states no time has the one of its report.
fn against(result: &Value, report: &Value, verified_alone: bool) -> Option<String> {
    if text(report, "status").is_some_and(|status| TAKEN_BACK.contains(&status)) {
        return Some(format!("{REPORT}.status"));
    }
    let stands = text(result, "status").is_none_or(|status| {
        VERIFIED.contains(&status) || status == PRELIMINARY && !verified_alone
    });
    if !stands {
        return Some(String::from(STATUS));
    }
    (member(result, "effective").is_some() && !agree(result, report, "effective"))
        .then(|| String::from("Observation.effective"))
}

/// Whether a mapping read the status of `result`, so that the composition reads back
/// with it.
fn gives_back(result: &Value, reads: &[Location]) -> bool {
    let Some(id) = text(result, "id") else {
        return false;
    };
    let named = format!("Observation/{id}");
    reads
        .iter()
        .any(|read| read.fhir() == Some(STATUS) && read.resource() == Some(named.as_str()))
}

/// Returns the string `resource` holds under `name`.
fn text<'a>(resource: &'a Value, name: &str) -> Option<&'a str> {
    resource.get(name).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::against;

    fn read(text: &str) -> Value {
        serde_json::from_str(text).expect("the resource should be JSON")
    }

    /// What speaks against a result of `status` at `time` in a report of 08:30.
    fn says(status: &str, time: &str, verified_alone: bool) -> Option<String> {
        let report = read(
            r#"{"resourceType":"DiagnosticReport","status":"final",
                "effectiveDateTime":"2026-11-20T08:30:00Z"}"#,
        );
        let result = read(&format!(
            r#"{{"resourceType":"Observation","status":"{status}",{time}
                "valueQuantity":{{"value":520,"unit":"ms"}}}}"#
        ));
        against(&result, &report, verified_alone)
    }

    #[test]
    fn a_result_that_does_not_stand_is_named_by_its_status() {
        for status in ["registered", "cancelled", "entered-in-error", "unknown"] {
            for verified_alone in [true, false] {
                assert_eq!(
                    says(status, "", verified_alone).as_deref(),
                    Some("Observation.status"),
                    "{status}"
                );
            }
        }
        for status in ["final", "amended", "corrected"] {
            assert_eq!(says(status, "", true), None, "{status}");
        }
    }

    #[test]
    fn an_early_result_stands_until_a_person_concluded_the_report() {
        assert_eq!(says("preliminary", "", false), None);
        assert_eq!(
            says("preliminary", "", true).as_deref(),
            Some("Observation.status")
        );
    }

    #[test]
    fn a_result_of_another_time_is_named_by_its_time() {
        for (time, named) in [
            (r#""effectiveDateTime":"2026-11-20T08:30:00Z","#, None),
            (r#""effectiveDateTime":"2026-11-20T09:30:00+01:00","#, None),
            (
                r#""effectiveDateTime":"2026-11-20T09:30:00Z","#,
                Some("Observation.effective"),
            ),
            (
                r#""effectivePeriod":{"start":"2026-11-20T08:30:00Z"},"#,
                Some("Observation.effective"),
            ),
        ] {
            assert_eq!(says("final", time, true).as_deref(), named, "{time}");
        }
    }

    #[test]
    fn no_result_of_a_report_that_was_taken_back_stands() {
        for status in ["cancelled", "entered-in-error"] {
            let report = read(&format!(
                r#"{{"resourceType":"DiagnosticReport","status":"{status}"}}"#
            ));
            let result = read(r#"{"resourceType":"Observation","status":"final"}"#);
            assert_eq!(
                against(&result, &report, false).as_deref(),
                Some("DiagnosticReport.status"),
                "{status}"
            );
        }
    }
}
