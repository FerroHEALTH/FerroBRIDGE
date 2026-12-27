// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose patient is not registered yet is kept, and stored once the
//! patient is.
//!
//! The sender is answered `AE` all the same: `AA` says that the receiver
//! processed "the message successfully" (HL7 v2.5.1 §2.9.2.2), and "commits it
//! to safe storage" has a code of its own, `CA`, in the enhanced mode alone
//! (§2.9.3, §2.9.3.2), which the face does not speak. The text of the `ERR`
//! says that the message is kept. One patient's messages are taken up in the
//! order they were made ([`take`]), and no person is remembered while one
//! waits: who the number names is asked when it is taken up.
//!
//! An ADT message is not kept: it says how a patient or a visit stands at one
//! moment, and a later one may have said more since. No specification governs
//! what a receiver keeps: our own design.

pub mod store;
mod take;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;
use ihe_iti::pixm::identifier::SourceIdentifier;

use crate::facade::ingest::{Cause, Provenance};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::exchange::{Ready, local};
use crate::hl7v2::wait::Arrival;
use crate::hl7v2::{Face, Routed, times, wait};
use crate::identity::subject::Subject;

use store::{Keeping, Waiting};

/// What the digest of a patient number is taken for, so it meets no other
/// digest under the same key.
const PATIENT: &str = "hl7v2-waiting.patient";

/// What a message waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The patient index knows no patient by the number.
    Unknown,
    /// The registration of the patient is on its way.
    Registering,
    /// The registration of the patient failed, and a person has to settle it.
    RegistrationParked,
    /// The patient has no record in the CDR, and the bridge makes none.
    WithoutRecord,
    /// Earlier messages of the patient wait.
    Behind,
}

impl Why {
    /// Returns what a message that `settled` so waits for, `None` for one that
    /// is stored or refused for another reason.
    pub(super) fn of(settled: &Settled) -> Option<Self> {
        match settled {
            Settled::Registering => Some(Self::Registering),
            Settled::RegistrationParked(_) => Some(Self::RegistrationParked),
            Settled::Refused(refused) => match refused.cause()? {
                Cause::PatientUnknown => Some(Self::Unknown),
                Cause::WithoutRecord | Cause::MergedWithoutRecord => Some(Self::WithoutRecord),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns the reason code and the reason a person reads.
    pub(super) const fn reason(self) -> (&'static str, &'static str) {
        match self {
            Self::Unknown => (
                "patient-unknown",
                "the patient index knows no patient by this number yet: the bridge keeps the message and stores it once the patient is registered",
            ),
            Self::Registering => (
                "patient-being-registered",
                "the patient is being registered: the bridge keeps the message and stores it after that",
            ),
            Self::RegistrationParked => (
                "registration-parked",
                "the registration of this patient failed and is parked in the inbound intake: settle it there, and the bridge stores the message it keeps",
            ),
            Self::WithoutRecord => (
                "patient-without-record",
                "the patient has no record in the CDR yet and the bridge makes none: create the EHR, and the bridge stores the message it keeps",
            ),
            Self::Behind => (
                "behind-an-earlier-message",
                "earlier messages of this patient wait: the bridge keeps this one and stores it after them",
            ),
        }
    }

    /// Returns what the sender reads of a message kept for `retention`.
    pub(super) fn told(self, retention: Duration) -> String {
        let why = match self {
            Self::Unknown => "the receiver knows no patient by this number yet",
            Self::Registering => "the patient is being registered",
            Self::RegistrationParked => "the registration of this patient failed",
            Self::WithoutRecord => "the patient has no record yet",
            Self::Behind => "earlier messages of this patient wait to be stored",
        };
        format!(
            "{why}: the message is not in the record. The receiver keeps it for {} and stores it by itself once it can",
            span(retention)
        )
    }
}

/// Returns `period` in whole days, or in hours or minutes when it is none.
fn span(period: Duration) -> String {
    let seconds = period.as_secs();
    let (length, unit) = [(86_400, "day"), (3_600, "hour"), (60, "minute")]
        .into_iter()
        .find(|(length, _)| seconds >= *length && seconds.is_multiple_of(*length))
        .unwrap_or((1, "second"));
    let count = seconds.checked_div(length).unwrap_or(seconds);
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// Why a message that would wait is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unkept {
    /// As many messages wait as the site keeps.
    Full,
    /// The state store did not take it.
    Store,
}

impl Unkept {
    /// Returns the reason code and the reason, for the sender and a person.
    pub(super) const fn reason(self) -> (&'static str, &'static str) {
        match self {
            Self::Full => (
                "waiting-full",
                "the patient is not registered yet or earlier messages of the patient wait, and the receiver keeps no more messages ([hl7v2.waiting] messages): this one is not kept, send it again later",
            ),
            Self::Store => (
                "waiting-unstored",
                "the patient is not registered yet or earlier messages of the patient wait, and the receiver could not keep the message: send it again later",
            ),
        }
    }
}

/// Whether a message is delivered now or was kept.
#[derive(Debug, Clone, Copy)]
pub(super) enum Turn<'a> {
    /// A sender delivers it, in these bytes.
    Delivered(&'a [u8]),
    /// It waited and is taken up.
    TakenUp,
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
    /// The digest of the number with its system.
    patient: Vec<u8>,
    /// When the message was made, MSH-7.
    made: Option<jiff::Timestamp>,
    /// Where it came from.
    peer: Option<SocketAddr>,
}

/// Whether a message of this kind is kept: all but ADT.
fn is_kept(message: &Message) -> bool {
    message.message_type(1) != Some("ADT")
}

impl Face {
    /// Returns the face keeping in `waiting` the messages whose patient is not
    /// registered yet, when the bridge has a state store.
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

    /// Returns what would be kept of `message`, which is `ready`, when it has to
    /// wait: `None` for a kind that never does, for one that waited already, and
    /// when the site keeps none.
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
        let entries = ready.bundle.get("entry").and_then(Value::as_array)?;
        let patient = entries
            .iter()
            .filter_map(|entry| entry.get("resource"))
            .find(|resource| {
                resource.get("resourceType").and_then(Value::as_str) == Some("Patient")
            })?;
        // NOTE: a patient without a number the index can be asked by legitimately waits for
        // nobody; the ingest refuses the message for it.
        let Ok(Subject::Identified(number)) = ready.settings.subject.patient(patient) else {
            return None;
        };
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let made = message.header().and_then(|header| header.text(7));
        Some(Held {
            key: format!("waiting/{}/{}", key.id(), key.digest()),
            control: message.control_id().unwrap_or_default().to_owned(),
            message_type: [message.message_type(1), message.message_type(2)]
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join("^")),
            bytes,
            patient: self.digest_of(&number),
            number,
            made: made.and_then(|made| times::instant(made, &zones)),
            peer,
        })
    }

    /// Returns the digest the messages of the patient of `number` are found by.
    fn digest_of(&self, number: &SourceIdentifier) -> Vec<u8> {
        use secrecy::ExposeSecret as _;
        let framed = format!(
            "{}\u{1f}{}",
            number.system(),
            number.value().expose_secret()
        );
        self.facade.store().digest(PATIENT, &framed)
    }

    /// Keeps `held` behind the earlier messages of its patient, `None` when none
    /// waits, so a correction is never stored before what it corrects.
    pub(super) async fn behind(&self, held: &Held<'_>) -> Option<Settled> {
        match self.keeping()?.has_earlier(&held.patient).await {
            Ok(false) => None,
            Ok(true) => self.keep(held, Why::Behind).await,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether earlier messages of a patient wait could not be read");
                Some(Settled::NotKept(Unkept::Store))
            }
        }
    }

    /// Keeps `held` when it `settled` for a patient who is not registered yet,
    /// and returns how it settles then. One that is stored is kept no longer.
    pub(super) async fn kept_or(&self, held: &Held<'_>, settled: Settled) -> Settled {
        if let Some(why) = Why::of(&settled) {
            return self.keep(held, why).await.unwrap_or(settled);
        }
        let is_stored = matches!(settled, Settled::Ingested(_) | Settled::Repeated);
        if let Some(waiting) = self.keeping().filter(|_| is_stored)
            && let Err(error) = waiting.deleted(&held.key, None).await
        {
            // NOTE: no specification governs this: our own design; the message is in the record,
            // and the kept one is found stored when it is taken up.
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a kept message that was delivered again could not be deleted");
        }
        settled
    }

    /// Keeps `held`, which waits for `why`; `None` when a person dismissed it.
    async fn keep(&self, held: &Held<'_>, why: Why) -> Option<Settled> {
        let waiting = self.keeping()?;
        match waiting.keep(held, why).await {
            Ok(Keeping::Kept) => Some(Settled::Kept(why, waiting.bounds().retention)),
            Ok(Keeping::Full) => {
                tracing::warn!(
                    "a message whose patient is not registered is not kept: as many wait as [hl7v2.waiting] messages allows"
                );
                Some(Settled::NotKept(Unkept::Full))
            }
            Ok(Keeping::Dismissed) => None,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message whose patient is not registered could not be kept");
                Some(Settled::NotKept(Unkept::Store))
            }
        }
    }

    /// Returns how a delivery of `message` settles that a trial found `settled`:
    /// kept, when it would be.
    pub(super) fn as_kept(&self, message: &Message, settled: Settled) -> Settled {
        match (self.keeping(), Why::of(&settled)) {
            (Some(waiting), Some(why)) if is_kept(message) => {
                Settled::Kept(why, waiting.bounds().retention)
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Why, span};

    #[test]
    fn a_period_is_told_in_its_largest_whole_unit() {
        let told = |seconds| span(Duration::from_secs(seconds));
        assert_eq!("7 days", told(7 * 86_400));
        assert_eq!("1 day", told(86_400));
        assert_eq!("36 hours", told(36 * 3_600));
        assert_eq!("90 seconds", told(90));
    }

    #[test]
    fn the_sender_reads_that_a_kept_message_is_not_in_the_record() {
        for why in [
            Why::Unknown,
            Why::Registering,
            Why::RegistrationParked,
            Why::WithoutRecord,
            Why::Behind,
        ] {
            let told = why.told(Duration::from_hours(24));
            assert!(told.contains("the message is not in the record"), "{told}");
            assert!(told.contains("keeps it for 1 day"), "{told}");
            assert!(told.is_ascii(), "an ERR-8 encodes in every character set");
        }
    }
}
