// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Taking up the messages that waited for their patient.
//!
//! Each replica looks for a message that is due and claims it, so one of them
//! takes it up. The patient index is asked for the number first, and the
//! message is opened only once it knows a patient by it, by whatever route they
//! were registered. The message then goes the way of a delivery, which finds one
//! that was stored meanwhile and stores nothing twice, and stops when the index
//! holds another person by the number. No specification governs what a receiver
//! keeps: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Header};
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ihe_atna::user::OnBehalfOf;
use tokio::sync::watch;

use super::Turn;
use super::store::{Claimed, For, Waiting, WaitingError};
use crate::hl7v2::answer::waits::UNLIKE;
use crate::hl7v2::exchange::charset_of;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::{Face, failed};
use crate::identity_source::PseudonymError;

/// How long a replica sleeps before it looks again for a message that is due.
const IDLE: Duration = Duration::from_secs(5);

/// Why a person looks at a message that its own key does not open.
const UNREADABLE: &str = "the kept message does not open under its key of [state.seal]: it stays as it is until its time is over. Have the sender send the message again";

/// Why a person looks at a message whose sender has no route any more.
const NO_ROUTE: &str = "the patient is registered, and no enabled route takes the sender of the kept message any more: turn the route on again and retry it";

/// What became of a message that was taken up.
enum Taken {
    /// It is in the record, and a delivery would have been told this of what is
    /// left out of it.
    Stored(Vec<String>),
    /// It is looked at again later, for this reason when there is a new one.
    Later(Option<(&'static str, &'static str)>),
    /// A person decides about it.
    Left(For, String),
}

impl Face {
    /// Takes up a kept message that is due; `false` when none was.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the state store fails. A message that was
    /// taken then comes back once its lease runs out.
    pub async fn take_waiting(&self) -> Result<bool, WaitingError> {
        let Some(waiting) = self.waiting.as_ref() else {
            return Ok(false);
        };
        if let Some(switches) = self.switches.as_ref()
            && !switches.is_on(crate::settings::general::Lane::Hl7v2).await
        {
            return Ok(false);
        }
        let Some(claimed) = waiting.claim().await? else {
            return Ok(false);
        };
        match self.taken(waiting, &claimed).await {
            Ok(Taken::Stored(told)) => {
                let left = (!told.is_empty())
                    .then(|| format!("stored, and not all as it was sent: {}", told.join("; ")));
                if !waiting.stored(&claimed.key, left.as_deref()).await? {
                    waiting.stored_all_the_same(&claimed).await?;
                }
                tracing::info!("a kept HL7 v2 message is stored");
            }
            Ok(Taken::Later(reason)) => waiting.later(&claimed, reason).await?,
            Ok(Taken::Left(why, reason)) => {
                waiting.hand(&claimed, (why, &reason)).await?;
                tracing::warn!("a kept HL7 v2 message is left to a person");
            }
            Err(WaitingError::Database(error)) => return Err(WaitingError::Database(error)),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a kept HL7 v2 message does not open");
                waiting.hand(&claimed, (For::Refused, UNREADABLE)).await?;
            }
        }
        Ok(true)
    }

    /// Takes `claimed` up when its patient is known now.
    async fn taken(&self, waiting: &Waiting, claimed: &Claimed) -> Result<Taken, WaitingError> {
        let number = waiting.number(claimed)?;
        let identity = self.facade.settings().subject.identity();
        match identity.recorded(&number, &OnBehalfOf::System).await {
            Err(PseudonymError::NotFound { .. } | PseudonymError::Upstream(_)) => {
                return Ok(Taken::Later(None));
            }
            // Any other answer is judged as for a delivery.
            Ok(_) | Err(_) => {}
        }
        let message = waiting.message(claimed).await?;
        let routed = self.route(&message).await;
        let stamped = Stamped::now();
        let received = inbound::receive(
            &message,
            charset_of(&routed),
            structure_for,
            stamped.stamp(),
        );
        let routed = match routed {
            Ok(Some(routed)) => routed,
            Ok(None) => return Ok(Taken::Left(For::Refused, NO_ROUTE.to_owned())),
            Err(()) => return Ok(Taken::Later(None)),
        };
        let Received::Parsed(inbound) = received else {
            return Ok(Taken::Left(
                For::Refused,
                String::from("the kept message does not parse as its sender is configured now"),
            ));
        };
        let turn = Turn::TakenUp((!claimed.is_confirmed).then_some(&number));
        let settled =
            Box::pin(self.settle((&inbound, turn), &stamped, claimed.peer, &routed)).await;
        let Some(answered) = settled else {
            return Ok(Taken::Later(None));
        };
        if answered.waits {
            return Ok(Taken::Later(None));
        }
        if let Some(queue) = self.failures.as_deref() {
            let header = Header::from_bytes(&message);
            for open in [&answered.open, &answered.patient] {
                failed::listed(queue, header.as_ref(), open).await;
            }
        }
        Ok(match answered.code {
            Code::Accept => Taken::Stored(answered.told),
            // NOTE: HL7 v2.5.1 §2.9.2.2: AR is for a reason unrelated to the content, so the
            // message is taken up again.
            Code::Reject => Taken::Later(answered.reason),
            Code::Error => {
                let (code, reason) = failed::named(answered.code, answered.reason);
                let why = if code == UNLIKE {
                    For::Person
                } else {
                    For::Refused
                };
                Taken::Left(
                    why,
                    match answered.places.join(", ") {
                        places if places.is_empty() => reason.to_owned(),
                        places => format!("{reason}: {places}"),
                    },
                )
            }
        })
    }

    /// Returns how many kept messages wait under a key this replica does not list,
    /// and logs it when that is another number than `before`. They stay as they
    /// are for a replica that has the key.
    async fn told_locked(&self, before: i64) -> i64 {
        let Some(waiting) = self.waiting.as_ref() else {
            return 0;
        };
        match waiting.locked().await {
            Ok(messages) => {
                if messages > 0 && messages != before {
                    tracing::warn!(
                        messages,
                        "kept HL7 v2 messages are sealed under a key this replica does not list in [state.seal]: they stay for a replica that lists it"
                    );
                }
                messages
            }
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the keys of the waiting HL7 v2 messages could not be read");
                before
            }
        }
    }

    /// Takes up the waiting messages on a task of its own until `stop` reads
    /// `true`.
    #[must_use]
    pub fn spawn_waiting(
        self: &Arc<Self>,
        stop: &watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        let face = Arc::clone(self);
        let mut stop = stop.clone();
        tokio::spawn(crate::connections::calls::LANE.scope("hl7v2", async move {
            let mut locked = 0;
            while !*stop.borrow() {
                match Box::pin(face.take_waiting()).await {
                    Ok(true) => continue,
                    Ok(false) => locked = face.told_locked(locked).await,
                    Err(error) => {
                        tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the waiting HL7 v2 messages could not be read");
                    }
                }
                tokio::select! {
                    () = tokio::time::sleep(IDLE) => {}
                    _ = stop.changed() => {}
                }
            }
        }))
    }
}
