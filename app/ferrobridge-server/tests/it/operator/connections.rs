// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/connections`, one connection with its last checks, and a
//! check on demand.

use std::error::Error;

use ferrobridge_operator_api::connections::{
    ConnectionDetail, Connections, Direction, Kind, State,
};
use ferrobridge_server::hl7v2::Listening;
use http::StatusCode;

use super::{Case, OPERATOR, bytes};

#[tokio::test]
async fn the_list_names_each_connection_before_its_first_check() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    let response = case.get("/operator/connections", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status());
    let listed: Connections = serde_json::from_slice(&bytes(response).await?)?;
    let [listener] = listed.connections.as_slice() else {
        return Err(format!("one connection, got {listed:?}").into());
    };
    assert_eq!(
        (
            "hl7v2-listener",
            Kind::Hl7v2Listener,
            Some("mllp://127.0.0.1:2575"),
            Direction::In,
            "hl7v2",
        ),
        (
            listener.id.as_str(),
            listener.kind,
            listener.address.as_deref(),
            listener.direction,
            listener.section.as_str(),
        ),
    );
    assert_eq!(vec![String::from("hl7v2")], listener.lanes);
    assert!(listener.checked.is_none(), "no check ran yet");
    Ok(())
}

#[tokio::test]
async fn readiness_keeps_its_check_in_the_history() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    let readiness = case.get("/operator/readiness", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, readiness.status());
    let response = case
        .get("/operator/connections/hl7v2-listener", Some(OPERATOR))
        .await?;
    assert_eq!(StatusCode::OK, response.status());
    let detail: ConnectionDetail = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(1, detail.checks.len());
    assert_eq!(
        Some(State::Down),
        detail.connection.checked.map(|check| check.state),
    );
    Ok(())
}

#[tokio::test]
async fn check_now_runs_the_check_and_keeps_it() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    for _ in 0..2 {
        let response = case
            .post("/operator/connections/hl7v2-listener/check", OPERATOR)
            .await?;
        assert_eq!(StatusCode::OK, response.status());
    }
    let response = case
        .post("/operator/connections/hl7v2-listener/check", OPERATOR)
        .await?;
    let detail: ConnectionDetail = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(
        3,
        detail.checks.len(),
        "each check is kept, the newest first"
    );
    let newest = detail.checks.first().ok_or("a check")?;
    assert_eq!(State::Down, newest.state);
    assert_eq!(
        Some("the MLLP listener is not accepting connections"),
        newest.detail.as_deref(),
    );
    Ok(())
}

#[tokio::test]
async fn check_all_runs_every_check() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    let response = case.post("/operator/connections/check", OPERATOR).await?;
    assert_eq!(StatusCode::OK, response.status());
    let checked: Connections = serde_json::from_slice(&bytes(response).await?)?;
    assert!(
        checked
            .connections
            .iter()
            .all(|connection| connection.checked.is_some()),
        "{checked:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_id_no_indicator_carries_answers_404() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    let read = case
        .get("/operator/connections/cdr", Some(OPERATOR))
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, read.status());
    let checked = case
        .post("/operator/connections/cdr/check", OPERATOR)
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, checked.status());
    Ok(())
}

#[tokio::test]
async fn a_check_needs_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let case = Case::checking(Listening::default()).await?;
    let response = case
        .post("/operator/connections/check", "system/*.cruds openid")
        .await?;
    assert_eq!(StatusCode::FORBIDDEN, response.status());
    Ok(())
}
