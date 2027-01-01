// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the notifier sends of a refused message after which a withdrawn result can still stand in
//! the record (#3902). The cases run only when `FERROBRIDGE_E2E=1` admits the harness. No
//! specification governs notifications: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::failures::{Failed, Link};
use ferrobridge_server::notify::{Notifier, Settings};
use ferrobridge_server::settings::{Register, Registers, Written};
use ferrobridge_server::store::Store;
use serde_json::{Value, json};

/// The key of the refused message, which the lane makes of its sender and its number.
const KEY: &str = "synthetic-key-of-the-message";

/// What the queue says of it.
const REASON: &str = "synthetic words of the entry";

/// The notifier over one store, and the webhook it posts to.
struct Notified {
    /// The webhook.
    hook: wiremock::MockServer,
    /// The registers.
    registers: Arc<Registers>,
    /// The notifier.
    notifier: Notifier,
    /// The failures queue.
    queue: Queue,
}

impl Notified {
    /// Opens the notifier over `store`, with nothing in its register.
    async fn open(store: &Store) -> Result<Self, Box<dyn Error>> {
        let hook = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(204))
            .mount(&hook)
            .await;
        let registers = Arc::new(Registers::new(store));
        let notifier = Notifier::new(
            &Settings::default(),
            store,
            Arc::clone(&registers),
            Arc::default(),
        )?;
        Ok(Self {
            hook,
            registers,
            notifier,
            queue: Queue::new(store.pool().clone()),
        })
    }

    /// Has the register send the event or not, in the place of its version `replaces`.
    async fn switch(&self, replaces: i64, is_on: bool) -> Result<(), Box<dyn Error>> {
        let document = json!({
            "events": { "withdrawal_refused": is_on },
            "webhook": format!("{}/told", self.hook.uri()),
        });
        let register = Register::Notifications;
        let written = (self.registers)
            .write(register, replaces, &document, "synthetic-client-sub")
            .await?;
        assert!(matches!(written, Written::Committed(_)), "{document}");
        Ok(())
    }

    /// Lists the message `ORU-7`, refused for `reason_code`.
    async fn refuse(&self, reason_code: &'static str) -> Result<(), Box<dyn Error>> {
        let failed = Failed {
            lane: Lane::Hl7v2,
            record_key: KEY,
            record: "ORU-7",
            reason_code,
            reason: REASON,
            mapping: Some("ORU^R01"),
            place: [None; 3],
            composition: None,
            run: None,
            link: Link::None,
            state: State::NeedsDecision,
        };
        Ok(self.queue.record(&failed).await?)
    }

    /// Runs one pass and returns every message sent since the start.
    async fn told(&self) -> Result<Vec<Value>, Box<dyn Error>> {
        self.notifier.pass().await;
        let received = self.hook.received_requests().await.ok_or("recorded")?;
        let bodies = received.iter().map(wiremock::Request::body_json::<Value>);
        Ok(bodies.collect::<Result<_, _>>()?)
    }
}

#[tokio::test]
async fn a_withdrawn_result_that_can_still_stand_is_told_once_while_its_entry_is_open()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let notified = Notified::open(&store).await?;
    notified.switch(0, true).await?;
    notified.refuse("withdrawal-changed-since").await?;
    assert_eq!(1, notified.told().await?.len(), "it is told");
    notified.refuse("withdrawal-changed-since").await?;
    assert_eq!(1, notified.told().await?.len(), "the message came again");
    sqlx::query("UPDATE notification_sent SET sent_at = now() - interval '3 days'")
        .execute(store.pool())
        .await?;
    notified.refuse("withdrawal-changed-since").await?;
    notified.told().await?;
    assert_eq!(1, notified.told().await?.len(), "it is open for days");

    let keys = [KEY.to_owned()];
    notified
        .queue
        .resolve(Lane::Hl7v2, &keys, "by hand")
        .await?;
    assert_eq!(1, notified.told().await?.len(), "a closed entry is silent");
    notified.refuse("withdrawal-changed-since").await?;
    assert_eq!(2, notified.told().await?.len(), "it stands again");
    Ok(())
}

#[tokio::test]
async fn the_message_of_a_refused_withdrawal_names_the_entry_and_nothing_of_the_patient()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let notified = Notified::open(&store).await?;
    notified.switch(0, true).await?;
    notified.refuse("withdrawal-in-part").await?;
    let told = notified.told().await?;
    let [message] = told.as_slice() else {
        return Err(format!("one message: {told:?}").into());
    };
    assert_eq!("withdrawal-refused", message["event"], "{message}");
    assert_eq!("hl7v2", message["lane"], "{message}");
    assert_eq!("ORU-7", message["record"], "{message}");
    assert_eq!("withdrawal-in-part", message["reason"], "{message}");
    let mut names: Vec<&String> = message.as_object().ok_or("an object")?.keys().collect();
    names.sort_unstable();
    let expected = [
        "at", "bridge", "event", "failure", "lane", "reason", "record", "summary",
    ];
    assert_eq!(expected.as_slice(), names, "{message}");
    let text = message.to_string();
    assert!(!text.contains(REASON) && !text.contains(KEY), "{text}");
    Ok(())
}

#[tokio::test]
async fn nothing_is_told_of_another_refusal_or_while_the_event_is_off() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let notified = Notified::open(&store).await?;
    notified.switch(0, false).await?;
    notified.refuse("withdrawal-in-part").await?;
    assert!(notified.told().await?.is_empty(), "the event is off");
    notified.switch(1, true).await?;
    notified.refuse("correction-in-part").await?;
    assert!(notified.told().await?.is_empty(), "no withdrawal");
    Ok(())
}
