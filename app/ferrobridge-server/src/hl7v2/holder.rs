// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient of a message is the one who has the number in PID-3.
//!
//! It is asked once for each message, before anything of it is stored. No specification
//! governs this: our own design.

use ferrobridge_hl7v2::parse::{Header, Location, Message};
use fhir_types::codec::Value;
use ihe_atna::user::OnBehalfOf;

use super::Face;
use super::answer::Settled;
use super::answer::tally::Tally;
use super::death::{self, Said};
use super::exchange::Ready;
use super::visit::read;
use super::{failed, intake};
use crate::facade::Settings;
use crate::facade::ingest::whose::{another_person, compared};
use crate::identity_source::holder::Compared;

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

impl Face {
    /// Refuses the `message`, whose bytes are `sent` and whose maps wrote `bundle`, when its
    /// patient is another person than the one who has the number, but when an operator said
    /// that they are the same. What else differs is told in `tally`.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Refused`] for another person, and for an identity source that does
    /// not answer.
    pub(super) async fn is_the_holder(
        &self,
        (message, sent): (&Message, &[u8]),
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
        let (field, text) = match compared.map_err(Settled::Refused)? {
            Compared::Same => return Ok(()),
            Compared::OtherName => (5, OTHER_NAME),
            Compared::OtherBirth => (7, OTHER_BIRTH),
            Compared::Another if self.is_said_the_same(sent).await => return Ok(()),
            Compared::Another => return Err(Settled::Refused(another_person())),
        };
        tally
            .notices
            .push((Location::segment("PID", 1).with_field(field), text));
        Ok(())
    }

    /// Refuses the `message` that is `ready`, whose patient nobody was known by the number until
    /// now, when the one who is registered since is another person.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Face::is_the_holder`].
    pub(super) async fn is_registered_for(
        &self,
        message: &Message,
        ready: &Ready,
    ) -> Result<(), Settled> {
        let mut told = Tally::default();
        let patient = (&ready.settings, &ready.bundle);
        self.is_the_holder((message, &[]), patient, &mut told).await
    }

    /// Whether an operator said of the message `sent`, which was refused before, that its
    /// patient is the one who has the number.
    async fn is_said_the_same(&self, sent: &[u8]) -> bool {
        let Some(queue) = self.failures.as_deref() else {
            return false;
        };
        let header = Header::from_bytes(sent);
        let control = header.as_ref().and_then(Header::control_id);
        let key = failed::key_of(self.facade.store(), sent, control);
        let lane = ferrobridge_operator_api::failures::Lane::Hl7v2;
        match crate::failures::same_patient::is_said(queue.pool(), (lane, &key)).await {
            Ok(is_said) => is_said,
            Err(error) => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "whether an operator decided about a patient number could not be read, so the message is refused");
                false
            }
        }
    }
}
