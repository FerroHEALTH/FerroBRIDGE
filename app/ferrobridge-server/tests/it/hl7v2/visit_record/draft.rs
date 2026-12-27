// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ADT message about a visit whose latest version is a draft (#3248).

use std::error::Error;

use serde_json::{Value, json};

use super::{ADMITTED, Adt, Hospital, accepted};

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
    draft["context"]["location"] = json!("half an addit");
    let saved = http
        .put(format!("{base}/ehr/{ehr}/composition/{container}"))
        .header("If-Match", format!("\"{uid}\""))
        .header("openehr-version", "lifecycle_state.code_string=\"553\"")
        .json(&draft)
        .send()
        .await?;
    let status = saved.status();
    assert!(status.is_success(), "{status} {}", saved.text().await?);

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
    assert_eq!(json!("half an addit"), standing["context"]["location"]);
    hospital.serving.stop().await
}
