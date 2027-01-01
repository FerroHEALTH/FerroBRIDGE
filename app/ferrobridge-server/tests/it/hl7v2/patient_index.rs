// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the patient index is given of a message that leaves a field out: an
//! omitted field "should remain unchanged" (HL7 v2.4 §2.7), and the index is
//! updated as a whole (ITI-104). Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::death::DeathRecord;
use ferrobridge_server::identity::placed::{self, Issuer, Key, Record};
use ferrobridge_server::inbound::store::{InboxStore, WorkKey};
use ferrobridge_server::sources::Sources;
use ferrobridge_server::store::Store;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Running, Serving, segments};

/// The number of the patient in the domain of the sender.
const PATIENT: &str = "synthetic-subject-0001";

/// The time of the death in the messages, and as FHIR has it.
const DIED: &str = "20260925140000+0200";
const DIED_AT: &str = "2026-09-25T14:00:00+02:00";

/// The face with an intake whose events no worker applies.
pub(super) struct Desk {
    /// The face.
    pub(super) running: Running,
    /// The intake.
    pub(super) inbox: InboxStore,
    /// What a person has to look at.
    pub(super) queue: Arc<Queue>,
    /// The senders the face knows.
    pub(super) sources: Arc<Sources>,
    /// The state store.
    pub(super) store: Store,
    /// Its database and its secrets, held so they stay.
    _state: Box<dyn std::any::Any + Send>,
}

/// One message about the patient, recorded at a minute after 14:00.
#[derive(Clone, Copy)]
pub(super) struct Adt<'a> {
    /// The trigger.
    pub(super) event: &'a str,
    /// The minute, which is also its number.
    pub(super) minute: u8,
    /// PID-7 and PID-8, and what follows them.
    pub(super) born: &'a str,
    /// PID-29 and PID-30.
    pub(super) died: &'a str,
    /// PV1-19.
    pub(super) visit: &'a str,
}

impl Desk {
    /// Starts the face, `None` without the harness.
    pub(super) async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let secrets = tempfile::tempdir()?;
        let sources = Arc::new(crate::inbound::store::sources(&store, secrets.path())?);
        let write = Write {
            name: String::from("northlab-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: json!({
                "routes": [super::route("ADT", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])],
                "patient_domains": [super::PATIENTS],
            }),
        };
        crate::inbound::store::create(&sources, &write).await?;
        let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let lookup =
            wiremock::ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
        let running = Box::pin(Running::start_wired(
            (
                super::listeners(),
                Arc::<Sources>::clone(&sources),
                Some(inbox.clone()),
                Some(Arc::clone(&queue)),
            ),
            lookup,
            None,
            ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
        ))
        .await?;
        Ok(Some(Self {
            running,
            inbox,
            queue,
            sources,
            store,
            _state: Box::new((postgres, secrets)),
        }))
    }

    /// Returns what another face over the same intake is wired with.
    fn wiring(&self) -> super::Wiring {
        (
            super::listeners(),
            Arc::<Sources>::clone(&self.sources),
            Some(self.inbox.clone()),
            Some(Arc::clone(&self.queue)),
        )
    }

    /// Starts a second replica over the same state store and intake.
    pub(super) async fn replica(&self) -> Result<Serving, Box<dyn Error>> {
        self.running
            .replica(self.wiring(), Path::new(super::FIXTURES))
            .await
    }

    /// Sends `adt` and returns the answer.
    async fn send(&self, adt: Adt<'_>) -> Result<String, Box<dyn Error>> {
        self.running.send(adt.message().as_bytes()).await
    }

    /// Returns whether a person is asked to look for the reason `code`.
    async fn listed(&self, code: &str) -> Result<bool, Box<dyn Error>> {
        let filter = Filter {
            limit: 50,
            ..Filter::default()
        };
        let page = self.queue.page(&filter).await?;
        Ok(page.failures.iter().any(|one| one.reason_code == code))
    }

    /// Returns the record the newest event of the patient carries, with how many
    /// events moved the patient.
    pub(super) async fn handed(&self) -> Result<(i64, Value), Box<dyn Error>> {
        let (source_id, tenant, generation): (Uuid, String, i64) = sqlx::query_as(
            "SELECT source_id, tenant, generation FROM inbound_work WHERE entity_key = $1",
        )
        .bind(PATIENT)
        .fetch_one(self.inbox.pool())
        .await?;
        let key = WorkKey {
            source_id,
            tenant,
            entity: String::from(PATIENT),
        };
        let mut waiting = self.inbox.waiting(&key, generation).await?;
        let newest = waiting.pop().ok_or("a body")?;
        Ok((generation, serde_json::from_slice(newest.body.as_bytes())?))
    }
}

/// An update that names everything but the death.
pub(super) const UPDATE: Adt<'static> = Adt {
    event: "A08",
    minute: 20,
    born: "19800101|M",
    died: "",
    visit: "",
};

/// PID-7 and PID-8 of a message that leaves the birth date out.
const UNBORN: &str = "|M";

/// Returns how many warnings of `ack` name field `field` of the PID.
fn warned(ack: &str, field: usize) -> usize {
    let at = format!("ERR||PID^1^{field}|");
    segments(ack, "ERR")
        .iter()
        .filter(|err| err.starts_with(&at) && err.contains("|W|"))
        .count()
}

/// The discharge that states the death.
fn discharge(died: &str) -> Adt<'_> {
    Adt {
        event: "A03",
        minute: 10,
        died,
        ..UPDATE
    }
}

#[tokio::test]
async fn an_update_that_leaves_the_death_out_hands_it_on() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(discharge(&format!("{DIED}|Y"))).await?;
    let ack = desk.send(UPDATE).await?;
    assert_eq!(vec!["MSA|AA|MSG-20"], segments(&ack, "MSA"), "{ack}");
    assert_eq!(1, warned(&ack, 30), "the patient stays dead: {ack}");
    let (events, patient) = desk.handed().await?;
    assert_eq!(2, events, "both messages are handed on");
    assert_eq!(json!(DIED_AT), patient["deceasedDateTime"], "{patient}");
    let denied = Adt {
        minute: 30,
        died: "|N",
        ..UPDATE
    };
    desk.send(denied).await?;
    let (_, patient) = desk.handed().await?;
    assert_eq!(json!(false), patient["deceasedBoolean"], "{patient}");
    assert_eq!(Value::Null, patient["deceasedDateTime"], "{patient}");
    let after = Adt {
        minute: 40,
        ..UPDATE
    };
    let ack = desk.send(after).await?;
    assert_eq!(0, warned(&ack, 30), "nobody is dead: {ack}");
    let (_, patient) = desk.handed().await?;
    assert_eq!(Value::Null, patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_without_a_time_stays_a_death() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(discharge("|Y")).await?;
    desk.send(UPDATE).await?;
    let (_, patient) = desk.handed().await?;
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn an_update_without_the_birth_date_is_not_handed_on() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(Adt {
        minute: 5,
        ..UPDATE
    })
    .await?;
    let without = Adt {
        born: "|M",
        ..UPDATE
    };
    let ack = desk.send(without).await?;
    assert_eq!(vec!["MSA|AA|MSG-20"], segments(&ack, "MSA"), "{ack}");
    assert!(ack.contains("PID^1^7"), "the field is named: {ack}");
    let (events, patient) = desk.handed().await?;
    assert_eq!(1, events, "the index keeps what it holds");
    assert_eq!(json!("1980-01-01"), patient["birthDate"], "{patient}");
    let deleted = Adt {
        minute: 30,
        born: "\"\"|M",
        ..UPDATE
    };
    desk.send(deleted).await?;
    let (events, patient) = desk.handed().await?;
    assert_eq!(2, events, "a deletion is handed on");
    assert_eq!(Value::Null, patient["birthDate"], "{patient}");
    let again = Adt {
        minute: 40,
        ..without
    };
    desk.send(again).await?;
    assert_eq!(3, desk.handed().await?.0, "the index holds no birth date");
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_an_older_message_states_is_for_a_person() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(UPDATE).await?;
    let late = Adt {
        event: "A08",
        ..discharge("|Y")
    };
    let ack = desk.send(late).await?;
    assert!(ack.contains("PID^1^30"), "{ack}");
    assert_eq!(1, desk.handed().await?.0, "the newer message stands");
    let next = Adt {
        minute: 30,
        ..UPDATE
    };
    desk.send(next).await?;
    let (_, patient) = desk.handed().await?;
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_reaches_the_index_without_the_birth_date() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let known = Adt {
        minute: 5,
        ..UPDATE
    };
    desk.send(known).await?;
    let dead = Adt {
        born: UNBORN,
        ..discharge("|Y")
    };
    desk.send(dead).await?;
    assert!(desk.listed("patient-detail-lost").await?, "a person looks");
    let (events, patient) = desk.handed().await?;
    assert_eq!(2, events, "the death is handed on");
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    assert_eq!(Value::Null, patient["birthDate"], "{patient}");
    let without = Adt {
        born: UNBORN,
        ..UPDATE
    };
    let ack = desk.send(without).await?;
    assert_eq!(0, warned(&ack, 7), "the index holds none to lose: {ack}");
    let (_, patient) = desk.handed().await?;
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_denied_death_leaves_the_index_without_the_birth_date() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(discharge("|Y")).await?;
    let denied = Adt {
        born: UNBORN,
        died: "|N",
        ..UPDATE
    };
    let ack = desk.send(denied).await?;
    assert_eq!(1, warned(&ack, 7), "the lost field is named: {ack}");
    let (events, patient) = desk.handed().await?;
    assert!(desk.listed("patient-detail-lost").await?, "a person looks");
    assert_eq!(2, events, "the end of the death is handed on");
    assert_eq!(json!(false), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_silent_cancel_takes_the_death_back_without_the_birth_date() -> Result<(), Box<dyn Error>>
{
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(Adt {
        visit: "VISIT-1",
        ..discharge(&format!("{DIED}|Y"))
    })
    .await?;
    let cancel = Adt {
        event: "A13",
        born: UNBORN,
        visit: "VISIT-1",
        ..UPDATE
    };
    desk.send(cancel).await?;
    assert!(desk.listed("patient-detail-lost").await?, "a person looks");
    assert!(desk.listed("death-taken-back").await?, "and at the death");
    let (events, patient) = desk.handed().await?;
    assert_eq!(2, events, "the cancel is handed on");
    assert_eq!(Value::Null, patient["deceasedDateTime"], "{patient}");
    assert_eq!(Value::Null, patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_the_index_holds_already_costs_no_birth_date() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(discharge("|Y")).await?;
    let again = Adt {
        born: UNBORN,
        died: "|Y",
        ..UPDATE
    };
    let ack = desk.send(again).await?;
    assert_eq!(1, warned(&ack, 7), "the field is named: {ack}");
    assert!(desk.listed("patient-not-updated").await?, "a person looks");
    assert!(
        !desk.listed("patient-detail-lost").await?,
        "nothing is lost"
    );
    let (events, patient) = desk.handed().await?;
    assert_eq!(1, events, "the index keeps what it holds");
    assert_eq!(json!("1980-01-01"), patient["birthDate"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_the_index_did_not_take_goes_with_the_next_message() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(UPDATE).await?;
    let late = Adt {
        event: "A08",
        ..discharge("|Y")
    };
    desk.send(late).await?;
    desk.send(late).await?;
    let next = Adt {
        minute: 30,
        born: UNBORN,
        ..UPDATE
    };
    let ack = desk.send(next).await?;
    assert_eq!(1, warned(&ack, 7), "the lost field is named: {ack}");
    let (events, patient) = desk.handed().await?;
    assert_eq!(2, events, "a death not taken counts as not given");
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

#[tokio::test]
async fn a_merge_older_than_the_last_update_is_told_at_the_number_that_ends()
-> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(UPDATE).await?;
    for (minute, warnings) in [(10, 1), (30, 0)] {
        let merge = Adt {
            event: "A40",
            minute,
            ..UPDATE
        };
        let ended = format!("\rMRG|{PATIENT}^^^&2.999.1&ISO^MR\rPV1");
        let message = merge.message().replace(PATIENT, "synthetic-subject-0002");
        let message = message.replace("\rPV1", &ended);
        let ack = desk.running.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let told = segments(&ack, "ERR");
        let told = told.iter().filter(|err| err.starts_with("ERR||MRG^1^1|"));
        assert_eq!(warnings, told.count(), "minute {minute}: {ack}");
    }
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_older_than_its_denial_is_told_and_not_taken() -> Result<(), Box<dyn Error>> {
    for (event, visit) in [("A31", ""), ("A03", "VISIT-1"), ("A03", "")] {
        let Some(desk) = Desk::open().await? else {
            return Ok(());
        };
        let denied = Adt {
            event: "A31",
            died: "|N",
            ..UPDATE
        };
        desk.send(denied).await?;
        let late = Adt {
            event,
            visit,
            ..discharge("|Y")
        };
        let ack = desk.send(late).await?;
        assert_eq!(1, warned(&ack, 30), "{event} {visit}: {ack}");
        assert!(desk.listed("death-denied-since").await?, "{event} {visit}");
        assert!(!desk.listed("death-in-visit").await?, "{event} {visit}");
        let (events, patient) = desk.handed().await?;
        assert_eq!(1, events, "{event} {visit}: the denial stands");
        assert_eq!(json!(false), patient["deceasedBoolean"], "{patient}");
        desk.running.stop().await?;
    }
    Ok(())
}

impl Adt<'_> {
    /// Returns the message.
    pub(super) fn message(self) -> String {
        let Self {
            event,
            minute,
            born,
            died,
            visit,
        } = self;
        let structure = match event {
            "A03" => "ADT_A03",
            "A31" => "ADT_A05",
            "A40" => "ADT_A39",
            _ => "ADT_A01",
        };
        let at = format!("2026092514{minute:02}00+0200");
        [
            format!(
                "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|{at}||ADT^{event}^{structure}|MSG-{minute}|P|2.5.1"
            ),
            format!("EVN||{at}"),
            format!(
                "PID|1||{PATIENT}^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||{born}{}{died}",
                "|".repeat(22_usize.saturating_sub(born.matches('|').count()))
            ),
            format!("PV1|1|I{}{visit}", "|".repeat(17)),
        ]
        .join("\r")
    }
}

/// A message about the patient that another replica is storing is known by its claim
/// alone, so nothing of the second one is stored when its wait ends. The face of the case
/// waits for no other message.
#[tokio::test]
async fn a_patient_another_replica_is_storing_is_not_stored_beside_it() -> Result<(), Box<dyn Error>>
{
    /// What a message holds in the state store, as its row says it.
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(transparent)]
    struct Underway(Value);

    impl Record for Underway {
        const KIND: &'static str = "underway";
    }

    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let facade = Arc::clone(&desk.running.facade);
    let at_once = Serving::start_as(facade, desk.wiring(), None, |face| {
        face.with_order_wait(Duration::ZERO)
    })
    .await?;
    let update = UPDATE.message();
    let store = desk.running.facade.store();
    let issuer = Issuer::Universal {
        id: super::PATIENTS,
        kind: "system",
    };
    let patient = Key::of::<DeathRecord>(store, issuer, PATIENT).claim();
    let claim = Key::of_name::<Underway>(store, &patient);
    let holder = Underway(json!({
        "by": {
            "contribution": "7b0a4c2e-0000-4000-8000-00000000000c",
            "since": "2026-09-25T12:00:00Z",
            "held": { "secs": 0, "nanos": 0 },
            "ehrs": [],
            "message": null
        },
        "let_go": []
    }));
    assert!(placed::write(store, &claim, &holder, None).await?);
    let ack = at_once.send(update.as_bytes()).await?;
    assert!(ack.contains("MSA|AR"), "it is sent again: {ack}");
    assert!(
        ack.contains("another message about this patient is still being stored"),
        "{ack}"
    );
    assert!(desk.handed().await.is_err(), "nothing of it is stored");

    let free = Underway(json!({ "by": null, "let_go": [] }));
    assert!(placed::write(store, &claim, &free, Some(1)).await?);
    let ack = at_once.send(update.as_bytes()).await?;
    assert!(ack.contains("MSA|AA"), "the claim is gone: {ack}");
    desk.handed().await?;
    at_once.stop().await?;
    desk.running.stop().await
}

#[tokio::test]
async fn a_death_and_an_update_at_two_replicas_lose_no_death() -> Result<(), Box<dyn Error>> {
    let died = format!("{DIED}|Y");
    for is_death_first in [true, false] {
        let Some(desk) = Desk::open().await? else {
            return Ok(());
        };
        let other = desk.replica().await?;
        let (first, second) = if is_death_first {
            (discharge(&died), UPDATE)
        } else {
            (UPDATE, discharge(&died))
        };
        let second = second.message();
        let (one, two) = tokio::join!(desk.send(first), other.send(second.as_bytes()));
        let acks = [one?, two?];
        assert!(
            acks.iter().any(|ack| ack.contains("MSA|AA|MSG-20")),
            "the update is taken: {acks:?}"
        );
        let (_, patient) = desk.handed().await?;
        assert!(
            patient["deceasedDateTime"] == json!(DIED_AT)
                || desk.listed("death-not-in-index").await?,
            "{patient}"
        );
        desk.running.stop().await?;
    }
    Ok(())
}

/// Whichever is read first, the index holds the death, or a person is asked for it.
#[tokio::test]
async fn a_death_and_an_update_without_it_at_one_moment_lose_no_death() -> Result<(), Box<dyn Error>>
{
    let died = format!("{DIED}|Y");
    for is_death_first in [true, false] {
        let Some(desk) = Desk::open().await? else {
            return Ok(());
        };
        let (first, second) = if is_death_first {
            (discharge(&died), UPDATE)
        } else {
            (UPDATE, discharge(&died))
        };
        let (one, other) = tokio::join!(desk.send(first), desk.send(second));
        let acks = [one?, other?];
        // This face stores no visit, so the discharge itself is answered `AE`, and its
        // death reaches the index. An `AR` would say that one of them was not taken.
        assert!(
            acks.iter().any(|ack| ack.contains("MSA|AA|MSG-20")),
            "the update is taken: {acks:?}"
        );
        assert!(
            acks.iter().any(|ack| ack.contains("MSA|AE|MSG-10")),
            "the discharge is read: {acks:?}"
        );
        let (_, patient) = desk.handed().await?;
        assert!(
            patient["deceasedDateTime"] == json!(DIED_AT)
                || desk.listed("death-not-in-index").await?,
            "{patient}"
        );
        desk.running.stop().await?;
    }
    Ok(())
}

/// PID-24 holds a code no table map translates, so the message itself is refused.
#[tokio::test]
async fn a_refused_message_still_says_what_became_of_its_patient() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(Adt {
        minute: 5,
        ..UPDATE
    })
    .await?;
    let untranslated = format!("{UNBORN}{}X", "|".repeat(16));
    let refused = Adt {
        born: &untranslated,
        died: "|Y",
        ..UPDATE
    };
    let ack = desk.send(refused).await?;
    assert_eq!(vec!["MSA|AE|MSG-20"], segments(&ack, "MSA"), "{ack}");
    assert_eq!(1, warned(&ack, 7), "the lost field is named: {ack}");
    assert!(desk.listed("patient-detail-lost").await?, "a person looks");
    let (_, patient) = desk.handed().await?;
    assert_eq!(json!(true), patient["deceasedBoolean"], "{patient}");
    desk.running.stop().await
}

/// An update that is older than what the intake has is left out, and its sender is told at the
/// time that orders it, also when the message is sent again.
#[tokio::test]
async fn an_update_older_than_the_last_one_is_told_at_its_time() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.send(UPDATE).await?;
    let older = Adt {
        minute: 10,
        ..UPDATE
    };
    for time in ["first", "again"] {
        let ack = desk.send(older).await?;
        assert!(ack.contains("MSA|AA|"), "{time}: {ack}");
        let told = segments(&ack, "ERR");
        let told = told.iter().filter(|err| err.starts_with("ERR||EVN^1^2|"));
        assert_eq!(1, told.count(), "{time}: {ack}");
    }
    let (events, _) = desk.handed().await?;
    assert_eq!(1, events, "it moves nothing");
    desk.running.stop().await
}

/// A refused message of another person has the index asked whose the number is. The death it states
/// is of that person alone, also when one thing differs: it never goes with the next message of the
/// patient who has the number, and a message sent again before the answer is refused again.
#[tokio::test]
async fn a_death_of_another_person_never_goes_with_the_next_message_of_the_holder()
-> Result<(), Box<dyn Error>> {
    for (event, given) in [("A08", "Bo"), ("A31", "Bo"), ("A03", "Bo"), ("A31", "Sam")] {
        let Some(desk) = Desk::open().await? else {
            return Ok(());
        };
        let of = format!("{event} of {given}");
        desk.running.number_is_of((given, "1951-07-23"), 1).await;
        super::index_decides::mount_statement(&desk.running.cdr).await;
        let died = Adt {
            event,
            died: "|Y",
            ..UPDATE
        };
        for time in ["first", "again"] {
            let ack = desk.send(died).await?;
            assert!(ack.contains("MSA|AE"), "{of}, {time}: {ack}");
        }
        let (events, patient) = desk.handed().await?;
        assert_eq!(1, events, "{of}: it is asked once");
        assert_eq!(json!(true), patient["deceasedBoolean"], "{of}");
        let holder = Adt {
            minute: 30,
            ..UPDATE
        };
        let holder = holder.message().replace("^Sam^", &format!("^{given}^"));
        let holder = holder.replace("|19800101|", "|19510723|");
        let ack = desk.running.send(holder.as_bytes()).await?;
        assert!(ack.contains("MSA|AA"), "{of}: {ack}");
        let (events, patient) = desk.handed().await?;
        assert_eq!(2, events, "{of}");
        assert_eq!(json!("1951-07-23"), patient["birthDate"], "{of}");
        assert_eq!(Value::Null, patient["deceasedBoolean"], "{of}: they live");
        desk.running.stop().await?;
    }
    Ok(())
}
