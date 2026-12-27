// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A list of vaccinations that comes after a merge was undone, while one of them
//! still stands in the record of the other person.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::{INFLUENZA, PATIENT, PNEUMOCOCCAL, Running, VACCINATIONS, send, start, stored, vxu};
use crate::facade::{EHR_ID, ehr_body};
use crate::support::{PIX_PATH, pseudonym_answer};

/// The record of the patient after the merge was undone.
pub(super) const OWN_EHR: &str = "bbbbbbbb-0000-4000-8000-000000000002";

/// The pseudonym of the patient after the merge was undone.
const OWN_PSEUDONYM: &str = "synthetic-pseudonym-2";

/// Has the identity source and the CDR know `patient` as a person with a record of
/// their own once the returned switch is on.
pub(super) async fn undoing(running: &Running, patient: &str) -> Arc<AtomicBool> {
    let undone = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&undone);
    let domain = running.facade.settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!("|{patient}")))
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
    let undone = undoing(&running, PATIENT).await;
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

/// A changed vaccination, or another one under its number, is not the one that waits: it
/// is told, and its sender keeps a message that brings nothing else.
#[tokio::test]
async fn a_changed_dose_before_the_move_is_told_and_kept_by_its_sender()
-> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let undone = undoing(&running, PATIENT).await;
    let list = vxu("M-1", &[("V-1", &[INFLUENZA]), ("V-2", &[PNEUMOCOCCAL])]);
    let answer = send(&running, &list).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    undone.store(true, Ordering::SeqCst);

    let lot = INFLUENZA.replace("LOT-1", "LOT-9");
    let vaccine = INFLUENZA.replace("141^Influenza, seasonal, injectable", "20^Another");
    for (control, other) in [("M-2", &lot), ("M-3", &lot), ("M-4", &vaccine)] {
        let (code, errors) = send(&running, &vxu(control, &[("V-1", &[other])])).await?;
        assert_eq!("AR", code, "{control}: {errors:?}");
        let [error] = errors.as_slice() else {
            return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
        };
        assert!(
            error.contains("ORC^1^3") && error.contains("was not stored: one with the same"),
            "{error}"
        );
        assert!(!error.contains("LOT-"), "no value is told: {error}");
    }

    let beside = vxu("M-5", &[("V-1", &[&lot]), ("V-2", &[PNEUMOCOCCAL])]);
    let (code, errors) = send(&running, &beside).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(2, errors.len(), "{errors:?}");
    for (place, why) in [
        ("ORC^1^3", "was not stored: one with the same"),
        ("RXA^2", "was not stored again"),
    ] {
        assert!(
            errors
                .iter()
                .any(|error| error.contains(place) && error.contains("|W|") && error.contains(why)),
            "{place}: {errors:?}"
        );
    }
    let own = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(
        own.is_empty(),
        "nothing is stored beside the one that waits"
    );
    assert_eq!(vec![2], stored(&running).await?, "which stands as it was");
    running.stop().await
}
