// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/overview`: the traffic record, the mappings running, the
//! connections and what needs the operator.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::etl::RunKind;
use ferrobridge_operator_api::overview::{Overview, TrafficLane};
use ferrobridge_server::etl::history::{self, Store};
use ferrobridge_server::etl::report::RunReport;
use ferrobridge_server::traffic::Outcome;
use ferrobridge_testkit::containers;
use http::StatusCode;
use omop_cdm::ddl::SchemaName;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::PersonPolicy;

use super::etl_runs::cdm;
use super::{Case, OPERATOR, bytes};

#[tokio::test]
async fn the_overview_reads_today_s_traffic_of_each_lane() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let now = jiff::Timestamp::now();
    case.traffic
        .record(TrafficLane::Fhir, Outcome::Mapped, 4, &now);
    case.traffic
        .record(TrafficLane::Hl7v2, Outcome::Refused, 1, &now);
    let response = case.get("/operator/overview", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status());
    let overview: Overview = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!((4, 1), (overview.today.mapped, overview.today.refused));
    let fhir = overview
        .lanes
        .iter()
        .find(|lane| lane.lane == TrafficLane::Fhir)
        .ok_or("the FHIR lane is listed")?;
    assert_eq!(4, fhir.counts.mapped);
    assert_eq!(24, overview.hours.len());
    assert_eq!(4, overview.hours.last().map_or(0, |hour| hour.fhir));
    assert_eq!(
        0,
        overview.hours.last().map_or(1, |hour| hour.hl7v2),
        "a refused HL7 v2 message is no accepted one"
    );
    assert_eq!(None, overview.change_feed, "the case runs no change feed");
    assert_eq!(1, overview.mappings.fhirconnect, "the one compiled context");
    assert_eq!(0, overview.connections.total, "the case registers no check");
    Ok(())
}

#[tokio::test]
async fn the_overview_carries_no_clinical_value() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case.get("/operator/overview", Some(OPERATOR)).await?;
    let body = String::from_utf8(bytes(response).await?)?;
    for field in ["\"ehr_id\"", "\"patient\"", "\"subject\":\"Patient"] {
        assert!(!body.contains(field), "{field} in {body}");
    }
    Ok(())
}

#[tokio::test]
async fn the_overview_counts_every_run_of_the_period() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let mut writer = CdmWriter::connect(
        postgres.url(),
        SchemaName::new("cdm")?,
        SchemaName::new("ferrobridge")?,
        PersonPolicy::CreateOnFirstSight,
    )
    .await?;
    writer.init().await?;
    let now = jiff::Timestamp::now();
    let record = async |index: u16, at: jiff::Timestamp| {
        let mut report = RunReport::new(format!("0b6c5a3e-1d3f-4c7e-9a43-{index:012}"));
        report.compositions.committed = 2;
        report.compositions.refused = 1;
        let run = history::document(&report, RunKind::Compositions, at, at);
        history::record(&writer, &run).await
    };
    let every = history::LISTED + 1;
    for index in 0..every {
        record(index, now).await?;
    }
    record(every, now - jiff::SignedDuration::from_hours(24 * 7)).await?;
    let case = Case::keeping(Arc::new(Store::new(&cdm(postgres.url())?)?)).await?;
    let response = case.get("/operator/overview", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status());
    let overview: Overview = serde_json::from_slice(&bytes(response).await?)?;
    // Midnight may pass between the runs and the read, so the two days count together.
    let before = overview.yesterday.unwrap_or_default();
    assert_eq!(
        (2 * u64::from(every), u64::from(every)),
        (
            overview.today.mapped + before.mapped,
            overview.today.refused + before.refused
        ),
        "a run of last week is out of the period"
    );
    Ok(())
}

#[tokio::test]
async fn runs_that_cannot_be_counted_refuse_the_overview() -> Result<(), Box<dyn Error>> {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let store = Store::new(&cdm(&format!(
        "postgres://ferrobridge@127.0.0.1:{closed}/ferrobridge?sslmode=disable"
    ))?)?;
    let case = Case::keeping(Arc::new(store)).await?;
    let response = case.get("/operator/overview", Some(OPERATOR)).await?;
    assert_eq!(
        StatusCode::SERVICE_UNAVAILABLE,
        response.status(),
        "no figure stands in for the runs"
    );
    Ok(())
}
