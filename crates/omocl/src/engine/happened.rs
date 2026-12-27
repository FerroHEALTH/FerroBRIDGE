// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a value says something that happened to the person of the record.
//!
//! The CDM holds "Clinical Events that happened to the Person" (CDM v5.4,
//! `OBSERVATION_PERIOD`), and THEMIS has a drug record made only for "actions
//! that suggest the drug was administered to the patient"
//! (<https://ohdsi.github.io/Themis/multiple_drug_admin_actions.html>). No CDM
//! column says whose entry a row is, that a value summarises a period, or that
//! an action was not performed, so such a value writes no row and is counted by
//! its reason. A laboratory result that is not verified, still to come or taken
//! back is no finding either, nor is one that does not say which it is, and no
//! column says so. OMOCL is silent on all four: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the OMOCL engine reads openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use jiff::Span;
use jiff::Timestamp;
use jiff::ZonedDateTime;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use openehr_mapping_core::subject;
use openehr_mapping_core::subject::NoSubject;
use openehr_mapping_core::subject::Subject;
use openehr_rm::v1_2::model;
use serde_json::Value;

/// The identifier of the openEHR terminology.
const OPENEHR: &str = "openehr";

/// The identifier of the codes an archetype defines itself.
const LOCAL: &str = "local";

/// The archetype of a laboratory report.
const REPORT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";

/// The archetype of one laboratory result.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The code of a laboratory result that is final.
const FINAL: &str = "at0018";

/// Returns why a value below `nodes`, itself among them, writes no row; `None`
/// when it says something that happened to the person.
pub(crate) fn left_out<'a>(
    nodes: impl Iterator<Item = &'a Value>,
    zone: &TimeZone,
) -> Option<&'static str> {
    nodes
        .filter_map(|node| Some((node.get("_type")?.as_str()?, node)))
        .find_map(|(class, node)| {
            another(class, node).or_else(|| match class {
                "ACTION" => unperformed(node),
                "CLUSTER" => unfinished(node),
                "OBSERVATION" => taken_back(node),
                "INTERVAL_EVENT" => summary(node, zone),
                _ => None,
            })
        })
}

/// Returns the reason an entry that is not about the patient writes no row.
fn another(class: &str, entry: &Value) -> Option<&'static str> {
    if !model::is_a(class, subject::ENTRY) {
        return None;
    }
    match subject::of_entry(entry) {
        Ok(Subject::Patient) => None,
        Ok(Subject::Another) => Some("the entry is about someone other than the patient"),
        Err(NoSubject) => Some("the entry does not say whom it is about"),
    }
}

/// Returns the reason an `ACTION` in its state writes no row.
///
/// The states are those of the instruction state machine (openEHR RM 1.1.0 ehr,
/// "The Standard Instruction State Machine").
fn unperformed(action: &Value) -> Option<&'static str> {
    match code_of(OPENEHR, action.pointer("/ism_transition/current_state")) {
        // active and completed
        Some("245" | "532") => None,
        // initial, planned, postponed, cancelled and scheduled
        Some("524" | "526" | "527" | "528" | "529") => Some("the action was not performed"),
        // NOTE: suspended and aborted record that a begun action stopped, and no new event; the CDM
        // has no status for it, and THEMIS makes no record of it.
        Some("530" | "531") => Some("the action records a stop"),
        // expired: "the action may have completed, been cancelled, or never occurred"
        Some("533") => Some("nobody says the action was performed"),
        _ => Some("the state of the action is not known"),
    }
}

/// Returns the reason a value of a laboratory report that was taken back writes no
/// row, whatever the status of the result itself is.
// NOTE: openEHR CKM, laboratory_test_result.v1 at0073: the status "of the laboratory test result
// as a whole".
fn taken_back(observation: &Value) -> Option<&'static str> {
    if !is_of(observation, REPORT) {
        return None;
    }
    let events = observation.pointer("/data/events")?.as_array()?;
    events
        .iter()
        .filter_map(|event| event.pointer("/data/items")?.as_array())
        .flatten()
        .filter(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some("at0073"))
        .any(|status| code_of(LOCAL, status.get("value")) == Some("at0116"))
        .then_some("the laboratory report was entered in error")
}

/// Returns the reason a laboratory result writes no row: each of its statuses has
/// to say that it is finished, since the row reads as final.
///
/// The FHIR route takes the same statuses (`final`, `amended`, `corrected`).
// NOTE: openEHR CKM, laboratory_test_analyte.v1 at0005: Partial "may be incomplete or unverified",
// and Final, Corrected and Amended are "complete and verified by an authorised person".
fn unfinished(cluster: &Value) -> Option<&'static str> {
    if !is_of(cluster, ANALYTE) {
        return None;
    }
    let mut statuses = cluster
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| is_status(item))
        .peekable();
    if statuses.peek().is_none() {
        return Some("the laboratory result states no status");
    }
    statuses.find_map(|status| match code_of(LOCAL, status.get("value")) {
        Some(FINAL | "at0019" | "at0020" | "at0021") => None,
        Some("at0015") => Some("the laboratory result is still to come"),
        Some("at0016" | "at0017") => Some("the laboratory result is not final"),
        Some("at0022") => Some("the laboratory result was entered in error"),
        Some("at0023") => Some("the laboratory test was cancelled"),
        _ => Some("the status of the laboratory result is not known"),
    })
}

/// Whether `element`, in a node of the archetype `parent`, says that a laboratory
/// result is final, which the row of the result says by being there.
pub(crate) fn is_final(parent: Option<&str>, element: &Value) -> bool {
    parent.is_some_and(|parent| parent.starts_with(ANALYTE))
        && is_status(element)
        && code_of(LOCAL, element.get("value")) == Some(FINAL)
}

/// Whether `item` of a laboratory result is its status.
fn is_status(item: &Value) -> bool {
    item.get("archetype_node_id").and_then(Value::as_str) == Some("at0005")
}

/// Whether `node` is of `archetype`, or of one that specialises it by name.
fn is_of(node: &Value, archetype: &str) -> bool {
    let id = node.get("archetype_node_id").and_then(Value::as_str);
    id.is_some_and(|id| id.starts_with(archetype))
}

/// Returns the reason an `INTERVAL_EVENT` of its function writes no row.
fn summary(event: &Value, zone: &TimeZone) -> Option<&'static str> {
    if occurred(event) {
        return (!within_a_day(event, zone))
            .then_some("a minimum, maximum or mode of an interval that spans several days");
    }
    match code_of(OPENEHR, event.get("math_function")) {
        // NOTE: openEHR RM 1.1.0 data structures, INTERVAL_EVENT.math_function: "Default value
        // 640|actual|", a value as it was measured.
        None | Some("640") => None,
        _ => Some("the value summarises an interval"),
    }
}

/// Returns `true` when `event` holds a value that did occur in its interval, at
/// a time it does not say: a minimum (145), a maximum (144) or a mode (267).
///
/// A mean, a median, a total, a change or a variation is computed from the
/// measured values, so no moment had it.
pub(crate) fn occurred(event: &Value) -> bool {
    event.get("_type").and_then(Value::as_str) == Some("INTERVAL_EVENT")
        && matches!(
            code_of(OPENEHR, event.get("math_function")),
            Some("144" | "145" | "267")
        )
}

/// Returns whether the interval of `event` lies in one day of `zone`.
///
/// `EVENT.time` is the end of an interval event (openEHR RM 1.1.0 data
/// structures, "Interval Events"), and `width` its length.
fn within_a_day(event: &Value, zone: &TimeZone) -> bool {
    let text = |pointer: &str| event.pointer(pointer).and_then(Value::as_str);
    let interval = || -> Option<(ZonedDateTime, ZonedDateTime)> {
        let end = at(text("/time/value")?, zone)?;
        let width: Span = text("/width/value")?.parse().ok()?;
        Some((end.checked_sub(width).ok()?, end))
    };
    interval().is_some_and(|(start, end)| start.date() == end.date())
}

/// Returns the instant `text` names, read in `zone` when it has no offset.
fn at(text: &str, zone: &TimeZone) -> Option<ZonedDateTime> {
    if let Ok(instant) = text.parse::<Timestamp>() {
        return Some(instant.to_zoned_datetime(zone.clone()));
    }
    // NOTE: a text that is no date and time legitimately names no instant here, and the column
    // that reads it refuses the record.
    text.parse::<DateTime>()
        .ok()?
        .to_zoned_datetime(zone.clone())
        .ok()
}

/// Returns the code of a `DV_CODED_TEXT` of `terminology`.
fn code_of<'a>(terminology: &str, coded: Option<&'a Value>) -> Option<&'a str> {
    let code = coded?.get("defining_code")?;
    let named = code.pointer("/terminology_id/value")?.as_str()?;
    (named == terminology).then(|| code.get("code_string")?.as_str())?
}

#[cfg(test)]
mod tests {
    use jiff::tz::{Offset, TimeZone};
    use serde_json::{Value, json};

    use super::left_out;

    /// A term `code` of `terminology`.
    fn term(terminology: &str, code: &str) -> Value {
        json!({"defining_code": {"terminology_id": {"value": terminology}, "code_string": code}})
    }

    /// Why a value below `node` writes no row, two hours east of UTC.
    fn why(node: &Value) -> Option<&'static str> {
        let zone = TimeZone::fixed(Offset::constant(2));
        left_out(std::iter::once(node), &zone)
    }

    #[test]
    fn a_relationship_of_self_is_the_patient() {
        let related = |relationship: Value| {
            json!({"_type": "OBSERVATION",
                   "subject": {"_type": "PARTY_RELATED", "relationship": relationship}})
        };
        assert_eq!(None, why(&related(term("openehr", "0"))));
        for other in [term("openehr", "3"), term("local", "0"), json!({})] {
            assert!(why(&related(other.clone())).is_some(), "{other}");
        }
    }

    #[test]
    fn a_result_that_is_not_final_is_no_finding() {
        let result = |status: Value| {
            json!({"_type": "CLUSTER",
                   "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                   "items": [{"_type": "ELEMENT", "archetype_node_id": "at0005", "value": status}]})
        };
        for open in ["at0015", "at0016", "at0017", "at0022", "at0023"] {
            assert!(why(&result(term("local", open))).is_some(), "{open}");
        }
        for last in ["at0018", "at0019", "at0020", "at0021"] {
            assert_eq!(None, why(&result(term("local", last))), "{last}");
        }
        let own = json!({"_type": "DV_TEXT", "value": "Authorised"});
        for unknown in [own, term("synthetic", "at0018"), term("local", "at0099")] {
            assert!(why(&result(unknown.clone())).is_some(), "{unknown}");
        }
    }

    #[test]
    fn every_status_of_a_result_has_to_say_that_it_is_finished() {
        let result = |codes: &[&str]| {
            let statuses: Vec<Value> = codes
                .iter()
                .map(|code| {
                    json!({"_type": "ELEMENT", "archetype_node_id": "at0005",
                           "value": term("local", code)})
                })
                .collect();
            json!({"_type": "CLUSTER",
                   "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                   "items": statuses})
        };
        assert!(why(&result(&[])).is_some(), "none is stated");
        assert_eq!(None, why(&result(&["at0018", "at0019"])));
        assert!(why(&result(&["at0018", "at0022"])).is_some());
    }

    #[test]
    fn a_report_entered_in_error_takes_its_results_with_it() {
        let report = |archetype: &str, status: &str| {
            json!({"_type": "OBSERVATION", "archetype_node_id": archetype,
                   "subject": {"_type": "PARTY_SELF"},
                   "data": {"events": [{"data": {"items": [
                       {"_type": "ELEMENT", "archetype_node_id": "at0073",
                        "value": term("local", status)}]}}]}})
        };
        let laboratory = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";
        assert!(why(&report(laboratory, "at0116")).is_some());
        for status in ["at0037", "at0038", "at0040", "at0115"] {
            assert_eq!(None, why(&report(laboratory, status)), "{status}");
        }
        let other = "openEHR-EHR-OBSERVATION.synthetic.v1";
        assert_eq!(None, why(&report(other, "at0116")), "another archetype");
    }

    #[test]
    fn an_extreme_counts_only_when_its_interval_lies_in_one_day() {
        let event = |function: &str, time: &str, width: &str| {
            json!({"_type": "INTERVAL_EVENT", "math_function": term("openehr", function),
                   "time": {"value": time}, "width": {"value": width}})
        };
        for function in ["144", "145", "267"] {
            assert_eq!(
                None,
                why(&event(function, "2026-10-02T16:00:00+02:00", "PT8H"))
            );
            // 22:30Z is 00:30 of the next day there, so the interval spans two days.
            assert!(why(&event(function, "2026-10-02T22:30:00Z", "PT1H")).is_some());
            assert!(why(&event(function, "2026-10-02T16:00:00", "PT24H")).is_some());
            assert!(why(&event(function, "2026-10-02T16:00:00", "unknown")).is_some());
        }
        for function in ["146", "147", "148", "149", "268", "521", "522"] {
            assert!(why(&event(function, "2026-10-02T16:00:00", "PT1H")).is_some());
        }
        assert_eq!(None, why(&event("640", "2026-10-02T16:00:00", "PT48H")));
    }
}
