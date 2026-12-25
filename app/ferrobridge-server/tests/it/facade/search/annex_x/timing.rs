// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A measurement of the try branch alone: one search over one hundred records.

use std::error::Error;

use axum::body::Body;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::group_named;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

#[tokio::test]
async fn timing_of_one_search() -> Result<(), Box<dyn Error>> {
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let group = group_named("EHDSCondition")?;
    for place in 0..100 {
        let mut resource = about(group.resource.clone(), "SYN-TIMING");
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
        resource["id"] = format!("t{place}").into();
        let (status, body) = call(
            app_over(&facade),
            Request::post("/fhir/Condition")
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::CREATED, status, "{body}");
    }
    let person = crate::support::pseudonym_of(PATIENT_SYSTEM, "SYN-TIMING");
    for asked in ["_count=20", "_count=20&_total=accurate", "_count=0"] {
        let mut taken = Vec::new();
        for round in 0..120 {
            let request = Request::get(format!("/fhir/Condition?patient=Patient/{person}&{asked}"))
                .body(Body::empty())?;
            let started = std::time::Instant::now();
            let (status, body) = call(app_over(&facade), request).await?;
            let took = started.elapsed();
            assert_eq!(StatusCode::OK, status, "{body}");
            if round >= 20 {
                taken.push(took);
            }
        }
        taken.sort();
        println!("TIMING {asked}: median {:?}, p90 {:?}, least {:?}", taken[50], taken[90], taken[0]);
    }
    Ok(())
}
