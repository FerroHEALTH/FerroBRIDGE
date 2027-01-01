// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient of a message is the one who has the number in PID-3.
//!
//! It is asked once for each message, before anything of it is stored. No specification
//! governs this: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::single::identified;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use ihe_atna::user::OnBehalfOf;
use secrecy::{ExposeSecret as _, SecretString};

use super::answer::Settled;
use super::answer::tally::Tally;
use super::death::{self, Said};
use super::exchange::Run;
use super::kept::sender_of;
use super::visit::read;
use super::wait::{self, Arrival, Standing};
use super::{Face, Routed};
use super::{failed, intake, repeat};
use crate::facade::Settings;
use crate::facade::ingest::Refused;
use crate::facade::ingest::whose::{
    Ahead, Whose, asked_ahead, asked_whose, compared, compared_while_open, decided_there, in_doubt,
    not_known_who_decides, two_patients, unlike_the_holder, whose,
};
use crate::failures::same_patient::Decision;
use crate::identity::message::MessageKey;
use crate::identity::store::Asked;
use crate::identity::subject::PATIENT;
use crate::identity_source::day;
use crate::identity_source::holder::{Compared, Found};
use crate::sources::document::Mllp;

/// What a sender and the failures queue read of another person, at PID-3.
pub(super) const ANOTHER_PERSON: &str = "the patient index has another person under this patient number: the given name and the birth date are both different. Nothing is stored. Look whose number it is. Two persons: give the second one a number of their own, and never write them over the first one in the patient index, which mixes their records. One patient: correct the patient index first. Then send this message again";

/// What a sender and the failures queue read of a message whose number is in doubt, at PID-3.
pub(super) const IN_DOUBT: &str = "nobody can say whether this message is about the patient whom the patient index has under this patient number: the given name, the birth date or the sex differs, or there is neither a name nor a birth date to compare, and a registration under the number is not in the index, or this message was stored before and brings more now. Nothing more of it is stored; a registration in it goes on to the patient index by itself. Look in the failures queue for a registration under this number first. Two persons: give the second one a number of their own, and send this message again under it; never say that they are one. One patient: have that registration taken or dismissed first; where the patient index does not decide this itself, you can say so at this entry. Then send this message again";

/// What a sender reads when the given name alone differs, at PID-5.
const OTHER_NAME: &str = "the patient index has another given name under this patient number, and the same birth date: the message is stored for that patient. Check that it is the same person";

/// What a sender reads when the birth date alone differs, at PID-7.
const OTHER_BIRTH: &str = "the patient index has another birth date under this patient number, and the same given name: the message is stored for that patient. Check that it is the same person";

/// What the digest of two people under one number is made for.
const PEOPLE: &str = "two-people-one-number";

/// Whether `message` does nothing but register a patient or join two. The intake compares a
/// registration before the index is fed, and whom a hospital joins it decides itself. What else
/// such a message brings is compared by [`Face::brings_to_the_holder`].
fn is_registration(message: &Message) -> bool {
    match intake::trigger(message) {
        Some(intake::Trigger::Merge) => true,
        Some(intake::Trigger::Upsert) => {
            read::trigger(message).is_none() && death::said(message) == Said::Nothing
        }
        Some(intake::Trigger::Death) | None => false,
    }
}

/// Returns how many resources of each kind `bundle` brings to a record beside the patient, `None`
/// when it brings none. One that claims no profile, as the visit of a message that does nothing to
/// one, is stored nowhere.
pub(super) fn holds(bundle: &Value) -> Option<String> {
    let mut counted = BTreeMap::new();
    let entries = bundle.get("entry").and_then(Value::as_array);
    let resources = entries.unwrap_or_default().iter();
    for resource in resources.filter_map(|entry| entry.get("resource")) {
        let profiles = resource.get("meta").and_then(|meta| meta.get("profile"));
        let kind = resource.get("resourceType").and_then(Value::as_str);
        if let (Some(_), Some(kind)) = (profiles, kind.filter(|kind| *kind != PATIENT)) {
            let count: &mut usize = counted.entry(kind).or_default();
            *count = count.saturating_add(1);
        }
    }
    let told: Vec<String> = counted
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect();
    (!told.is_empty()).then(|| told.join(", "))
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

    /// Compares `patient` with the one who has their number, as strictly as `asked` needs, what is
    /// open about whose it is. What was said `ahead`, and when what is said of them was `done`, count
    /// only while nothing is.
    async fn compared_as(
        &self,
        (settings, patient): (&Settings, &Value),
        asked: Option<Asked>,
        (done, ahead): (&[String], Option<Ahead>),
    ) -> Result<Found, Refused> {
        if asked.is_some() {
            compared_while_open(settings, (patient, asked), &OnBehalfOf::System).await
        } else {
            compared(settings, (patient, done, ahead), &OnBehalfOf::System).await
        }
    }

    /// Compares each of `patients` as [`Face::compared_as`] does, and returns what is found of the
    /// first who is not the holder: every PID can name somebody else under the same number. What was
    /// said `ahead` is of the first.
    async fn first_unlike(
        &self,
        (settings, patients): (&Settings, &[&Value]),
        asked: Option<Asked>,
        (done, mut ahead): (&[String], Option<Ahead>),
    ) -> Result<Found, Refused> {
        let mut found = Found::from(Compared::Same);
        for patient in patients {
            let of = (settings, *patient);
            found = self.compared_as(of, asked, (done, ahead.take())).await?;
            if found.compared != Compared::Same {
                break;
            }
        }
        Ok(found)
    }

    /// Returns what is open about whose the number of `patient` is once the registration that is
    /// on its way arrived, for which this waits as `Face::since_registered` does. A correction with
    /// a result right behind it is not held then.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a store that does not answer.
    async fn asked_after_it_came(
        &self,
        (settings, patient): (&Settings, &Value),
    ) -> Result<Option<Asked>, Settled> {
        let store = self.facade.store();
        let look = || async {
            let asked = asked_whose((settings, store), patient).await?;
            Ok::<_, Refused>(match asked {
                None => Standing::Applied,
                Some(Asked::Coming) => Standing::Coming,
                Some(Asked::Here | Asked::Nobody | Asked::InTheIndex) => {
                    Standing::Parked(String::new())
                }
            })
        };
        let arrival = wait::arrival(self.registration_wait, look).await;
        match arrival.map_err(Settled::Refused)? {
            Arrival::Nobody | Arrival::Arrived => Ok(None),
            Arrival::Late => Ok(Some(Asked::Coming)),
            // Who is asked is known only now.
            Arrival::Parked(_) => asked_whose((settings, store), patient)
                .await
                .map_err(Settled::Refused),
        }
    }

    /// Refuses the `message` that was `sent`, whose maps wrote `bundle`, when its patient is
    /// another person than the one who has the number, but when an operator said that they are
    /// the same: that is returned, and holds for the patient event of the message too. What else
    /// differs is told in `tally`. A message that is stored already is answered as the first time,
    /// whoever has the number now, and stores nothing more ([`Face::doubt_the_rest`]).
    ///
    /// While a registration under the number is refused or on its way, one difference is enough.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Refused`] for another person, for one whose number is in doubt or of whom
    /// the patient index decides that, and for an identity source or a store that does not answer.
    pub(super) async fn is_the_holder(
        &self,
        (message, mut sent): (&Message, Option<Sent<'_>>),
        (settings, bundle): (&Settings, &Value),
        tally: &mut Tally,
    ) -> Result<bool, Settled> {
        if is_registration(message) {
            return Ok(false);
        }
        // One without a patient names no record, and the ingest refuses it.
        let patients = intake::patients(bundle);
        let Some(patient) = patients.first().copied() else {
            return Ok(false);
        };
        let ahead = sent.as_mut().and_then(|sent| sent.ahead.take());
        let store = self.facade.store();
        let asked = asked_whose((settings, store), patient).await;
        let mut asked = asked.map_err(Settled::Refused)?;
        let died = intake::trigger(message).is_some() && death::said(message) == Said::Died;
        // Its own registration goes to the identity source first, or a correction could never end
        // the doubt. A death is not handed on at a difference, and nothing is while the index is
        // asked whose the number is: one difference could write a twin over who has it.
        if matches!(asked, Some(Asked::Coming | Asked::Here))
            && sent.is_some()
            && self.inbox.is_some()
            && intake::trigger(message) == Some(intake::Trigger::Upsert)
            && !died
        {
            tally.asked_before = asked.take();
        }
        let of = (settings, patient);
        let entries = bundle.get("entry").and_then(Value::as_array);
        let entries = entries.unwrap_or_default().iter();
        let done = day::done(entries.filter_map(|entry| entry.get("resource")));
        let each = (settings, patients.as_slice());
        let mut compared = self.first_unlike(each, asked, (&done, ahead)).await;
        if matches!(&compared, Ok(found) if found.compared == Compared::Same) {
            return Ok(false);
        }
        if let Some(sent) = &sent
            && self.is_stored(message, bundle, sent).await?
        {
            self.doubt_the_rest((settings, &patients), (message, sent.routed), tally)
                .await;
            return Ok(false);
        }
        if asked == Some(Asked::Coming)
            && matches!(&compared, Ok(found) if found.compared.can_be_settled())
        {
            asked = self.asked_after_it_came(of).await?;
            compared = self.first_unlike(each, asked, (&done, None)).await;
        }
        let found = compared.map_err(Settled::Refused)?;
        let people = found.people.as_ref().filter(|_| sent.is_some());
        let own = sent.as_ref().map(|sent| {
            let control = message.control_id().unwrap_or_default();
            failed::numbered(sender_of(sent.routed), control)
        });
        tally.people = people.map(|people| {
            let own = own.as_deref().filter(|_| found.is_blind);
            repeat::written(&self.digest_of(people, own))
        });
        // A death would stand under the number, and go with the next message of who has it.
        let whose = whose(settings, asked, (&found, died)).await;
        if whose == Whose::OfOneOfTwo {
            // Nobody is asked whether it is one patient: that does not say whose the pseudonym is.
            tally.people = None;
            // What the index refused and keeps nowhere is ended by a correction alone.
            if asked == Some(Asked::Nobody)
                && let Some(sent) = &sent
            {
                self.ask_there(message, bundle, (sent.routed, sent.key))
                    .await?;
            }
            return Err(Settled::Refused(two_patients()));
        }
        if matches!(whose, Whose::DecidedThere | Whose::RefusedThere) {
            // A correction differs in one thing, and ends what the index refused and keeps nowhere.
            let is_correction = whose == Whose::RefusedThere;
            if let Some(sent) = &sent
                && (died || is_correction || found.is_another)
            {
                self.ask_there(message, bundle, (sent.routed, sent.key))
                    .await?;
            }
            return Err(Settled::Refused(decided_there()));
        }
        let (field, text) = match found.compared {
            Compared::Same => return Ok(false),
            Compared::OtherName => (5, OTHER_NAME),
            Compared::OtherBirth => (7, OTHER_BIRTH),
            Compared::Another
            | Compared::InDoubt
            | Compared::TwoPatients
            | Compared::BeforeTheirs => {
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
                return Err(Settled::Refused(unlike_the_holder(found.compared)));
            }
        };
        tally
            .notices
            .push((Location::segment("PID", 1).with_field(field), text));
        Ok(false)
    }

    /// Compares each of `patients` of the `message`, which came from the source of `routed` and was
    /// stored before, for what it may still store: the number can be somebody else's by now. One
    /// difference, or an identity source that does not say, and `tally` holds what the message is
    /// refused with then. A repeat that stores nothing more is not refused.
    async fn doubt_the_rest(
        &self,
        (settings, patients): (&Settings, &[&Value]),
        (message, routed): (&Message, &Routed),
        tally: &mut Tally,
    ) {
        for patient in patients {
            let store = self.facade.store();
            let asked = match asked_whose((settings, store), patient).await {
                Ok(asked) => asked,
                Err(refused) => {
                    tally.unsure = Some(refused);
                    return;
                }
            };
            let of = (*patient, asked);
            let found = match compared_while_open(settings, of, &OnBehalfOf::System).await {
                Ok(found) if found.compared == Compared::Same => continue,
                Ok(found) => found,
                Err(refused) => {
                    tally.unsure = Some(refused);
                    return;
                }
            };
            match whose(settings, asked, (&found, false)).await {
                Whose::DecidedThere | Whose::RefusedThere => {
                    tally.unsure = Some(decided_there());
                    return;
                }
                Whose::OfOneOfTwo => {
                    tally.unsure = Some(two_patients());
                    return;
                }
                Whose::OfTheHolder
                | Whose::Anothers
                | Whose::AnothersUnanswered
                | Whose::InDoubt => {}
            }
            let control = message.control_id().unwrap_or_default();
            let own = failed::numbered(sender_of(routed), control);
            let alone = found.is_blind.then_some(own.as_str());
            let people = found.people.as_ref();
            let people = people.map(|people| repeat::written(&self.digest_of(people, alone)));
            let said = self.said_the_same(people.as_deref(), Some(&own)).await;
            tally.people = people;
            if !said.is_some_and(|said| said.is_of_this) {
                tally.unsure = Some(in_doubt());
                return;
            }
        }
    }

    /// Returns the digest of two `people` under one number. Where nothing tells the patient of the
    /// next message from this one, `own`, what this one is known by, is in it, so that the answer
    /// of an operator holds for this one alone.
    fn digest_of(&self, people: &SecretString, own: Option<&str>) -> Vec<u8> {
        let (store, people) = (self.facade.store(), people.expose_secret());
        match own {
            Some(own) => store.digest(PEOPLE, &format!("{people}\u{1e}{own}")),
            None => store.digest(PEOPLE, people),
        }
    }

    /// Refuses what the `message`, whose maps wrote `bundle` and which `key` names, brings beside
    /// the registration that its source of `routed` just handed on, unless it is about the one who
    /// has the number: it is stored under that number, whatever the identity source makes of the
    /// registration.
    ///
    /// One difference is enough. A corrected name or birth date is one until the identity source
    /// took it, so the registration is waited for, `registration_wait` at most. A message that was
    /// compared before ([`Face::is_the_holder`]) is compared again only when something differed or
    /// another registration under the number was open.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Registering`] while the registration is still on its way, so that the
    /// sender sends the message again, [`Settled::Refused`] for a patient who is not surely the one
    /// who has the number, and the refusals of an identity source or a store that does not answer.
    pub(super) async fn brings_to_the_holder(
        &self,
        (message, bundle, key): (&Message, &Value, &MessageKey),
        (routed, run): (&Routed, Run),
        tally: &mut Tally,
    ) -> Result<(), Settled> {
        let differed = |tally: &Tally| {
            let mut told = tally.notices.iter().map(|(_, text)| *text);
            told.any(|text| [OTHER_NAME, OTHER_BIRTH].contains(&text))
        };
        let holds = holds(bundle);
        let is_new = is_registration(message) && holds.is_some();
        let is_open = tally.asked_before.is_some() || differed(tally);
        if run == Run::Trial || intake::trigger(message).is_none() || !(is_new || is_open) {
            return Ok(());
        }
        let Some(patient) = intake::patients(bundle).into_iter().next() else {
            return Ok(());
        };
        let settings = self.settings_of(routed.mllp());
        let delivered = self.delivered(bundle, key).await?;
        if delivered.is_bound || delivered.is_unfinished {
            self.doubt_the_rest((&settings, &[patient]), (message, routed), tally)
                .await;
            return Ok(());
        }
        let of = (&settings, patient);
        let store = self.facade.store();
        let asked = asked_whose((&settings, store), patient).await;
        let mut asked = asked.map_err(Settled::Refused)?;
        if !is_new && asked.is_none() {
            return Ok(());
        }
        let on_behalf = OnBehalfOf::System;
        let found = compared_while_open(&settings, (patient, asked), &on_behalf).await;
        let mut found = found.map_err(Settled::Refused)?;
        if found.compared == Compared::Same {
            return Ok(());
        }
        if asked == Some(Asked::Coming) {
            asked = self.asked_after_it_came(of).await?;
            if !is_new && asked.is_none() {
                return Ok(());
            }
            let again = compared_while_open(&settings, (patient, asked), &on_behalf).await;
            found = again.map_err(Settled::Refused)?;
        }
        // Nothing says that they are two persons when nothing is open and nothing can be compared.
        let is_unopposed = found.is_blind && !found.is_of_two && asked.is_none();
        if found.compared == Compared::Same || is_unopposed {
            return Ok(());
        }
        if asked == Some(Asked::Coming) {
            return Err(Settled::Registering);
        }
        let control = message.control_id().unwrap_or_default();
        let own = failed::numbered(sender_of(routed), control);
        let people = found.people.as_ref().map(|people| {
            let alone = found.is_blind.then_some(own.as_str());
            repeat::written(&self.digest_of(people, alone))
        });
        tally.holds = holds;
        let whose = whose(&settings, asked, (&found, false)).await;
        let refused = match whose {
            Whose::DecidedThere | Whose::RefusedThere => Some(decided_there()),
            Whose::OfOneOfTwo => Some(two_patients()),
            Whose::OfTheHolder | Whose::Anothers | Whose::AnothersUnanswered | Whose::InDoubt => {
                None
            }
        };
        tally.people = people;
        if refused.is_none() {
            tally.said = self
                .said_the_same(tally.people.as_deref(), Some(&own))
                .await;
        }
        if tally.said.is_some() {
            // The answer of a data steward goes before what was said here.
            if whose == Whose::AnothersUnanswered {
                return Err(Settled::Refused(not_known_who_decides()));
            }
            return Ok(());
        }
        let is_stored = |text: &str| [OTHER_NAME, OTHER_BIRTH].contains(&text);
        tally.notices.retain(|(_, text)| !is_stored(text));
        Err(Settled::Refused(refused.unwrap_or_else(in_doubt)))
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
