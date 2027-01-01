// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender's messages come to when they arrive faster than the intake applies them, as an
//! interface engine sends what it kept in an outage: the order of the messages is the order of the
//! facts. The identity source is a stand-in that refuses what `FerroPIX` refuses:
//! a merge into a patient it does not know, and an update of one that was merged away. Every person
//! and number is invented.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_operator_api::failures::Merge;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::hl7v2::intake::{Trigger, events};
use ferrobridge_server::identity_source::domains::Domains;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::store::{Accepted, Claimed, InboxStore, Returned, WorkKey};
use ferrobridge_server::inbound::worker::{Pool, Settings};
use ferrobridge_server::retry::{Backoff, Decided, Decision, Policy};
use ferrobridge_server::sources::Sources;
use ferrobridge_server::store::Store;
use fhir_types::codec::Value;
use uuid::Uuid;
use wiremock::{Request, Respond, ResponseTemplate};

use super::intake::{key, message};
use crate::inbound::apply::{Holding, LOCAL, Upstreams};
use crate::inbound::store::{LEASE, create, event, settings, sources, webhook};
use crate::support::mount_holder;

/// How often an item is tried before a person is asked.
pub(super) const TRIES: u32 = 4;

/// Whom the messages are about, unless a case says otherwise.
pub(super) const FIRST: (&str, &str) = ("Anna", "19920304");

/// The same person with a birth date that the stand-in refuses.
pub(super) const REFUSED: (&str, &str) = ("Anna", "19010101");

/// The patients of the stand-in, each with the one it was merged into, and what it was sent.
#[derive(Debug, Default)]
struct Patients {
    /// Each number it knows, and the one it was merged into.
    known: BTreeMap<String, Option<String>>,
    /// Each number it took an update of, each merge as `old>new`, and `!` before a refused one.
    sent: Vec<String>,
}

impl Patients {
    /// Takes an update of `number` with its birth date, or its merge into `survivor`; returns
    /// whether it is accepted.
    fn take(&mut self, (number, born): (&str, &str), survivor: Option<&str>) -> bool {
        let is_active = |number: &str| matches!(self.known.get(number), Some(None));
        let is_taken = match survivor {
            Some(survivor) => is_active(survivor),
            None => born != "1901-01-01" && (is_active(number) || !self.known.contains_key(number)),
        };
        let said = survivor.map_or_else(|| number.to_owned(), |new| format!("{number}>{new}"));
        if is_taken {
            self.known
                .insert(number.to_owned(), survivor.map(str::to_owned));
            self.sent.push(said);
        } else {
            self.sent.push(format!("!{said}"));
        }
        is_taken
    }
}

/// The identity source of a case.
#[derive(Debug, Clone, Default)]
pub(super) struct Index(Arc<Mutex<Patients>>);

impl Index {
    /// What it was sent, in order.
    pub(super) fn sent(&self) -> Vec<String> {
        let patients = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        patients.sent.clone()
    }
}

impl Respond for Index {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let condition = request
            .url
            .query_pairs()
            .find(|(name, _)| name == "identifier");
        let number = condition
            .and_then(|(_, asked)| asked.rsplit_once('|').map(|(_, value)| value.to_owned()))
            .expect("an update names its patient");
        let patient: serde_json::Value =
            serde_json::from_slice(&request.body).expect("an update is JSON");
        let survivor = patient["link"][0]["other"]["identifier"]["value"].as_str();
        let born = patient["birthDate"].as_str().unwrap_or_default();
        let mut patients = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        ResponseTemplate::new(if patients.take((&number, born), survivor) {
            200
        } else {
            422
        })
    }
}

/// What the maps make of a message about `number`, given to `person`, whose empty parts it leaves out, and
/// who `died`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn registered(number: &str, (given, born): (&str, &str), died: bool) -> Value {
    let mut patient = serde_json::json!({
        "resourceType": "Patient",
        "identifier": [{"system": LOCAL, "value": number}],
        "name": [{"family": "Doe"}]
    });
    if !given.is_empty() {
        patient["name"][0]["given"] = serde_json::json!([given]);
    }
    if let Some((year, day)) = born.split_at_checked(4) {
        let (month, day) = day.split_at(2);
        patient["birthDate"] = serde_json::json!(format!("{year}-{month}-{day}"));
    }
    if died {
        patient["deceasedBoolean"] = serde_json::json!(true);
    }
    let bundle = serde_json::json!({"resourceType": "Bundle", "entry": [{"resource": patient}]});
    serde_json::from_value(bundle).expect("a legal Bundle")
}

/// The intake of one sender, its workers driven by the case.
pub(super) struct Backlog {
    /// The database and the secrets, held so they stay.
    _state: Box<dyn std::any::Any + Send>,
    /// The state store.
    pub(super) store: Store,
    /// The identity source and the CDR, held so they answer.
    pub(super) upstreams: Upstreams,
    /// Every source of the bridge.
    pub(super) sources: Arc<Sources>,
    /// The sender.
    pub(super) source: Uuid,
    /// The intake.
    pub(super) inbox: InboxStore,
    /// The identity source.
    pub(super) index: Index,
    /// The workers.
    pub(super) workers: Pool,
    /// The messages sent.
    sent: u8,
    /// The given name and the birth date of whom the next message is about.
    pub(super) person: (&'static str, &'static str),
    /// Whether the identity source offers a patient search.
    offers: bool,
    /// The minute after 08:00 at which the sender records the next message.
    pub(super) minute: u8,
    /// Whether the next message says when it was recorded (EVN-2). Each was made at 09:00 (MSH-7).
    pub(super) is_timed: bool,
    /// Whether the next message says that its patient died.
    pub(super) died: bool,
    /// What the intake says of the next message.
    pub(super) became: Accepted,
}

/// The workers of one replica over `inbox`, of the senders in `sources`, whose identity source offers
/// a patient search when `offers` says so.
fn replica(
    inbox: &InboxStore,
    sources: &Arc<Sources>,
    upstreams: &Upstreams,
    offers: bool,
) -> Pool {
    let handler = upstreams
        .handler_over(Arc::new(Holding), offers)
        .with_inbox(Some(inbox.clone()));
    let at_once = Settings {
        policy: Policy {
            backoff: Backoff {
                initial: Duration::ZERO,
                max: Duration::ZERO,
            },
            max_attempts: TRIES,
        },
        ..settings(1)
    };
    Pool::new(
        inbox.clone(),
        Arc::clone(sources),
        Arc::new(handler),
        at_once,
    )
}

/// A registration a worker of another replica holds.
pub(super) struct Held(Claimed, Uuid);

impl Backlog {
    /// Starts it, `None` without the harness.
    pub(super) async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_over(true).await
    }

    /// As [`Self::open`], over an identity source that offers a patient search when `offers` says
    /// so.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(super) async fn open_over(offers: bool) -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let secrets = tempfile::tempdir()?;
        let held = Arc::new(sources(&store, secrets.path())?);
        let write = Write {
            name: String::from("northhosp-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: serde_json::json!({"routes": [{
                "sending_application": "ADMIT", "sending_facility": "NORTHHOSP",
                "source_cidrs": ["127.0.0.0/8"]
            }], "patient_domains": [LOCAL]}),
        };
        let source = create(&held, &write).await?.id;
        let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
        let index = Index::default();
        let upstreams = Upstreams::indexed(index.clone()).await;
        Ok(Some(Self {
            workers: replica(&inbox, &held, &upstreams, offers),
            _state: Box::new((postgres, secrets)),
            store,
            upstreams,
            sources: held,
            source,
            inbox,
            index,
            sent: 0,
            offers,
            person: FIRST,
            minute: 59,
            is_timed: true,
            died: false,
            became: Accepted::Stored,
        }))
    }

    /// Stores what the message `trigger` says of `number`, which takes the place of `prior`.
    pub(super) async fn send(
        &mut self,
        trigger: &str,
        number: &str,
        prior: Option<&str>,
    ) -> Result<(), Box<dyn Error>> {
        self.sent += 1;
        let header = format!(
            "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^{trigger}|MSG|P|2.5.1"
        );
        let (given, born) = self.person;
        let died = if self.died {
            format!("{}Y", "|".repeat(22))
        } else {
            String::new()
        };
        let pid = format!("PID|1||{number}^^^NORTHHOSP^MR||Doe^{given}^^^^^L||{born}|F{died}");
        let mrg = prior.map(|prior| format!("MRG|{prior}^^^NORTHHOSP^MR"));
        let evn = if self.is_timed {
            format!("EVN||2026092508{:02}00+0200", self.minute)
        } else {
            String::from("EVN|")
        };
        let mut segments = vec![header.as_str(), evn.as_str(), pid.as_str()];
        segments.extend(mrg.as_deref());
        let asked = if prior.is_some() {
            Trigger::Merge
        } else {
            Trigger::Upsert
        };
        let domains = Domains::new(vec![String::from(LOCAL)], "the source's patient_domains");
        let bundle = registered(number, self.person, self.died);
        let told = events(
            &message(&segments),
            &bundle,
            (asked, &domains),
            &key(self.sent),
        )?;
        for patient in told {
            let accepted = self
                .inbox
                .accept_with_body(
                    self.source,
                    &patient.tenant,
                    &patient.event,
                    &patient.body(self.offers),
                )
                .await?;
            assert_eq!(self.became, accepted, "{trigger} of {number}");
        }
        Ok(())
    }

    /// Stores a registration of `number` that the identity source refuses.
    pub(super) async fn send_refused(&mut self, number: &str) -> Result<(), Box<dyn Error>> {
        self.person = REFUSED;
        let sent = self.send("A28", number, None).await;
        self.person = FIRST;
        sent
    }

    /// How many entries of the failures queue ask a person.
    pub(super) async fn open_entries(&self) -> Result<i64, Box<dyn Error>> {
        let open = "SELECT count(*) FROM failure WHERE state NOT IN ('resolved', 'dismissed')";
        Ok(sqlx::query_scalar(open)
            .fetch_one(self.inbox.pool())
            .await?)
    }

    /// Stores the merge of `old` into `new` that the sender recorded before all it sent so far.
    pub(super) async fn send_late_merge(
        &mut self,
        new: &str,
        old: &str,
    ) -> Result<(), Box<dyn Error>> {
        (self.minute, self.became) = (30, Accepted::Held);
        let sent = self.send("A40", new, Some(old)).await;
        (self.minute, self.became) = (59, Accepted::Stored);
        sent
    }

    /// Lets an operator settle what waits of `number`, who compared the numbers of its merge now;
    /// returns what that did.
    pub(super) async fn settle(
        &self,
        number: &str,
        decision: Decision,
    ) -> Result<Settled, Box<dyn Error>> {
        let shown = super::confirmed::shown(self, number).await?;
        self.settle_as(number, decision, shown.as_ref()).await
    }

    /// Lets an operator settle what waits of `number`, who confirms the merge `confirmed`; returns
    /// what that did.
    pub(super) async fn settle_as(
        &self,
        number: &str,
        decision: Decision,
        confirmed: Option<&Merge>,
    ) -> Result<Settled, Box<dyn Error>> {
        let item = WorkKey {
            source_id: self.source,
            tenant: String::from(LOCAL),
            entity: String::from(number),
        };
        let decided = Decided {
            decision,
            by: String::from("operator-test"),
            reason: String::from("synthetic"),
        };
        Ok(self.inbox.settle(&item, &decided, confirmed).await?)
    }

    /// Registers `number`, whose registration a worker of another replica takes and holds.
    #[expect(
        clippy::disallowed_methods,
        reason = "a fixture id is non-key randomness, a random version 4 UUID"
    )]
    pub(super) async fn held(&mut self, number: &str) -> Result<Held, Box<dyn Error>> {
        self.send("A28", number, None).await?;
        let holder = Uuid::new_v4();
        let mut claimed = self.inbox.claim(holder, LEASE, 1).await?.items;
        let item = claimed.pop().ok_or("the registration is claimed")?;
        assert_eq!(number, item.key.entity, "nothing else is due");
        Ok(Held(item, holder))
    }

    /// Lets go of a held registration as `returned` says.
    pub(super) async fn let_go(
        &self,
        held: &Held,
        returned: Returned,
    ) -> Result<(), Box<dyn Error>> {
        self.inbox.give_back(&held.0, held.1, returned).await?;
        Ok(())
    }

    /// Starts the workers of another replica over the same store, or of this one after a restart.
    pub(super) fn replica(&self) -> Pool {
        replica(&self.inbox, &self.sources, &self.upstreams, true)
    }

    /// Works until nothing is due.
    pub(super) async fn work(&self) -> Result<(), Box<dyn Error>> {
        while self.workers.step().await? {}
        Ok(())
    }

    /// The numbers that wait for a person, with the reason of each.
    pub(super) async fn parked(&self) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let parked = self.inbox.parked(self.source).await?;
        Ok(parked
            .into_iter()
            .map(|one| (one.key.entity, one.reason))
            .collect())
    }
}

/// A merge right after the registrations of its two patients, of which the one that goes on is
/// still being fed. It waits for that one and for nobody else.
#[tokio::test]
async fn a_merge_waits_for_the_registrations_of_its_two_patients() -> Result<(), Box<dyn Error>> {
    for trigger in ["A40", "A47"] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        let new = backlog.held("new").await?;
        backlog.send("A28", "old", None).await?;
        backlog.send(trigger, "new", Some("old")).await?;
        backlog.send("A28", "other", None).await?;
        for _ in 0..2 {
            assert!(backlog.workers.step().await?, "the merge and the other");
        }
        assert_eq!(
            vec!["old", "other"],
            backlog.index.sent(),
            "{trigger}: the merge waits and the other patient does not"
        );
        backlog
            .let_go(&new, Returned::Retry(Duration::ZERO))
            .await?;
        backlog.work().await?;
        let sent = backlog.index.sent();
        assert_eq!(vec!["old", "other", "new", "old>new"], sent, "{trigger}");
        assert!(backlog.parked().await?.is_empty(), "{trigger}");
    }
    Ok(())
}

/// Two merges in a row: the second ends the patient the first one goes into.
#[tokio::test]
async fn two_merges_in_a_row_are_applied_in_the_order_they_were_sent() -> Result<(), Box<dyn Error>>
{
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    for number in ["third", "second", "first"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.send("A40", "second", Some("first")).await?;
    backlog.send("A40", "third", Some("second")).await?;
    backlog.work().await?;
    let mut sent = backlog.index.sent();
    let merges = sent.split_off(3);
    assert_eq!(
        vec!["first>second", "second>third"],
        merges,
        "after {sent:?}"
    );
    assert_eq!(0, backlog.parked().await?.len());
    Ok(())
}

/// An update under the old number after its merge: the merge is applied, and the update, which
/// the identity source refuses, is what a person looks at.
#[tokio::test]
async fn an_update_of_the_old_number_never_takes_the_place_of_its_merge()
-> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    backlog.send("A28", "old", None).await?;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.send("A31", "old", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old", "old>new", "!old"], backlog.index.sent());
    let refused = (String::from("old"), String::from("feed-refused"));
    assert_eq!(vec![refused], backlog.parked().await?);
    Ok(())
}

/// A merge behind an update that the identity source refuses: the refusal can say that the number is
/// another person's, so the merge waits for a person too, and is kept.
#[tokio::test]
async fn a_merge_never_passes_an_update_that_was_refused() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    for number in ["old", "new", "other"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.send("A40", "new", Some("old")).await?;
    backlog.send("A31", "old", None).await?;
    backlog.send("A40", "other", Some("old")).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert!(sent.contains(&String::from("old>new")), "{sent:?}");
    assert!(!sent.contains(&String::from("old>other")), "{sent:?}");
    let refused = (String::from("old"), String::from("feed-refused"));
    assert_eq!(vec![refused], backlog.parked().await?);
    Ok(())
}

/// A merge whose survivor's registration never ends is tried within a bound and then listed.
#[tokio::test]
async fn a_merge_that_waits_too_long_is_listed_for_a_person() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    let _new = backlog.held("new").await?;
    backlog.send("A40", "new", Some("old")).await?;
    let mut tries = 0;
    while backlog.workers.step().await? {
        tries += 1;
    }
    assert_eq!(TRIES, tries, "it is tried within a bound");
    assert!(backlog.index.sent().is_empty(), "and never sent too early");
    let waited = (
        String::from("old"),
        String::from("merge-awaits-registration"),
    );
    assert_eq!(vec![waited], backlog.parked().await?);
    Ok(())
}

/// Nobody is waited for whose registration is not on its way: one that nobody sent, and one that
/// failed for good.
#[tokio::test]
async fn a_merge_into_somebody_nobody_registers_is_listed_at_once() -> Result<(), Box<dyn Error>> {
    for failed in [false, true] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        if failed {
            let new = backlog.held("new").await?;
            let refused = Returned::Park("feed-refused".into());
            backlog.let_go(&new, refused).await?;
        }
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        assert_eq!(vec!["!old>new"], backlog.index.sent());
        let parked = backlog.parked().await?;
        let refused = (String::from("old"), String::from("feed-refused"));
        assert!(parked.contains(&refused), "{parked:?}");
    }
    Ok(())
}

/// An update right after the registration: the newest is applied, and nothing is refused.
#[tokio::test]
async fn an_update_right_after_the_registration_is_applied() -> Result<(), Box<dyn Error>> {
    for trigger in ["A08", "A31"] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        let patient = backlog.held("one").await?;
        backlog.send(trigger, "one", None).await?;
        backlog.let_go(&patient, Returned::Done).await?;
        backlog.work().await?;
        assert_eq!(vec!["one"], backlog.index.sent(), "{trigger}");
        assert!(backlog.parked().await?.is_empty(), "{trigger}");
    }
    Ok(())
}

/// A patient of whom more is said while everybody waits keeps the place of the first message.
#[tokio::test]
async fn a_patient_of_whom_more_is_said_keeps_the_place() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "first", None).await?;
    backlog.send("A28", "second", None).await?;
    backlog.send("A31", "first", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["first", "second"], backlog.index.sent());
    Ok(())
}

/// A merge recorded before the last message about its old number, which can be somebody else's
/// since: it is not applied and not lost, a newer message does not take its place, and an operator
/// has it applied or drops it. The newer merge behind it is asked about on its own then.
#[tokio::test]
async fn a_merge_older_than_what_was_applied_waits_for_an_operator() -> Result<(), Box<dyn Error>> {
    for decision in [Decision::Retry, Decision::Discard] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.send("A28", "new", None).await?;
        backlog.send("A28", "old", None).await?;
        backlog.work().await?;
        backlog.send_late_merge("new", "old").await?;
        backlog.work().await?;
        let listed = (
            String::from("old"),
            String::from("merge-older-than-applied"),
        );
        assert_eq!(vec![listed.clone()], backlog.parked().await?);
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        assert_eq!(vec!["new", "old"], backlog.index.sent(), "nobody is merged");
        assert_eq!(vec![listed], backlog.parked().await?);
        let settled = match decision {
            Decision::Retry => Settled::Done,
            Decision::Discard => Settled::MergeStays,
        };
        assert_eq!(settled, backlog.settle("old", decision).await?);
        backlog.work().await?;
        let merges = backlog.index.sent().split_off(2);
        if decision == Decision::Retry {
            assert_eq!(Some("old>new"), merges.first().map(String::as_str));
        } else {
            assert!(merges.is_empty(), "{merges:?}");
            let next = (String::from("old"), String::from("merge-behind-discarded"));
            assert_eq!(
                vec![next],
                backlog.parked().await?,
                "the newer one is asked about"
            );
        }
    }
    Ok(())
}

/// Two people under one number at once: the first is shown to the identity source, so that the
/// second is compared with somebody, and an operator is asked.
#[tokio::test]
async fn the_next_holder_of_a_number_never_takes_the_place_of_the_first()
-> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, ("Anna", "1992-03-04"), 1).await;
    backlog.send("A28", "one", None).await?;
    backlog.person = ("Bram", "19850615");
    for _ in 0..2 {
        backlog.send("A28", "one", None).await?;
    }
    backlog.work().await?;
    assert_eq!(vec!["one"], backlog.index.sent(), "the first alone");
    let asked = (
        String::from("one"),
        String::from("number-of-another-person"),
    );
    assert_eq!(vec![asked], backlog.parked().await?);
    Ok(())
}

/// A corrected birth date, then a corrected name: each is applied, since the last message beside the
/// first one reads as another person. What is said twice is applied once.
#[tokio::test]
async fn corrections_in_a_row_are_applied_one_by_one() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    let (born, named) = (("Anna", "19920403"), ("Else", "19920403"));
    for person in [FIRST, born, named, named] {
        backlog.person = person;
        backlog.send("A31", "one", None).await?;
    }
    backlog.work().await?;
    assert_eq!(vec!["one", "one", "one"], backlog.index.sent());
    assert_eq!(0, backlog.parked().await?.len());
    Ok(())
}

/// A registration that the identity source refuses, one or two merges behind it, and its
/// correction with the time it had at first: the correction is applied first, then what waited,
/// and nobody has to look.
#[tokio::test]
async fn a_correction_takes_the_place_of_what_was_refused() -> Result<(), Box<dyn Error>> {
    for (trigger, merges) in [
        ("A28", vec!["new"]),
        ("A08", vec!["new"]),
        ("A31", vec!["new", "third"]),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.minute = 10;
        for number in ["new", "third"] {
            backlog.send("A28", number, None).await?;
        }
        backlog.send_refused("old").await?;
        backlog.minute = 11;
        for new in &merges {
            backlog.send("A40", new, Some("old")).await?;
        }
        backlog.work().await?;
        let refused = (String::from("old"), String::from("feed-refused"));
        assert_eq!(vec![refused], backlog.parked().await?, "{trigger}");
        backlog.minute = 10;
        backlog.send(trigger, "old", None).await?;
        backlog.work().await?;
        let mut expected = vec![String::from("!old"), String::from("old")];
        expected.extend(merges.iter().map(|new| format!("old>{new}")));
        assert_eq!(expected, backlog.index.sent().split_off(3), "{trigger}");
        assert!(backlog.parked().await?.is_empty(), "{trigger}");
        assert_eq!(0, backlog.open_entries().await?, "{trigger}: it is closed");
    }
    Ok(())
}

/// What is sent after a refused registration and is refused too, names somebody else, or has another
/// birth date and no time before the merge, corrects nothing: the merge waits as it did.
#[tokio::test]
async fn what_is_no_correction_leaves_the_merge_waiting() -> Result<(), Box<dyn Error>> {
    for person in [REFUSED, ("Bram", "19850615"), FIRST] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.send("A28", "new", None).await?;
        backlog.send_refused("old").await?;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.person = person;
        backlog.send("A28", "old", None).await?;
        backlog.work().await?;
        let sent = backlog.index.sent();
        assert!(
            !sent.iter().any(|one| one == "old" || one == "old>new"),
            "{sent:?}"
        );
        let refused = (String::from("old"), String::from("feed-refused"));
        assert_eq!(vec![refused], backlog.parked().await?);
    }
    Ok(())
}

/// An operator discards a refused registration with a merge behind it: the merge is listed on its
/// own, and is applied or dropped by a decision about itself.
#[tokio::test]
async fn a_discard_never_takes_the_merge_behind_it_along() -> Result<(), Box<dyn Error>> {
    for (decision, merged) in [(Decision::Retry, true), (Decision::Discard, false)] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.send("A28", "new", None).await?;
        backlog.send_refused("old").await?;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        let dropped = backlog.settle("old", Decision::Discard).await?;
        assert_eq!(Settled::MergeStays, dropped);
        backlog.work().await?;
        let listed = (String::from("old"), String::from("merge-behind-discarded"));
        assert_eq!(vec![listed], backlog.parked().await?);
        assert_eq!(1, backlog.open_entries().await?, "a person is asked");
        assert_eq!(Settled::Done, backlog.settle("old", decision).await?);
        backlog.work().await?;
        let sent = backlog.index.sent();
        assert_eq!(merged, sent.contains(&String::from("old>new")), "{sent:?}");
        assert!(backlog.parked().await?.is_empty(), "it is answered");
        assert_eq!(0, backlog.open_entries().await?);
    }
    Ok(())
}

/// A message that is refused after an operator discarded an earlier one about the number is a new
/// question, so it is listed again.
#[tokio::test]
async fn what_is_refused_after_a_discard_is_listed_again() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send_refused("one").await?;
    backlog.work().await?;
    let dropped = backlog.settle("one", Decision::Discard).await?;
    assert_eq!(Settled::Done, dropped);
    assert_eq!(0, backlog.open_entries().await?, "it is discarded");
    backlog.send_refused("one").await?;
    backlog.work().await?;
    assert_eq!(1, backlog.parked().await?.len());
    assert_eq!(1, backlog.open_entries().await?);
    Ok(())
}

/// The registration comes from another source, which calls the same numbers its tenant `t1`: the
/// merge waits for it too, and not for a patient of another tenant.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_merge_waits_for_the_registration_of_another_source() -> Result<(), Box<dyn Error>> {
    for (tenant, sent) in [("t1", vec![]), ("t2", vec!["!old>7"])] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        let mut write = webhook("example-webhook", &["t1", "t2"], 1);
        write.document["tenants"][0]["identifier_system"] = serde_json::json!(LOCAL);
        let other = create(&backlog.sources, &write).await?.id;
        let told = event(tenant, "CREATE", 7, "2026-09-25T06:00:00Z");
        backlog.inbox.accept(other, tenant, &told).await?;
        let claimed = backlog.inbox.claim(Uuid::new_v4(), LEASE, 1).await?.items;
        assert_eq!(1, claimed.len(), "a worker of another replica holds it");
        backlog.send("A40", "7", Some("old")).await?;
        backlog.work().await?;
        assert_eq!(sent, backlog.index.sent(), "{tenant}");
    }
    Ok(())
}
