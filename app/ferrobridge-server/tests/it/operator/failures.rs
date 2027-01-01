// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures routes of the operator API on a bridge without a state
//! store, and behind the operator scope. The queue's own cases run over the
//! store (`crate::failures`).

use std::error::Error;

use http::StatusCode;

use super::{Case, OPERATOR};

#[tokio::test]
async fn a_bridge_without_state_keeps_no_failures_queue() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in ["/operator/failures", "/operator/failures/1"] {
        let response = case.get(path, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    for path in [
        "/operator/failures/retry",
        "/operator/failures/dismiss",
        "/operator/failures/one-patient-now",
        "/operator/failures/assign",
        "/operator/failures/1/notes",
        "/operator/failures/1/answer",
    ] {
        let response = case.post(path, OPERATOR).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn the_failures_queue_needs_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .get("/operator/failures", Some("system/*.cruds openid"))
        .await?;
    assert_eq!(StatusCode::FORBIDDEN, response.status());
    Ok(())
}
