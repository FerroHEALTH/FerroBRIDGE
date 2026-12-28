// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The value of a result, whatever its type: a text reaches its Observation,
//! and a value that reaches none is named.

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::{Mapped, Outcome, map};
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::{resources, tables};
use crate::support;

/// Maps an ORU^R01 of `version` holding `results` through `corpus`, its
/// table values answered.
async fn run(version: &str, results: &[&str], corpus: &Maps) -> Mapped {
    mapped(version, None, results, corpus).await
}

/// Maps an ORU^R01 of `version` with the segment `visit` after its patient,
/// through the shipped maps.
async fn run_of(version: &str, visit: Option<&str>, results: &[&str]) -> Mapped {
    mapped(version, visit, results, support::shipped()).await
}

/// Maps an ORU^R01 of `version` holding `visit` and `results` through
/// `corpus`, its table values answered.
async fn mapped(version: &str, visit: Option<&str>, results: &[&str], corpus: &Maps) -> Mapped {
    mapped_on(&tables(), version, visit, results, corpus).await
}

/// Maps what [`mapped`] maps with the table values `tables` answers.
async fn mapped_on(
    tables: &support::Tables,
    version: &str,
    visit: Option<&str>,
    results: &[&str],
    corpus: &Maps,
) -> Mapped {
    let header = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01|MSG00050|P|{version}"
    );
    let mut segments = vec![
        header.as_str(),
        "PID|1||PAT-0050^^^NORTHLAB^MR||Doe^Sam^^^^^L||19800101|M",
    ];
    segments.extend(visit);
    segments.push("OBR|1|PLC-1|FIL-1|600-7^Culture^LN");
    segments.extend_from_slice(results);
    let bytes: Vec<&[u8]> = segments.iter().map(|segment| segment.as_bytes()).collect();
    let (_server, client) = tables.serve().await;
    map(
        &support::parsed(&fixtures::message(&bytes)),
        corpus,
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps")
}

/// Where each result is whose value the run lost.
fn lost(mapped: &Mapped) -> Vec<String> {
    mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::ValueLost { at } => Some(at.to_string()),
            _ => None,
        })
        .collect()
}

/// The `valueString` of each Observation, in order.
fn texts(mapped: &Mapped) -> Vec<&str> {
    resources(mapped.bundle(), "Observation")
        .into_iter()
        .filter_map(|observation| observation.get("valueString").and_then(Value::as_str))
        .collect()
}

// NOTE: `segment-obx-to-observation` gates the row of ST, FT and TX by a remark; the
// supplement leaves the remark out, so the text is the Observation's value (#3050).
#[tokio::test]
async fn a_text_result_is_the_value_of_its_observation() {
    let results = [
        "OBX|1|ST|1^First^L||Reactive||||||F",
        "OBX|2|TX|2^Second^L||No growth after 48 hours||||||F",
        "OBX|3|FT|3^Third^L||See the note||||||F",
    ];
    for version in ["2.3", "2.4", "2.5.1", "2.9.1"] {
        let mapped = run(version, &results, support::shipped()).await;
        assert_eq!(
            texts(&mapped),
            ["Reactive", "No growth after 48 hours", "See the note"],
            "{version}"
        );
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{version}");
    }
}

#[tokio::test]
async fn the_guide_alone_loses_a_text_and_the_run_names_it() {
    let result = "OBX|1|ST|1^First^L||Reactive||||||F";
    let mapped = run("2.5.1", &[result], support::corpus()).await;
    assert_eq!(texts(&mapped), Vec::<&str>::new());
    assert_eq!(lost(&mapped), ["OBX[1]-5(1)"]);
}

// NOTE: R4 Observation.status is 1..1 and `N` of HL7 table 0085, "Not asked", has no FHIR status, so
// the Observation is left out.
#[tokio::test]
async fn a_result_whose_status_has_no_translation_is_named_beside_the_one_that_stays() {
    let results = [
        "OBX|1|NM|1^First^L||5.4|mmol/L|||||F",
        "OBX|2|NM|2^Second^L||6.1|mmol/L|||||N",
    ];
    let mapped = run("2.5.1", &results, support::shipped()).await;
    assert_eq!(resources(mapped.bundle(), "Observation").len(), 1);
    assert_eq!(lost(&mapped), ["OBX[2]-5(1)"]);
}

#[tokio::test]
async fn a_result_nobody_verified_is_preliminary_and_keeps_its_value() {
    for status in ["R", "S"] {
        let result = format!("OBX|1|NM|1^First^L||5.4|mmol/L|||||{status}");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        let observations = resources(mapped.bundle(), "Observation");
        assert_eq!(observations.len(), 1, "{status}");
        assert_eq!(
            observations[0].get("status").and_then(Value::as_str),
            Some("preliminary"),
            "{status}"
        );
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{status}");
    }
}

// The server holds the guide's map of table 0085 and not the one that extends it, as `FerroTERM`
// before 0.8.5.
#[tokio::test]
async fn a_final_result_needs_no_more_than_the_guide_s_own_map() {
    let guide = support::Tables::default().answer(
        "table-hl70085-to-observation-status",
        "F",
        "http://hl7.org/fhir/observation-status",
        "final",
        "Final",
    );
    let results = [
        "OBX|1|NM|1^First^L||5.4|mmol/L|||||F",
        "OBX|2|NM|2^Second^L||6.1|mmol/L|||||R",
    ];
    let mapped = mapped_on(&guide, "2.5.1", None, &results, support::shipped()).await;
    let observations = resources(mapped.bundle(), "Observation");
    assert_eq!(observations.len(), 1);
    assert_eq!(
        observations[0].get("status").and_then(Value::as_str),
        Some("final")
    );
    assert_eq!(
        lost(&mapped),
        ["OBX[2]-5(1)"],
        "the guide has no status for it"
    );
}

/// Each code of the table map at `path` with the codes it becomes.
fn rows(path: &std::path::Path) -> std::collections::BTreeMap<String, Vec<String>> {
    let text = std::fs::read_to_string(path).expect("the table map");
    let map: Value = serde_json::from_str(&text).expect("JSON");
    let list = |value: &Value, name: &str| {
        let found = value.get(name).and_then(Value::as_array);
        found.unwrap_or_default().to_vec()
    };
    let code = |value: &Value| {
        let code = value.get("code").and_then(Value::as_str);
        code.map(str::to_owned)
    };
    list(&map, "group")
        .iter()
        .flat_map(|group| list(group, "element"))
        .filter_map(|element| {
            let targets: Vec<String> = list(&element, "target").iter().filter_map(code).collect();
            (!targets.is_empty()).then_some((code(&element)?, targets))
        })
        .collect()
}

#[test]
fn the_map_of_result_statuses_holds_every_row_of_the_guide_s() {
    let guide =
        rows(&support::package().join("ConceptMap-table-hl70085-to-observation-status.json"));
    let extended = rows(
        &support::corrected_tables()
            .join("ConceptMap-table-hl70085-result-to-observation-status.json"),
    );
    assert!(guide.contains_key("F"), "{guide:?}");
    for (code, targets) in &guide {
        assert_eq!(Some(targets), extended.get(code), "{code}");
    }
}

// OBX-6 of a pending test is its unit, and a unit alone is no value.
#[tokio::test]
async fn a_pending_test_with_its_unit_holds_no_value() {
    let result = "OBX|1|NM|1^First^L|||mmol/L|||||I";
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    let observations = resources(mapped.bundle(), "Observation");
    assert_eq!(observations.len(), 1);
    assert_eq!(
        observations[0].get("status").and_then(Value::as_str),
        Some("registered")
    );
    assert_eq!(observations[0].get("valueQuantity"), None);
    assert_eq!(lost(&mapped), Vec::<String>::new());
}

// A final result without its value is never one a reader sees: its unit stays, which the ingest
// refuses as a quantity without a number.
#[tokio::test]
async fn a_final_result_with_its_unit_alone_is_not_made_to_look_whole() {
    for status in ["F", "C"] {
        let result = format!("OBX|1|NM|1^First^L|||mmol/L|||||{status}");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        let observations = resources(mapped.bundle(), "Observation");
        let quantity = observations[0].get("valueQuantity").expect("the unit");
        assert!(quantity.get("unit").is_some(), "{status}");
        assert_eq!(quantity.get("value"), None, "{status}");
    }
}

#[tokio::test]
async fn a_result_that_holds_no_value_loses_none() {
    for value in ["", "\"\""] {
        let result = format!("OBX|1|ST|1^First^L||{value}||||||F");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{value:?}");
    }
}

// NOTE: HL7 v2.5.1 §2.A.24; the bytes are those of "Hello", whatever encodes them.
#[tokio::test]
async fn a_file_is_the_value_of_its_result_in_the_extension_of_r5() {
    for data in ["Base64^SGVsbG8=", "Hex^48656C6C6F", "A^Hello"] {
        let result = format!("OBX|1|ED|1^First^L||^application^pdf^{data}||||||F");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{data}");
        let results = resources(mapped.bundle(), "Observation");
        let extension = results
            .first()
            .and_then(|result| result.get("extension"))
            .expect("the file");
        let expected = r#"[{"url":"http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value","valueAttachment":{"contentType":"application/pdf","data":"SGVsbG8=","title":"First"}}]"#;
        let expected: Value = serde_json::from_str(expected).expect("JSON");
        assert_eq!(*extension, expected, "{data}");
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_read_and_a_reference_are_named_as_lost() {
    for result in [
        "OBX|1|ED|1^First^L||^AP^PDF^Base64^SGVsbG8=||||||F",
        "OBX|1|ED|1^First^L||^application^pdf^Base64^not base64||||||F",
        "OBX|1|RP|1^First^L||report-1^DOCS||||||F",
    ] {
        let mapped = run("2.5.1", &[result], support::shipped()).await;
        assert_eq!(lost(&mapped), ["OBX[1]-5(1)"], "{result}");
    }
}

#[tokio::test]
async fn the_lines_of_a_text_are_one_observation_and_its_report_lists_it_once() {
    let results = [
        "OBX|1|TX|1^First^L||Heart normal.||||||F",
        "OBX|2|TX|1^First^L||||||||F",
        "OBX|3|TX|1^First^L||No infiltrate.||||||F",
        "OBX|4|NM|2^Second^L||5.4|mmol/L|||||F",
    ];
    let mapped = run("2.5.1", &results, support::shipped()).await;
    assert_eq!(texts(&mapped), ["Heart normal.\n\nNo infiltrate."]);
    assert_eq!(resources(mapped.bundle(), "Observation").len(), 2);
    assert_eq!(lost(&mapped), Vec::<String>::new());
    let reports = resources(mapped.bundle(), "DiagnosticReport");
    let listed = reports
        .first()
        .and_then(|report| report.get("result")?.as_array())
        .expect("the results");
    assert_eq!(listed.len(), 2);
}

// NOTE: HL7 v2.4 §7.3.1: the orders follow the patient group, with and without a visit in it.
#[tokio::test]
async fn the_results_of_two_orders_of_a_2_4_message_map_like_those_of_2_5_1() {
    let results = [
        "OBX|1|ST|1^First^L||Reactive||||||F",
        "OBX|2|NM|2^Second^L||5.4|mmol/L|||||F",
        "OBR|2|PLC-2|FIL-2|601-5^Other^LN",
        "OBX|1|TX|3^Third^L||No growth after 48 hours||||||F",
    ];
    for visit in [None, Some("PV1|1|O")] {
        let mut held = Vec::new();
        for version in ["2.4", "2.5.1"] {
            let mapped = run_of(version, visit, &results).await;
            assert_eq!(lost(&mapped), Vec::<String>::new(), "{version} {visit:?}");
            let observations: Vec<String> = resources(mapped.bundle(), "Observation")
                .into_iter()
                .map(|observation| serde_json::to_string(observation).expect("JSON"))
                .collect();
            assert_eq!(observations.len(), 3, "{version} {visit:?}");
            held.push(observations);
        }
        assert_eq!(held.first(), held.get(1), "{visit:?}");
    }
}

// Every version the parser reads, each result held as its text or named, and never neither.
#[tokio::test]
async fn in_every_version_a_text_is_held_or_named_as_lost() {
    let results = [
        "OBX|1|ST|1^First^L||Reactive||||||F",
        "OBX|2|TX|2^Second^L||No growth after 48 hours||||||F",
        "OBX|3|FT|3^Third^L||See the note||||||F",
    ];
    let versions = [
        "2.1", "2.2", "2.3", "2.3.1", "2.4", "2.5", "2.5.1", "2.6", "2.7", "2.7.1", "2.8", "2.8.1",
        "2.8.2", "2.9", "2.9.1",
    ];
    let mut per_version = Vec::new();
    for version in versions {
        let mapped = run(version, &results, support::shipped()).await;
        per_version.push((version, texts(&mapped).len(), lost(&mapped).len()));
    }
    let neither: Vec<_> = per_version
        .iter()
        .filter(|(_, held, lost)| held.saturating_add(*lost) != results.len())
        .collect();
    assert!(neither.is_empty(), "{neither:?} of {per_version:?}");
    let held_nowhere: Vec<&str> = per_version
        .iter()
        .filter(|(_, held, _)| *held == 0)
        .map(|(version, _, _)| *version)
        .collect();
    assert_eq!(held_nowhere, Vec::<&str>::new(), "{per_version:?}");
}

/// The one Observation of an ORU^R01 of 2.5.1 with the single `result`.
async fn observation_of(result: &str) -> Value {
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    assert_eq!(lost(&mapped), Vec::<String>::new(), "{result}");
    let held = resources(mapped.bundle(), "Observation");
    assert_eq!(held.len(), 1, "{result}");
    held.first().map(|held| (*held).clone()).expect("one")
}

/// The text of the one Observation of `result`.
async fn text_of(result: &str) -> Option<String> {
    observation_of(result)
        .await
        .get("valueString")
        .and_then(Value::as_str)
        .map(String::from)
}

// NOTE: HL7 v2.5.1 §2.A, `TX`: "the repeat delimiters are regarded as paragraph terminators or hard
// carriage returns", and leading spaces are part of the text.
#[tokio::test]
async fn the_lines_of_a_microbiology_report_are_one_text_in_their_order() {
    let report = "OBX|1|TX|600-7^Culture^L||Culture, wound swab~~1. Staphylococcus aureus: many~   \
                  Flucloxacillin S, erythromycin R~2. Mixed skin flora^few~Reported by phone & letter||||||F";
    assert_eq!(
        text_of(report).await.as_deref(),
        Some(
            "Culture, wound swab\n\n1. Staphylococcus aureus: many\n   Flucloxacillin S, erythromycin R\n\
             2. Mixed skin flora^few\nReported by phone & letter"
        )
    );
}

// NOTE: HL7 v2.4 §2.10.6, figures 2-3 and 2-4: a radiology impression as formatted text, each line
// marked by the component separator, and how it reads.
#[tokio::test]
async fn formatted_text_reads_as_the_standard_shows_it() {
    let report = r"OBX|1|FT|1^Impression^L||\.in+4\\.ti-4\1. The silhouette is normal.^\.sp\\.ti-4\2. Lung fields show a minimal change.^\.sp\\.ti-4\3. A loop of colon is abnormal.\.in-4\||||||F";
    assert_eq!(
        text_of(report).await.as_deref(),
        Some(
            "1. The silhouette is normal.\n2. Lung fields show a minimal change.\n3. A loop of colon is abnormal."
        )
    );
    assert_eq!(
        text_of(r"OBX|1|FT|1^Note^L||One\.br\Two~Three||||||F")
            .await
            .as_deref(),
        Some("One\nTwo\nThree")
    );
}

// NOTE: `segment-obx-component-to-observation` writes each value of a repeated OBX-5 into a
// component of its own, with the code of OBX-3 beside it.
#[tokio::test]
async fn several_coded_answers_are_a_component_each() {
    let observation =
        observation_of("OBX|1|CWE|1^Risk factors^L||A^Smoking^L~B^Diabetes^L||||||F").await;
    let components = observation
        .get("component")
        .and_then(Value::as_array)
        .expect("components");
    let shown = |element: &Value, name: &str| {
        serde_json::to_string(element.get(name).expect("the element")).expect("JSON")
    };
    assert_eq!(components.len(), 2);
    for (component, answer) in components.iter().zip(["Smoking", "Diabetes"]) {
        assert!(
            shown(component, "code").contains("Risk factors"),
            "{answer}"
        );
        assert!(
            shown(component, "valueCodeableConcept").contains(answer),
            "{answer}"
        );
    }
    assert!(observation.get("valueCodeableConcept").is_none());
}

// NOTE: tests/fixtures/practicum/PROVENANCE.md: messages of a device, made-up patients.
#[tokio::test]
async fn the_results_of_a_device_s_own_messages_all_arrive() {
    let (_server, client) = tables().serve().await;
    for (message, values) in [
        (
            include_bytes!("../fixtures/practicum/lipid-panel-bounds.hl7").as_slice(),
            [
                "4.85 mmol/L",
                "<1.87 mmol/L",
                ">2.59 mmol/L",
                "0.86 mmol/L",
                "<2.26 mmol/L",
                "<1.9",
            ]
            .as_slice(),
        ),
        (
            include_bytes!("../fixtures/practicum/acr-no-result.hl7").as_slice(),
            ["--- mg/mmol", "<5.0 mg/L", "<1.5 mmol/L"].as_slice(),
        ),
    ] {
        let mapped = map(
            &support::parsed(message),
            support::shipped(),
            Some(&client),
            &MediaTypes::default(),
        )
        .await
        .expect("the message maps");
        assert_eq!(lost(&mapped), Vec::<String>::new());
        let held: Vec<&str> = texts(&mapped).into_iter().map(str::trim).collect();
        assert_eq!(held, values);
    }
}

// NOTE: HL7 v2 has a sender escape a separator in a text. One that did not still wrote the whole
// text, and the first part alone can say another finding.
#[tokio::test]
async fn a_text_with_a_separator_nobody_escaped_is_kept_whole() {
    for (kind, sent, kept) in [
        ("ST", "No growth & see note", "No growth & see note"),
        ("ST", "Line one^Line two", "Line one^Line two"),
        ("TX", "No growth & see note", "No growth & see note"),
        ("FT", "No growth & see note", "No growth & see note"),
        ("FT", "Line one^Line two", "Line one\nLine two"),
    ] {
        for version in ["2.3.1", "2.4", "2.5.1", "2.9.1"] {
            let result = format!("OBX|1|{kind}|1^First^L||{sent}||||||F");
            let mapped = run(version, &[&result], support::shipped()).await;
            assert_eq!(texts(&mapped), [kept], "{kind} in {version}");
            assert_eq!(lost(&mapped), Vec::<String>::new(), "{kind} in {version}");
        }
    }
}

// A note is a text as well (NTE-3, `FT`), and so is the name of a coded value (CWE.2, `ST`).
#[tokio::test]
async fn a_note_and_the_name_of_a_code_are_kept_whole() {
    let mapped = run(
        "2.5.1",
        &[
            "OBX|1|CWE|1^First^L||A^Phone & letter^L||||||F",
            "NTE|1||Call the ward & repeat the test",
        ],
        support::shipped(),
    )
    .await;
    let bundle = serde_json::to_string(mapped.bundle()).expect("JSON");
    for whole in ["Phone & letter", "Call the ward & repeat the test"] {
        assert!(bundle.contains(whole), "{whole}: {bundle}");
    }
}

/// The `valueQuantity` of the one Observation of `result`, as JSON.
async fn quantity_of(result: &str) -> String {
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    assert_eq!(lost(&mapped), Vec::<String>::new(), "{result}");
    let held = resources(mapped.bundle(), "Observation")
        .into_iter()
        .next()
        .and_then(|observation| observation.get("valueQuantity"))
        .expect("a quantity");
    serde_json::to_string(held).expect("JSON")
}

#[tokio::test]
async fn a_number_with_its_bound_in_a_numeric_field_keeps_the_bound() {
    for (sent, comparator, value) in [
        ("<5", "<", "5"),
        ("< 5.0", "<", "5.0"),
        (">=250", ">=", "250"),
    ] {
        let result = format!("OBX|1|NM|1988-5^CRP^LN||{sent}|mg/L|||||F");
        let held = quantity_of(&result).await;
        assert!(
            held.contains(&format!(r#""comparator":"{comparator}""#)),
            "{sent}: {held}"
        );
        assert!(
            held.contains(&format!(r#""value":{value}}}"#)),
            "{sent}: {held}"
        );
        assert!(held.contains(r#""unit":"mg/L""#), "{sent}: {held}");
    }
    // What can be read in two ways is still refused.
    for sent in ["5-7", "<", "about 5", "<5>"] {
        let result = format!("OBX|1|NM|1988-5^CRP^LN||{sent}|mg/L|||||F");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        assert_eq!(lost(&mapped), ["OBX[1]-5(1)"], "{sent}");
    }
}

// The guide reads the unit of a number alone, and a unit beside a code says something too.
#[tokio::test]
async fn a_unit_nothing_holds_is_counted() {
    let result = "OBX|1|CWE|1^Finding^L||POS^Positive^L|S/CO|||||F";
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    let units = mapped.outcomes().iter().filter(
        |outcome| matches!(outcome, Outcome::UnmappedField { at } if at.to_string() == "OBX[1]-6"),
    );
    assert_eq!(units.count(), 1, "{:?}", mapped.outcomes());
}

// A site's own code says nothing to a reader, and some senders write the unit in both places.
#[tokio::test]
async fn a_text_gets_the_unit_a_reader_knows_and_gets_it_once() {
    for (text, unit, kept) in [
        ("4.85", "07^mmol/L^L", "4.85 mmol/L"),
        ("4.85", "mmol/L", "4.85 mmol/L"),
        ("4.85 mmol/L", "mmol/L", "4.85 mmol/L"),
        ("4.85 mmol/L", "07^mmol/L^L", "4.85 mmol/L"),
        ("4.85mmol/L", "mmol/L", "4.85mmol/L"),
        ("1.07", "07^mmol/L^L", "1.07 mmol/L"),
        ("1.07", "07", "1.07 07"),
        ("Neg", "g", "Neg g"),
        ("Negative", "mg/dL", "Negative mg/dL"),
        ("Negative", "", "Negative"),
    ] {
        let result = format!("OBX|1|ST|1^First^L||{text}|{unit}|||||F");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        assert_eq!(texts(&mapped), [kept], "{text:?} with {unit:?}");
    }
}
