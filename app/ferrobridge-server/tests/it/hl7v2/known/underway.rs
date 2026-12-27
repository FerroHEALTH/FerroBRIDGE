// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter or a vaccination is stored once when the answer of the CDR is lost
//! and when two replicas take it at one moment.

use std::error::Error;
use std::path::Path;

use serde_json::Value;
use wiremock::ResponseTemplate;

use super::{DOCUMENTS, INFLUENZA, LETTER, Running, Set, VACCINATIONS};
use super::{lane, mdm, send, start, stored, told, vxu};
use crate::facade::stub::Echo;
use crate::facade::{EHR_ID, ehr_body};

/// Asserts that `message`, whose commit the CDR takes and whose answer is lost, is
/// not acknowledged, and adds nothing when it is sent again, nor does `next`,
/// which says the same under another MSH-10.
async fn lost_and_found(set: Set, (message, next): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let lane = lane();
    let routes = lane.routes()?;
    let running = Box::pin(Running::start_echoing(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            (Path::new(set.mappings), set.name, set.template),
            Echo::Lost,
        ),
    ))
    .await?;
    let (code, errors) = send(&running, message).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");
    for again in [message, message, next] {
        let answer = send(&running, again).await?;
        assert_eq!((String::from("AA"), Vec::new()), answer, "{again}");
    }
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let uids: Vec<Value> = bodies
        .iter()
        .map(|body| Ok(serde_json::from_slice::<Value>(body)?["uid"].clone()))
        .collect::<Result<_, serde_json::Error>>()?;
    let [first, second] = uids.as_slice() else {
        return Err(format!("{} commits were sent, not two", uids.len()).into());
    };
    assert!(first.is_object(), "the message names its contribution");
    assert_eq!(first, second, "so the CDR refuses it the second time");
    running.stop().await
}

#[tokio::test]
async fn a_letter_whose_answer_was_lost_is_stored_once() -> Result<(), Box<dyn Error>> {
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    lost_and_found(DOCUMENTS, (&letter("M-1"), &letter("M-2"))).await
}

#[tokio::test]
async fn a_vaccination_whose_answer_was_lost_is_stored_once() -> Result<(), Box<dyn Error>> {
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    lost_and_found(VACCINATIONS, (&list("M-1"), &list("M-2"))).await
}

/// Asserts that `first` and `second`, sent at one moment to two replicas, are
/// both taken and stored as one.
async fn stored_by_two(set: Set, (first, second): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let running = start(set).await?;
    let lane = lane();
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    let other = running.replica(wiring, Path::new(set.mappings)).await?;
    let (one, two) = tokio::join!(send(&running, first), other.send(second.as_bytes()));
    for answer in [one?, told(&two?)?] {
        assert_eq!((String::from("AA"), Vec::new()), answer, "both are taken");
    }
    assert_eq!(vec![1], stored(&running).await?, "stored once");
    running.stop().await
}

#[tokio::test]
async fn two_replicas_store_one_letter_once() -> Result<(), Box<dyn Error>> {
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    stored_by_two(DOCUMENTS, (&letter("M-1"), &letter("M-2"))).await
}

#[tokio::test]
async fn two_replicas_store_one_vaccination_once() -> Result<(), Box<dyn Error>> {
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    stored_by_two(VACCINATIONS, (&list("M-1"), &list("M-2"))).await
}
