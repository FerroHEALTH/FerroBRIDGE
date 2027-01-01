// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What waits for a data steward of the patient index outlives a restart, an upgrade and an index
//! that is not there, whichever lane it came in on, and is applied once. Every person and number is
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::store::Asked;
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_testkit::containers;
use http::StatusCode;
use ihe_iti::pixm::identifier::SourceIdentifier;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::another_person::code;
use super::backlog::Backlog;
use super::correction_record::disputed;
use super::doubt::{BRAM, HOLDER, waits};
use super::index_decides::{
    Says, Statement, Steward, WAITS, asked, entry, is_due, mount_statement, whole,
};
use super::patient_index::{Desk, UPDATE};
use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::inbound::apply::TENANT;
use crate::inbound::store::{create, webhook};
use crate::support::mount_holder;

/// The answer of an index that keeps a registration for a data steward.
const KEPT: Option<&str> = Some("kept-for-data-steward");

/// The reason code of a registration that an operator of the bridge is asked about.
const HERE: &str = "number-of-another-person";

/// An intake over an index that says nothing of whose a number is, with [`HOLDER`] in it, and what
/// it answers a registration with.
async fn silent() -> Result<Option<(Backlog, Steward)>, Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(None);
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.person = BRAM;
    let steward = Steward::default();
    steward.answers(&backlog).await;
    Ok(Some((backlog, steward)))
}

/// A replica that starts later finds what waits, does not send it before its time, and two that
/// work at one moment send it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_waits_outlives_a_restart_and_is_sent_by_one_replica() -> Result<(), Box<dyn Error>> {
    let Some((backlog, steward)) = asked(KEPT).await? else {
        return Ok(());
    };
    let (first, second) = (backlog.replica(), backlog.replica());
    assert!(!first.step().await?, "nothing is due after the restart");
    assert_eq!(1, steward.sent().len());

    is_due(&backlog).await?;
    let (one, other) = tokio::join!(first.step(), second.step());
    assert_eq!((true, false), (one? != other?, first.step().await?));
    assert_eq!(vec![whole(); 2], steward.sent(), "one of them sent it");
    assert_eq!(vec![waits("one", WAITS)], backlog.parked().await?);
    assert_eq!(1, backlog.open_entries().await?);

    steward.says(None);
    is_due(&backlog).await?;
    let (one, other) = tokio::join!(first.step(), second.step());
    assert!(one? != other?, "one of them has it");
    assert_eq!(vec![whole(); 3], steward.sent());
    assert_eq!(0, backlog.parked().await?.len());
    assert_eq!(0, backlog.open_entries().await?);
    assert_eq!(1, backlog.upstreams.count("POST", "/ehr").await);
    Ok(())
}

/// What was received is kept for as long as it is sent again, however short a parked one is kept, so the
/// index gets all of it.
#[tokio::test]
async fn what_waits_is_kept_for_as_long_as_it_is_sent_again() -> Result<(), Box<dyn Error>> {
    let Some((backlog, steward)) = asked(KEPT).await? else {
        return Ok(());
    };
    let cleared = backlog.inbox.expire_parked_bodies(Duration::ZERO).await?;
    assert_eq!(0, cleared, "it is sent again");
    is_due(&backlog).await?;
    backlog.work().await?;
    assert_eq!(vec![whole(); 2], steward.sent());
    steward.says(Some("said-another-patient"));
    is_due(&backlog).await?;
    backlog.work().await?;
    let cleared = backlog.inbox.expire_parked_bodies(Duration::ZERO).await?;
    assert_eq!(1, cleared, "it is answered");
    Ok(())
}

/// An index of an older version takes the place of the one that kept the registration: it might
/// write one person over the other, so it is sent nothing and an operator is asked here.
#[tokio::test]
async fn an_older_index_is_sent_nothing_of_what_waits() -> Result<(), Box<dyn Error>> {
    let Some((mut backlog, steward)) = silent().await? else {
        return Ok(());
    };
    steward.says(KEPT);
    let statement = Statement::mount(&backlog.upstreams.cdr, Says::Never).await;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    assert_eq!(vec![waits("one", WAITS)], backlog.parked().await?);
    statement.says(Says::Nothing);
    steward.says(None);
    is_due(&backlog).await?;
    backlog.work().await?;
    assert_eq!(1, steward.sent().len(), "nobody is replaced");
    assert_eq!(vec![waits("one", HERE)], backlog.parked().await?);
    assert_eq!(1, backlog.open_entries().await?);
    Ok(())
}

/// A webhook names no patient: the bridge reads them at the source, and the index decides as for
/// any other registration.
#[tokio::test]
async fn a_registration_of_a_webhook_waits_for_the_index_too() -> Result<(), Box<dyn Error>> {
    let Some((backlog, steward)) = silent().await? else {
        return Ok(());
    };
    mount_statement(&backlog.upstreams.cdr).await;
    steward.says(KEPT);
    let source = create(&backlog.sources, &webhook("admission", &[TENANT], 1)).await?;
    let event = Event {
        change: Change::Upsert,
        tenant: Some(TENANT.to_owned()),
        entity: String::from("local-0001"),
        dedupe_key: DedupeKey::of(vec![Value::from(1)]),
        stamp: None,
    };
    backlog.inbox.accept(source.id, TENANT, &event).await?;
    backlog.work().await?;
    let sam = json!(["Sam", "1980-01-01"]);
    assert_eq!(vec![sam.clone()], steward.sent());
    let listed = entry(&backlog).await?;
    assert_eq!(json!(WAITS), listed["reason_code"], "{listed}");
    assert_eq!(0, backlog.upstreams.count("POST", "/ehr").await);

    steward.says(None);
    is_due(&backlog).await?;
    backlog.work().await?;
    assert_eq!(vec![sam; 2], steward.sent());
    assert_eq!(0, backlog.open_entries().await?);
    assert_eq!(1, backlog.upstreams.count("POST", "/ehr").await);
    Ok(())
}

/// A death that waits is told as that, and a later message that does not say it neither passes it
/// nor takes its place.
#[tokio::test]
async fn a_death_that_waits_is_never_dropped() -> Result<(), Box<dyn Error>> {
    let Some((mut backlog, steward)) = silent().await? else {
        return Ok(());
    };
    mount_statement(&backlog.upstreams.cdr).await;
    steward.says(KEPT);
    backlog.died = true;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    let death = waits("one", "death-waits-for-the-patient-index");
    assert_eq!(vec![death.clone()], backlog.parked().await?);
    let listed = entry(&backlog).await?;
    let words = listed["reason"].as_str().unwrap_or_default();
    assert!(words.contains("the death is in no record yet"), "{words}");

    backlog.died = false;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    assert_eq!(vec![death], backlog.parked().await?);
    assert_eq!(1, backlog.open_entries().await?);
    let died = json!(["Bram", "1985-06-15", "died"]);
    let sent = steward.sent();
    assert!(sent.iter().all(|one| *one == died), "{sent:?}");

    steward.says(None);
    is_due(&backlog).await?;
    backlog.work().await?;
    let sent = steward.sent();
    let last = sent.len().checked_sub(2).and_then(|at| sent.get(at..));
    assert_eq!(Some(&[died, whole()][..]), last, "each in its turn");
    assert_eq!(0, backlog.parked().await?.len());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// What waited for an operator before the index stated that it decides, and a merge behind it: the
/// next message of the number, or an operator who says "same patient", brings it to the index,
/// which decides.
#[tokio::test]
async fn what_waited_before_the_upgrade_goes_to_the_index() -> Result<(), Box<dyn Error>> {
    for is_said_here in [false, true] {
        let Some((mut backlog, steward)) = silent().await? else {
            return Ok(());
        };
        backlog.send("A31", "one", None).await?;
        backlog.send("A40", "one", Some("old")).await?;
        backlog.work().await?;
        assert!(backlog.parked().await?.contains(&waits("one", HERE)));
        assert_eq!(Vec::<Value>::new(), steward.sent());

        mount_statement(&backlog.upstreams.cdr).await;
        steward.says(KEPT);
        if is_said_here {
            let queue = Arc::new(Queue::new(backlog.inbox.pool().clone()));
            assert_eq!(json!(["done"]), same_patient(&queue).await?);
        } else {
            backlog.send("A31", "one", None).await?;
        }
        backlog.work().await?;
        let sent = steward.sent();
        assert!(!sent.is_empty(), "the index is asked");
        assert!(sent.iter().all(|one| *one == whole()), "{sent:?}");
        assert!(backlog.parked().await?.contains(&waits("one", WAITS)));
        assert_eq!(1, backlog.open_entries().await?, "it is one entry");
        assert_eq!(0, backlog.upstreams.count("POST", "/ehr").await);

        steward.says(None);
        mount_holder(&backlog.upstreams.cdr, ("Bram", "1985-06-15"), 1).await;
        is_due(&backlog).await?;
        backlog.work().await?;
        assert_eq!(0, backlog.parked().await?.len(), "{is_said_here}");
        assert_eq!(0, backlog.open_entries().await?, "{is_said_here}");
    }
    Ok(())
}

/// Says of every open entry of `queue` that it is the same patient, over an index that states
/// nothing, and returns what became of each.
async fn same_patient(queue: &Arc<Queue>) -> Result<Value, Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let outcomes = same_patient_at(&running, queue).await?;
    running.stop().await?;
    Ok(outcomes)
}

/// As [`same_patient`], at the bridge `running`.
pub(super) async fn same_patient_at(
    running: &Running,
    queue: &Arc<Queue>,
) -> Result<Value, Box<dyn Error>> {
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let ids: Vec<u64> = page.failures.iter().map(|one| one.id).collect();
    let desk = disputed::Desk::open(queue).await;
    let body = json!({"ids": ids, "reason": "one patient"});
    let path = "/operator/failures/same-patient";
    let (status, answer) = desk.post(&running.facade, path, &body).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let outcomes = answer["outcomes"].as_array().ok_or("the outcomes")?;
    Ok(outcomes.iter().map(|one| one["outcome"].clone()).collect())
}

/// An operator said "same patient" of a result before the upgrade. It is not stored while the index
/// does not say whether it decides, nor once it states it, nor ever after.
#[tokio::test]
async fn what_was_said_of_a_result_before_the_upgrade_stores_nothing() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running.number_is_of(("Bo", "1951-07-23"), 1).await;
    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    let said = same_patient_at(&running, &queue).await?;
    assert_eq!(json!(["sender-resends"]), said);

    let statement = Statement::mount(&running.cdr, Says::Outage).await;
    let later = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AR"), code(&later), "it is sent again: {later}");
    statement.says(Says::Never);
    let held = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&held), "{held}");
    let is_told_where = segments(&held, "ERR")
        .iter()
        .any(|error| error.contains("Same patient?"));
    assert!(is_told_where, "{held}");
    assert_eq!(0, running.contributions().await);

    // Once it was decided there, what was said here before holds nowhere any more.
    statement.says(Says::Nothing);
    let again = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&again), "{again}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

/// The registration in a refused visit is handed on to the index, or nobody there would be asked.
/// That of a result says too little of its patient, and an index that does not decide is handed
/// nothing.
#[tokio::test]
async fn the_registration_of_a_refused_visit_is_handed_on() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let visit = UPDATE.message();
    desk.running.number_is_of(("Bo", "1951-07-23"), 1).await;
    let refused = desk.running.send(visit.as_bytes()).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    assert!(desk.handed().await.is_err(), "the operator here is asked");

    mount_statement(&desk.running.cdr).await;
    let result = String::from_utf8(oru_r01("MSG-RESULT"))?.replacen("|LAB|", "|ADT|", 1);
    let refused = desk.running.send(result.as_bytes()).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    assert!(desk.handed().await.is_err(), "a result registers nobody");

    let refused = desk.running.send(visit.as_bytes()).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    let (events, patient) = desk.handed().await?;
    assert_eq!(1, events, "{patient}");
    assert_eq!(json!("Sam"), patient["name"][0]["given"][0], "{patient}");
    assert_eq!(json!("1980-01-01"), patient["birthDate"], "{patient}");

    // The data steward said one patient, and the sender sends the visit again.
    desk.running.number_is_of(("Sam", "1980-01-01"), 2).await;
    let taken = desk.running.send(visit.as_bytes()).await?;
    assert_eq!(Some("AA"), code(&taken), "{taken}");
    let (events, _) = desk.handed().await?;
    assert_eq!(2, events, "the question was no delivery of it");
    desk.running.stop().await
}

/// The index refused a registration and asks nobody. An update that corrects one thing is refused
/// here, and is what ends that, so the index is handed it. While a data steward is asked it is not.
#[tokio::test]
async fn a_correction_reaches_an_index_that_asks_nobody() -> Result<(), Box<dyn Error>> {
    for (asked, is_handed) in [(Asked::Nobody, true), (Asked::InTheIndex, false)] {
        let Some(desk) = Desk::open().await? else {
            return Ok(());
        };
        desk.running.number_is_of(("Sam", "1951-07-23"), 1).await;
        mount_statement(&desk.running.cdr).await;
        let number = SourceIdentifier::new("urn:oid:2.999.1", "synthetic-subject-0001".into())?;
        desk.running.state.ask_whose(&number, asked)?;
        let result = String::from_utf8(oru_r01("MSG-RESULT"))?.replacen("|LAB|", "|ADT|", 1);
        let refused = desk.running.send(result.as_bytes()).await?;
        assert_eq!(Some("AE"), code(&refused), "{asked:?}: {refused}");
        assert!(desk.handed().await.is_err(), "{asked:?}: a result");

        let correction = UPDATE.message();
        let refused = desk.running.send(correction.as_bytes()).await?;
        assert_eq!(Some("AE"), code(&refused), "{asked:?}: {refused}");
        if is_handed {
            let (events, patient) = desk.handed().await?;
            assert_eq!(1, events, "{patient}");
            assert_eq!(json!("1980-01-01"), patient["birthDate"], "{patient}");
        } else {
            assert!(desk.handed().await.is_err(), "the data steward is asked");
        }

        desk.running.number_is_of(("Sam", "1980-01-01"), 2).await;
        let taken = desk.running.send(correction.as_bytes()).await?;
        assert_eq!(Some("AA"), code(&taken), "{asked:?}: {taken}");
        desk.running.stop().await?;
    }
    Ok(())
}
