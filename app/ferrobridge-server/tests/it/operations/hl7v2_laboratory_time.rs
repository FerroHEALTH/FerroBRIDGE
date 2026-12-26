// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The time of a laboratory report that came in over HL7 v2, in the record and
//! read back as FHIR through the shipped set (#3272): a time nobody states is
//! never taken for one, and a timed collection keeps its start and its end.
//!
//! Every number and result is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};

use super::hl7v2_laboratory::{bundle, nodes, quantity, result, stored};
use super::hl7v2_laboratory_out::answered;

/// The name of an event whose time nobody states.
const NOT_STATED: &str = "Time of measurement not stated";

/// The latest a report without a time can be of.
const LATEST: &str = "2026-09-30T11:45:00+02:00";

/// The Bundle of a report of one result, with `time` in place of its own.
fn report(time: Value) -> Value {
    let glucose = json!({"valueQuantity": quantity(5.4, "mmol/L")});
    let mut bundle = bundle(&[result("2339-0", "Glucose", glucose)], json!({}), &[]);
    let report = &mut bundle["entry"][0]["resource"];
    if let (Some(report), Value::Object(time)) = (report.as_object_mut(), time) {
        report.remove("effectiveDateTime");
        report.extend(time);
    }
    bundle
}

/// The composition of `bundle`, the report it is read back as and its one result.
fn there_and_back(bundle: &Value) -> Result<(Value, Value, Value), Box<dyn Error>> {
    let composition = stored(bundle)?;
    let read = answered(&composition)?;
    let of = |kind: &str| {
        read.iter()
            .find(|resource| resource["resourceType"] == kind)
            .cloned()
    };
    let report = of("DiagnosticReport").ok_or("the report")?;
    let result = of("Observation").ok_or("the result")?;
    Ok((composition, report, result))
}

#[test]
fn a_time_nobody_states_is_said_to_be_so_in_the_record_and_over_fhir() -> Result<(), Box<dyn Error>>
{
    let absent = json!({"extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"}]});
    let (composition, read, result) = there_and_back(&report(json!({
        "_effectiveDateTime": absent,
        "extension": [{
            "url": "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-time-not-stated",
            "valueDateTime": LATEST}]})))?;
    let history = &composition["content"][0]["data"];
    let event = &history["events"][0];
    assert_eq!(NOT_STATED, event["name"]["value"], "{event}");
    for (what, time) in [
        ("the event", &event["time"]),
        ("the history", &history["origin"]),
        ("the composition", &composition["context"]["start_time"]),
    ] {
        assert_eq!(LATEST, time["value"], "{what} has the one time");
    }
    for (node, name) in [
        (event, "/time"),
        (history, "/origin"),
        (&composition, "/context/start_time"),
    ] {
        let audit = &node["feeder_audit"]["feeder_system_audit"];
        assert_ne!(
            LATEST, audit["time"]["value"],
            "the bridge handled the message at another time: {audit}"
        );
        assert!(audit["time"]["value"].is_string(), "{audit}");
        let filled = audit["other_details"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["name"]["value"] == name)
            .ok_or("what the time was filled with")?;
        assert_eq!(LATEST, filled["value"]["value"], "{audit}");
    }
    assert_eq!(
        None,
        Stated::start_in(&composition),
        "nobody stated the start"
    );
    let stated = Stated::of(&composition);
    for time in [
        "/content/0/data/events/0/time",
        "/content/0/data/origin",
        "/context/start_time",
    ] {
        assert!(composition.pointer(time).is_some(), "{time}: {composition}");
        assert_eq!(None, stated.value().pointer(time), "nobody stated {time}");
    }
    let mut comments = Vec::new();
    nodes(event, "at0101", &mut comments);
    let [comment] = comments.as_slice() else {
        return Err(format!("{} comments, not one", comments.len()).into());
    };
    let said = comment["value"]["value"].as_str().ok_or("a text")?;
    assert!(said.contains("did not state"), "{said}");
    assert_eq!(None, read.get("effectiveDateTime"), "{read}");
    assert_eq!(absent, read["_effectiveDateTime"], "{read}");
    assert_eq!(None, result.get("effectiveDateTime"), "{result}");
    assert_eq!(absent, result["_effectiveDateTime"], "{result}");
    Ok(())
}

#[test]
fn a_report_with_neither_a_time_nor_the_extension_is_refused() -> Result<(), Box<dyn Error>> {
    let absent = json!({"_effectiveDateTime": {"extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"}]}});
    for time in [json!({}), absent] {
        let Err(refused) = stored(&report(time.clone())) else {
            return Err(format!("stored with {time}").into());
        };
        let refused = refused.to_string();
        assert!(
            refused.contains("DiagnosticReport.effective[x]"),
            "{refused}"
        );
    }
    Ok(())
}

#[test]
fn a_time_the_sender_states_is_no_other_and_has_no_remark() -> Result<(), Box<dyn Error>> {
    let taken = "2026-09-30T08:15:00+02:00";
    let (composition, read, result) = there_and_back(&report(json!({"effectiveDateTime": taken})))?;
    let history = &composition["content"][0]["data"];
    let event = &history["events"][0];
    assert_eq!(taken, event["time"]["value"], "{event}");
    assert_eq!(taken, history["origin"]["value"], "{history}");
    assert_eq!(
        Some(&json!(taken)),
        Stated::of(&composition)
            .value()
            .pointer("/content/0/data/events/0/time/value"),
        "the sender stated it"
    );
    assert_ne!(NOT_STATED, event["name"]["value"], "{event}");
    let mut comments = Vec::new();
    nodes(event, "at0101", &mut comments);
    assert!(comments.is_empty(), "{comments:?}");
    assert_eq!(taken, read["effectiveDateTime"], "{read}");
    assert_eq!(taken, result["effectiveDateTime"], "{result}");
    assert_eq!(None, result.get("_effectiveDateTime"), "{result}");
    assert_eq!(None, read.get("_effectiveDateTime"), "{read}");
    Ok(())
}

/// The extension says something only of a report that states no time.
#[test]
fn a_stated_time_stands_beside_the_extension_of_one_that_is_not() -> Result<(), Box<dyn Error>> {
    let taken = "2026-09-30T08:15:00+02:00";
    let (composition, read, _) = there_and_back(&report(json!({
        "effectiveDateTime": taken,
        "extension": [{
            "url": "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-time-not-stated",
            "valueDateTime": LATEST}]})))?;
    let event = &composition["content"][0]["data"]["events"][0];
    assert_ne!(NOT_STATED, event["name"]["value"], "{event}");
    assert!(!event.to_string().contains("did not state"), "{event}");
    assert_eq!(
        Some(&json!(taken)),
        Stated::of(&composition)
            .value()
            .pointer("/content/0/data/events/0/time/value"),
        "the sender stated it: {event}"
    );
    assert_eq!(taken, read["effectiveDateTime"], "{read}");
    assert_eq!(None, read.get("_effectiveDateTime"), "{read}");
    Ok(())
}

#[test]
fn a_timed_collection_keeps_its_start_and_its_end() -> Result<(), Box<dyn Error>> {
    let (start, end) = ("2026-09-29T08:00:00+02:00", "2026-09-30T08:00:00+02:00");
    let period = json!({"start": start, "end": end});
    let (composition, read, result) = there_and_back(&report(json!({"effectivePeriod": period})))?;
    let history = &composition["content"][0]["data"];
    let event = &history["events"][0];
    assert_eq!("INTERVAL_EVENT", event["_type"], "{event}");
    assert_eq!(end, event["time"]["value"], "{event}");
    assert_eq!(
        start, history["origin"]["value"],
        "a search finds its start"
    );
    assert_eq!(period, read["effectivePeriod"], "{read}");
    assert_eq!(end, result["effectiveDateTime"], "{result}");
    Ok(())
}
