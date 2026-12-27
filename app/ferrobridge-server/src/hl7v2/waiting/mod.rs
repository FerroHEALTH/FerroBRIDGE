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
//! Nothing else is kept, and nothing waits behind a kept message: one for a
//! patient the index knows is stored or refused as if none waited. A message
//! that withdraws or corrects a kept one meets it first ([`Face::met`]). When a
//! kept one is taken up ([`take`]), its patient is held against the one the
//! index has by the number ([`person`]).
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
use crate::hl7v2::{Face, Routed, repeat, times, wait};
use crate::identity::subject::Subject;

use names::{Change, Names};
use store::{Keeping, Met, Waiting};

/// What the entry of a kept message says.
const WAITS: &str = "the patient index knows no patient by this number yet: the bridge keeps the message and stores it once the patient is registered";

/// What it says when the registration needs a person.
const WAITS_FOR_A_PERSON: &str = "the registration of this patient failed and is parked in the inbound intake: settle it there, and the bridge stores the message it keeps";

/// What the sender of a correction is told once the kept message is taken out.
const REPLACED: &str = "the message this one corrects was still waiting for its patient: this one takes its place, and that one is in no record";

/// What the sender is told when a person decides about the kept message.
const LEFT_TO_A_PERSON: &str = "an earlier message this one may be about was still waiting for its patient: it is in no record and is no longer stored by itself, and a person decides about it";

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

/// Whether a message is delivered now or was kept.
#[derive(Debug, Clone, Copy)]
pub(super) enum Turn<'a> {
    /// A sender delivers it, in these bytes.
    Delivered(&'a [u8]),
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

    /// Returns the waiting messages, when the site keeps any.
    fn keeping(&self) -> Option<&Waiting> {
        self.waiting
            .as_ref()
            .filter(|waiting| !waiting.bounds().retention.is_zero())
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
        let Turn::Delivered(bytes) = turn else {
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
            key: format!("waiting/{}/{}", key.id(), key.digest()),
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

    /// Runs one parsed message through the guide and the ingest service, once it
    /// met the kept ones it is about.
    pub(super) async fn ingest(
        &self,
        (inbound, turn): (&Inbound, Turn<'_>),
        (stamped, peer): (&Stamped, Option<SocketAddr>),
        routed: &Routed,
    ) -> (Settled, Tally) {
        let mut tally = Tally::default();
        let met = match turn {
            Turn::Delivered(_) => self.met(inbound.parsed().message(), routed).await,
            Turn::TakenUp(_) => Ok(None),
        };
        let met = match met {
            Ok(met) => met,
            Err(settled) => return (settled, tally),
        };
        let of_sender = (stamped, peer);
        let taken = self.taken_in((inbound, turn), of_sender, routed, &mut tally);
        let settled = Box::pin(taken).await;
        if let Some(met) = met {
            tally.of_kept = Some(self.replaced(&met, &settled).await);
        }
        (settled, tally)
    }

    /// Holds a delivered `message` that withdraws, cancels or corrects another
    /// against the kept ones, so none of those is stored as if nothing had been
    /// said of it. `None` for any other message, and for one no kept message is
    /// about.
    ///
    /// # Errors
    ///
    /// Returns how a message settles that the face would refuse for what it does:
    /// [`Waits::TakenOut`] once everything it names is taken out and
    /// [`Waits::Undecided`] when a person decides. Any message that names a kept one
    /// settles as [`Waits::Busy`] or [`Waits::Store`] when that cannot be reached.
    async fn met(&self, message: &Message, routed: &Routed) -> Result<Option<Met>, Settled> {
        let Some(waiting) = &self.waiting else {
            return Ok(None);
        };
        // A message that is no production message is refused, so it says nothing of another.
        let is_real = message.processing_id() == Some(PRODUCTION);
        let Some(change) = Change::of(message).filter(|_| is_real && is_kept(message)) else {
            return Ok(None);
        };
        let (names, made) = self.names_of(message, routed);
        let digest = repeat::digest_of(message, self.facade.store());
        let met = match waiting.meet(&names, change, (made, &digest)).await {
            Ok(Some(met)) => met,
            Ok(None) => return Err(Settled::Waits(Waits::Busy)),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the kept messages could not be read for one that changes another");
                return Err(Settled::Waits(Waits::Store));
            }
        };
        if met.surely.is_empty() && met.perhaps == 0 {
            return Ok(None);
        }
        match (change.brings, met.is_all) {
            (true, _) => Ok(Some(met)),
            (false, true) => Err(Settled::Waits(Waits::TakenOut)),
            (false, false) => Err(Settled::Waits(Waits::Undecided)),
        }
    }

    /// Takes out the kept messages that one that `settled` corrects, once that is
    /// in the record or kept itself, and returns what its sender is told of them.
    async fn replaced(&self, met: &Met, settled: &Settled) -> &'static str {
        let is_in = matches!(
            settled,
            Settled::Ingested(_) | Settled::Repeated | Settled::Waits(Waits::Kept(_))
        );
        if let Some(waiting) = self.waiting.as_ref().filter(|_| is_in) {
            match waiting.replaced(&met.surely).await {
                Ok(()) if met.perhaps == 0 => return REPLACED,
                Ok(()) => {}
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a kept message that is corrected could not be taken out, so a person decides about it");
                }
            }
        }
        LEFT_TO_A_PERSON
    }

    /// Keeps `held` when it `settled` for a patient the index does not know, and
    /// returns how it settles then. One that is stored is kept no longer.
    pub(super) async fn kept_or(&self, held: &Held<'_>, settled: Settled) -> Settled {
        let Some(waiting) = self.keeping() else {
            return settled;
        };
        if let Some(reason) = reason_of(&settled) {
            return match waiting.keep(held, reason).await {
                Ok(Keeping::Kept) => Settled::Waits(Waits::Kept(waiting.bounds().retention)),
                Ok(Keeping::Full) => {
                    tracing::warn!(
                        "a message whose patient is not registered is not kept: [hl7v2.waiting] allows no more in all or of its sender"
                    );
                    Settled::Waits(Waits::Full)
                }
                Ok(Keeping::Dismissed) => settled,
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message whose patient is not registered could not be kept");
                    Settled::Waits(Waits::Store)
                }
            };
        }
        if matches!(settled, Settled::Ingested(_) | Settled::Repeated)
            && let Err(error) = waiting.stored(&held.key, None).await
        {
            // NOTE: no specification governs this: our own design; the message is in the record,
            // and the kept one is found stored when it is taken up.
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a kept message that was delivered again could not be deleted");
        }
        settled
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
