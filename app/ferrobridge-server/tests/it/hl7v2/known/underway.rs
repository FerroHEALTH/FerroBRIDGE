// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter or a vaccination is stored once when the answer of the CDR is lost
//! and when two replicas take it at one moment.

use std::error::Error;
use std::path::Path;
use std::sync::atomic::Ordering;

use ferrobridge_server::identity::document::Documents;
use ferrobridge_server::identity::placed::{self, Issuer, Key, Record};
use ferrobridge_server::identity::store::Store;
use ferrobridge_testkit::stubs::its_rest;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::undone::{OWN_EHR, undoing};
use super::{DOCUMENTS, INFLUENZA, LETTER, PATIENT, Running, Set, VACCINATIONS};
use super::{lane, mdm, send, start, stored, told, vxu};
use crate::facade::stub::Echo;
use crate::facade::{EHR_ID, ehr_body};

/// The patient of the second letter under one number.
const OTHER: &str = "synthetic-subject-0002";

/// What a message holds in the state store, as its row says it.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
struct Underway(Value);

impl Record for Underway {
    const KIND: &'static str = "underway";
}

/// The name of the letter DOC-0087 of the sender in the state store.
fn letter_key(store: &dyn Store) -> Key {
    let sender = Issuer::Sender {
        application: "LAB",
        facility: "NORTHLAB",
    };
    let letter = Key::of::<Documents>(store, sender, "DOC-0087");
    Key::of_name::<Underway>(store, &letter.claim())
}

/// A time longer ago than a commit without an answer is waited for.
fn long_ago() -> Value {
    json!(Timestamp::now() - SignedDuration::from_mins(10))
}

/// Starts the face over `set` and a CDR that takes the first commit and loses its
/// answer.
async fn losing(set: Set) -> Result<Running, Box<dyn Error>> {
    let lane = lane();
    let routes = lane.routes()?;
    Box::pin(Running::start_echoing(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            (Path::new(set.mappings), set.name, set.template),
            Echo::Lost,
        ),
    ))
    .await
}

/// Asserts that `message`, whose commit the CDR takes and whose answer is lost, is
/// not acknowledged, and adds nothing when it is sent again, nor does `next`,
/// which says the same under another MSH-10.
async fn lost_and_found(set: Set, (message, next): (&str, &str)) -> Result<(), Box<dyn Error>> {
    let running = losing(set).await?;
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

/// The first letter is in the record of its own patient, so the CDR is asked there,
/// whomever the next one is about.
#[tokio::test]
async fn a_letter_without_an_answer_is_looked_for_in_the_record_of_its_patient()
-> Result<(), Box<dyn Error>> {
    let running = losing(DOCUMENTS).await?;
    let other = undoing(&running, OTHER).await;
    other.store(true, Ordering::SeqCst);
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    let (code, errors) = send(&running, &letter("M-1")).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");

    let store = running.facade.store();
    let key = letter_key(store);
    let row = placed::read::<Underway>(store, &key).await?;
    let mut row = row.ok_or("the letter is held")?;
    assert_eq!(json!([EHR_ID]), row.record.0["by"]["ehrs"]);
    row.record.0["by"]["since"] = long_ago();
    assert!(placed::write(store, &key, &row.record, Some(row.revision)).await?);

    // It can be read now, by each of the two that ask for it.
    let held = its_rest::contribution_body(
        "7b0a4c2e-0000-4000-8000-00000000000c",
        &["7b0a4c2e-0000-4000-8000-00000000000d::ferrobridge.test::1"],
    );
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .respond_with(its_rest::retrieved(&held))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    for message in [letter("M-2").replace(PATIENT, OTHER), letter("M-3")] {
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AR", code, "{errors:?}");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("send that message again first")),
            "{errors:?}"
        );
    }
    let of_other = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(
        of_other.is_empty(),
        "nothing is stored before it is settled"
    );
    let answer = send(&running, &letter("M-1")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    running.stop().await
}

#[tokio::test]
async fn a_letter_whose_commit_never_arrived_holds_nothing_up_for_long()
-> Result<(), Box<dyn Error>> {
    // One named the record it was about to commit in, the other stopped before that.
    for ehrs in [json!([EHR_ID]), json!([])] {
        let running = start(DOCUMENTS).await?;
        let store = running.facade.store();
        let stopped = Underway(json!({ "by": {
            "contribution": "7b0a4c2e-0000-4000-8000-00000000000c",
            "since": long_ago(),
            "ehrs": ehrs,
        }}));
        assert!(placed::write(store, &letter_key(store), &stopped, None).await?);
        let letter = mdm("M-2", ("DOC-0087", "", "AU"), &[LETTER]);
        let answer = send(&running, &letter).await?;
        assert_eq!((String::from("AA"), Vec::new()), answer, "{ehrs}");
        assert_eq!(vec![1], stored(&running).await?);
        running.stop().await?;
    }
    Ok(())
}
