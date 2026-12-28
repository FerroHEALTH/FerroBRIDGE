// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which report a received laboratory document of HL7 Europe is stored with
//! (#3628), over the example documents of Laboratory Report 2.1.0.
//!
//! "A Laboratory Report is always represented by one and only one
//! `DiagnosticReport`", and "only resources directly or indirectly - referred from
//! the composition can be included" is the rule the guide sets aside
//! (<https://hl7.eu/fhir/laboratory/design-choice.html>): a section names the
//! report, an extension of the `Composition` does, or the report names the
//! `Composition`.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::unlinked::Unlinked;
use fhirconnect::operations::error::OperationError;
use serde_json::{Value, json};

use super::laboratory::{Mapped, PROJECT, events_of, example, listing_its_report, map_in};

/// Five results in one panel, whose report names the `Composition`.
const HEPATITIS: &str = "Bundle-BundleHepatitisPanel.json";

/// Two results in two sections, whose report names the `Composition`.
const CHEMISTRY: &str = "Bundle-SimpleChemistryResultReport.json";

/// A blood group that the section names and the report does not list; the
/// `Composition` names the report in its extension.
const BLOOD_GROUP: &str = "Bundle-BundleLabResultReportPOC.json";

/// The code of the blood group.
const GROUP_A: &str = "112144000";

/// The extension of the `Composition` that names the report.
const REPORT_OF: &str =
    "http://hl7.eu/fhir/extensions/StructureDefinition/composition-diagnosticReportReference";

/// The address of what a case adds.
const ADDED: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e001";

/// Maps the document `bundle`.
fn document(bundle: &Value) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    map_in(PROJECT, PROJECT, (bundle, "Composition"))
}

/// The error the document `bundle` is refused with, and its words.
fn refused(bundle: &Value) -> Result<(OperationError, String), Box<dyn Error>> {
    let error = document(bundle)?.err().ok_or("the document is refused")?;
    let told = ferrohealth_server::run::chain(&error);
    Ok((error, told))
}

/// The entry of the first resource of the type `kind`.
fn entry<'a>(bundle: &'a mut Value, kind: &str) -> Result<&'a mut Value, Box<dyn Error>> {
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == kind)
        .ok_or_else(|| format!("the document holds a {kind}").into())
}

/// Adds a copy of the first resource of the type `kind` at [`ADDED`], and returns the
/// address of the first.
fn doubled(bundle: &mut Value, kind: &str) -> Result<String, Box<dyn Error>> {
    let mut copy = entry(bundle, kind)?.clone();
    let first = copy["fullUrl"].as_str().ok_or("the address")?.to_owned();
    copy["fullUrl"] = json!(ADDED);
    copy["resource"]["id"] = json!("synthetic-second");
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .push(copy);
    Ok(first)
}

/// Adds `resource` to `bundle` at the address `url`.
fn add(bundle: &mut Value, url: &str, resource: &Value) -> Result<(), Box<dyn Error>> {
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .push(json!({"fullUrl": url, "resource": resource}));
    Ok(())
}

/// The results and the reports `mapped` tells as not in the record, by their addresses.
fn unlinked(mapped: &Mapped) -> (Vec<&str>, Vec<&str>) {
    let (mut results, mut reports) = (Vec::new(), Vec::new());
    for warning in &mapped.warnings {
        match *warning.loss() {
            Loss::Unlinked(Unlinked::Result { ref name }) => results.push(name.as_str()),
            Loss::Unlinked(Unlinked::Report { ref name }) => reports.push(name.as_str()),
            _ => {}
        }
    }
    (results, reports)
}

/// Whether the content of `mapped` holds the quantity `value`.
fn holds(mapped: &Mapped, value: usize) -> bool {
    mapped.composition["content"]
        .to_string()
        .contains(&format!("\"magnitude\":{value}"))
}

#[test]
fn a_document_that_no_report_belongs_to_is_refused_for_that() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(HEPATITIS)?;
    entry(&mut bundle, "DiagnosticReport")?["resource"]
        .as_object_mut()
        .ok_or("the report")?
        .remove("extension");
    let (error, told) = refused(&bundle)?;
    assert!(matches!(error, OperationError::NoReport), "{told}");
    assert_eq!(error.issue_type(), "not-found");
    assert!(
        told.contains("no DiagnosticReport is linked to the Composition"),
        "{told}"
    );
    Ok(())
}

#[test]
fn two_reports_that_name_one_composition_are_refused_by_name() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(HEPATITIS)?;
    let first = doubled(&mut bundle, "DiagnosticReport")?;
    let (error, told) = refused(&bundle)?;
    let OperationError::SeveralReports { ref reports } = error else {
        return Err(told.into());
    };
    assert_eq!(reports, &[first.clone(), String::from(ADDED)]);
    assert!(told.contains(&first) && told.contains(ADDED), "{told}");
    Ok(())
}

#[test]
fn a_section_and_another_report_that_contradict_each_other_are_refused()
-> Result<(), Box<dyn Error>> {
    let mut bundle = listing_its_report(example(HEPATITIS)?)?;
    assert!(document(&bundle)?.is_ok(), "one report, named twice");
    let first = doubled(&mut bundle, "DiagnosticReport")?;
    let (error, told) = refused(&bundle)?;
    assert!(
        matches!(error, OperationError::SeveralReports { ref reports } if *reports == [first, String::from(ADDED)]),
        "{told}"
    );
    Ok(())
}

#[test]
fn an_extension_that_names_no_report_of_the_document_is_refused() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(BLOOD_GROUP)?;
    let result = entry(&mut bundle, "Observation")?["fullUrl"].clone();
    for named in [json!(ADDED), result] {
        entry(&mut bundle, "Composition")?["resource"]["extension"] =
            json!([{"url": REPORT_OF, "valueReference": {"reference": named}}]);
        let (error, told) = refused(&bundle)?;
        assert!(
            matches!(error, OperationError::ReportNotHeld { ref reference } if *reference == named),
            "{told}"
        );
    }
    Ok(())
}

#[test]
fn a_result_that_no_section_and_no_report_names_is_told() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(CHEMISTRY)?;
    let whole = document(&bundle)??;
    assert_eq!(
        (vec![], vec![]),
        unlinked(&whole),
        "every result is in the report"
    );
    doubled(&mut bundle, "Observation")?;
    let mapped = document(&bundle)??;
    assert_eq!((vec![ADDED], vec![]), unlinked(&mapped));
    Ok(())
}

/// The chemistry with a second report that nothing links to the `Composition` and that
/// lists the sodium in place of the first one, and the address of the sodium.
fn sodium_of_another_report() -> Result<(Value, String), Box<dyn Error>> {
    let mut bundle = example(CHEMISTRY)?;
    let mut other = entry(&mut bundle, "DiagnosticReport")?["resource"].clone();
    let sodium = other["result"][1]["reference"]
        .as_str()
        .ok_or("the second result")?
        .to_owned();
    entry(&mut bundle, "DiagnosticReport")?["resource"]["result"]
        .as_array_mut()
        .ok_or("the results")?
        .truncate(1);
    other["id"] = json!("synthetic-second");
    other["result"] = json!([{"reference": sodium}]);
    other
        .as_object_mut()
        .ok_or("the report")?
        .remove("extension");
    add(&mut bundle, ADDED, &other)?;
    Ok((bundle, sodium))
}

// The sodium would come under the status, the conclusion and the specimen of a report that
// does not list it.
#[test]
fn a_result_of_a_report_that_is_not_linked_is_never_stored_under_the_linked_one()
-> Result<(), Box<dyn Error>> {
    let (bundle, sodium) = sodium_of_another_report()?;
    let mapped = document(&bundle)??;
    assert!(holds(&mapped, 310), "the urea of the linked report");
    assert!(!holds(&mapped, 156), "the sodium of the other one");
    assert_eq!((vec![sodium.as_str()], vec![ADDED]), unlinked(&mapped));
    let told: Vec<String> = mapped.warnings.iter().map(ToString::to_string).collect();
    assert!(
        told.iter()
            .any(|told| told.contains("no report that is linked to the Composition lists it")),
        "{told:?}"
    );
    Ok(())
}

#[test]
fn a_panel_with_a_member_of_a_report_that_is_not_linked_is_told() -> Result<(), Box<dyn Error>> {
    let (mut bundle, sodium) = sodium_of_another_report()?;
    let panel = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e002";
    add(
        &mut bundle,
        panel,
        &json!({"resourceType": "Observation", "id": "synthetic-panel", "status": "final",
            "code": {"text": "Synthetic panel"}, "hasMember": [{"reference": sodium}]}),
    )?;
    entry(&mut bundle, "Composition")?["resource"]["section"] =
        json!([{"entry": [{"reference": panel}]}]);
    let mapped = document(&bundle)??;
    assert!(!holds(&mapped, 156), "the sodium of the other report");
    assert_eq!(
        (vec![sodium.as_str(), panel], vec![ADDED]),
        unlinked(&mapped)
    );
    Ok(())
}

#[test]
fn a_report_that_is_not_linked_and_lists_nothing_is_told() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(CHEMISTRY)?;
    add(
        &mut bundle,
        ADDED,
        &json!({"resourceType": "DiagnosticReport", "id": "synthetic-second", "status": "final",
            "code": {"text": "Synthetic report"}, "conclusion": "A synthetic conclusion."}),
    )?;
    let mapped = document(&bundle)??;
    assert_eq!((vec![], vec![ADDED]), unlinked(&mapped));
    Ok(())
}

#[test]
fn a_document_is_stored_as_its_report_alone_is() -> Result<(), Box<dyn Error>> {
    for (name, analytes) in [
        (HEPATITIS, vec![0, 5]),
        (CHEMISTRY, vec![2]),
        (
            "Bundle-IT-CDA2FHIR-17e2cad1-c3e3-4901-adb1-c35a0b82b883.json",
            vec![1],
        ),
    ] {
        let stored = document(&example(name)?)??.composition;
        let events = events_of(&stored);
        assert_eq!(
            analytes,
            events.iter().map(|event| event.1).collect::<Vec<_>>(),
            "{name}: {events:?}"
        );
        let alone = super::laboratory::map_report(&example(name)?)??.composition;
        assert_eq!(events_of(&alone), events, "{name}");
    }
    Ok(())
}

// NOTE: the author of a document records the results "consistently" in the report and in the
// sections (design-choice.html); this report lists none.
#[test]
fn a_result_that_only_a_section_names_is_stored() -> Result<(), Box<dyn Error>> {
    let stored = document(&example(BLOOD_GROUP)?)??.composition;
    let events = events_of(&stored);
    assert_eq!(
        vec![1],
        events.iter().map(|event| event.1).collect::<Vec<_>>(),
        "{events:?}"
    );
    assert!(stored["content"].to_string().contains(GROUP_A), "{stored}");
    Ok(())
}

#[test]
fn a_result_of_the_sections_is_stored_once_beside_those_of_the_report() -> Result<(), Box<dyn Error>>
{
    // The report leaves out the second of its two results, and the sections name both.
    let mut bundle = example(CHEMISTRY)?;
    let results = entry(&mut bundle, "DiagnosticReport")?["resource"]["result"]
        .as_array_mut()
        .ok_or("the results")?;
    assert_eq!(results.len(), 2, "{results:?}");
    results.pop();
    let mapped = document(&bundle)??;
    let whole = document(&example(CHEMISTRY)?)??;
    assert_eq!(
        events_of(&whole.composition),
        events_of(&mapped.composition)
    );
    for value in ["\"magnitude\":310", "\"magnitude\":156"] {
        let held = mapped.composition["content"].to_string();
        assert_eq!(1, held.matches(value).count(), "{value}: {held}");
    }
    Ok(())
}

#[test]
fn a_member_that_a_section_names_beside_its_panel_is_stored_once() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(HEPATITIS)?;
    let report = &mut entry(&mut bundle, "DiagnosticReport")?["resource"];
    let panel = report["result"][0].clone();
    report.as_object_mut().ok_or("the report")?.remove("result");
    let member = entry(&mut bundle, "Observation")?["resource"]["hasMember"][0].clone();
    entry(&mut bundle, "Composition")?["resource"]["section"][0]["entry"] = json!([member, panel]);
    let stored = document(&bundle)??.composition;
    let analytes: Vec<usize> = events_of(&stored).iter().map(|event| event.1).collect();
    assert_eq!(vec![0, 5], analytes, "the member stands in its panel alone");
    Ok(())
}

/// The status the composition `stored` holds for the report.
fn status_of(stored: &Value) -> Option<&str> {
    stored
        .pointer("/context/other_context/items")?
        .as_array()?
        .iter()
        .find(|item| item["archetype_node_id"] == "at0005")?
        .pointer("/value/defining_code/code_string")?
        .as_str()
}

/// The path of each status that `mapped` tells as contradicted.
fn contradicted(mapped: &Mapped) -> Vec<&str> {
    mapped
        .warnings
        .iter()
        .filter(|warning| matches!(warning.loss(), Loss::Contradicted))
        .filter_map(|warning| warning.location().fhir())
        .collect()
}

// NOTE: Laboratory Report 2.1.0, status-mgmt.html: "the status of the laboratory report is recorded
// in the DiagnosticReport.status", with a table of the pairs. Of two that are no pair the weaker stands.
#[test]
fn the_record_never_claims_more_than_the_report_or_its_document() -> Result<(), Box<dyn Error>> {
    let told_document = vec!["Composition.status"];
    let told_report = vec!["DiagnosticReport.status"];
    for (report, composition, held, told) in [
        ("registered", "final", "registered", &told_document),
        ("partial", "final", "partial", &told_document),
        ("corrected", "final", "corrected", &told_document),
        ("final", "preliminary", "preliminary", &told_report),
        ("final", "amended", "amended", &told_report),
        ("amended", "final", "amended", &told_document),
        ("corrected", "amended", "corrected", &Vec::new()),
        (
            "final",
            "entered-in-error",
            "entered-in-error",
            &told_report,
        ),
        ("registered", "preliminary", "registered", &Vec::new()),
        ("partial", "preliminary", "partial", &Vec::new()),
        ("appended", "amended", "appended", &Vec::new()),
        ("cancelled", "final", "cancelled", &Vec::new()),
        ("unknown", "final", "unknown", &Vec::new()),
        ("final", "final", "final", &Vec::new()),
    ] {
        let mut bundle = example(CHEMISTRY)?;
        entry(&mut bundle, "DiagnosticReport")?["resource"]["status"] = json!(report);
        entry(&mut bundle, "Composition")?["resource"]["status"] = json!(composition);
        let mapped = document(&bundle)?.map_err(|error| {
            format!(
                "{report}, {composition}: {}",
                ferrohealth_server::run::chain(&error)
            )
        })?;
        assert_eq!(
            Some(held),
            status_of(&mapped.composition),
            "{report}, {composition}"
        );
        assert_eq!(told, &contradicted(&mapped), "{report}, {composition}");
    }
    Ok(())
}

// The run skips the report that the Bundle does not hold and stores the other one.
#[test]
fn a_report_beside_one_that_the_document_does_not_hold_keeps_its_status()
-> Result<(), Box<dyn Error>> {
    let mut bundle = example(CHEMISTRY)?;
    let held = entry(&mut bundle, "DiagnosticReport")?["fullUrl"].clone();
    entry(&mut bundle, "Composition")?["resource"]["section"] = json!([{"entry": [
        {"reference": held},
        {"reference": "http://example.org/fhir/DiagnosticReport/9"}
    ]}]);
    let mapped = document(&bundle)??;
    assert_eq!(Some("registered"), status_of(&mapped.composition));
    assert_eq!(vec!["Composition.status"], contradicted(&mapped));
    Ok(())
}

#[test]
fn two_reports_of_one_document_with_two_statuses_are_refused() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(HEPATITIS)?;
    let first = doubled(&mut bundle, "DiagnosticReport")?;
    entry(&mut bundle, "DiagnosticReport")?["resource"]["status"] = json!("registered");
    entry(&mut bundle, "Composition")?["resource"]["section"] =
        json!([{"entry": [{"reference": first}, {"reference": ADDED}]}]);
    let (error, told) = refused(&bundle)?;
    assert!(
        matches!(error, OperationError::SeveralReports { .. }),
        "{told}"
    );
    Ok(())
}

/// The time of the first event of `stored`.
fn time_of(stored: &Value) -> Option<&str> {
    stored
        .pointer("/content/0/data/events/0/time/value")
        .and_then(Value::as_str)
}

// The report states 19 April and its one result 9 March, and the value is of March.
#[test]
fn a_result_keeps_its_own_time_beside_that_of_its_report() -> Result<(), Box<dyn Error>> {
    let mapped = document(&example(BLOOD_GROUP)?)??;
    assert_eq!(
        Some("2023-03-09T13:35:00+01:00"),
        time_of(&mapped.composition)
    );
    assert!(
        mapped
            .warnings
            .iter()
            .any(|warning| warning.location().fhir() == Some("DiagnosticReport.effective")),
        "the time of the report is told: {:?}",
        mapped.warnings
    );
    Ok(())
}

#[test]
fn the_results_of_two_reports_each_keep_their_own_time() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(BLOOD_GROUP)?;
    let other = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e002";
    let held = entry(&mut bundle, "Observation")?.clone();
    entry(&mut bundle, "DiagnosticReport")?["resource"]["result"] =
        json!([{"reference": held["fullUrl"]}]);
    let mut result = held["resource"].clone();
    result["id"] = json!("synthetic-second");
    result["effectiveDateTime"] = json!("2023-03-10T08:00:00+01:00");
    add(&mut bundle, other, &result)?;
    let mut second = entry(&mut bundle, "DiagnosticReport")?.clone();
    second["resource"]["id"] = json!("synthetic-second");
    second["resource"]["result"] = json!([{"reference": other}]);
    add(&mut bundle, ADDED, &second["resource"])?;
    entry(&mut bundle, "Composition")?["resource"]["section"] =
        json!([{"entry": [{"reference": second["fullUrl"]}, {"reference": ADDED}]}]);
    let mapped = document(&bundle)??;
    let mut times: Vec<&str> = mapped.composition["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.pointer("/data/events")?.as_array())
        .flatten()
        .filter_map(|event| event.pointer("/time/value")?.as_str())
        .collect();
    times.sort_unstable();
    assert_eq!(
        vec!["2023-03-09T13:35:00+01:00", "2023-03-10T08:00:00+01:00"],
        times
    );
    let told = mapped
        .warnings
        .iter()
        .filter(|warning| warning.location().fhir() == Some("DiagnosticReport.effective"))
        .count();
    assert_eq!(2, told, "the time of each report: {:?}", mapped.warnings);
    Ok(())
}

#[test]
fn results_of_two_times_are_not_given_the_time_of_their_report() -> Result<(), Box<dyn Error>> {
    let mut bundle = example(CHEMISTRY)?;
    entry(&mut bundle, "DiagnosticReport")?["resource"]["effectiveDateTime"] =
        json!("2023-03-27T11:24:26+01:00");
    assert!(document(&bundle)?.is_ok(), "all of one time");
    entry(&mut bundle, "Observation")?["resource"]["effectiveDateTime"] =
        json!("2023-03-28T07:00:00+01:00");
    let (_, told) = refused(&bundle)?;
    assert!(told.contains("DiagnosticReport.result["), "{told}");
    Ok(())
}
