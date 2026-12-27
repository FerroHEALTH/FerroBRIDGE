// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose patient the index does not know is kept, and stored once
//! the patient is registered.
//!
//! The sender is answered `AE` all the same: `AA` says that the receiver
//! processed "the message successfully" (HL7 v2.5.1 §2.9.2.2), and "commits it
//! to safe storage" has a code of its own, `CA`, in the enhanced mode alone
//! (§2.9.3, §2.9.3.2), which the face does not speak. The text of the `ERR`
//! says that the message is kept.
//!
//! Nothing else is kept, and nothing waits behind a kept message. Before anything
//! of a delivery is committed it looks at itself and at the kept ones it is about
//! ([`Face::met`]): one that is kept already stores nothing, and one that
//! withdraws a kept one leaves both to a person. One that corrects a kept one is
//! kept beside it, and only the kept one is left to a person. Only [`take`] stores
//! a kept message, once its patient is held against the one the index has by the
//! number ([`person`]). An index that states no patient to compare with
//! (`[identity_source] pdqm`) has nothing kept for it.
//!
//! An ADT message is not kept: it says how a patient or a visit stands at one
//! moment, and a later one may have said more since. No specification governs
//! what a receiver keeps: our own design.

mod names;
mod person;
pub mod store;
mod take;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;
use ihe_iti::pixm::identifier::SourceIdentifier;

use crate::facade::ingest::{Cause, Provenance};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::waits::Waits;
use crate::hl7v2::exchange::{PRODUCTION, Ready, local};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::wait::Arrival;
use crate::hl7v2::{Face, Routed, message_type_of, repeat, times, wait};
use crate::identity::message::MessageKey;
use crate::identity::subject::Subject;

use names::{Change, Names};
use store::{Look, Waiting};

/// What the entry of a kept message says.
const WAITS: &str = "the patient index knows no patient by this number yet: the bridge keeps the message and stores it once a patient with the same name and birth date is registered";

/// What it says when the registration needs a person.
const WAITS_FOR_A_PERSON: &str = "the registration of this patient failed and is parked in the inbound intake: settle it there, and the bridge stores the message it keeps";

/// What the entry of a message says that was kept before and comes again.
const COMES_AGAIN: (&str, &str) = (
    "patient-not-compared",
    "the time of this message was over and it came again: the bridge keeps it, and stores it once the patient the index knows by the number is compared with the one of the message",
);

/// What the entry of a message says that brings a newer result than a kept one.
const FOLLOWS: (&str, &str) = (
    "patient-not-compared",
    "an earlier message about the same order is kept and a person decides about that one: the bridge keeps this one too, and stores it by itself once the patient the index knows by the number is compared with the one of the message",
);

/// What the entry of a kept message says whose patient has no EHR yet.
const NO_EHR: (&str, &str) = (
    "patient-without-ehr",
    "the patient index knows the patient, who has no EHR yet: the bridge keeps the message and stores it once there is one",
);

/// Returns the code and the words the entry of a message that `settled` so gets
/// when it is kept, `None` for one the index knows the patient of.
pub(super) fn reason_of(settled: &Settled) -> Option<(&'static str, &'static str)> {
    match settled {
        Settled::Registering => Some(("patient-being-registered", WAITS)),
        Settled::RegistrationParked(_) => Some(("registration-parked", WAITS_FOR_A_PERSON)),
        Settled::Refused(refused) if refused.cause() == Some(Cause::PatientUnknown) => {
            Some(("patient-unknown", WAITS))
        }
        _ => None,
    }
}

/// Returns the code and the words the entry gets of a kept message that `settled`
/// so when it was taken up, `None` when it does not wait on.
pub(super) fn waits_on(settled: &Settled) -> Option<(&'static str, &'static str)> {
    match settled {
        Settled::Refused(refused) if refused.cause() == Some(Cause::WithoutEhr) => Some(NO_EHR),
        _ => reason_of(settled),
    }
}

/// Returns the key of the entry of the message `key` in the failures queue.
fn entry_of(key: &MessageKey) -> String {
    format!("waiting/{}/{}", key.id(), key.digest())
}

/// Whether a message is delivered now or was kept.
#[derive(Debug, Clone, Copy)]
pub(super) enum Turn<'a> {
    /// A sender delivers it, in these bytes.
    Delivered(&'a [u8]),
    /// As [`Self::Delivered`], and it is kept for this reason before anything else,
    /// a code and its words.
    Kept(&'a [u8], (&'static str, &'static str)),
    /// It waited and is taken up for the patient of this number. A person may
    /// have said that they are the one the index knows; otherwise it is `None`.
    TakenUp(Option<&'a SourceIdentifier>),
}

/// What is kept of a message that has to wait.
pub(super) struct Held<'a> {
    /// The key of its entry in the failures queue.
    key: String,
    /// MSH-10.
    control: String,
    /// MSH-9, when it names a type.
    message_type: Option<String>,
    /// The message as it arrived.
    bytes: &'a [u8],
    /// The number of the patient, as the index is asked for it.
    number: SourceIdentifier,
    /// What it is about.
    names: Names,
    /// When the message was made, MSH-7.
    made: Option<jiff::Timestamp>,
    /// Where it came from.
    peer: Option<SocketAddr>,
}

/// Whether a message of this kind is kept: all but ADT.
fn is_kept(message: &Message) -> bool {
    message.message_type(1) != Some("ADT")
}

/// Returns the Patient of `bundle`, a message's.
fn patient_of(bundle: &Value) -> Option<&Value> {
    let entries = bundle.get("entry").and_then(Value::as_array)?;
    entries
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .find(|resource| resource.get("resourceType").and_then(Value::as_str) == Some("Patient"))
}

impl Face {
    /// Returns the face keeping in `waiting` the messages whose patient the index
    /// does not know, when the bridge has a state store.
    #[must_use]
    pub fn with_waiting(mut self, waiting: Option<Waiting>) -> Self {
        self.waiting = waiting;
        self
    }

    /// Returns the waiting messages, when the site keeps any and its index states
    /// whom a kept one is compared with (ITI-78).
    fn keeping(&self) -> Option<&Waiting> {
        let is_compared = self
            .facade
            .settings()
            .subject
            .identity()
            .asks_about_merges();
        self.waiting
            .as_ref()
            .filter(|waiting| is_compared && !waiting.bounds().retention.is_zero())
    }

    /// Returns what `message` from `routed` is about, and when it was made.
    fn names_of(&self, message: &Message, routed: &Routed) -> (Names, Option<jiff::Timestamp>) {
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let made = message.header().and_then(|header| header.text(7));
        (
            Names::of(message, sender_of(routed), self.facade.store(), &zones),
            made.and_then(|made| times::instant(made, &zones)),
        )
    }

    /// Returns what would be kept of `message`, which is `ready`, when the index
    /// does not know its patient: `None` for a kind that is never kept, for one
    /// that waited already, and when the site keeps none.
    pub(super) fn held<'a>(
        &self,
        (message, ready): (&Message, &Ready),
        (routed, peer): (&Routed, Option<SocketAddr>),
        turn: Turn<'a>,
    ) -> Option<Held<'a>> {
        self.keeping()?;
        let (Turn::Delivered(bytes) | Turn::Kept(bytes, _)) = turn else {
            return None;
        };
        let Provenance::Message { key, .. } = &ready.provenance else {
            return None;
        };
        if !is_kept(message) {
            return None;
        }
        // NOTE: a patient without a number the index can be asked by legitimately waits for
        // nobody; the ingest refuses the message for it.
        let patient = ready.settings.subject.patient(patient_of(&ready.bundle)?);
        let Ok(Subject::Identified(number)) = patient else {
            return None;
        };
        let (names, made) = self.names_of(message, routed);
        Some(Held {
            key: entry_of(key),
            control: message.control_id().unwrap_or_default().to_owned(),
            message_type: [message.message_type(1), message.message_type(2)]
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join("^")),
            bytes,
            number,
            names,
            made,
            peer,
        })
    }

    /// Runs one parsed message through the guide and the ingest service, once a
    /// delivery looked at itself and at the kept ones it is about.
    pub(super) async fn ingest(
        &self,
        (inbound, mut turn): (&Inbound, Turn<'_>),
        of_sender: (&Stamped, Option<SocketAddr>),
        routed: &Routed,
    ) -> (Settled, Tally) {
        let mut tally = Tally::default();
        if let Turn::Delivered(bytes) = turn {
            match self.met(inbound, routed).await {
                Look::Free => {}
                Look::Again => turn = Turn::Kept(bytes, COMES_AGAIN),
                // Where nothing is kept any more nobody is compared, so it waits for the person.
                Look::Follows if self.keeping().is_none() => {
                    return (Settled::Waits(Waits::About), tally);
                }
                Look::Follows => turn = Turn::Kept(bytes, FOLLOWS),
                Look::Settled(waits) => return (Settled::Waits(waits), tally),
            }
        }
        let taken = self.taken_in((inbound, turn), of_sender, routed, &mut tally);
        let settled = Box::pin(taken).await;
        (settled, tally)
    }

    /// Returns what the delivered message `inbound` finds of itself and of the kept
    /// ones it is about, before anything of it is stored.
    async fn met(&self, inbound: &Inbound, routed: &Routed) -> Look {
        let message = inbound.parsed().message();
        // A message that is no production message is refused, so it says nothing of another.
        let is_real = message.processing_id() == Some(PRODUCTION);
        let Some(waiting) = self
            .waiting
            .as_ref()
            .filter(|_| is_real && is_kept(message))
        else {
            return Look::Free;
        };
        let typed = message_type_of(inbound).zip(message.control_id());
        let key = typed.and_then(|(kind, control)| {
            let typed = (kind.as_str(), control);
            // NOTE: a message without a usable number legitimately has no key; it is refused for that.
            repeat::key_of(message, typed, &routed.route, self.facade.store()).ok()
        });
        let Some(key) = key.as_ref().map(entry_of) else {
            return Look::Free;
        };
        let (names, _) = self.names_of(message, routed);
        match waiting.look(&key, &names, Change::of(message)).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the kept messages could not be read for one that is delivered");
                Look::Settled(Waits::Store)
            }
        }
    }

    /// Keeps `held` for `reason`, a code and its words, and returns how it settles.
    pub(super) async fn kept_for(
        &self,
        held: &Held<'_>,
        reason: (&'static str, &'static str),
    ) -> Settled {
        let Some(waiting) = self.keeping() else {
            return Settled::Waits(Waits::Store);
        };
        Settled::Waits(match waiting.keep(held, reason).await {
            Ok(true) => Waits::Kept(waiting.bounds().retention),
            Ok(false) => {
                tracing::warn!(
                    "a message whose patient is not registered is not kept: [hl7v2.waiting] allows no more in all or of its sender"
                );
                Waits::Full
            }
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message whose patient is not registered could not be kept");
                Waits::Store
            }
        })
    }

    /// Returns how a delivery of `message` settles that a trial found `settled`:
    /// kept, when it would be.
    pub(super) fn as_kept(&self, message: &Message, settled: Settled) -> Settled {
        match self.keeping() {
            Some(waiting) if is_kept(message) && reason_of(&settled).is_some() => {
                Settled::Waits(Waits::Kept(waiting.bounds().retention))
            }
            _ => settled,
        }
    }

    /// Returns whether the patient of `bundle`, when `unknown` to the identity
    /// source, is registered now, so the message is to be taken again. A
    /// registration on its way is waited for, `bound` at most.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Registering`] when the registration did not arrive in
    /// time or the intake could not be read, and
    /// [`Settled::RegistrationParked`] when it failed for good.
    pub(super) async fn since_registered(
        &self,
        bundle: &Value,
        unknown: bool,
        bound: Duration,
    ) -> Result<bool, Settled> {
        let Some(inbox) = self.inbox.as_ref().filter(|_| unknown) else {
            return Ok(false);
        };
        let patient = wait::identifiers(bundle);
        let started = Instant::now();
        let arrival = wait::arrival(bound, || inbox.standing(&patient)).await;
        let waited = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::Span::current().record("waited_ms", waited);
        match arrival {
            Ok(Arrival::Nobody) => Ok(false),
            Ok(Arrival::Arrived) => Ok(true),
            Ok(Arrival::Late) => Err(Settled::Registering),
            Ok(Arrival::Parked(reason)) => Err(Settled::RegistrationParked(reason)),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the inbound intake could not be read for the patient of a message");
                Err(Settled::Registering)
            }
        }
    }
}
