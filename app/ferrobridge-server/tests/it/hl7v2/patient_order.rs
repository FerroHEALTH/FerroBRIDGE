// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the events of a patient goes first, and which one waits. No specification governs an
//! inbound intake: our own design. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::failures::Merge;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::inbound::apply::{Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::store::{Accepted, Claimed, Returned, WorkKey};
use ferrobridge_server::inbound::worker::{Pool, Settings};
use ferrobridge_server::retry::{Backoff, Decided, Decision, Policy};
use ferrobridge_server::sources::Source;
use ferrobridge_server::sources::document::Tenant;
use fhir_types::codec::Value;
use serde_json::json;
use uuid::Uuid;

use super::backlog::{Backlog, FIRST, TRIES};
use super::confirmed::shown;
use super::doubt::{BRAM, HOLDER, waits};
use super::patient_index::{Desk, UPDATE};
use super::segments;
use crate::inbound::apply::{LOCAL, held};
use crate::inbound::store::{LEASE, create, settings, webhook};
use crate::support::mount_holder;

/// The tenant of the webhook source, whose numbers are those of [`LOCAL`].
const TENANT: &str = "t1";

/// A message that its sender stamped a hundred years ahead is taken and told, and what is sent after it is
/// ordered as if it had no time: the next one goes on, and one older than that is left out.
#[tokio::test]
async fn a_time_that_has_not_come_yet_sets_nothing_aside() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let at = |minute: &str, year: &str| {
        let message = UPDATE.message().replace("MSG-20", &format!("MSG-{minute}"));
        message.replace("20260925142000", &format!("{year}092514{minute}00"))
    };
    for (message, moved, told) in [
        (at("20", "2126"), 1, 1),
        (at("30", "2026"), 2, 0),
        (at("25", "2026"), 2, 1),
    ] {
        let ack = desk.running.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let errs = segments(&ack, "ERR");
        let errs = errs.iter().filter(|err| err.starts_with("ERR||EVN^1^2|"));
        assert_eq!(told, errs.count(), "{ack}");
        assert_eq!(moved, desk.handed().await?.0, "{ack}");
    }
    desk.running.stop().await
}

/// An update is applied, a later one is refused and discarded: one older than the applied one is
/// still older.
#[tokio::test]
async fn an_older_update_stays_older_after_a_discard() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.minute = 20;
    backlog.send("A28", "one", None).await?;
    backlog.minute = 30;
    backlog.send_refused("one").await?;
    backlog.work().await?;
    backlog.settle("one", Decision::Discard).await?;
    (backlog.minute, backlog.became) = (10, Accepted::Superseded);
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["one", "!one"], backlog.index.sent());
    Ok(())
}

/// A correction sent with the time it had at first is applied before a later message that waited:
/// what came between those two is still older.
#[tokio::test]
async fn a_correction_sets_no_time_back() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.minute = 10;
    backlog.send_refused("one").await?;
    backlog.work().await?;
    backlog.minute = 30;
    backlog.person = ("", "");
    backlog.send("A31", "one", None).await?;
    backlog.minute = 10;
    backlog.person = FIRST;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    assert_eq!(0, backlog.parked().await?.len(), "nothing waits");
    (backlog.minute, backlog.became) = (20, Accepted::Superseded);
    backlog.send("A31", "one", None).await
}

/// Two refused updates and a merge: after each discard the entry is about the message that is next,
/// and the merge is asked about by itself.
#[tokio::test]
async fn an_entry_after_a_discard_is_about_the_next_message() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.send("A28", "new", None).await?;
    for person in [BRAM, ("Mia", "19700101")] {
        backlog.person = person;
        backlog.send("A31", "old", None).await?;
    }
    backlog.person = FIRST;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    for reason in ["number-of-another-person", "merge-behind-discarded"] {
        let settled = backlog.settle("old", Decision::Discard).await?;
        assert_eq!(Settled::MergeStays, settled, "{reason}");
        backlog.work().await?;
        assert_eq!(vec![waits("old", reason)], backlog.parked().await?);
        assert_eq!(1, backlog.open_entries().await?, "{reason}");
    }
    assert_eq!(vec!["new"], backlog.index.sent(), "nobody is merged");
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old>new"], backlog.index.sent());
    Ok(())
}

/// An update behind a dismissed question is of the patient who has the number: it is applied, and
/// the merge behind it still waits for a person.
#[tokio::test]
async fn an_update_goes_on_and_the_merge_behind_it_is_asked_about() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.send("A28", "new", None).await?;
    backlog.person = BRAM;
    backlog.send("A31", "old", None).await?;
    backlog.person = FIRST;
    backlog.send("A31", "old", None).await?;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    backlog.settle("old", Decision::Discard).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old"], backlog.index.sent());
    let asks = waits("old", "merge-behind-discarded");
    assert_eq!(vec![asks], backlog.parked().await?);
    assert_eq!(1, backlog.open_entries().await?);
    Ok(())
}

/// Lets a worker of another replica take the one item that is due.
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn taken(backlog: &Backlog) -> Result<Claimed, Box<dyn Error>> {
    let taken = backlog.inbox.claim(Uuid::new_v4(), LEASE, 1).await?;
    Ok(taken.items.into_iter().next().ok_or("nothing is due")?)
}

/// Gives the `item` back, which is due again at once.
async fn given_back(backlog: &Backlog, item: &Claimed) -> Result<(), Box<dyn Error>> {
    let returned = Returned::Defer(Duration::ZERO);
    backlog.inbox.give_back(item, item.holder, returned).await?;
    Ok(())
}

/// A merge that names its patient in full, while a worker applies a later registration of another
/// source under the number it goes into: the merge waits for it, also when that worker dies, and is
/// then compared with who has the number.
#[tokio::test]
async fn a_merge_waits_for_a_registration_of_another_source_under_its_number()
-> Result<(), Box<dyn Error>> {
    for dies in [false, true] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        let write = Write {
            name: String::from("southhosp-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: json!({"routes": [{
                "sending_application": "LAB", "sending_facility": "SOUTHHOSP",
                "source_cidrs": ["127.0.0.0/8"]
            }], "patient_domains": [LOCAL]}),
        };
        let other = create(&backlog.sources, &write).await?.id;
        for number in ["new", "old"] {
            backlog.send("A28", number, None).await?;
        }
        backlog.work().await?;
        mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
        backlog.send("A40", "new", Some("old")).await?;
        let merge = taken(&backlog).await?;
        let sender = std::mem::replace(&mut backlog.source, other);
        backlog.person = ("Mia", FIRST.1);
        backlog.send("A31", "new", None).await?;
        backlog.source = sender;
        let registration = taken(&backlog).await?;
        given_back(&backlog, &merge).await?;
        assert!(backlog.workers.step().await?, "the merge is tried");
        assert_eq!(vec!["new", "old"], backlog.index.sent(), "it waits");
        if !dies {
            given_back(&backlog, &registration).await?;
            backlog.work().await?;
            let sent = vec!["new", "old", "old>new", "new"];
            assert_eq!(sent, backlog.index.sent(), "the merge came first");
            assert_eq!(0, backlog.parked().await?.len());
            continue;
        }
        sqlx::query("UPDATE inbound_work SET leased_until = 'epoch' WHERE state = 'running'")
            .execute(backlog.inbox.pool())
            .await?;
        assert!(backlog.workers.step().await?, "it is taken over");
        assert_eq!(vec!["new", "old", "new"], backlog.index.sent());
        mount_holder(&backlog.upstreams.cdr, ("Mia", HOLDER.1), 1).await;
        backlog.work().await?;
        let asks = waits("old", "merge-number-changed-since");
        assert_eq!(vec![asks], backlog.parked().await?);
        assert_eq!(3, backlog.index.sent().len(), "nobody is merged");
    }
    Ok(())
}

/// A source that says of a number which other one takes its place.
#[derive(Debug)]
struct Replaced(Vec<(&'static str, &'static str)>);

impl Resolve for Replaced {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        let mut patient = serde_json::to_value(held(entity)).expect("a JSON Patient");
        patient["name"] = json!([{"given": [HOLDER.0]}]);
        patient["birthDate"] = json!(HOLDER.1);
        if let Some((_, into)) = self.0.iter().find(|(from, _)| *from == entity) {
            patient["link"] = json!([{
                "other": {"identifier": {"system": LOCAL, "value": into}},
                "type": "replaced-by"
            }]);
        }
        Box::pin(std::future::ready(Ok(Resolved::Patient(
            serde_json::from_value::<Value>(patient).expect("a legal Patient"),
        ))))
    }
}

/// A webhook source beside the sender of a backlog, and the workers that read it.
struct Webhook {
    source: Uuid,
    workers: Pool,
}

impl Webhook {
    /// Adds the source to `backlog`, which merged the numbers of `replaced`.
    async fn open(
        backlog: &Backlog,
        replaced: &[(&'static str, &'static str)],
    ) -> Result<Self, Box<dyn Error>> {
        let mut write = webhook("example-webhook", &[TENANT], 1);
        write.document["tenants"][0]["identifier_system"] = json!(LOCAL);
        let source = create(&backlog.sources, &write).await?.id;
        let handler = backlog
            .upstreams
            .handler_over(Arc::new(Replaced(replaced.to_vec())), true)
            .with_inbox(Some(backlog.inbox.clone()));
        let backoff = Backoff {
            initial: Duration::ZERO,
            max: Duration::ZERO,
        };
        let policy = Policy {
            backoff,
            max_attempts: TRIES,
        };
        let at_once = Settings {
            policy,
            ..settings(1)
        };
        let workers = Pool::new(
            backlog.inbox.clone(),
            Arc::clone(&backlog.sources),
            Arc::new(handler),
            at_once,
        );
        Ok(Self { source, workers })
    }

    /// Has the recovery poll find `numbers`.
    async fn found(&self, backlog: &Backlog, numbers: &[&str]) -> Result<(), Box<dyn Error>> {
        let numbers: Vec<String> = numbers.iter().map(|one| String::from(*one)).collect();
        let marked = backlog
            .inbox
            .mark(self.source, TENANT, &numbers, Change::Upsert);
        marked.await?;
        Ok(())
    }

    /// The numbers that wait for a person, with the reason of each.
    async fn parked(&self, backlog: &Backlog) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let parked = backlog.inbox.parked(self.source).await?;
        let mut parked: Vec<_> = parked
            .into_iter()
            .map(|one| (one.key.entity, one.reason))
            .collect();
        parked.sort();
        Ok(parked)
    }

    /// Works until nothing is due.
    async fn work(&self) -> Result<(), Box<dyn Error>> {
        while self.workers.step().await? {}
        Ok(())
    }

    /// Lets an operator settle the entry of `number`, who confirms the merge `confirmed`.
    async fn settle(
        &self,
        backlog: &Backlog,
        (number, decision): (&str, Decision),
        confirmed: Option<&Merge>,
    ) -> Result<Settled, Box<dyn Error>> {
        let item = WorkKey {
            source_id: self.source,
            tenant: String::from(TENANT),
            entity: String::from(number),
        };
        let decided = Decided {
            decision,
            by: String::from("operator-test"),
            reason: String::from("synthetic"),
        };
        Ok(backlog.inbox.settle(&item, &decided, confirmed).await?)
    }
}

/// A webhook source says of two numbers that each goes into the other: both entries say so at once
/// and show both numbers, and the operator who keeps one of them has the other merged into it.
#[tokio::test]
async fn two_merges_of_a_webhook_into_each_other_are_told() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    for number in ["one", "two"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    let webhook = Webhook::open(&backlog, &[("one", "two"), ("two", "one")]).await?;
    webhook.found(&backlog, &["one", "two"]).await?;
    webhook.work().await?;
    let parked = webhook.parked(&backlog).await?;
    let each = "merges-into-each-other";
    assert_eq!(vec![waits("one", each), waits("two", each)], parked);
    for (from, into) in [("one", "two"), ("two", "one")] {
        let merge = shown(&backlog, from).await?.ok_or("a merge")?;
        assert_eq!((from, into), (merge.from.as_str(), merge.into.as_str()));
        let unconfirmed = webhook.settle(&backlog, (from, Decision::Retry), None);
        assert_eq!(Settled::NotConfirmed, unconfirmed.await?, "{from}");
    }
    let dismissed = webhook.settle(&backlog, ("two", Decision::Discard), None);
    assert_eq!(Settled::Done, dismissed.await?);
    let merge = shown(&backlog, "one").await?;
    let retried = webhook.settle(&backlog, ("one", Decision::Retry), merge.as_ref());
    assert_eq!(Settled::Done, retried.await?);
    webhook.work().await?;
    assert_eq!(vec!["one", "two", "one>two"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// The recovery poll found a merge of a webhook source, then an operator dismissed the question
/// whose the number is that it goes into, and a later message about that number was applied: the
/// merge waits for a decision of its own.
#[tokio::test]
async fn a_found_merge_waits_after_a_dismissed_question() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.send("A28", "old", None).await?;
    backlog.person = BRAM;
    backlog.send("A31", "new", None).await?;
    backlog.work().await?;
    let webhook = Webhook::open(&backlog, &[("old", "new")]).await?;
    webhook.found(&backlog, &["old"]).await?;
    let merge = taken(&backlog).await?;
    backlog.settle("new", Decision::Discard).await?;
    backlog.person = FIRST;
    backlog.send("A31", "new", None).await?;
    backlog.work().await?;
    given_back(&backlog, &merge).await?;
    webhook.work().await?;
    assert_eq!(vec!["old", "new"], backlog.index.sent(), "nobody is merged");
    let asks = waits("old", "merge-behind-discarded");
    assert_eq!(vec![asks], webhook.parked(&backlog).await?);
    let merge = shown(&backlog, "old").await?;
    let retried = webhook.settle(&backlog, ("old", Decision::Retry), merge.as_ref());
    assert_eq!(Settled::Done, retried.await?);
    webhook.work().await?;
    assert_eq!(vec!["old", "new", "old>new"], backlog.index.sent());
    Ok(())
}
