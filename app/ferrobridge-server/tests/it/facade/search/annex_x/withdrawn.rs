// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result of a laboratory report that was withdrawn or cancelled in the
//! record (#3400). The status of the report stands in the composition and that
//! of the result in its analyte, and a client that reads the result alone sees
//! the second one only.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store as _;
use http::StatusCode;
use serde_json::Value;

use super::super::super::EHR_ID;
use super::super::super::VERSION_ONE;
use super::super::super::harness_built;
use super::super::super::outbound::put;
use super::super::super::outbound::sent;
use super::super::super::settings;
use super::super::super::stub::mount_read;
use super::super::PSEUDONYM;
use super::super::SUBJECT;
use super::super::get;
use super::super::mount_rows;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::groups::diagnostic_report;
use super::groups::group_laboratory_observation;
use crate::operations::laboratory::PROJECT;

/// The archetype of an analyte, the node a search for results selects.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The context of a report of the set `laboratory`.
const REPORT: &str = "ferrobridge_eu_laboratory.context";

/// The status of the report in the record, that of its result, and what the result
/// is answered with.
const WITHDRAWN: [(&str, &str, &str); 5] = [
    ("final", "final", "final"),
    ("entered-in-error", "final", "entered-in-error"),
    ("entered-in-error", "cancelled", "entered-in-error"),
    ("cancelled", "final", "cancelled"),
    ("cancelled", "entered-in-error", "entered-in-error"),
];

/// The report of the suite with a result of the status `result`.
fn report_with(result: &str) -> Result<Value, Box<dyn Error>> {
    let mut report = diagnostic_report().resource;
    let held = report["contained"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|contained| contained["resourceType"] == "Observation")
        .ok_or("the result")?;
    held["status"] = result.into();
    Ok(report)
}

/// Gives the report `composition` holds the status `status`, as somebody does in
/// the record by hand.
fn restate(composition: &mut Value, status: &str) -> Result<(), Box<dyn Error>> {
    let held = composition["context"]["other_context"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0005")
        .ok_or("the record holds the report's status")?;
    held["value"]["value"] = status.into();
    held["value"]["defining_code"]["code_string"] = status.into();
    Ok(())
}

/// The status of each `Observation` among `resources`.
fn statuses<'a>(resources: impl IntoIterator<Item = &'a Value>) -> Vec<&'a str> {
    resources
        .into_iter()
        .filter(|resource| resource["resourceType"] == "Observation")
        .filter_map(|resource| resource["status"].as_str())
        .collect()
}

#[tokio::test]
async fn a_result_of_a_withdrawn_report_is_read_and_found_as_withdrawn()
-> Result<(), Box<dyn Error>> {
    for (report, result, expected) in WITHDRAWN {
        for (search, archetype) in [
            ("Observation?category=laboratory&patient=", ANALYTE),
            (
                "DiagnosticReport?category=LAB&_include=DiagnosticReport:result&patient=",
                diagnostic_report().archetype,
            ),
        ] {
            let harness = annex_x().await?;
            let mut group = group_laboratory_observation();
            group.resource = report_with(result)?;
            let mut composition = composition_of(&harness, &group);
            restate(&mut composition, report)?;
            mount_rows(&harness.cdr, &[entry_row(&composition, archetype)?]).await;
            mount_read(&harness.cdr, VERSION_ONE, &composition).await;
            let (status, body) = get(&harness, &format!("{search}{SUBJECT}")).await?;
            assert_eq!(StatusCode::OK, status, "{body}");
            let resources: Vec<&Value> = body["entry"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| &entry["resource"])
                .collect();
            assert_eq!(
                vec![expected],
                statuses(resources.iter().copied()),
                "{report}, {result}, {search}: {body}"
            );
            let id = resources
                .iter()
                .find(|resource| resource["resourceType"] == "Observation")
                .and_then(|resource| resource["id"].as_str())
                .ok_or("the result has an id")?;
            let (status, read) = get(&harness, &format!("Observation/{id}")).await?;
            assert_eq!(StatusCode::OK, status, "{read}");
            assert_eq!(expected, read["status"], "{report}, {result}: {read}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_a_withdrawn_report_goes_out_as_withdrawn_with_each_set()
-> Result<(), Box<dyn Error>> {
    for (report, result, expected) in WITHDRAWN {
        let harness = annex_x().await?;
        let mut group = diagnostic_report();
        group.resource = report_with(result)?;
        let mut composition = composition_of(&harness, &group);
        restate(&mut composition, report)?;
        let Some(bundle) = sent(harness, &composition).await? else {
            return Ok(());
        };
        let results = put(&bundle, "Observation");
        assert_eq!(vec![expected], statuses(results), "annex-x: {bundle}");
        // The set `laboratory` sends a report as a document, and the status of a document has no
        // code for a cancelled one, so such a report is not sent with it.
        if report == "cancelled" {
            continue;
        }
        let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
        harness
            .store
            .record_ehr(
                &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
                &EhrId::new(EHR_ID)?,
            )
            .await?;
        let mut composition = harness.composition_under(REPORT, &report_with(result)?);
        restate(&mut composition, report)?;
        let Some(bundle) = sent(harness, &composition).await? else {
            return Ok(());
        };
        let results = put(&bundle, "Observation");
        assert_eq!(vec![expected], statuses(results), "laboratory: {bundle}");
    }
    Ok(())
}
