// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient of a message is the one who has the number in PID-3.
//!
//! It is asked once for each message, before anything of it is stored. No specification
//! governs this: our own design.

use ferrobridge_hl7v2::ack::Header;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use ihe_atna::user::OnBehalfOf;

use super::answer::Settled;
use super::answer::tally::Tally;
use super::death::{self, Said};
use super::visit::read;
use super::{Face, Routed};
use super::{failed, intake};
use crate::facade::Settings;
use crate::facade::ingest::whose::{another_person, compared};
use crate::identity::message::MessageKey;
use crate::identity_source::holder::Compared;

/// What a sender and the failures queue read of another person, at PID-3.
pub(super) const ANOTHER_PERSON: &str = "the patient index has another person under this patient number: the given name and the birth date are both different. Nothing is stored. Check whose number it is, and correct the number or the person in the patient index. When both are one patient, an operator says so in the failures queue first. Then send this message again";

/// What a sender reads when the given name alone differs, at PID-5.
const OTHER_NAME: &str = "the patient index has another given name under this patient number, and the same birth date: the message is stored for that patient. Check that it is the same person";

/// What a sender reads when the birth date alone differs, at PID-7.
const OTHER_BIRTH: &str = "the patient index has another birth date under this patient number, and the same given name: the message is stored for that patient. Check that it is the same person";

/// Whether `message` does nothing but register a patient or join two. The intake compares a
/// registration before the index is fed, and whom a hospital joins it decides itself.
fn is_registration(message: &Message) -> bool {
    match intake::trigger(message) {
        Some(intake::Trigger::Merge) => true,
        Some(intake::Trigger::Upsert) => {
            read::trigger(message).is_none() && death::said(message) == Said::Nothing
        }
        Some(intake::Trigger::Death) | None => false,
    }
}

/// A message as it came, by which a decision about it and an earlier delivery of it are found.
pub(super) struct Sent<'a> {
    /// Its bytes.
    pub(super) bytes: &'a [u8],
    /// What it is recognised by when it is sent again.
    pub(super) key: &'a MessageKey,
    /// Its source.
    pub(super) routed: &'a Routed,
}

impl Face {
    /// Refuses the `message` that was `sent`, whose maps wrote `bundle`, when its patient is
    /// another person than the one who has the number, but when an operator said that they are
    /// the same. What else differs is told in `tally`. A message that is stored already is
    /// answered as the first time, whoever has the number now.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Refused`] for another person, and for an identity source that does
    /// not answer.
    pub(super) async fn is_the_holder(
        &self,
        (message, sent): (&Message, Option<Sent<'_>>),
        (settings, bundle): (&Settings, &Value),
        tally: &mut Tally,
    ) -> Result<(), Settled> {
        if is_registration(message) {
            return Ok(());
        }
        let Some(patient) = intake::patients(bundle).into_iter().next() else {
            return Ok(());
        };
        let compared = compared(settings, patient, &OnBehalfOf::System).await;
        if matches!(compared, Ok(Compared::Same)) {
            return Ok(());
        }
        if let Some(sent) = &sent
            && self.is_stored(message, bundle, sent).await?
        {
            return Ok(());
        }
        let (field, text) = match compared.map_err(Settled::Refused)? {
            Compared::Same => return Ok(()),
            Compared::OtherName => (5, OTHER_NAME),
            Compared::OtherBirth => (7, OTHER_BIRTH),
            Compared::Another if self.is_said_the_same(sent.as_ref()).await => return Ok(()),
            Compared::Another => return Err(Settled::Refused(another_person())),
        };
        tally
            .notices
            .push((Location::segment("PID", 1).with_field(field), text));
        Ok(())
    }

    /// Whether an earlier delivery of the `message` that was `sent`, whose maps wrote `bundle`,
    /// was stored. One that says nothing but that its patient died is stored in the intake.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unstored`] when that cannot be read.
    async fn is_stored(
        &self,
        message: &Message,
        bundle: &Value,
        sent: &Sent<'_>,
    ) -> Result<bool, Settled> {
        if self.stored_before(bundle, sent.key).await?
            || self.is_unfinished(bundle, sent.key).await?
        {
            return Ok(true);
        }
        let trigger = intake::trigger(message).filter(|_| read::trigger(message).is_none());
        let (Some(trigger), Some(inbox)) = (trigger, self.inbox.as_ref()) else {
            return Ok(false);
        };
        let domains = sent.routed.mllp().domains();
        let events = intake::events(message, bundle, (trigger, &domains), sent.key);
        // NOTE: no specification governs this: our own design; a patient without a number has no
        // event, and the message is refused for that later.
        let Some(patient) = events.ok().and_then(|events| events.into_iter().next()) else {
            return Ok(false);
        };
        let held = inbox.holds(sent.routed.source.id, &patient.event).await;
        held.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether a patient event was stored before could not be read");
            Settled::Unstored
        })
    }

    /// Whether an operator said of the message that was `sent`, which was refused before, that
    /// its patient is the one who has the number.
    async fn is_said_the_same(&self, sent: Option<&Sent<'_>>) -> bool {
        let (Some(sent), Some(queue)) = (sent, self.failures.as_deref()) else {
            return false;
        };
        let sent = sent.bytes;
        let header = Header::from_bytes(sent);
        let control = header.as_ref().and_then(Header::control_id);
        let key = failed::key_of(self.facade.store(), sent, control);
        let lane = ferrobridge_operator_api::failures::Lane::Hl7v2;
        match crate::failures::same_patient::said_at(queue.pool(), (lane, &key)).await {
            Ok(said) => said.is_some(),
            Err(error) => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "whether an operator decided about a patient number could not be read, so the message is refused");
                false
            }
        }
    }
}
