// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Taking up the messages that waited for their patient.
//!
//! Each replica looks for a message that is due and claims it, so one of them
//! takes it up. The patient index is asked for the number first, and the
//! message is opened only once it knows the patient, by whatever route they were
//! registered. The message then goes the way of a delivery, which finds one that
//! was stored meanwhile and stores nothing twice. No specification governs what
//! a receiver keeps: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Header};
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ihe_atna::user::OnBehalfOf;
use tokio::sync::watch;

use super::store::{Claimed, Part, Waiting, WaitingError};
use super::{Turn, Why};
use crate::hl7v2::exchange::charset_of;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::{Face, failed};
use crate::identity_source::PseudonymError;

/// How long a replica sleeps before it looks again for a message that is due.
const IDLE: Duration = Duration::from_secs(5);

/// Why a message stays that its key does not open.
const UNREADABLE: &str = "the kept message does not open: a key of [state.seal] is missing. Put the key back and retry, or have the sender send the message again";

/// Why a message waits whose sender has no route any more.
const NO_ROUTE: (&str, &str) = (
    "sender-not-routed",
    "the patient may be registered, and no enabled route takes the sender of the kept message any more: turn the route on again, and the bridge stores it",
);

/// What became of a message that was taken up.
enum Taken {
    /// It is in the record, with these places a delivery would have named in its
    /// answer.
    Stored(Vec<String>),
    /// It is looked at again later, for this reason when there is a new one.
    Later(Option<(&'static str, &'static str)>),
    /// It is refused for its content or for what the record holds.
    Refused(String),
}

impl Face {
    /// Deletes the kept messages whose time is out, then takes up one that is
    /// due; `false` when none was.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the state store fails. A message that was
    /// taken then comes back once its lease runs out.
    pub async fn take_waiting(&self) -> Result<bool, WaitingError> {
        let Some(waiting) = self.waiting.as_ref() else {
            return Ok(false);
        };
        let expired = waiting.expire().await?;
        if expired > 0 {
            tracing::warn!(
                messages = expired,
                "HL7 v2 messages waited too long and are deleted; the failures queue names each"
            );
        }
        if let Some(switches) = self.switches.as_ref()
            && !switches.is_on(crate::settings::general::Lane::Hl7v2).await
        {
            return Ok(false);
        }
        let Some(claimed) = waiting.claim().await? else {
            return Ok(false);
        };
        match self.taken(waiting, &claimed).await {
            Ok(Taken::Stored(places)) => {
                let remark = (!places.is_empty())
                    .then(|| format!("stored, and not all as it was sent: {}", places.join(", ")));
                waiting.stored(&claimed, remark.as_deref()).await?;
                tracing::info!("a kept HL7 v2 message is stored");
            }
            Ok(Taken::Later(reason)) => waiting.later(&claimed, reason).await?,
            Ok(Taken::Refused(reason)) => {
                waiting.park(&claimed, &reason).await?;
                tracing::warn!("a kept HL7 v2 message was refused when it was taken up");
            }
            Err(WaitingError::Database(error)) => return Err(WaitingError::Database(error)),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a kept HL7 v2 message does not open");
                waiting.park(&claimed, UNREADABLE).await?;
            }
        }
        Ok(true)
    }

    /// Takes `claimed` up when its patient is known now.
    async fn taken(&self, waiting: &Waiting, claimed: &Claimed) -> Result<Taken, WaitingError> {
        let number = waiting.number(claimed)?;
        let identity = self.facade.settings().subject.identity();
        match identity.recorded(&number, &OnBehalfOf::System).await {
            Err(PseudonymError::NotFound { .. }) => {
                return Ok(Taken::Later(Some(Why::Unknown.reason())));
            }
            Err(PseudonymError::Upstream(_)) => return Ok(Taken::Later(None)),
            // Any other answer is judged as for a delivery.
            Ok(_) | Err(_) => {}
        }
        let message = waiting.open(claimed, Part::Body)?;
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
            Ok(None) => return Ok(Taken::Later(Some(NO_ROUTE))),
            Err(()) => return Ok(Taken::Later(None)),
        };
        let Received::Parsed(inbound) = received else {
            return Ok(Taken::Refused(String::from(
                "the kept message does not parse as its sender is configured now",
            )));
        };
        let settled =
            Box::pin(self.settle((&inbound, Turn::TakenUp), &stamped, claimed.peer, &routed)).await;
        let Some(answered) = settled else {
            return Ok(Taken::Later(None));
        };
        if let Some(why) = answered.waits {
            return Ok(Taken::Later(Some(why.reason())));
        }
        if let Some(queue) = self.failures.as_deref() {
            let header = Header::from_bytes(&message);
            for open in [&answered.open, &answered.patient] {
                failed::listed(queue, header.as_ref(), open).await;
            }
        }
        Ok(match answered.code {
            Code::Accept => Taken::Stored(answered.places),
            // NOTE: HL7 v2.5.1 §2.9.2.2: AR is for a reason unrelated to the content, so the
            // message is taken up again.
            Code::Reject => Taken::Later(answered.reason),
            Code::Error => {
                let (_, reason) = failed::named(answered.code, answered.reason);
                Taken::Refused(if answered.places.is_empty() {
                    reason.to_owned()
                } else {
                    format!("{reason}: {}", answered.places.join(", "))
                })
            }
        })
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
            while !*stop.borrow() {
                match Box::pin(face.take_waiting()).await {
                    Ok(true) => continue,
                    Ok(false) => {}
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
