// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A report with its order numbers, and the results and specimens of its own
//! order.
//!
//! The group of an OBR holds the OBX segments of that order (HL7 v2.5.1
//! §7.3.1). How the resources refer to each other is our own design, since the
//! guide leaves it to the implementer.

use ferrobridge_hl7v2::map::Mapped;
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::{entries, resources};
use crate::supplement::translated;
use crate::support;

/// Maps a message of `event` in `version` for one patient, with `segments`.
async fn run(event: &str, version: &str, segments: &[&str]) -> Mapped {
    let header = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||{event}|MSG00052|P|{version}"
    );
    let mut all = vec![
        header.as_str(),
        "PID|1||PAT-0052^^^NORTHLAB^MR||Doe^Sam^^^^^L||19800101|M",
    ];
    all.extend_from_slice(segments);
    let bytes: Vec<&[u8]> = all.iter().map(|segment| segment.as_bytes()).collect();
    translated(&fixtures::message(&bytes), support::shipped()).await
}

// An application finds the order of a resource by the segment that opened it.
#[tokio::test]
async fn each_entry_names_the_segment_it_came_from() {
    let mapped = run(
        "ORU^R01^ORU_R01",
        "2.5.1",
        &[
            &order("PLC-1", "FIL-1", "A"),
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            "OBX|2|NM|A2^Two^L||2|mmol/L|||||F",
            &order("PLC-2", "FIL-2", "B"),
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    let entries = entries(mapped.bundle());
    assert_eq!(entries.len(), mapped.origins().len());
    let of = |kind: &str| -> Vec<(String, usize)> {
        entries
            .iter()
            .zip(mapped.origins())
            .filter(|(entry, _)| {
                entry
                    .get("resource")
                    .and_then(|resource| text(resource, "resourceType"))
                    == Some(kind)
            })
            .filter_map(|(_, origin)| origin.as_ref())
            .map(|origin| (origin.segment.to_string(), origin.sequence))
            .collect()
    };
    let at = |id: &str, places: &[usize]| -> Vec<(String, usize)> {
        places.iter().map(|place| (id.to_owned(), *place)).collect()
    };
    assert_eq!(at("MSH", &[1]), of("MessageHeader"));
    assert_eq!(at("OBR", &[1, 2]), of("DiagnosticReport"));
    assert_eq!(at("OBX", &[1, 2, 3]), of("Observation"));
}

#[tokio::test]
async fn a_report_lists_a_text_of_several_lines_once() {
    let mapped = run(
        "ORU^R01^ORU_R01",
        "2.5.1",
        &[
            &order("PLC-1", "FIL-1", "A"),
            "OBX|1|TX|A1^One^L||Heart normal.||||||F",
            "OBX|2|TX|A1^One^L||||||||F",
            "OBX|3|TX|A1^One^L||No infiltrate.||||||F",
            "OBX|4|NM|A2^Two^L||5.4|mmol/L|||||F",
        ],
    )
    .await;
    let reports = reports(&mapped);
    let [(_, listed)] = reports.as_slice() else {
        panic!("one report: {reports:?}");
    };
    assert_eq!(*listed, ["A1", "A2"]);
}

/// An OBR of the order `placer` and `filler` for the test `code`, final.
fn order(placer: &str, filler: &str, code: &str) -> String {
    format!("OBR|1|{placer}|{filler}|{code}^Panel^L{}F", "|".repeat(21))
}

/// The text of `value` at `name`.
fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name).and_then(Value::as_str)
}

/// The items of the array `name` of `value`.
fn items<'v>(value: &'v Value, name: &str) -> &'v [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .unwrap_or_default()
}

/// The code of an Observation, its first coding's.
fn code(observation: &Value) -> Option<&str> {
    observation
        .get("code")
        .and_then(|code| items(code, "coding").first())
        .and_then(|coding| text(coding, "code"))
}

/// Each report as the values of its identifiers and the codes of the
/// Observations it refers to, in order.
fn reports(mapped: &Mapped) -> Vec<(Vec<&str>, Vec<&str>)> {
    resources(mapped.bundle(), "DiagnosticReport")
        .into_iter()
        .map(|report| {
            let numbers = items(report, "identifier")
                .iter()
                .filter_map(|identifier| text(identifier, "value"))
                .collect();
            let results = items(report, "result")
                .iter()
                .map(|result| {
                    let url = text(result, "reference").expect("a reference");
                    let entry = entries(mapped.bundle())
                        .iter()
                        .find(|entry| text(entry, "fullUrl") == Some(url))
                        .expect("the result is in the Bundle");
                    entry
                        .get("resource")
                        .and_then(code)
                        .expect("a coded result")
                })
                .collect();
            (numbers, results)
        })
        .collect()
}

#[tokio::test]
async fn each_report_holds_the_results_of_its_own_order() {
    let (first, second) = (order("PLC-1", "FIL-1", "A"), order("PLC-2", "FIL-2", "B"));
    let segments = [
        first.as_str(),
        "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
        "OBX|2|NM|A2^Two^L||2|mmol/L|||||F",
        second.as_str(),
        "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
    ];
    for version in ["2.3.1", "2.4", "2.5.1", "2.9.1"] {
        let mapped = run("ORU^R01", version, &segments).await;
        assert_eq!(
            reports(&mapped),
            [
                (vec!["PLC-1", "FIL-1"], vec!["A1", "A2"]),
                (vec!["PLC-2", "FIL-2"], vec!["B1"]),
            ],
            "{version}: {:?}",
            mapped.outcomes()
        );
    }
}

// NOTE: HL7 v2.5.1 §4.5.3.3: a number the ORC of the order does not hold is in its OBR.
#[tokio::test]
async fn an_order_without_an_orc_keeps_its_own_numbers() {
    let (first, second) = (order("PLC-1", "FIL-1", "A"), order("PLC-2", "FIL-2", "B"));
    let mapped = run(
        "ORU^R01",
        "2.5.1",
        &[
            "ORC|RE|PLC-1|FIL-1",
            &first,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            &second,
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    assert_eq!(
        reports(&mapped),
        [
            (vec!["PLC-1", "FIL-1"], vec!["A1"]),
            (vec!["PLC-2", "FIL-2"], vec!["B1"]),
        ],
        "{:?}",
        mapped.outcomes()
    );
}

#[tokio::test]
async fn what_describes_a_specimen_is_no_result_of_the_report() {
    let order = order("PLC-1", "FIL-1", "A");
    let mapped = run(
        "ORU^R01",
        "2.5.1",
        &[
            &order,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            "SPM|1|SPC-1||BLD^Whole blood^HL70487",
            "OBX|1|NM|S1^Volume^L||4|mL|||||F",
        ],
    )
    .await;
    assert_eq!(
        reports(&mapped),
        [(vec!["PLC-1", "FIL-1"], vec!["A1"])],
        "{:?}",
        mapped.outcomes()
    );
}

#[tokio::test]
async fn the_orders_of_two_specimens_keep_their_results_apart() {
    let (first, second) = (order("PLC-1", "FIL-1", "A"), order("PLC-2", "FIL-2", "B"));
    let mapped = run(
        "OUL^R22^OUL_R22",
        "2.5.1",
        &[
            "SPM|1|SPC-1||BLD^Whole blood^HL70487",
            &first,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            "SPM|2|SPC-2||BLD^Whole blood^HL70487",
            &second,
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    assert_eq!(
        reports(&mapped),
        [
            (vec!["PLC-1", "FIL-1"], vec!["A1"]),
            (vec!["PLC-2", "FIL-2"], vec!["B1"]),
        ],
        "{:?}",
        mapped.outcomes()
    );
}

/// The numbers of the specimens each report refers to, in order.
fn specimens(mapped: &Mapped) -> Vec<Vec<&str>> {
    resources(mapped.bundle(), "DiagnosticReport")
        .into_iter()
        .map(|report| {
            items(report, "specimen")
                .iter()
                .map(|specimen| {
                    let url = text(specimen, "reference").expect("a reference");
                    entries(mapped.bundle())
                        .iter()
                        .find(|entry| text(entry, "fullUrl") == Some(url))
                        .and_then(|entry| entry.get("resource"))
                        .and_then(|specimen| text(items(specimen, "identifier").first()?, "value"))
                        .expect("a numbered specimen")
                })
                .collect()
        })
        .collect()
}

// NOTE: HL7 v2.5.1 §7.3.1: the SPECIMEN group stands in the group of its order.
#[tokio::test]
async fn each_report_names_the_specimens_of_its_own_order() {
    let (first, second) = (order("PLC-1", "FIL-1", "A"), order("PLC-2", "FIL-2", "B"));
    let mapped = run(
        "ORU^R01",
        "2.5.1",
        &[
            &first,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            "SPM|1|SPC-1||BLD^Whole blood^HL70487",
            "SPM|2|SPC-2||BLD^Whole blood^HL70487",
            &second,
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    assert_eq!(
        specimens(&mapped),
        [vec!["SPC-1", "SPC-2"], vec![]],
        "the second order names no specimen: {:?}",
        mapped.outcomes()
    );
}

// NOTE: HL7 v2.5.1 §7.4.3.17: SPM-17 is a range, whose start alone is the moment of the collection.
#[tokio::test]
async fn a_specimen_says_when_it_was_taken_in_every_version() {
    let first = order("PLC-1", "FIL-1", "A");
    let (from, to) = ("2026-09-25T07:00:00+02:00", "2026-09-25T09:00:00+02:00");
    let at = |time: &str| time.replace(['-', ':', 'T'], "");
    let (from_v2, to_v2) = (at(from), at(to));
    let whole = format!("{from_v2}^{to_v2}");
    for (event, version) in [
        ("ORU^R01", "2.5"),
        ("ORU^R01", "2.5.1"),
        ("ORU^R01", "2.6"),
        ("ORU^R01", "2.8"),
        ("OUL^R22^OUL_R22", "2.5.1"),
    ] {
        for (range, moment) in [(&from_v2, true), (&whole, false)] {
            let specimen = format!("SPM|1|SPC-1||BLD^Whole blood^HL70487|||||||||||||{range}");
            let result = "OBX|1|NM|A1^One^L||1|mmol/L|||||F";
            let segments = if event.starts_with("OUL") {
                [specimen.as_str(), &first, result]
            } else {
                [&first, result, specimen.as_str()]
            };
            let mapped = run(event, version, &segments).await;
            let named: Vec<&Value> = resources(mapped.bundle(), "Specimen")
                .into_iter()
                .filter(|specimen| !items(specimen, "identifier").is_empty())
                .filter_map(|specimen| specimen.get("collection"))
                .collect();
            let [collection] = named.as_slice() else {
                panic!("{event} {version}: one collection: {:?}", mapped.outcomes());
            };
            let period = collection.get("collectedPeriod");
            let read = if moment {
                (text(collection, "collectedDateTime"), None)
            } else {
                (
                    period.and_then(|period| text(period, "start")),
                    period.and_then(|period| text(period, "end")),
                )
            };
            assert_eq!(
                (Some(from), (!moment).then_some(to)),
                read,
                "{event} {version}: {:?}",
                mapped.outcomes()
            );
        }
    }
}

// NOTE: HL7 v2.5.1 §7.4.2.5: each value of a repeated OBX-5 is read on its own, so the unit of a number
// is no number of the interval beside it.
#[tokio::test]
async fn the_unit_of_a_result_stands_with_each_value_as_that_value_is() {
    let first = order("PLC-1", "FIL-1", "A");
    let mapped = run(
        "ORU^R01",
        "2.5.1",
        &[&first, "OBX|1|SN|A1^One^L||^5~^10^-^20|mg/L|3-25||||F"],
    )
    .await;
    let results = resources(mapped.bundle(), "Observation");
    let [result] = results.as_slice() else {
        panic!("one result: {:?}", mapped.outcomes());
    };
    let [number, interval] = items(result, "component") else {
        panic!("two values: {result:?}");
    };
    let unit = |quantity: Option<&Value>| {
        quantity
            .and_then(|quantity| text(quantity, "unit"))
            .map(str::to_owned)
    };
    assert_eq!(Some("mg/L"), unit(number.get("valueQuantity")).as_deref());
    assert!(number.get("valueRange").is_none(), "{number:?}");
    let range = interval.get("valueRange").expect("an interval");
    for end in ["low", "high"] {
        assert_eq!(Some("mg/L"), unit(range.get(end)).as_deref(), "{end}");
    }
    assert!(interval.get("valueQuantity").is_none(), "{interval:?}");
    assert_eq!(1, items(result, "referenceRange").len(), "{result:?}");
}

// NOTE: HL7 v2.5.1 §7.3.7: the ORDER group stands in the group of its specimen.
#[tokio::test]
async fn an_order_below_its_specimen_names_that_one_alone() {
    let (first, second) = (order("PLC-1", "FIL-1", "A"), order("PLC-2", "FIL-2", "B"));
    let mapped = run(
        "OUL^R22^OUL_R22",
        "2.5.1",
        &[
            "SPM|1|SPC-1||BLD^Whole blood^HL70487",
            &first,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            "SPM|2|SPC-2||BLD^Whole blood^HL70487",
            &second,
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    assert_eq!(
        specimens(&mapped),
        [["SPC-1"], ["SPC-2"]],
        "{:?}",
        mapped.outcomes()
    );
}

// NOTE: HL7 v2.5.1 §7.4.1.15: OBR-15 names the specimen where no SPM does. The guide makes a
// Specimen of the other fields of an OBR as well, and that one names none.
#[tokio::test]
async fn an_older_order_names_its_specimen_in_the_obr() {
    let named = "OBR|1|PLC-1|FIL-1|A^Panel^L|||20260925120000+0200||||||||BLD^Whole blood^HL70070||||||||||F";
    let unnamed = "OBR|2|PLC-2|FIL-2|B^Panel^L|||20260925120000+0200||||||||||||||||||F";
    let mapped = run(
        "ORU^R01",
        "2.4",
        &[
            named,
            "OBX|1|NM|A1^One^L||1|mmol/L|||||F",
            unnamed,
            "OBX|1|NM|B1^Three^L||3|mmol/L|||||F",
        ],
    )
    .await;
    let referred: Vec<usize> = resources(mapped.bundle(), "DiagnosticReport")
        .into_iter()
        .map(|report| items(report, "specimen").len())
        .collect();
    assert_eq!(referred, [1, 0], "{:?}", mapped.outcomes());
}

// NOTE: HL7 v2.5.1 §7.4.3: the SPM describes the specimen, so OBR-15 says nothing beside one.
#[tokio::test]
async fn a_specimen_has_what_its_order_says_of_it_when_no_spm_does() {
    let order = "OBR|1|PLC-1|FIL-1|A^Panel^L|||20260925120000+0200||||||||ZZT&Scrapings&L^ADD^By brush^ZZS&Left cheek&L||||||||||F";
    let result = "OBX|1|NM|A1^One^L||1|mmol/L|||||F";
    for (segments, expected) in [
        (vec![order, result], [true, true, true]),
        (vec![order, result, "SPM|1|SPC-1||ZZU^Urine^L"], [false; 3]),
        (
            vec![
                "OBR|1|PLC-1|FIL-1|A^Panel^L|||||||||||ZZT^Scrapings^HL70070||||||||||F",
                result,
            ],
            [false; 3],
        ),
    ] {
        let mapped = run("ORU^R01^ORU_R01", "2.5.1", &segments).await;
        let specimens = resources(mapped.bundle(), "Specimen");
        let written = serde_json::to_string(&specimens).expect("JSON");
        let words = ["Scrapings", "By brush", "Left cheek"].map(|one| written.contains(one));
        assert_eq!(words, expected, "{written}");
        assert!(!written.contains("HL70070"), "no method: {written}");
    }
}
