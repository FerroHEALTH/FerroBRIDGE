// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ADT message about a visit whose latest version is a draft (#3248) or inactive (#3867).

use std::error::Error;

use serde_json::{Value, json};

use super::{ADMITTED, Adt, Hospital, accepted};

/// What a clinician adds to the visit.
const ADDED: &str = "half an addit";

/// Stores the visit of `hospital` again by hand in the lifecycle `state`, at the `location` when
/// there is one.
async fn saved(
    hospital: &Hospital,
    state: &str,
    location: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let (_, opened) = hospital.visit().await?;
    let uid = opened["uid"]["value"].as_str().ok_or("a uid")?;
    let container = uid.split("::").next().ok_or("a container")?;
    let base = hospital.cdr.base_url();
    let base = base.trim_end_matches('/');
    let http = reqwest::Client::new();
    let ehrs: Value = http
        .post(format!("{base}/query/aql"))
        .json(&json!({"q": "SELECT e/ehr_id/value FROM EHR e CONTAINS COMPOSITION c"}))
        .send()
        .await?
        .json()
        .await?;
    let ehr = ehrs["rows"][0][0].as_str().ok_or("an EHR")?;
    let mut draft = opened.clone();
    draft.as_object_mut().ok_or("an object")?.remove("uid");
    if let Some(location) = location {
        draft["context"]["location"] = json!(location);
    }
    let saved = http
        .put(format!("{base}/ehr/{ehr}/composition/{container}"))
        .header("If-Match", format!("\"{uid}\""))
        .header(
            "openehr-version",
            format!("lifecycle_state.code_string=\"{state}\""),
        )
        .json(&draft)
        .send()
        .await?;
    let status = saved.status();
    assert!(status.is_success(), "{status} {}", saved.text().await?);
    Ok(())
}

/// A clinician has half an addition to the visit open. No message finishes it
/// in their place, and none takes it away (openEHR RM 1.1.0 Common, §Version
/// Lifecycle; that the message is refused is our own design, #3248).
#[tokio::test]
async fn a_message_about_a_visit_somebody_is_writing_changes_nothing() -> Result<(), Box<dyn Error>>
{
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    saved(&hospital, "553", Some(ADDED)).await?;

    for (event, control, recorded) in [
        ("A08", "ADT-2", "1000"),
        ("A02", "ADT-3", "1010"),
        ("A11", "ADT-4", "1020"),
    ] {
        let (code, ack) = hospital
            .send(Adt {
                event,
                control,
                recorded,
                ..ADMITTED
            })
            .await?;
        assert_eq!("AE", code, "{event}: {ack}");
        assert!(ack.contains("a draft of this composition is open"), "{ack}");
    }
    let (version, standing) = hospital.visit().await?;
    assert_eq!("2", version, "the draft is the latest version still");
    assert_eq!(json!(ADDED), standing["context"]["location"]);
    hospital.serving.stop().await
}

/// A message does not make a visit current again that somebody marked as no longer valid for use,
/// and a cancelled one is deleted: openEHR RM development Common, 6.3.1.2, an inactive item "may be
/// deleted at any time" (#3867, #3905).
#[tokio::test]
async fn a_visit_marked_inactive_is_deleted_by_its_cancel_and_changed_by_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    saved(&hospital, "800", None).await?;
    let of = |event, control, recorded| Adt {
        event,
        control,
        recorded,
        ..ADMITTED
    };
    let (code, ack) = hospital.send(of("A08", "ADT-2", "1000")).await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("marked as no longer valid for use"), "{ack}");
    assert_eq!("2", hospital.visit().await?.0, "nothing is changed");

    accepted(&hospital.send(of("A11", "ADT-3", "1020")).await?);
    let base = hospital.cdr.base_url();
    let held: Value = reqwest::Client::new()
        .post(format!("{}/query/aql", base.trim_end_matches('/')))
        .json(&json!({"q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c"}))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(json!([]), held["rows"], "{held}");
    hospital.serving.stop().await
}

/// What a clinician wrote would go with the visit, so its cancel is left to a person.
#[tokio::test]
async fn a_visit_that_somebody_changed_and_marked_inactive_outlives_its_cancel()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    saved(&hospital, "800", Some(ADDED)).await?;
    let cancel = Adt {
        event: "A11",
        control: "ADT-2",
        recorded: "1020",
        ..ADMITTED
    };
    let (code, ack) = hospital.send(cancel).await?;
    assert_eq!("AE", code, "{ack}");
    let (version, standing) = hospital.visit().await?;
    assert_eq!("2", version, "nothing is changed");
    assert_eq!(json!(ADDED), standing["context"]["location"]);
    hospital.serving.stop().await
}
