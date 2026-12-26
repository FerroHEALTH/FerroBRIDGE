// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report of the shipped `laboratory` set goes out inside its
//! document, whose context takes the place of the report's own (#3090), and
//! still says what the report says.
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store as _;
use serde_json::json;

use super::outbound::{put, sent};
use super::{EHR_ID, harness_built, settings};
use crate::operations::hl7v2_laboratory::{bundle, quantity, result};
use crate::operations::laboratory::{PROJECT, map_report};

#[tokio::test]
async fn a_report_goes_out_with_the_number_of_its_order() -> Result<(), Box<dyn Error>> {
    let order = json!([{"type": "ServiceRequest", "identifier": {
        "system": "http://example.org/fhir/sid/ferrobridge-lab-orders",
        "value": "ORD-1"
    }}]);
    let lipids = json!({"coding": [{
        "system": "http://loinc.org",
        "code": "24331-1",
        "display": "Lipid panel - Serum or Plasma"
    }]});
    let cholesterol = json!({
        "effectiveDateTime": "2026-09-30T08:15:00+02:00",
        "valueQuantity": quantity(182.0, "mg/dL")
    });
    let more = json!({
        "meta": {"profile": ["http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab"]},
        "identifier": [{"value": "synthetic-report-0004"}],
        "basedOn": order,
        "code": lipids
    });
    let received = bundle(&[result("2093-3", "Cholesterol", cholesterol)], more, &[]);
    let stored = map_report(&received)??.composition;

    let harness = harness_built(PROJECT, settings(), None).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", "p-1")?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    let Some(sent) = sent(harness, &stored).await? else {
        return Ok(());
    };
    assert_eq!(1, put(&sent, "Composition").len(), "the document: {sent}");
    let reports = put(&sent, "DiagnosticReport");
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one: {sent}", reports.len()).into());
    };
    assert_eq!(order, report["basedOn"], "{report}");
    assert_eq!(
        lipids["coding"][0]["code"],
        report["code"]["coding"][0]["code"]
    );
    assert_eq!("synthetic-report-0004", report["identifier"][0]["value"]);
    Ok(())
}
