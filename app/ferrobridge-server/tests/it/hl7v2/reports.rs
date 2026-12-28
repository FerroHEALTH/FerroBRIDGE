// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory message through the shipped set, from MLLP to the
//! CONTRIBUTION: each order becomes a report of its own, with its own number
//! and its own results.
//!
//! The group of an OBR holds the OBX segments of that order (HL7 v2.5.1
//! §7.3.1). Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::sources::Source;
use ferrobridge_server::terminology::Translator;
use serde_json::Value;
use wiremock::{MockServer, ResponseTemplate};

use super::{CONTROL_ID, Lane, Running, face_settings, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::operations::hl7v2_laboratory_out::observations_of;

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
const TEMPLATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
));

/// The id of [`TEMPLATE`].
const TEMPLATE_ID: &str = "ferrobridge_laboratory_report.v1.0.0";

/// The profile the face claims for a laboratory report.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// A final OBR of the filler number `filler`, with the composer the CDR needs.
pub(super) fn order(filler: &str) -> String {
    format!(
        "OBR|1|PLACED-1|{filler}|PANEL^Synthetic panel^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F"
    )
}

/// A final numeric OBX of the test `code`, with its unit and its range.
fn result(code: &str, value: &str, unit: &str, range: &str) -> String {
    format!(
        "OBX|1|NM|{code}^Synthetic {code}^LN||{value}|{unit}|{range}||||F|||20260925130000+0200"
    )
}

/// The compositions of the one CONTRIBUTION the CDR received.
pub(super) async fn compositions(running: &Running) -> Result<Vec<Value>, Box<dyn Error>> {
    let sent = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [contribution] = sent.as_slice() else {
        return Err(format!("{} contributions, not one", sent.len()).into());
    };
    let contribution: Value = serde_json::from_slice(contribution)?;
    Ok(contribution["versions"]
        .as_array()
        .ok_or("the contribution has its versions")?
        .iter()
        .map(|version| version["data"].clone())
        .collect())
}

/// What a report says of one test.
#[derive(Debug, PartialEq)]
struct Analyte {
    /// Its code.
    code: String,
    /// Its value and unit.
    value: (f64, String),
    /// The two ends of its normal range.
    range: (Option<f64>, Option<f64>),
    /// Its range in the words of the sender.
    words: Option<String>,
}

/// Collects the objects below `node` whose archetype node id is `id`.
pub(super) fn nodes<'a>(node: &'a Value, id: &str, found: &mut Vec<&'a Value>) {
    match node {
        Value::Object(object) => {
            if object.get("archetype_node_id").and_then(Value::as_str) == Some(id) {
                found.push(node);
            }
            object.values().for_each(|child| nodes(child, id, found));
        }
        Value::Array(items) => items.iter().for_each(|child| nodes(child, id, found)),
        _ => {}
    }
}

/// Every analyte of `composition`, refusing one without its code, value or unit.
fn analytes(composition: &Value) -> Result<Vec<Analyte>, Box<dyn Error>> {
    let mut found = Vec::new();
    nodes(
        composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut found,
    );
    found
        .into_iter()
        .map(|analyte| {
            let (mut names, mut values, mut texts) = (Vec::new(), Vec::new(), Vec::new());
            nodes(analyte, "at0024", &mut names);
            nodes(analyte, "at0001", &mut values);
            nodes(analyte, "at0003", &mut texts);
            let ([name], [value]) = (names.as_slice(), values.as_slice()) else {
                return Err(format!("an analyte has one name and one result: {analyte}").into());
            };
            let word = |node: &Value, at: &str| node.pointer(at)?.as_str().map(String::from);
            let number = |at: &str| value.pointer(at).and_then(Value::as_f64);
            word(name, "/value/defining_code/code_string")
                .zip(number("/value/magnitude").zip(word(value, "/value/units")))
                .map(|(code, value)| Analyte {
                    code,
                    value,
                    range: (
                        number("/value/normal_range/lower/magnitude"),
                        number("/value/normal_range/upper/magnitude"),
                    ),
                    words: texts
                        .iter()
                        .find(|node| node["name"]["value"] == "Reference range")
                        .and_then(|node| word(node, "/value/value")),
                })
                .ok_or_else(|| format!("an analyte lost a part: {analyte}").into())
        })
        .collect()
}

/// The order number the report of `composition` holds as its filler's.
pub(super) fn filler(composition: &Value) -> Option<&str> {
    let mut found = Vec::new();
    nodes(composition, "at0063", &mut found);
    match found.as_slice() {
        [one] => one.pointer("/value/id")?.as_str(),
        _ => None,
    }
}

/// The compositions the CDR receives of an ORU^R01 of `orders`, which the face
/// answers `AA` over the shipped set.
pub(super) async fn stored(orders: &[String]) -> Result<Vec<Value>, Box<dyn Error>> {
    Ok(answered(orders).await?.1)
}

/// The face over the shipped set, with the source its messages are tried as.
pub(super) async fn started() -> Result<(Running, Arc<Source>), Box<dyn Error>> {
    started_as(face_settings(true)).await
}

/// Has the sender of `lane` claim the profile of a laboratory report.
pub(super) fn reporting(lane: &mut Lane) {
    lane.source()["profiles"] = serde_json::json!({ "DiagnosticReport": PROFILE });
}

/// The facade of `running` with a terminology server, as the server gives its own one, and
/// that server.
pub(super) async fn translating(
    running: &Running,
) -> Result<(Arc<Facade>, MockServer), Box<dyn Error>> {
    let set = programs::read_set(std::path::Path::new(PROJECT))?;
    let sets = std::slice::from_ref(&set);
    let client = running.facade.client().clone();
    let templates = programs::fetch_templates(sets, &client, None).await?;
    let (names, term) = super::terminology_stub().await;
    let facade = Facade::new(
        programs::compile_sets(sets, &templates)?,
        running.facade.store_handle(),
        client,
        running.facade.settings().clone(),
    );
    let facade = facade.with_translator(Translator::new(Some(term)));
    Ok((Arc::new(facade), names))
}

/// The face [`started`] gives, for the sender of `lane`.
pub(super) async fn started_as(mut lane: Lane) -> Result<(Running, Arc<Source>), Box<dyn Error>> {
    reporting(&mut lane);
    let source = super::trial::source(&lane, true)?;
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let routes = lane.routes()?;
    let running = Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        lookup,
        None,
        (std::path::Path::new(PROJECT), TEMPLATE_ID, TEMPLATE),
    ))
    .await?;
    Ok((running, source))
}

/// An ORU^R01 of `orders` in the HL7 `version`.
pub(super) fn message(version: &str, orders: &[String]) -> Vec<u8> {
    let mut message = vec![
        format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|{CONTROL_ID}|P|{version}"
        ),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
    ];
    message.extend_from_slice(orders);
    (message.join("\r") + "\r").into_bytes()
}

/// The answer to an ORU^R01 of `orders`, an `AA`, and the compositions [`stored`]
/// gives.
pub(super) async fn answered(orders: &[String]) -> Result<(String, Vec<Value>), Box<dyn Error>> {
    answered_in("2.5.1", orders).await
}

/// What [`answered`] gives of a message in the HL7 `version`.
pub(super) async fn answered_in(
    version: &str,
    orders: &[String],
) -> Result<(String, Vec<Value>), Box<dyn Error>> {
    let (running, _) = started().await?;
    let ack = running.send(&message(version, orders)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let reports = compositions(&running).await?;
    running.stop().await?;
    Ok((ack, reports))
}

#[tokio::test]
async fn two_orders_become_two_reports_each_with_its_own_results() -> Result<(), Box<dyn Error>> {
    let reports = stored(&[
        order("FILLED-1"),
        result("1111-1", "5.4", "mmol/L", "3.5-5.6"),
        result("2222-2", "13.1", "g/dL", "12-16"),
        order("FILLED-2"),
        result("3333-3", "140", "mmol/L", "135-145"),
        result("4444-4", "71", "mL/min", ">60"),
        result("5555-5", "0.2", "mg/L", "see report"),
    ])
    .await?;
    let read = reports
        .iter()
        .map(|report| Ok((filler(report), analytes(report)?)))
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    let analyte = |code: &str, value, unit: &str, range, words: &str| Analyte {
        code: String::from(code),
        value: (value, String::from(unit)),
        range,
        words: Some(String::from(words)),
    };
    assert_eq!(
        vec![
            (
                Some("FILLED-1"),
                vec![
                    analyte("1111-1", 5.4, "mmol/L", (Some(3.5), Some(5.6)), "3.5-5.6"),
                    analyte("2222-2", 13.1, "g/dL", (Some(12.0), Some(16.0)), "12-16"),
                ]
            ),
            (
                Some("FILLED-2"),
                vec![
                    analyte(
                        "3333-3",
                        140.0,
                        "mmol/L",
                        (Some(135.0), Some(145.0)),
                        "135-145"
                    ),
                    analyte("4444-4", 71.0, "mL/min", (Some(60.0), None), ">60"),
                    analyte("5555-5", 0.2, "mg/L", (None, None), "see report"),
                ]
            ),
        ],
        read,
        "each report the CDR received holds the results of its own order"
    );
    Ok(())
}

// NOTE: HL7 v2.5.1 §7.3.1: the SPECIMEN group stands in the group of its order.
#[tokio::test]
async fn a_report_holds_the_specimen_of_its_own_order() -> Result<(), Box<dyn Error>> {
    let reports = stored(&[
        order("FILLED-1"),
        result("1111-1", "5.4", "mmol/L", "3.5-5.6"),
        String::from("SPM|1|SPC-1||BLD^Whole blood^HL70487|||||||P"),
        order("FILLED-2"),
        result("3333-3", "140", "mmol/L", "135-145"),
    ])
    .await?;
    let kinds: Vec<(Option<&str>, Vec<bool>)> = reports
        .iter()
        .map(|report| {
            let mut specimens = Vec::new();
            nodes(report, "openEHR-EHR-CLUSTER.specimen.v1", &mut specimens);
            let blood = specimens
                .iter()
                .map(|specimen| specimen.to_string().contains("Whole blood"))
                .collect();
            (filler(report), blood)
        })
        .collect();
    assert_eq!(
        vec![
            (Some("FILLED-1"), vec![true]),
            (Some("FILLED-2"), Vec::new()),
        ],
        kinds,
        "the first report names the blood it was measured in, the second names none: {reports:?}"
    );
    Ok(())
}

// Two ways laboratories send a value that is no plain number: a bound in a numeric field, and a
// number as text.
#[tokio::test]
async fn a_value_with_a_bound_or_as_text_reaches_the_record_whole() -> Result<(), Box<dyn Error>> {
    let when = "|||||F|||20260925130000+0200";
    let reports = stored(&[
        order("FILLED-1"),
        format!("OBX|1|NM|1988-5^CRP^LN||<5|mg/L{when}"),
        format!("OBX|2|ST|2093-3^Cholesterol^LN||4.85|mmol/L{when}"),
    ])
    .await?;
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one", reports.len()).into());
    };
    let mut results = Vec::new();
    nodes(report, "at0001", &mut results);
    let values: Vec<&Value> = results
        .iter()
        .filter(|result| result["_type"] == "ELEMENT")
        .map(|result| &result["value"])
        .collect();
    let [crp, cholesterol] = values.as_slice() else {
        return Err(format!("{} values, not two: {report}", values.len()).into());
    };
    assert_eq!(
        (Some(5.0), Some("mg/L"), Some("<")),
        (
            crp["magnitude"].as_f64(),
            crp["units"].as_str(),
            crp["magnitude_status"].as_str()
        ),
        "{crp}"
    );
    assert_eq!(
        Some("4.85 mmol/L"),
        cholesterol["value"].as_str(),
        "{cholesterol}"
    );
    // And read back: what the record holds is what a FHIR reader gets.
    let observations = observations_of(report)?;
    let [crp, cholesterol] = observations.as_slice() else {
        return Err(format!("{} results read back, not two", observations.len()).into());
    };
    let quantity = &crp["valueQuantity"];
    assert_eq!(
        (Some(5.0), Some("<"), Some("mg/L")),
        (
            quantity["value"].as_f64(),
            quantity["comparator"].as_str(),
            quantity["unit"].as_str()
        ),
        "{crp}"
    );
    assert_eq!(
        Some("4.85 mmol/L"),
        cholesterol["valueString"].as_str(),
        "{cholesterol}"
    );
    Ok(())
}

// NOTE: HL7 v2.5.1 §7.4.1.25: OBR-25 "is required whenever the OBR is contained in a report message".
#[tokio::test]
async fn a_report_without_its_status_is_refused_at_that_field() -> Result<(), Box<dyn Error>> {
    let without = order("FILLED-2")
        .strip_suffix('F')
        .map(str::to_owned)
        .ok_or("the status is the last field")?;
    let (running, source) = started().await?;
    let sent = message(
        "2.5.1",
        &[
            order("FILLED-1"),
            result("1111-1", "5.4", "mmol/L", "3.5-5.6"),
            without,
            result("3333-3", "140", "mmol/L", "135-145"),
        ],
    );
    let tried = super::trial::tried(&running, &source, &sent).await?;
    let run = running.serving.face.dry_run(&sent).await?;
    for refused in [tried.refused, run.refused] {
        let refused = refused.ok_or("it is refused")?;
        let named: Vec<(&str, Option<&str>)> = refused
            .errors
            .iter()
            .map(|error| (error.code.as_str(), error.location.as_deref()))
            .collect();
        assert_eq!(vec![("101", Some("OBR[2]-25"))], named);
    }
    let ack = running.send(&sent).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let errors = segments(&ack, "ERR");
    assert!(
        matches!(errors.as_slice(), [one] if one.starts_with("ERR||OBR^2^25|101")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nor is the other report");
    running.stop().await
}

/// A text sent with an OBX for each line is a result for each, so none loses its method (OBX-17).
#[tokio::test]
async fn each_line_of_one_test_keeps_its_own_method() -> Result<(), Box<dyn Error>> {
    let line = |number: usize, method: &str| {
        format!(
            "OBX|{number}|TX|1111-1^Synthetic 1^LN||Synthetic line {number}||||||F|||20260925130000+0200|||{method}^Synthetic {method}^L"
        )
    };
    let reports = stored(&[
        order("FILLED-1"),
        line(1, "METHOD-A"),
        line(2, "METHOD-B"),
        line(3, "METHOD-B"),
    ])
    .await?;
    let mut lines = Vec::new();
    for report in &reports {
        nodes(
            report,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            &mut lines,
        );
    }
    let methods: Vec<Vec<&str>> = lines
        .iter()
        .map(|line| {
            let text = line.to_string();
            let named = ["METHOD-A", "METHOD-B"].into_iter();
            named.filter(|method| text.contains(method)).collect()
        })
        .collect();
    assert_eq!(
        vec![vec!["METHOD-A"], vec!["METHOD-B"], vec!["METHOD-B"]],
        methods,
        "{reports:?}"
    );
    Ok(())
}
