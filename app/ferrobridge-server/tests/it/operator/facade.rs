// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/facade` and `GET /operator/facade/security` on a bridge
//! that mounts no facade.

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
