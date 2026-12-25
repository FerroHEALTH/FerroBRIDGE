// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The feed over ITI-8 (IHE ITI TF-2 §3.8) from the intake into an index: every
//! waiting change goes, in order, and what the index does with one holds back
//! no other. Cases with a store run only when `FERROBRIDGE_E2E=1` admits the
//! containers. How a refusal is treated is our own design.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler, serve};
use ferrobridge_hl7v2::mllp::sender::SendTimeouts;
use ferrobridge_server::hl7v2::iti8::Ends;
use ferrobridge_server::identity_source::iti8::{Feed, Untaken};
use ferrobridge_server::inbound::apply::DEATH_WITHHELD;
use ferrobridge_server::inbound::body::Body;
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{Claimed, InboxStore, Returned};
use ferrobridge_server::inbound::worker::Handler as _;
use ferrobridge_server::retry::Failure;
use ferrobridge_server::sources::Source;
use uuid::Uuid;

use super::apply::{Holding, LOCAL, Upstreams};
use crate::support::PIX_PATH;

/// An index that answers each message as its control id is scripted, `AA` when
/// it is not, and keeps what it was sent.
#[derive(Default)]
struct Index {
    /// The acknowledgment code of a control id, with its `ERR` code.
    scripted: Mutex<BTreeMap<String, (&'static str, &'static str)>>,
    /// The control ids, in the order they came.
    seen: Mutex<Vec<String>>,
}

impl Index {
    /// Answers `control` with `code` and `error` from now on.
    fn script(&self, control: &str, code: &'static str, error: &'static str) {
        let mut scripted = self.scripted.lock().unwrap_or_else(PoisonError::into_inner);
        scripted.insert(control.to_owned(), (code, error));
    }

    /// Takes what came since the last call.
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Handler for Index {
    fn handle(
        &self,
        message: Vec<u8>,
        _connection: &Connection,
    ) -> impl Future<Output = Option<Vec<u8>>> + Send {
        let text = String::from_utf8_lossy(&message).into_owned();
        let control = text.split('|').nth(9).unwrap_or_default().to_owned();
        let scripted = self.scripted.lock().unwrap_or_else(PoisonError::into_inner);
        let (code, error) = scripted.get(&control).copied().unwrap_or(("AA", ""));
        let error = if error.is_empty() {
            String::new()
        } else {
            format!("ERR||PID^1^3|{error}^x^HL70357|E\r")
        };
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(control.clone());
        let reply =
            format!("MSH|^~\\&|PIX|X|B|S|20260301||ACK|R1|P|2.3.1\rMSA|{code}|{control}\r{error}");
        std::future::ready(Some(reply.into_bytes()))
    }
}

/// Starts `index` and returns the feed that reaches it.
async fn feeding(index: &Arc<Index>) -> Result<Feed, Box<dyn Error>> {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = socket.local_addr()?.to_string();
    let codec = Codec::default();
    tokio::spawn(serve(
        socket,
        Arc::clone(index),
        codec,
        std::future::pending(),
    ));
    let named = |name: &str| (String::from(name), String::from("X"));
    let ends = Ends {
        sending: named("BRIDGE"),
        receiving: named("PIX"),
    };
    Ok(Feed {
        address,
        protection: None,
        timeouts: SendTimeouts {
            connect: Duration::from_secs(5),
            reply: Duration::from_secs(5),
        },
        domains: BTreeMap::from([(LOCAL.to_owned(), ends)]),
    })
}

/// The A08 `control`, whose PID ends in `died`, PID-29 and PID-30.
fn a08(control: &str, died: &str) -> String {
    format!(
        "MSH|^~\\&|BRIDGE|X|PIX|X|20260301||ADT^A08^ADT_A01|{control}|P|2.3.1\rEVN|A08\rPID|1||SYN-1||Synthetic^Sam{}{died}\rPV1||N\r",
        "|".repeat(24)
    )
}

/// The intake of an HL7 v2 source.
struct Intake {
    _held: Box<dyn std::any::Any + Send>,
    source: Source,
    inbox: InboxStore,
    worker: Uuid,
}

impl Intake {
    /// Opens it, `None` where no container may run.
    #[expect(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "a fixture id is non-key randomness, and the source is JSON"
    )]
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let secrets = tempfile::tempdir()?;
        let sources = super::store::sources(&store, secrets.path())?;
        let write = ferrobridge_operator_api::sources::Write {
            name: String::from("northhosp-adt"),
            kind: ferrobridge_operator_api::sources::Kind::Mllp,
            enabled: true,
            document: serde_json::json!({"routes": [{
                "sending_application": "ADMIT", "sending_facility": "NORTHHOSP",
                "source_cidrs": ["127.0.0.0/8"]
            }], "patient_domains": [LOCAL]}),
        };
        let source = super::store::create(&sources, &write).await?;
        let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
        Ok(Some(Self {
            _held: Box::new((postgres, store, secrets)),
            source,
            inbox,
            worker: Uuid::new_v4(),
        }))
    }

    /// Stores the change `text` under `control`.
    async fn store(&self, control: &str, text: &str) -> Result<(), Box<dyn Error>> {
        let event = Event {
            change: Change::Upsert,
            tenant: Some(LOCAL.to_owned()),
            entity: String::from("SYN-1"),
            dedupe_key: DedupeKey::of(vec![control.into()]),
            stamp: None,
        };
        let body = Body::Change(text.as_bytes().to_vec());
        self.inbox
            .accept_with_body(self.source.id, LOCAL, &event, &body)
            .await?;
        Ok(())
    }

    /// Claims the patient's item.
    async fn claim(&self) -> Result<Claimed, Box<dyn Error>> {
        let lease = Duration::from_secs(30);
        let mut claimed = self.inbox.claim(self.worker, lease, 1).await?;
        Ok(claimed.pop().ok_or("an item waits")?)
    }
}

#[tokio::test]
async fn a_change_the_index_refuses_holds_back_no_later_one() -> Result<(), Box<dyn Error>> {
    let Some(intake) = Intake::open().await? else {
        return Ok(());
    };
    let index = Arc::new(Index::default());
    index.script("M2", "AE", "204");
    let upstreams = Upstreams::start().await;
    let handler = upstreams
        .over_iti8(Arc::new(Holding), Some(feeding(&index).await?))
        .with_inbox(Some(intake.inbox.clone()));
    for control in ["M1", "M2", "M3"] {
        intake.store(control, &a08(control, "|")).await?;
    }
    let item = intake.claim().await?;
    let failed = handler.apply(&intake.source, &item).await;
    let failed = failed.expect_err("one of the three is refused");
    assert_eq!(Failure::Poisoned, failed.failure);
    assert_eq!("feed-refused", failed.reason);
    assert_eq!(vec!["M1", "M2", "M3"], index.take());
    assert_eq!(0, upstreams.fed().await?.len(), "nothing goes over ITI-104");
    assert!(
        upstreams.count("POST", PIX_PATH).await > 0,
        "the EHR is ensured"
    );
    let parked = Returned::Park(failed.reason);
    intake.inbox.give_back(&item, intake.worker, parked).await?;

    // The next message brings the refused one along, and no taken one.
    index.script("M2", "AA", "");
    intake.store("M4", &a08("M4", "|")).await?;
    let item = intake.claim().await?;
    let applied = handler.apply(&intake.source, &item).await;
    applied.map_err(|failed| failed.reason)?;
    assert_eq!(vec!["M2", "M4"], index.take());
    Ok(())
}

#[tokio::test]
async fn a_death_the_index_does_not_take_says_so_and_stands_first() -> Result<(), Box<dyn Error>> {
    let Some(intake) = Intake::open().await? else {
        return Ok(());
    };
    let index = Arc::new(Index::default());
    index.script("M1", "AE", "102");
    index.script("M2", "AE", "204");
    let upstreams = Upstreams::start().await;
    let handler = upstreams
        .over_iti8(Arc::new(Holding), Some(feeding(&index).await?))
        .with_inbox(Some(intake.inbox.clone()));
    intake.store("M1", &a08("M1", "|")).await?;
    intake
        .store("M2", &a08("M2", "20260301093000+0100|Y"))
        .await?;
    intake.store("M3", &a08("M3", "|")).await?;
    let item = intake.claim().await?;
    let failed = handler.apply(&intake.source, &item).await;
    let failed = failed.expect_err("the death is refused");
    assert_eq!(DEATH_WITHHELD, failed.reason, "the death comes first");
    assert_eq!(vec!["M1", "M2", "M3"], index.take());
    let parked = Returned::Park(failed.reason);
    intake.inbox.give_back(&item, intake.worker, parked).await?;
    let code: String = sqlx::query_scalar("SELECT reason_code FROM failure")
        .fetch_one(intake.inbox.pool())
        .await?;
    assert_eq!(ferrobridge_server::failures::DEATH_WITHHELD, code);
    Ok(())
}

#[tokio::test]
async fn an_index_that_gives_no_answer_keeps_every_change_waiting() -> Result<(), Box<dyn Error>> {
    let Some(intake) = Intake::open().await? else {
        return Ok(());
    };
    let index = Arc::new(Index::default());
    let mut away = feeding(&index).await?;
    let there = away.clone();
    away.address = String::from("127.0.0.1:1");
    let upstreams = Upstreams::start().await;
    let through = |feed: Feed| {
        upstreams
            .over_iti8(Arc::new(Holding), Some(feed))
            .with_inbox(Some(intake.inbox.clone()))
    };
    intake.store("M1", &a08("M1", "|")).await?;
    intake.store("M2", &a08("M2", "|")).await?;
    let item = intake.claim().await?;
    let failed = through(away).apply(&intake.source, &item).await;
    let failed = failed.expect_err("nobody listens there");
    assert_eq!(Failure::Transient, failed.failure);
    assert_eq!("feed-unavailable", failed.reason);
    let applied = through(there).apply(&intake.source, &item).await;
    applied.map_err(|failed| failed.reason)?;
    assert_eq!(vec!["M1", "M2"], index.take());
    Ok(())
}

#[tokio::test]
async fn an_answer_is_read_by_its_code_and_for_its_own_message() -> Result<(), Box<dyn Error>> {
    let index = Arc::new(Index::default());
    index.script("M1", "AE", "204");
    index.script("M2", "AR", "207");
    let feed = feeding(&index).await?;
    let sent = |control: &'static str| {
        let feed = feed.clone();
        async move { feed.send(a08(control, "|").as_bytes()).await }
    };
    let refused = sent("M1").await.expect_err("refused");
    assert!(!refused.transient(), "{refused}");
    assert!(matches!(refused, Untaken::Refused { code: Some(code) } if code == "204"));
    let rejected = sent("M2").await.expect_err("rejected");
    assert!(rejected.transient(), "{rejected}");
    assert!(matches!(rejected, Untaken::Rejected { code: Some(code) } if code == "207"));
    sent("M3").await?;
    Ok(())
}
