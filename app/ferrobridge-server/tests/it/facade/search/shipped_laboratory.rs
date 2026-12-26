// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-laboratory` set through the facade: a client finds a
//! report of a patient and reads each of its results on its own (#3242).
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use serde_json::{Value, json};

use super::super::{EHR_ID, VERSION_ONE, harness_built, settings};
use super::{PSEUDONYM, SUBJECT, get, matches, mount_rows, row};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, quantity, result, stored};

#[tokio::test]
async fn a_report_is_found_with_its_results_and_each_says_when_and_what()
-> Result<(), Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    let titre = json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}});
    let composition = stored(&bundle(
        &[
            result(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(4.1, "mmol/L")}),
            ),
            result("22587-0", "Titre", titre),
        ],
        json!({}),
        &[],
    ))?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(
        &harness,
        &format!("DiagnosticReport?patient={SUBJECT}&_include=DiagnosticReport:result"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    let read: Vec<Value> = body["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .filter(|entry| entry["search"]["mode"] == "include")
        .map(|entry| {
            let one = &entry["resource"];
            json!([
                one["code"]["coding"][0]["code"],
                one["category"][0]["coding"][0]["code"],
                one["effectiveDateTime"],
            ])
        })
        .collect();
    let taken = "2026-09-30T08:15:00+02:00";
    assert_eq!(
        vec![
            json!(["2823-3", "laboratory", taken]),
            json!(["22587-0", "laboratory", taken]),
        ],
        read,
        "{body}"
    );
    Ok(())
}
