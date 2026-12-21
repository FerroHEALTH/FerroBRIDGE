// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/overview`: the traffic record, the mappings running, the
//! connections and what needs the operator.

use std::error::Error;

use ferrobridge_operator_api::overview::{Overview, TrafficLane};
use ferrobridge_server::traffic::Outcome;
use http::StatusCode;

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
