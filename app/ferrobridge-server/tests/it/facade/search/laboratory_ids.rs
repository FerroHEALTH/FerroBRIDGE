// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The id of a laboratory result and of a specimen names that one alone, in
//! every version of the report (#3449): with its report, where the mapping of
//! the report creates it, and found on its own.
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use serde_json::{Value, json};

use super::super::stub::mount_read;
use super::super::{EHR_ID, Harness, VERSION_ONE, harness_built, settings};
use super::{PSEUDONYM, SUBJECT, get, mount_rows, row};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, quantity, result, stored};

/// The two ways to a result: with its report, and on its own.
const SEARCHES: [&str; 2] = [
    "DiagnosticReport?_include=DiagnosticReport:result&patient=",
    "Observation?category=laboratory&patient=",
];

/// A facade over the laboratory set, which knows the record of [`PSEUDONYM`].
async fn laboratory() -> Result<Harness, Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    Ok(harness)
}

/// The composition of a report with `results`, each a LOINC code and a value.
fn report(results: &[(&str, f64)]) -> Result<Value, Box<dyn Error>> {
    let results: Vec<Value> = results
        .iter()
        .map(|(code, value)| {
            let more = json!({"valueQuantity": quantity(*value, "mmol/L")});
            result(code, "Synthetic analyte", more)
        })
        .collect();
    stored(&bundle(&results, json!({}), &[]))
}

/// Returns the `kind` resources `search` finds in `harness`, whose CDR holds
/// `composition`.
async fn found(
    harness: &Harness,
    composition: &Value,
    (search, kind): (&str, &str),
) -> Result<Vec<Value>, Box<dyn Error>> {
    mount_rows(&harness.cdr, &[row(VERSION_ONE, composition)]).await;
    let (status, body) = get(harness, &format!("{search}{SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| resource["resourceType"] == kind)
        .collect())
}

/// Returns the code and the id of each result `search` finds in a record that
/// holds `composition`, in the order of the report.
async fn ids(composition: &Value, search: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let harness = laboratory().await?;
    found(&harness, composition, (search, "Observation"))
        .await?
        .iter()
        .map(|one| {
            let code = one["code"]["coding"][0]["code"].as_str().ok_or("a code")?;
            let id = one["id"].as_str().ok_or("an id")?;
            Ok((code.to_owned(), id.to_owned()))
        })
        .collect()
}

#[tokio::test]
async fn a_result_keeps_its_id_when_one_before_it_is_removed_or_added() -> Result<(), Box<dyn Error>>
{
    for search in SEARCHES {
        let both = ids(&report(&[("2951-2", 138.5), ("2823-3", 4.1)])?, search).await?;
        let [sodium, potassium] = both.as_slice() else {
            return Err(format!("{search}: {both:?}").into());
        };
        assert_ne!(sodium.1, potassium.1, "{search}");
        let left = ids(&report(&[("2823-3", 4.1)])?, search).await?;
        assert_eq!(vec![potassium.clone()], left, "{search}");
        let more = report(&[("2345-7", 5.1), ("2951-2", 138.5), ("2823-3", 4.1)])?;
        let more = ids(&more, search).await?;
        assert_eq!(both, more[1..], "{search}");
        assert!(!both.contains(&more[0]), "{search}");
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_result_keeps_its_id() -> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let first = ids(&report(&[("2951-2", 138.5), ("2823-3", 4.1)])?, search).await?;
        let corrected = ids(&report(&[("2951-2", 138.5), ("2823-3", 5.9)])?, search).await?;
        assert_eq!(2, first.len(), "{search}: {first:?}");
        assert_eq!(first, corrected, "{search}");
    }
    Ok(())
}

#[tokio::test]
async fn of_two_results_of_one_code_the_one_left_takes_the_id_of_neither()
-> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let both = ids(&report(&[("2345-7", 5.1), ("2345-7", 9.9)])?, search).await?;
        let [first, second] = both.as_slice() else {
            return Err(format!("{search}: {both:?}").into());
        };
        assert_ne!(first.1, second.1, "{search}");
        let left = ids(&report(&[("2345-7", 9.9)])?, search).await?;
        let [ref left] = *left.as_slice() else {
            return Err(format!("{search}: {left:?}").into());
        };
        assert!(!both.contains(left), "{search}: {left:?} was in {both:?}");
    }
    Ok(())
}

#[tokio::test]
async fn the_id_of_a_removed_result_answers_404_and_the_others_read_as_themselves()
-> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let harness = laboratory().await?;
        let both = report(&[("2951-2", 138.5), ("2823-3", 4.1)])?;
        let held = found(&harness, &both, (search, "Observation")).await?;
        let [sodium, potassium] = held.as_slice() else {
            return Err(format!("{search}: {held:?}").into());
        };
        mount_read(&harness.cdr, VERSION_ONE, &report(&[("2823-3", 4.1)])?).await;
        let id = |one: &Value| format!("Observation/{}", one["id"].as_str().unwrap_or_default());
        let (status, body) = get(&harness, &id(sodium)).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{search}: {body}");
        let (status, body) = get(&harness, &id(potassium)).await?;
        assert_eq!(StatusCode::OK, status, "{search}: {body}");
        assert_eq!("2823-3", body["code"]["coding"][0]["code"], "{body}");
    }
    Ok(())
}

/// Returns the reference of each result `search` finds in `harness`, whose CDR
/// holds a report with the glucose values `values`, by its value.
async fn glucose(
    harness: &Harness,
    values: &[f64],
    search: &str,
) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let results: Vec<_> = values.iter().map(|value| ("2345-7", *value)).collect();
    let held = found(harness, &report(&results)?, (search, "Observation")).await?;
    assert_eq!(values.len(), held.len(), "{search}: {held:?}");
    held.iter()
        .map(|one| {
            let id = one["id"].as_str().ok_or("an id")?;
            let value = one["valueQuantity"]["value"].to_string();
            Ok((value, format!("Observation/{id}")))
        })
        .collect()
}

#[tokio::test]
async fn two_glucose_values_keep_their_ids_when_a_corrected_report_sends_them_the_other_way_round()
-> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let before = glucose(&laboratory().await?, &[5.1, 9.9], search).await?;
        let turned = glucose(&laboratory().await?, &[9.9, 5.1], search).await?;
        assert_eq!(before, turned, "{search}");
    }
    Ok(())
}

#[tokio::test]
async fn the_id_of_a_corrected_glucose_value_beside_another_answers_404()
-> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let harness = laboratory().await?;
        let before = glucose(&harness, &[5.1, 9.9], search).await?;
        let corrected = report(&[("2345-7", 9.9), ("2345-7", 5.3)])?;
        mount_read(&harness.cdr, VERSION_ONE, &corrected).await;
        let (status, body) = get(&harness, &before["5.1"]).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{search}: {body}");
        let (status, body) = get(&harness, &before["9.9"]).await?;
        assert_eq!(StatusCode::OK, status, "{search}: {body}");
        assert_eq!(json!(9.9), body["valueQuantity"]["value"], "{body}");
    }
    Ok(())
}

/// The one exception the book states: the id of a result that stands alone names
/// the one of its code and specimen, and the record does not tell a corrected
/// result from another one in its place.
#[tokio::test]
async fn the_id_of_a_glucose_value_that_stands_alone_names_the_one_that_is_left_alone()
-> Result<(), Box<dyn Error>> {
    for search in SEARCHES {
        let first = glucose(&laboratory().await?, &[5.1], search).await?;
        let both = glucose(&laboratory().await?, &[5.1, 9.9], search).await?;
        let left = glucose(&laboratory().await?, &[9.9], search).await?;
        assert_eq!(first["5.1"], left["9.9"], "{search}");
        let alone = &first["5.1"];
        assert!(both.values().all(|id| id != alone), "{search}: {both:?}");
    }
    Ok(())
}

/// Returns the composition of a report whose specimen has the type `kind` and,
/// when it has one, the number `number`.
fn of_specimen(kind: &str, number: Option<&str>) -> Result<Value, Box<dyn Error>> {
    let url = "urn:uuid:5b0c3f7e-0000-4000-8000-000000000202";
    let mut specimen = json!({
        "resourceType": "Specimen",
        "type": {"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0487",
            "code": kind, "display": "Synthetic specimen"}]}});
    if let Some(number) = number {
        specimen["accessionIdentifier"] = json!({"system": "urn:oid:2.999.2", "value": number});
    }
    let more = json!({"valueQuantity": quantity(5.1, "mmol/L")});
    stored(&bundle(
        &[result("2345-7", "Glucose", more)],
        json!({"specimen": [{"reference": url}]}),
        &[(url, specimen)],
    ))
}

/// Returns the one specimen and the one result the report in `composition` names.
async fn specimen_and_result(composition: &Value) -> Result<(String, String), Box<dyn Error>> {
    let harness = laboratory().await?;
    let search = ("DiagnosticReport?patient=", "DiagnosticReport");
    let held = found(&harness, composition, search).await?;
    let [ref report] = *held.as_slice() else {
        return Err(format!("one report: {held:?}").into());
    };
    let named = |element: &str| {
        let reference = report[element][0]["reference"].as_str();
        reference
            .map(str::to_owned)
            .ok_or_else(|| format!("{element}: {report}"))
    };
    Ok((named("specimen")?, named("result")?))
}

#[tokio::test]
async fn another_specimen_in_the_same_place_has_another_id_and_so_has_its_result()
-> Result<(), Box<dyn Error>> {
    let blood = specimen_and_result(&of_specimen("BLDC", None)?).await?;
    let urine = specimen_and_result(&of_specimen("UR", None)?).await?;
    assert_ne!(blood.0, urine.0);
    assert_ne!(blood.1, urine.1);
    let first = specimen_and_result(&of_specimen("BLDC", Some("SYNTH-1"))?).await?;
    let other = specimen_and_result(&of_specimen("BLDC", Some("SYNTH-2"))?).await?;
    assert_ne!(first, other);
    let corrected = specimen_and_result(&of_specimen("BLDV", Some("SYNTH-1"))?).await?;
    assert_eq!(first, corrected, "a numbered specimen is the same one");
    Ok(())
}
