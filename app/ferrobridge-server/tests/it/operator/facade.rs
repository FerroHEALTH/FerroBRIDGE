// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The routes of a lane the bridge does not run: the facade's and the HL7 v2
//! face's.

use std::error::Error;

use http::StatusCode;

use super::{Case, OPERATOR};

#[tokio::test]
async fn a_bridge_without_a_facade_answers_404() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in ["/operator/facade", "/operator/facade/security"] {
        let response = case.get(path, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn a_bridge_without_an_hl7v2_face_answers_404_for_its_messages() -> Result<(), Box<dyn Error>>
{
    let case = Case::new().await?;
    let response = case.get("/operator/hl7v2", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    Ok(())
}
