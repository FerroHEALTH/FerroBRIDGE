// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter or a vaccination is stored once when the answer of the CDR is lost
//! and when two replicas take it at one moment.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::document::Documents;
use ferrobridge_server::identity::placed::{self, Issuer, Key, Record};
use ferrobridge_server::identity::store::Store;
use ferrobridge_server::identity::vaccination::Vaccinations;
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::record::listed;
use super::undone::{OWN_EHR, undoing};
use super::{DOCUMENTS, INFLUENZA, LETTER, PATIENT, Running, Set, VACCINATIONS};
use super::{lane, mdm, send, start, stored, told, vxu};
use crate::facade::stub::Echo;
use crate::facade::{EHR_ID, ehr_body};
use crate::hl7v2::{CONTAINERS, DOMAIN_NAME};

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

/// Longer than a commit without an answer is waited for.
pub(super) const LONG: Duration = Duration::from_mins(10);

/// Has what `key` names be claimed long ago, by a commit in the EHR of the patient.
async fn aged(running: &Running, key: &Key) -> Result<(), Box<dyn Error>> {
    let row = placed::read::<Underway>(running.facade.store(), key).await?;
    let row = row.ok_or("the name is held")?;
    assert_eq!(
        json!([EHR_ID]),
        row.record.0["by"]["ehrs"],
        "it names the record"
    );
    running.state.grow_older(LONG)?;
    Ok(())
}

/// Has the CDR of `running` answer the next `times` reads of a contribution of the
/// patient that it holds it.
pub(super) async fn readable(running: &Running, times: u64) {
    let held = its_rest::contribution_body(
        "7b0a4c2e-0000-4000-8000-00000000000c",
        &["7b0a4c2e-0000-4000-8000-00000000000d::ferrobridge.test::1"],
    );
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .respond_with(its_rest::retrieved(&held))
        .up_to_n_times(times)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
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
    aged(&running, &key).await?;

    // It can be read now, by each of the two that ask for it.
    readable(&running, 2).await;
    for message in [letter("M-2").replace(PATIENT, OTHER), letter("M-3")] {
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AR", code, "{errors:?}");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("send that message again first")
                    && error.contains("MSH-10 M-1 of ")
                    && error.contains("NORTHLAB")),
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
            "since": "2026-12-04T09:00:00Z",
            "ehrs": ehrs,
        }}));
        assert!(placed::write(store, &letter_key(store), &stopped, None).await?);
        running.state.grow_older(LONG)?;
        let letter = mdm("M-2", ("DOC-0087", "", "AU"), &[LETTER]);
        let answer = send(&running, &letter).await?;
        assert_eq!((String::from("AA"), Vec::new()), answer, "{ehrs}");
        assert_eq!(vec![1], stored(&running).await?);
        running.stop().await?;
    }
    Ok(())
}

/// Starts the vaccination face over a CDR that has no EHR of the patient and makes one,
/// answering a contribution as `echo` says.
async fn without_an_ehr(echo: Echo) -> Result<Running, Box<dyn Error>> {
    let mut lane = lane();
    lane.source()["ehr_policy"] = json!("create_on_first_write");
    let routes = lane.routes()?;
    let set = VACCINATIONS;
    let running = Box::pin(Running::start_echoing(
        (lane.listeners, routes, lane.inbox, lane.failures),
        its_rest::not_found("no EHR for the subject"),
        None,
        ((Path::new(set.mappings), set.name, set.template), echo),
    ))
    .await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\"")))
        .mount(&running.cdr)
        .await;
    Ok(running)
}

/// Returns the vaccination `control` of the patient, whose number another sender writes
/// with the name of its domain.
fn written_otherwise(control: &str) -> String {
    let list = vxu(control, &[("V-1", &[INFLUENZA])]);
    let named = format!("^^^{DOMAIN_NAME}&2.999.1&ISO");
    let other = list.replace("^^^&2.999.1&ISO", &named);
    assert_ne!(list, other, "the number is written in two ways");
    other
}

/// The two senders write the number of one new patient in two ways, so nothing but the
/// EHR says that they are one.
#[tokio::test]
async fn a_new_patient_written_two_ways_gets_a_dose_once_after_a_lost_answer()
-> Result<(), Box<dyn Error>> {
    let running = without_an_ehr(Echo::Lost).await?;
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    let (code, errors) = send(&running, &first).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");

    let store = running.facade.store();
    let of_ehr = Key::of_ehr::<Vaccinations>(store, &EhrId::new(EHR_ID)?);
    aged(&running, &Key::of_name::<Underway>(store, &of_ehr.claim())).await?;
    readable(&running, 1).await;
    let other = written_otherwise("M-2");
    let (code, errors) = send(&running, &other).await?;
    assert_eq!("AR", code, "{errors:?}");
    assert!(
        errors.iter().any(|error| error.contains("MSH-10 M-1 of ")),
        "{errors:?}"
    );
    for message in [&first, &other] {
        let (code, errors) = send(&running, message).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    assert_eq!(
        2,
        running.contributions().await,
        "the first message alone was sent to the CDR, twice under one uid"
    );
    running.stop().await
}

#[tokio::test]
async fn two_replicas_store_one_dose_of_a_new_patient_written_two_ways()
-> Result<(), Box<dyn Error>> {
    let running = without_an_ehr(Echo::Sent).await?;
    let mut lane = lane();
    lane.source()["ehr_policy"] = json!("create_on_first_write");
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    let directory = Path::new(VACCINATIONS.mappings);
    let other = running.replica(wiring, directory).await?;
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    let second = written_otherwise("M-2");
    let (one, two) = tokio::join!(send(&running, &first), other.send(second.as_bytes()));
    for answer in [one?, told(&two?)?] {
        assert_eq!((String::from("AA"), Vec::new()), answer, "both are taken");
    }
    assert_eq!(vec![1], stored(&running).await?, "stored once");
    running.stop().await
}

/// The earlier message never comes again: a person closes its entry, and the ones that
/// wait for it are taken. The CDR holds that message, so the first of them is told and
/// listed as one that may stand twice (#3512).
#[tokio::test]
async fn a_person_lets_go_of_a_message_that_never_comes_again() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let state = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(state.pool().clone()));
    let mut lane = lane();
    lane.failures = Some(Arc::clone(&queue));
    let routes = lane.routes()?;
    let set = DOCUMENTS;
    let running = Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(set.mappings), set.name, set.template),
    ))
    .await?;
    let store = running.facade.store();
    let stopped = Underway(json!({ "by": {
        "contribution": "7b0a4c2e-0000-4000-8000-00000000000c",
        "since": "2026-12-04T09:00:00Z",
        "ehrs": [EHR_ID],
        "message": { "sender": "LAB^NORTHLAB", "control": "M-1" },
    }}));
    assert!(placed::write(store, &letter_key(store), &stopped, None).await?);
    running.state.grow_older(LONG)?;
    readable(&running, 2).await;
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    for control in ["M-2", "M-3"] {
        let (code, errors) = send(&running, &letter(control)).await?;
        assert_eq!("AR", code, "{errors:?}");
    }
    let open = listed(&queue).await?;
    let [one] = open.as_slice() else {
        return Err(format!("{} entries, not one", open.len()).into());
    };
    assert_eq!(
        (
            "an-earlier-message-is-not-finished",
            State::NeedsDecision,
            2
        ),
        (one.reason_code.as_str(), one.state, one.tries)
    );
    assert!(
        one.reason.contains("(MSH-10 M-1 of LAB^NORTHLAB)"),
        "{}",
        one.reason
    );

    readable(&running, 1).await;
    let targets = queue.targets(&[one.id]).await?;
    let mut tx = queue.begin().await?;
    let decided = Decided {
        decision: Decision::Discard,
        by: String::from("operator-1"),
        reason: String::from("the laboratory does not send it again"),
    };
    failures::decided(&mut tx, (Lane::Hl7v2, &targets[0].record_key), &decided).await?;
    tx.commit().await?;
    let (code, errors) = send(&running, &letter("M-2")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("TXA^1^12") && one.contains("in the record twice")),
        "{errors:?}"
    );
    assert_eq!(vec![1], stored(&running).await?);
    let mut open = listed(&queue).await?;
    open.retain(|one| one.state == State::NeedsDecision);
    let [one] = open.as_slice() else {
        return Err(format!("{} open entries, not one", open.len()).into());
    };
    assert_eq!("may-stand-twice", one.reason_code);
    assert!(
        one.reason.contains("(MSH-10 M-1 of LAB^NORTHLAB)"),
        "{}",
        one.reason
    );
    let composition = CONTAINERS.first().ok_or("a container")?;
    let targets = queue.targets(&[one.id]).await?;
    assert!(
        targets[0].record_key.ends_with(composition),
        "it names the composition"
    );

    // The letter is known now, so it is not stored again.
    let answer = send(&running, &letter("M-3")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    assert_eq!(vec![1], stored(&running).await?);
    running.stop().await
}
