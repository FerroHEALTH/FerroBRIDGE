// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A list of vaccinations that comes after a merge was undone, while one of them
//! still stands in the record of the other person.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::{INFLUENZA, PATIENT, Running, VACCINATIONS, send, start, stored, vxu};
use crate::facade::{EHR_ID, ehr_body};
use crate::support::{PIX_PATH, pseudonym_answer};

/// The record of the patient after the merge was undone.
const OWN_EHR: &str = "bbbbbbbb-0000-4000-8000-000000000002";

/// The pseudonym of the patient after the merge was undone.
const OWN_PSEUDONYM: &str = "synthetic-pseudonym-2";

/// Has the identity source and the CDR know [`PATIENT`] as a person with a record
/// of their own once the returned switch is on.
async fn undoing(running: &Running) -> Arc<AtomicBool> {
    let undone = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&undone);
    let domain = running.facade.settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!("|{PATIENT}")))
        .and(move |_: &Request| asked.load(Ordering::SeqCst))
        .respond_with(pseudonym_answer(&domain, OWN_PSEUDONYM))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(|request: &Request| {
            let query = request.url.query().unwrap_or_default();
            query.contains(OWN_PSEUDONYM)
        })
        .respond_with(
            ResponseTemplate::new(200).set_body_string(ehr_body().replace(EHR_ID, OWN_EHR)),
        )
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    undone
}

#[tokio::test]
async fn a_list_before_the_move_finds_the_dose_in_the_other_record() -> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let undone = undoing(&running).await;
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    let answer = send(&running, &list("M-1")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    assert_eq!(vec![1], stored(&running).await?, "in the merged record");

    undone.store(true, Ordering::SeqCst);
    for control in ["M-2", "M-3"] {
        let (code, errors) = send(&running, &list(control)).await?;
        assert_eq!("AA", code, "{errors:?}");
        let [error] = errors.as_slice() else {
            return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
        };
        assert!(
            error.contains("RXA^1") && error.contains("record of another person"),
            "{error}"
        );
        assert!(!error.contains(PATIENT), "no value is told: {error}");
    }
    let own = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(own.is_empty(), "the dose is not stored a second time");
    assert_eq!(vec![1], stored(&running).await?, "and it stands as it was");
    running.stop().await
}
