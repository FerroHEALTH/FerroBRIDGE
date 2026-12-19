// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/omop`, its tables and its vocabulary on a bridge with no
//! CDM database.

use std::error::Error;

use http::StatusCode;

use super::{Case, OPERATOR};

#[tokio::test]
async fn a_bridge_without_a_cdm_answers_404() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in [
        "/operator/omop",
        "/operator/omop/tables",
        "/operator/omop/vocabulary",
    ] {
        let response = case.get(path, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    Ok(())
}
