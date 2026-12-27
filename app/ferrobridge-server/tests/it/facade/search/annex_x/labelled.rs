// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A security label the record cannot hold refuses the write of every type of the
//! set, so none reads as a resource nobody restricted (#3355).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::json;

use super::super::super::assert_nothing_written;
use super::super::super::call;
use super::super::super::stub::mount_ehr;
use super::annex_x;
use super::groups::diagnostic_report;
use super::groups::groups;

#[tokio::test]
async fn a_label_refuses_the_write_of_every_type() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    mount_ehr(&harness.cdr).await;
    let mut failed = Vec::new();
    for group in groups().into_iter().chain([diagnostic_report()]) {
        let mut resource = group.resource;
        if resource.get("meta").is_none() {
            resource["meta"] = json!({ "profile": [group.profile] });
        }
        resource["meta"]["security"] = json!([{
            "system": "http://terminology.hl7.org/CodeSystem/v3-Confidentiality",
            "code": "V"
        }]);
        let kind = resource["resourceType"].as_str().ok_or("a type")?;
        let label = format!("{kind}.meta.security[0]");
        let (status, body) = call(
            harness.app(),
            Request::post(format!("/fhir/{kind}"))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        if status != StatusCode::UNPROCESSABLE_ENTITY || !body.to_string().contains(&label) {
            failed.push(format!("{}: {status}: {body}", group.name));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert_nothing_written(&harness).await;
    Ok(())
}
