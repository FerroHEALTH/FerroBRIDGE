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
//! back is no finding either, nor is one of which neither the result nor its test
//! says which it is, and no column says so. OMOCL is silent on all four: our own design.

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

/// Why a result of a report that was entered in error writes no row.
const REPORT_IN_ERROR: &str = "the laboratory report was entered in error";

/// Why a result of a test that was cancelled writes no row.
const TEST_CANCELLED: &str = "the laboratory test was cancelled";

/// Returns why a value below `nodes`, itself among them, writes no row; `None`
/// when it says something that happened to the person.
pub(crate) fn left_out<'a>(
    nodes: impl Iterator<Item = &'a Value>,
    zone: &TimeZone,
) -> Option<&'static str> {
    let nodes: Vec<&Value> = nodes.collect();
    nodes
        .iter()
        .filter_map(|node| Some((node.get("_type")?.as_str()?, *node)))
        .find_map(|(class, node)| {
            another(class, node).or_else(|| match class {
                "ACTION" => unperformed(node),
                "CLUSTER" => unfinished(node, &nodes),
                "OBSERVATION" => taken_back(node).or_else(|| cancelled(&nodes)),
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
        .flat_map(|event| stated(event.pointer("/data/items"), "at0073"))
        .any(|status| code_of(LOCAL, Some(status)) == Some("at0116"))
        .then_some(REPORT_IN_ERROR)
}

/// Returns the reason a value below `nodes` writes no row when the test of its event was
/// cancelled, whatever the status of the result itself is.
// NOTE: openEHR CKM, laboratory_test_result.v1 at0073, at0074: a test that was cancelled gave no
// result, so a result that says it is final contradicts it.
fn cancelled(nodes: &[&Value]) -> Option<&'static str> {
    of_its_test(nodes)
        .any(|status| code_of(LOCAL, Some(status)) == Some("at0074"))
        .then_some(TEST_CANCELLED)
}

/// What one status says of a laboratory result.
enum Stage {
    /// It is complete and verified.
    Finished,
    /// It is no finding, and why.
    Open(&'static str),
    /// Nothing the archetype knows: words, or a code of another terminology.
    Unknown,
}

/// Returns the reason a laboratory result in `cluster`, which stands below `nodes`,
/// writes no row: the row reads as final, so a status has to say so.
///
/// Its own status counts, and that of its test where it states none; a test that was
/// [`cancelled`] is asked before. Several can
/// stand beside each other: one finished status is enough, one that is open
/// decides against it, and words decide nothing. The FHIR route takes the same
/// statuses (`final`, `amended`, `corrected`).
// NOTE: openEHR CKM, laboratory_test_analyte.v1 at0005 and laboratory_test_result.v1 at0073: each
// may stand several times, and the latter is "the status of the laboratory test result as a whole".
fn unfinished(cluster: &Value, nodes: &[&Value]) -> Option<&'static str> {
    if !is_of(cluster, ANALYTE) {
        return None;
    }
    let mut own = stated(cluster.get("items"), "at0005").peekable();
    if own.peek().is_some() {
        return open(own.map(of_the_result));
    }
    let mut whole = of_its_test(nodes).peekable();
    if whole.peek().is_none() {
        return Some("the laboratory result states no status");
    }
    open(whole.map(of_the_test))
}

/// Returns why the statuses `stages` of one result do not say that it is finished.
fn open(stages: impl Iterator<Item = Stage>) -> Option<&'static str> {
    let mut finished = false;
    for stage in stages {
        match stage {
            Stage::Finished => finished = true,
            Stage::Open(why) => return Some(why),
            Stage::Unknown => {}
        }
    }
    (!finished).then_some("the status of the laboratory result is not known")
}

/// Returns what `status` of a laboratory result itself says of it.
fn of_the_result(status: &Value) -> Stage {
    match code_of(LOCAL, Some(status)) {
        Some(FINAL | "at0019" | "at0020" | "at0021") => Stage::Finished,
        Some("at0015") => Stage::Open("the laboratory result is still to come"),
        Some("at0016" | "at0017") => Stage::Open("the laboratory result is not final"),
        Some("at0022") => Stage::Open("the laboratory result was entered in error"),
        Some("at0023") => Stage::Open(TEST_CANCELLED),
        _ => Stage::Unknown,
    }
}

/// Returns what `status` of a laboratory test as a whole says of each result that
/// states none itself.
fn of_the_test(status: &Value) -> Stage {
    match code_of(LOCAL, Some(status)) {
        // final, amended, corrected and appended
        Some("at0038" | "at0040" | "at0115" | "at0119") => Stage::Finished,
        Some("at0107") => Stage::Open("the laboratory result is still to come"),
        Some("at0037" | "at0120") => Stage::Open("the laboratory result is not final"),
        Some("at0074") => Stage::Open(TEST_CANCELLED),
        Some("at0116") => Stage::Open(REPORT_IN_ERROR),
        _ => Stage::Unknown,
    }
}

/// Returns the statuses of the laboratory test the result below `nodes` is of, in
/// the event it stands in.
fn of_its_test<'a>(nodes: &[&'a Value]) -> impl Iterator<Item = &'a Value> {
    let class =
        |node: &Value, class: &str| node.get("_type").and_then(Value::as_str) == Some(class);
    let event = nodes
        .iter()
        .skip_while(|node| !is_of(node, REPORT))
        .find(|node| class(node, "POINT_EVENT") || class(node, "INTERVAL_EVENT"));
    stated(
        event.and_then(|event| event.pointer("/data/items")),
        "at0073",
    )
}

/// Returns the value of each element `code` of `items` that has one.
fn stated<'a>(items: Option<&'a Value>, code: &'static str) -> impl Iterator<Item = &'a Value> {
    items
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |item| has_code(item, code))
        .filter_map(|item| item.get("value"))
}

/// Whether `element`, in a node of the archetype `parent`, says that a laboratory
/// result is final, which the row of the result says by being there.
pub(crate) fn is_final(parent: Option<&str>, element: &Value) -> bool {
    parent.is_some_and(|parent| parent.starts_with(ANALYTE))
        && has_code(element, "at0005")
        && code_of(LOCAL, element.get("value")) == Some(FINAL)
}

/// Whether `item` is the element `code` of its archetype.
fn has_code(item: &Value, code: &str) -> bool {
    item.get("archetype_node_id").and_then(Value::as_str) == Some(code)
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

    /// Why a result with the statuses `own`, of a test with the statuses `whole`,
    /// writes no row.
    fn result_of(own: &[Value], whole: &[Value]) -> Option<&'static str> {
        let elements = |node: &str, values: &[Value]| -> Vec<Value> {
            let element = |value: &Value| json!({"_type": "ELEMENT", "archetype_node_id": node, "value": value});
            values.iter().map(element).collect()
        };
        let result = json!({"_type": "CLUSTER",
            "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            "items": elements("at0005", own)});
        let event = json!({"_type": "POINT_EVENT", "data": {"items": elements("at0073", whole)}});
        let test = json!({"_type": "OBSERVATION", "subject": {"_type": "PARTY_SELF"},
            "archetype_node_id": "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
            "data": {"events": [event]}});
        let zone = TimeZone::fixed(Offset::constant(2));
        left_out([&test, &event, &result].into_iter(), &zone)
    }

    #[test]
    fn of_several_statuses_one_says_it_is_finished_and_none_that_it_is_open() {
        let own = |code| term("local", code);
        let words = json!({"_type": "DV_TEXT", "value": "Authorised"});
        assert_eq!(None, result_of(&[own("at0018"), own("at0019")], &[]));
        assert_eq!(None, result_of(&[own("at0018"), words.clone()], &[]));
        assert_eq!(None, result_of(&[words.clone(), own("at0018")], &[]));
        for open in ["at0015", "at0016", "at0017", "at0022", "at0023"] {
            assert!(
                result_of(&[own("at0018"), own(open)], &[]).is_some(),
                "{open}"
            );
        }
        assert!(result_of(&[words.clone(), words], &[]).is_some());
    }

    #[test]
    fn a_result_without_a_status_takes_that_of_its_test() {
        let of = |code| term("local", code);
        assert!(result_of(&[], &[]).is_some(), "neither states one");
        for last in ["at0038", "at0040", "at0115", "at0119"] {
            assert_eq!(None, result_of(&[], &[of(last)]), "{last}");
        }
        for open in ["at0107", "at0037", "at0120", "at0074", "at0116"] {
            assert!(result_of(&[], &[of(open)]).is_some(), "{open}");
            assert!(
                result_of(&[], &[of("at0038"), of(open)]).is_some(),
                "{open}"
            );
        }
        let words = json!({"_type": "DV_TEXT", "value": "Authorised"});
        assert!(result_of(&[], std::slice::from_ref(&words)).is_some());
        assert!(
            result_of(&[words], &[of("at0038")]).is_some(),
            "its own counts"
        );
        assert!(result_of(&[of("at0016")], &[of("at0038")]).is_some());
        assert_eq!(None, result_of(&[of("at0018")], &[of("at0037")]));
        assert!(
            result_of(&[of("at0018")], &[of("at0074")]).is_some(),
            "a cancelled test has no result"
        );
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
