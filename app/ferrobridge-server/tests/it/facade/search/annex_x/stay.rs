// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a patient is still there: a visit is over when it has an end, and
//! a client that says otherwise is refused.

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;

use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::groups::group_encounter;
use super::groups::group_immunisation;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::serve;
use crate::facade::call;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_visit_is_over_when_it_has_an_end() -> Result<(), Box<dyn Error>> {
    for (period, status) in [
        (
            serde_json::json!({ "start": "2026-09-01T08:00:00Z", "end": "2026-09-03T12:00:00Z" }),
            "finished",
        ),
        (
            serde_json::json!({ "start": "2026-09-01T08:00:00Z" }),
            "in-progress",
        ),
    ] {
        let mut group = group_encounter();
        group.resource["status"] = status.into();
        group.resource["period"] = period.clone();
        let read = serve(&group).await?;
        assert_eq!(Some(status), read["status"].as_str(), "{read}");
        assert_eq!(period.get("end"), read["period"].get("end"), "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn a_status_the_record_would_contradict_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for status in ["finished", "planned", "arrived", "onleave", "cancelled"] {
        let mut resource = group_encounter().resource;
        resource["meta"]["profile"] = vec![group_encounter().profile].into();
        resource["status"] = status.into();
        resource["period"]
            .as_object_mut()
            .ok_or("the period")?
            .remove("end");
        let (answer, body) = call(
            harness.app(),
            Request::post("/fhir/Encounter")
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answer, "{status}: {body}");
        assert!(
            body.to_string().contains(&format!("`{status}`")),
            "{status}: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_vaccination_is_no_stay_that_goes_on() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group_immunisation());
    let archetype = group_encounter().archetype;
    mount_rows(&harness.cdr, &[entry_row(&composition, archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Encounter?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    for found in matches(&body) {
        assert_eq!(
            Some("finished"),
            found["resource"]["status"].as_str(),
            "{body}"
        );
    }
    Ok(())
}
