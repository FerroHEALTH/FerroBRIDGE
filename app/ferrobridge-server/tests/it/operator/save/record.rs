// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A save is kept in the operator action record with its actor, the file
//! and the reason the operator gave, and never the file's content. No
//! specification governs the record: our own design.

use std::error::Error;

use axum::body::Body;
use http::{Request, StatusCode};

use super::{Case, MODEL, REASON};
use crate::operator::bytes;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
async fn a_save_is_kept_in_the_record_with_its_actor_file_and_reason() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::new().await? else {
        return Ok(());
    };
    let response = case.create("ferrobridge_console.yml", MODEL).await?;
    assert_eq!(StatusCode::OK, response.status());
    let read = case
        .send(Request::get("/operator/audit?action=save").body(Body::empty())?)
        .await?;
    assert_eq!(StatusCode::OK, read.status());
    let page: serde_json::Value = serde_json::from_slice(&bytes(read).await?)?;
    let saves = page["actions"].as_array().expect("the page lists actions");
    assert_eq!(1, saves.len(), "{page}");
    assert_eq!("synthetic-client-sub", saves[0]["actor"], "{page}");
    assert_eq!(REASON, saves[0]["reason"], "{page}");
    assert_eq!(200, saves[0]["status"], "{page}");
    let object = saves[0]["object"].as_str().unwrap_or_default();
    assert!(
        object.starts_with("file=fhirconnect/ferrobridge_console.yml old_sha256=- new_sha256="),
        "{page}"
    );
    assert!(!page.to_string().contains("problemDiagnose"), "{page}");
    Ok(())
}
