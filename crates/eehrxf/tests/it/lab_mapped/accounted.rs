// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The received reference range and order of a laboratory report: each maps
//! into the element `KDS_Laborbericht` provides for it, and an instance the
//! run carries into no structured element is declared in its outcome, in the
//! feeder audit and in the composition's comment.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::DECLARATION;
use openehr_mapping_core::composition::audit::FILLED_VALUE;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use serde_json::Value;

use fhirconnect::engine::context::CallContext;
use fhirconnect::operations::run::Settings;

use super::{
    LAB_TEMPLATE, NOW, committed, mapping, only, received_text, received_text_of, report, result,
    settings,
};

/// What the template holds of no laboratory document: its header, and what repeats elsewhere.
const HEADER: [&str; 14] = [
    "Composition.author[0]",
    "Composition.author[1]",
    "Composition.date",
    "Composition.extension[0]",
    "Composition.identifier",
    "Composition.status",
    "Composition.title",
    "Composition.type",
    "DiagnosticReport.extension[0]",
    "DiagnosticReport.identifier[0].system",
    "DiagnosticReport.identifier[1]",
    "Observation.category[0]",
    "Bundle.identifier",
    "Bundle.timestamp",
];

/// The element paths the run's outcome declares not carried into the
/// composition, mapping the report `report` of the result `result`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn not_carried(result: &Value, report: &Value) -> Result<Vec<String>, Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text_of(result, report)?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    let Some(outcome) = composition.outcome() else {
        return Ok(Vec::new());
    };
    let outcome = serde_json::to_value(outcome)?;
    let paths = outcome["issue"]
        .as_array()
        .ok_or("the outcome's issues")?
        .iter()
        .filter(|issue| {
            issue["severity"] == "warning"
                && issue["code"] == "incomplete"
                && issue["details"]["text"].as_str().is_some_and(|text| {
                    text.starts_with("the element is carried into no structured element")
                })
        })
        .filter_map(|issue| issue["expression"][0].as_str());
    let left = crate::support::beside_the_header(paths, &HEADER)?;
    // The type of an order whose number is stored.
    let left = left
        .into_iter()
        .filter(|path| *path != "DiagnosticReport.basedOn[0].type");
    Ok(left.map(String::from).collect())
}

/// Returns the `DV_QUANTITY` of the canonical composition `value` whose
/// magnitude is `magnitude`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn quantity_of(value: &Value, magnitude: f64) -> Option<&Value> {
    match value {
        Value::Object(members) => {
            if value["_type"] == "DV_QUANTITY"
                && value["magnitude"]
                    .as_f64()
                    .is_some_and(|held| held.to_bits() == magnitude.to_bits())
            {
                return Some(value);
            }
            members
                .values()
                .find_map(|member| quantity_of(member, magnitude))
        }
        Value::Array(items) => items.iter().find_map(|item| quantity_of(item, magnitude)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }
}

/// The synthetic result with one further range per `(meaning, low, high)`,
/// each typed by its code in the R4 `referencerange-meaning` code system.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn typed_result(ranges: &[(&str, Option<u32>, Option<u32>)]) -> Result<Value, Box<dyn Error>> {
    let quantity = |value: u32| {
        serde_json::json!({
            "value": value,
            "unit": "mg/dL",
            "system": "http://unitsofmeasure.org",
            "code": "mg/dL"
        })
    };
    let mut typed = result();
    let held = typed["referenceRange"]
        .as_array_mut()
        .ok_or("the synthetic ranges")?;
    for &(meaning, low, high) in ranges {
        let mut range = serde_json::json!({"type": {"coding": [{
            "system": REFERENCE_RANGE_MEANING,
            "code": meaning
        }]}});
        if let Some(low) = low {
            range["low"] = quantity(low);
        }
        if let Some(high) = high {
            range["high"] = quantity(high);
        }
        held.push(range);
    }
    Ok(typed)
}

/// The R4 code system of `Observation.referenceRange.type`.
const REFERENCE_RANGE_MEANING: &str =
    "http://terminology.hl7.org/CodeSystem/referencerange-meaning";

// NOTE: openEHR RM data_types §DV_ORDERED `normal_range`, and R4 Observation.referenceRange.type:
// "If this element is not present then the normal range is assumed".
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_received_reference_range_is_the_normal_range_of_the_result() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text()?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let measured = quantity_of(&canonical, 182.0).ok_or("the result's quantity")?;
    for (bound, magnitude) in [("lower", 120.0), ("upper", 200.0)] {
        assert_eq!(
            measured["normal_range"][bound]["magnitude"].as_f64(),
            Some(magnitude),
            "{bound}: {measured}"
        );
        assert_eq!(
            measured["normal_range"][bound]["units"], "mg/dL",
            "{measured}"
        );
    }
    assert_eq!(
        measured["normal_range"]["lower_included"], true,
        "{measured}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_received_order_identifier_is_the_order_the_template_holds() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text()?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let protocol = &canonical["content"][0]["protocol"];
    assert!(
        protocol.to_string().contains("synthetic-order-0001"),
        "the order identifier is in the protocol: {protocol}"
    );
    assert_eq!(not_carried(&result(), &report())?, Vec::<String>::new());
    Ok(())
}

// NOTE: openEHR RM data_types §DV_ORDERED `other_reference_ranges` and FHIRconnect DV_QUANTITY.adoc
// §Range: a range that is not the normal range is one of the quantity's other reference ranges.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_typed_reference_range_is_another_reference_range_of_the_result() -> Result<(), Box<dyn Error>>
{
    let typed = typed_result(&[("treatment", None, Some(160))])?;
    assert_eq!(not_carried(&typed, &report())?, Vec::<String>::new());
    let document = ReceivedDocument::read(&received_text_of(&typed, &report())?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let measured = quantity_of(&canonical, 182.0).ok_or("the result's quantity")?;
    assert_eq!(
        measured["normal_range"]["upper"]["magnitude"].as_f64(),
        Some(200.0),
        "the treatment range is no normal range: {measured}"
    );
    let others = measured["other_reference_ranges"]
        .as_array()
        .ok_or("the quantity's other reference ranges")?;
    assert_eq!(others.len(), 1, "{measured}");
    let treatment = &others[0];
    // NOTE: RM REFERENCE_RANGE.meaning is a DV_TEXT, and FHIRconnect DV_TEXT.adoc §CodeableConcept
    // carries each coding as a TERM_MAPPING of it.
    let coded = &treatment["meaning"]["mappings"][0]["target"];
    assert_eq!(coded["code_string"], "treatment", "{treatment}");
    assert_eq!(
        coded["terminology_id"]["value"], REFERENCE_RANGE_MEANING,
        "{treatment}"
    );
    assert_eq!(
        treatment["range"]["upper"]["magnitude"].as_f64(),
        Some(160.0),
        "{treatment}"
    );
    assert_eq!(treatment["range"]["upper"]["units"], "mg/dL", "{treatment}");
    assert!(
        treatment["range"].get("lower").is_none_or(Value::is_null),
        "the treatment range has no lower bound: {treatment}"
    );
    // NOTE: ITS-JSON `INTERVAL` requires all four flags, and BASE foundation types
    // §Interval makes an absent bound unbounded and not included.
    for (flag, expected) in [
        ("lower_unbounded", true),
        ("lower_included", false),
        ("upper_unbounded", false),
        ("upper_included", true),
    ] {
        assert_eq!(
            treatment["range"][flag].as_bool(),
            Some(expected),
            "{flag}: {treatment}"
        );
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_range_text_is_declared_not_carried() -> Result<(), Box<dyn Error>> {
    let mut described = result();
    described["referenceRange"][0]["text"] = Value::from("Synthetic range text.");
    assert_eq!(
        not_carried(&described, &report())?,
        ["Observation.referenceRange[0].text"]
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_order_a_result_answers_is_declared_not_carried() -> Result<(), Box<dyn Error>> {
    let mut ordered = result();
    ordered["basedOn"] = serde_json::json!([{"reference": "ServiceRequest/synthetic-order"}]);
    assert_eq!(
        not_carried(&ordered, &report())?,
        ["Observation.basedOn[0]"]
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_order_named_by_reference_alone_is_declared_not_carried() -> Result<(), Box<dyn Error>> {
    let mut referenced = report();
    referenced["basedOn"] = serde_json::json!([{"reference": "ServiceRequest/synthetic-order"}]);
    assert_eq!(
        not_carried(&result(), &referenced)?,
        ["DiagnosticReport.basedOn[0].reference"]
    );
    Ok(())
}

// NOTE: R4 Observation.referenceRange.type: "Codes to indicate what part of the targeted reference
// population it applies to"; each other reference range is served with its meaning as the type.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn each_other_reference_range_of_a_result_is_served_with_its_type() -> Result<(), Box<dyn Error>> {
    let typed = typed_result(&[
        ("treatment", None, Some(160)),
        ("normal", Some(100), Some(190)),
    ])?;
    let document = ReceivedDocument::read(&received_text_of(&typed, &report())?)?;
    let mapping = mapping()?;
    let composition = mapping.to_openehr(&document, &settings())?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let measured = quantity_of(&canonical, 182.0).ok_or("the result's quantity")?;
    assert_eq!(
        measured["other_reference_ranges"].as_array().map(Vec::len),
        Some(2),
        "{measured}"
    );
    let (run, warnings) = mapping.to_fhir_with_warnings(
        &committed(composition.composition())?,
        &Settings::new("Device/ferrobridge-eehrxf-test", NOW),
        CallContext::new(),
    )?;
    let bundle = serde_json::to_value(run.bundle())?;
    let served = only(&bundle, "Observation")?;
    let ranges = served["referenceRange"]
        .as_array()
        .ok_or("the served ranges")?;
    assert_eq!(ranges.len(), 3, "{served}");
    let normal = &ranges[0];
    assert!(normal.get("type").is_none(), "{normal}");
    assert_eq!(normal["low"]["value"], 120, "{normal}");
    assert_eq!(normal["high"]["value"], 200, "{normal}");
    for (range, (meaning, low, high)) in ranges[1..]
        .iter()
        .zip([("treatment", None, 160), ("normal", Some(100), 190)])
    {
        assert_eq!(
            range["type"]["coding"][0],
            serde_json::json!({"system": REFERENCE_RANGE_MEANING, "code": meaning}),
            "{range}"
        );
        assert_eq!(range["high"]["value"], high, "{range}");
        assert_eq!(range["high"]["unit"], "mg/dL", "{range}");
        match low {
            Some(low) => assert_eq!(range["low"]["value"], low, "{range}"),
            None => assert!(range.get("low").is_none(), "{range}"),
        }
    }
    let declared: Vec<String> = warnings
        .iter()
        .filter_map(|warning| warning.location().fhir().map(String::from))
        .filter(|path| path.starts_with("Observation.referenceRange"))
        .collect();
    assert_eq!(declared, Vec::<String>::new(), "{warnings:?}");
    Ok(())
}

/// The composition the report `report` of the result `result` maps into.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn received(
    result: &Value,
    report: &Value,
) -> Result<eehrxf::receive::openehr::ReceivedComposition, Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text_of(result, report)?)?;
    Ok(mapping()?.to_openehr(&document, &settings())?)
}

/// The elements `composition` names as not carried, beside the entries of the two authors of the
/// document, which the context of the report alone does not store.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn elements(
    composition: &eehrxf::receive::openehr::ReceivedComposition,
) -> Result<Vec<&str>, Box<dyn Error>> {
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let original = canonical["feeder_audit"]["original_content"]["value"].as_str();
    let document: Value = serde_json::from_str(original.ok_or("the original content")?)?;
    let (entries, elements): (Vec<&str>, Vec<&str>) = (composition.not_carried().iter())
        .map(String::as_str)
        .partition(|path| path.starts_with("Bundle.entry["));
    let authors: Vec<String> = (document["entry"].as_array().into_iter().flatten())
        .enumerate()
        .filter(|(_, entry)| {
            let kind = entry["resource"]["resourceType"].as_str();
            kind.is_some_and(|kind| ["Device", "Organization"].contains(&kind))
        })
        .map(|(place, _)| format!("Bundle.entry[{place}]"))
        .collect();
    assert_eq!(entries, authors, "the authors, and no other entry");
    let left = crate::support::beside_the_header(elements, &HEADER)?;
    // The type of an order whose number is stored.
    let left = left
        .into_iter()
        .filter(|path| *path != "DiagnosticReport.basedOn[0].type");
    Ok(left.collect())
}

// NOTE: RM Release 1.1.0, Common IM, FEEDER_AUDIT_DETAILS.other_details carries "any custom
// meta-data"; of a report the run carries whole nothing but the authors of its document is declared.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_report_carried_whole_names_the_authors_of_its_document_alone() -> Result<(), Box<dyn Error>> {
    let composition = received(&result(), &report())?;
    assert_eq!(elements(&composition)?, Vec::<&str>::new());
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let details = &canonical["feeder_audit"]["feeder_system_audit"]["other_details"];
    assert_eq!(declared(details), composition.not_carried(), "{details}");
    assert!(canonical["feeder_audit"]["original_content"].is_object());
    assert_eq!(comments(&canonical).len(), 1, "{}", canonical["context"]);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_range_text_is_named_in_the_feeder_audit_and_the_composition_validates()
-> Result<(), Box<dyn Error>> {
    let mut described = result();
    described["referenceRange"][0]["text"] = Value::from("Synthetic range text.");
    let composition = received(&described, &report())?;
    assert_eq!(
        elements(&composition)?,
        ["Observation.referenceRange[0].text"]
    );
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let details = &canonical["feeder_audit"]["feeder_system_audit"]["other_details"];
    assert_eq!(details["name"]["value"], DECLARATION, "{details}");
    assert_eq!(declared(details), composition.not_carried());
    WebTemplateIndex::build(&TemplateSource::opt14(LAB_TEMPLATE)?)?.accept(canonical)?;
    Ok(())
}

/// The name of each element `details` declares: every one it holds but the
/// values the run filled in.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn declared(details: &Value) -> Vec<&str> {
    details["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] != FILLED_VALUE)
        .filter_map(|item| item["name"]["value"].as_str())
        .collect()
}

/// The comments `canonical`, a composition, holds in its context.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn comments(canonical: &Value) -> Vec<&Value> {
    canonical["context"]["other_context"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "at0007")
        .collect()
}

// NOTE: openEHR-EHR-COMPOSITION.report-result.v1 revision 1.1.0 at0007 is the composition's
// Comment, a DV_TEXT in other_context, where the record's reader sees what it does not carry.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_range_text_is_named_in_the_comment_the_reader_sees_and_the_composition_validates()
-> Result<(), Box<dyn Error>> {
    let mut described = result();
    described["referenceRange"][0]["text"] = Value::from("Synthetic range text.");
    let composition = received(&described, &report())?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let [comment] = comments(&canonical)[..] else {
        return Err(format!("one comment: {}", canonical["context"]).into());
    };
    assert_eq!(comment["value"]["_type"], "DV_TEXT", "{comment}");
    let said = comment["value"]["value"].as_str().ok_or("the comment")?;
    crate::support::beside_the_header(crate::support::named_in(said)?, &HEADER)?;
    let said: Vec<&str> = (said.lines())
        .filter(|line| {
            ["referenceRange", "a device: ", "a hospital, "]
                .iter()
                .any(|one| line.contains(one))
        })
        .collect();
    let [range, device, organisation] = said.as_slice() else {
        return Err(format!("the range and the two authors: {said:?}").into());
    };
    assert!(
        range.starts_with("referenceRange.text of a result or observation: "),
        "{range}"
    );
    assert!(
        range.ends_with(" [Observation.referenceRange[0].text]"),
        "{range}"
    );
    assert!(
        device.starts_with("a device: Synthetic gateway ["),
        "{device}"
    );
    assert!(
        organisation
            .starts_with("a hospital, department or other organisation: Synthetic operator ["),
        "{organisation}"
    );
    WebTemplateIndex::build(&TemplateSource::opt14(LAB_TEMPLATE)?)?.accept(canonical)?;
    Ok(())
}

// NOTE: R4 Composition.attester, "a participant who has attested to the accuracy of the
// composition/document", is no author (#3615).
#[test]
fn a_signer_of_a_received_document_is_named_and_none_names_nothing() -> Result<(), Box<dyn Error>> {
    for (attester, count) in [(Some("legal"), 1), (None, 0)] {
        let mut document: Value = serde_json::from_str(&received_text()?)?;
        let composition = &mut document["entry"][0]["resource"];
        if let Some(members) = composition.as_object_mut() {
            members.remove("attester");
        }
        if let Some(mode) = attester {
            composition["attester"] =
                serde_json::json!([{"mode": mode, "time": "2026-05-01T09:00:00Z"}]);
        }
        let text = serde_json::to_string(&document)?;
        let received = mapping()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
        let named = (received.not_carried().iter())
            .filter(|path| path.starts_with("Composition.attester"))
            .count();
        assert_eq!(count, named, "{attester:?}: {:?}", received.not_carried());
    }
    Ok(())
}

// NOTE: HL7 Europe Laboratory Report 2.1.0, Observation-resultslab-eu-lab: effective[x] is a dateTime
// or a Period, and the event of the report holds one point in time (#3631).
#[test]
fn the_period_of_a_result_is_named_and_the_time_of_its_report_is_not() -> Result<(), Box<dyn Error>>
{
    let mut collected = result();
    let members = collected.as_object_mut().ok_or("the result")?;
    members.remove("effectiveDateTime");
    members.insert(
        String::from("effectivePeriod"),
        serde_json::json!({
            "start": "2026-03-01T07:00:00+01:00", "end": "2026-03-02T07:00:00+01:00"
        }),
    );
    for (sent, count) in [(collected, 1), (result(), 0)] {
        let composition = received(&sent, &report())?;
        let canonical: Value = serde_json::from_str(composition.composition())?;
        let named = (composition.not_carried().iter())
            .filter(|path| *path == "Observation.effective")
            .count();
        assert_eq!(count, named, "{:?}", composition.not_carried());
        let told = (comments(&canonical).iter())
            .filter(|comment| comment.to_string().contains("Observation.effective"))
            .count();
        assert_eq!(count, told, "the reader is told: {canonical}");
    }
    Ok(())
}
