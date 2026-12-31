// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient of a message is the one who has the number in PID-3.
//!
//! It is asked once for each message, before anything of it is stored. No specification
//! governs this: our own design.

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::single::identified;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use ihe_atna::user::OnBehalfOf;
use secrecy::ExposeSecret as _;

use super::answer::Settled;
use super::answer::tally::Tally;
use super::death::{self, Said};
use super::exchange::Run;
use super::kept::sender_of;
use super::visit::read;
use super::{Face, Routed};
use super::{failed, intake, repeat};
use crate::facade::Settings;
use crate::facade::ingest::whose::{
    Ahead, Whose, another_person, asked_ahead, compared, decided_there, not_known_who_decides,
    whose,
};
use crate::failures::same_patient::Decision;
use crate::identity::message::MessageKey;
use crate::identity::subject::PATIENT;
use crate::identity_source::holder::Compared;
use crate::sources::document::Mllp;

/// What a sender and the failures queue read of another person, at PID-3.
pub(super) const ANOTHER_PERSON: &str = "the patient index has another person under this patient number: the given name and the birth date are both different. Nothing is stored. Look whose number it is. Two persons: give the second one a number of their own, and never write them over the first one in the patient index, which mixes their records. One patient: correct the patient index first. Then send this message again";

/// What a sender reads when the given name alone differs, at PID-5.
const OTHER_NAME: &str = "the patient index has another given name under this patient number, and the same birth date: the message is stored for that patient. Check that it is the same person";

/// What a sender reads when the birth date alone differs, at PID-7.
const OTHER_BIRTH: &str = "the patient index has another birth date under this patient number, and the same given name: the message is stored for that patient. Check that it is the same person";

/// What the digest of two people under one number is made for.
const PEOPLE: &str = "two-people-one-number";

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

/// A delivery of a message, by which an earlier one is found.
pub(super) struct Sent<'a> {
    /// What it is recognised by when it is sent again.
    key: &'a MessageKey,
    /// Its source.
    routed: &'a Routed,
    /// What the identity source said of its number while its maps ran.
    ahead: Option<Ahead>,
}

impl Face {
    /// Asks the identity source who has the number of the patient of `inbound`, a message of the
    /// source of `mllp` in a [`Run::Delivery`], while its maps run. `None` when the message is
    /// not compared or its number is not known from the PID segment alone, and the question then
    /// follows the maps.
    pub(super) async fn asked_ahead(
        &self,
        inbound: &Inbound,
        (mllp, run): (&Mllp, Run),
    ) -> Option<Ahead> {
        let parsed = inbound.parsed();
        let message = parsed.message();
        if run == Run::Trial || is_registration(message) {
            return None;
        }
        let place = message
            .segments()
            .iter()
            .position(|one| one.id() == "PID")?;
        let registry = self.terminology.as_ref();
        let of_pid = identified(parsed, place, PATIENT, Maps::corrected(), registry).await;
        let patient = &of_pid.as_ref().ok()?.resource()?.resource;
        asked_ahead(&self.settings_of(mllp), patient, &OnBehalfOf::System).await
    }

    /// Compares the patient of the `message` whose maps wrote `bundle` and which `key` names, as
    /// [`Face::is_the_holder`] does, in a [`Run::Delivery`] of the source of `routed`.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Face::is_the_holder`].
    pub(super) async fn is_admitted(
        &self,
        (message, bundle, key): (&Message, &Value, &MessageKey),
        (routed, run, ahead): (&Routed, Run, Option<Ahead>),
        tally: &mut Tally,
    ) -> Result<bool, Settled> {
        if run == Run::Trial {
            return Ok(false);
        }
        let settings = self.settings_of(routed.mllp());
        let sent = Sent { key, routed, ahead };
        self.is_the_holder((message, Some(sent)), (&settings, bundle), tally)
            .await
    }

    /// Refuses the `message` that was `sent`, whose maps wrote `bundle`, when its patient is
    /// another person than the one who has the number, but when an operator said that they are
    /// the same: that is returned, and holds for the patient event of the message too. What else
    /// differs is told in `tally`. A message that is stored already is answered as the first time,
    /// whoever has the number now.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Refused`] for another person, for one of whom the patient index decides
    /// that, and for an identity source that does
    /// not answer.
    pub(super) async fn is_the_holder(
        &self,
        (message, mut sent): (&Message, Option<Sent<'_>>),
        (settings, bundle): (&Settings, &Value),
        tally: &mut Tally,
    ) -> Result<bool, Settled> {
        if is_registration(message) {
            return Ok(false);
        }
        let Some(patient) = intake::patients(bundle).into_iter().next() else {
            return Ok(false);
        };
        let ahead = sent.as_mut().and_then(|sent| sent.ahead.take());
        let compared = compared(settings, (patient, ahead), &OnBehalfOf::System).await;
        if matches!(&compared, Ok(found) if found.compared == Compared::Same) {
            return Ok(false);
        }
        if let Some(sent) = &sent
            && self.is_stored(message, bundle, sent).await?
        {
            return Ok(false);
        }
        let found = compared.map_err(Settled::Refused)?;
        let people = found.people.as_ref().filter(|_| sent.is_some());
        let own = sent.as_ref().map(|sent| {
            let control = message.control_id().unwrap_or_default();
            failed::numbered(sender_of(sent.routed), control)
        });
        tally.people = people.map(|people| {
            repeat::written(&self.facade.store().digest(PEOPLE, people.expose_secret()))
        });
        let store = self.facade.store();
        let whose = whose((settings, store), patient, found.compared).await;
        let whose = whose.map_err(Settled::Refused)?;
        if whose == Whose::DecidedThere {
            if let Some(sent) = &sent
                && found.compared == Compared::Another
            {
                self.asked_there(message, bundle, sent).await?;
            }
            return Err(Settled::Refused(decided_there()));
        }
        let (field, text) = match found.compared {
            Compared::Same => return Ok(false),
            Compared::OtherName => (5, OTHER_NAME),
            Compared::OtherBirth => (7, OTHER_BIRTH),
            Compared::Another => {
                tally.said = self
                    .said_the_same(tally.people.as_deref(), own.as_deref())
                    .await;
                if tally.said.is_some() {
                    // The answer of a data steward goes before what was said here.
                    if whose == Whose::AnothersUnanswered {
                        return Err(Settled::Refused(not_known_who_decides()));
                    }
                    return Ok(true);
                }
                return Err(Settled::Refused(another_person()));
            }
        };
        tally
            .notices
            .push((Location::segment("PID", 1).with_field(field), text));
        Ok(false)
    }

    /// Hands the registration in the `message` of a visit that was `sent`, whose maps wrote `bundle`,
    /// on to the patient index, which asks a data steward whose its number is. The visit itself is
    /// stored when the message comes again after the answer.
    ///
    /// Any other message says too little of its patient, or is known by its event when it comes
    /// again, so it asks nobody.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Face::store_patient`].
    async fn asked_there(
        &self,
        message: &Message,
        bundle: &Value,
        sent: &Sent<'_>,
    ) -> Result<(), Settled> {
        let is_of_a_visit = read::trigger(message).is_some();
        if !is_of_a_visit || intake::trigger(message) != Some(intake::Trigger::Upsert) {
            return Ok(());
        }
        let delivered = (sent.routed, Run::Delivery);
        self.store_patient(message, bundle, delivered, (sent.key, false))
            .await
            .map(drop)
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
        let delivered = self.delivered(bundle, sent.key).await?;
        if delivered.is_bound || delivered.is_unfinished {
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

    /// Returns what an operator said of a refused message about the same two `people`, that they
    /// are one: of the one whose key begins with `own`, or of another one, since a sender can make
    /// a message anew, with another number or more in it.
    async fn said_the_same(&self, people: Option<&str>, own: Option<&str>) -> Option<Decision> {
        let (people, own, queue) = (people?, own?, self.failures.as_deref()?);
        match crate::failures::same_patient::said_of(queue.pool(), people, own).await {
            Ok(said) => said,
            Err(error) => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "whether an operator decided about a patient number could not be read, so the message is refused");
                None
            }
        }
    }
}
