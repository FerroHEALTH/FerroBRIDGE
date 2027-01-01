// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient events of a message on their way into the inbound intake, with
//! what stands of the death of the patient.
//!
//! The patient index is updated as a whole (ITI-104), and a field a message leaves
//! out is unchanged (HL7 v2.4 §2.7). So a death that stands goes along with a
//! message that does not name it. The bridge keeps no name, birth date or sex: a
//! message that leaves out one the index was given is handed on only when the death
//! that stands is another than the index was last given, since a wrong death is worse
//! there than a missing detail. Its sender is told either way.
//!
//! The intake stores the events first and what is known of the patient after it, so
//! a message sent again finds its event there and writes the missing half. From
//! reading what is known until both are written, the patient is claimed in every
//! replica ([`Held`]), so of two messages at one moment the second reads what the
//! first left. A message that failed between the two keeps its claim, which it takes
//! up again when it is sent again. No specification governs this: our own design.

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;

use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::correction::stored::ORDER_WAIT;
use crate::hl7v2::death::{self, About, Dated, Outcome, Said, Word};
use crate::hl7v2::exchange::{Registration, Run, local};
use crate::hl7v2::intake::{self, Given, PatientEvent};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::known::Sent;
use crate::hl7v2::known::underway::{Ended, Held};
use crate::hl7v2::visit::{read, stored};
use crate::hl7v2::{Face, Routed, times};
use crate::identity::claims::Claim;
use crate::identity::death::{DeathRecord, Detail};
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::recorded::Recorded;
use crate::identity::store::StoreError;
use crate::identity::visit::VisitRecord;
use crate::inbound::store::Accepted;
use crate::inbound::told::note_asked;

/// Why a message is not handed on to the patient index.
const WITHHELD: (&str, &str) = (
    "patient-not-updated",
    "the message leaves out a detail the patient index holds (PID-5, PID-7, PID-8 or PID-24 and PID-25), and the index is updated as a whole, so nothing of this message is handed on to it: send the message again with every one of them",
);

/// Returns why a person should look at a patient whose `detail` the index lost to a
/// death, or its end.
const fn lost(detail: Detail) -> (&'static str, &'static str) {
    let reason = match detail {
        Detail::Name => {
            "the death this message changes went to the patient index, which is updated as a whole, without the name (PID-5) that the message leaves out, so the index holds no name any more: send an A08 with PID-5, PID-7, PID-8, PID-24 and PID-25"
        }
        Detail::BirthDate => {
            "the death this message changes went to the patient index, which is updated as a whole, without the birth date (PID-7) that the message leaves out, so the index holds no birth date any more: send an A08 with PID-5, PID-7, PID-8, PID-24 and PID-25"
        }
        Detail::Sex => {
            "the death this message changes went to the patient index, which is updated as a whole, without the sex (PID-8) that the message leaves out, so the index holds no sex any more: send an A08 with PID-5, PID-7, PID-8, PID-24 and PID-25"
        }
        Detail::BirthOrder => {
            "the death this message changes went to the patient index, which is updated as a whole, without the birth order (PID-24 and PID-25) that the message leaves out, so the index holds none any more: send an A08 with PID-5, PID-7, PID-8, PID-24 and PID-25"
        }
    };
    ("patient-detail-lost", reason)
}

/// Why a death, or its end, has not reached the patient index.
const LATE: (&str, &str) = (
    "death-not-in-index",
    "the patient index took a newer message about the patient already, so the death this message states or takes back is not in the index yet: send an A08 of the patient as they are now",
);

/// What the sender is told of a merge that is older than what its patient applied.
const LATE_MERGE: &str = "the bridge took a newer message about this number already, so the two patients are not merged: a person decides about the merge";

/// What the sender is told of a message that is older than what the bridge has of its patient.
const OLDER: &str = "the bridge has a newer message about this patient, by the time in this field, so nothing of this message goes to the patient index: to correct the patient, send the message again with the time of the correction here";

/// What the sender is told of a message whose time lies ahead of its arrival.
const AHEAD: &str = "the time in this field has not come yet, so the bridge does not go by it: this message counts as the newest about the patient now, and a later one is not held back by it. Correct the clock of the sender or the time_zone of the source";

/// What of a message did not reach the patient index, or left it.
enum Unsent {
    /// Nothing was handed on, since the message leaves this field out.
    Withheld(usize),
    /// The death, or its end, came after a newer message.
    Late,
    /// The message is older than what the bridge has, by the time in this field.
    Older(Location),
    /// The index lost these details, each with the field that says it.
    Lost(Vec<(Detail, usize)>),
    /// These merges, each by its place among the MRG segments, are older than what the patient who
    /// ends applied, and wait for a person.
    Merges(Vec<usize>),
}

/// What became of the patient of a message.
pub(super) struct Admitted {
    /// What became of its events.
    pub(super) registration: Registration,
    /// What the message does to the death of the patient.
    pub(super) death: Outcome,
    /// What the failures queue knows the patient by.
    pub(super) key: Option<String>,
    /// What did not reach the patient index.
    unsent: Option<Unsent>,
    /// The field whose time lies ahead of the arrival of the message.
    ahead: Option<Location>,
}

impl Admitted {
    /// Returns a message that `registration` says all of, but what it does to the
    /// `death`.
    const fn plain(registration: Registration, death: Outcome) -> Self {
        Self {
            registration,
            death,
            key: None,
            unsent: None,
            ahead: None,
        }
    }

    /// Notes in `tally` what did not reach the patient index, or left it.
    pub(super) fn tell(&self, tally: &mut Tally) {
        let at = |field| Location::segment("PID", 1).with_field(field);
        let key = self.key.as_deref();
        tally
            .notices
            .extend(self.ahead.iter().map(|at| (at.clone(), AHEAD)));
        match &self.unsent {
            Some(Unsent::Withheld(field)) => death::list(at(*field), WITHHELD, key, tally),
            Some(Unsent::Late) => death::list(at(intake::PID_30), LATE, key, tally),
            Some(Unsent::Older(at)) => tally.notices.push((at.clone(), OLDER)),
            Some(Unsent::Lost(details)) => {
                for (detail, field) in details {
                    let key = key.map(|key| format!("{key}/PID-{field}"));
                    death::list(at(*field), lost(*detail), key.as_deref(), tally);
                }
            }
            Some(Unsent::Merges(places)) => {
                for place in places {
                    let at = Location::segment("MRG", *place).with_field(1);
                    tally.notices.push((at, LATE_MERGE));
                }
            }
            None => {}
        }
    }
}

/// What the bridge knows of a patient, as a message finds and leaves it.
struct Known {
    /// The row of the patient.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// What it held.
    stood: DeathRecord,
    /// What it holds next.
    next: DeathRecord,
}

impl Known {
    /// Whether the death that stands is another than the index was last given.
    fn moved(&self) -> bool {
        self.next.death() != self.next.given
    }

    /// Returns each detail that the index was given and that `message`, whose event
    /// is `patient`, leaves out, with its field.
    fn left_out(&self, message: &Message, patient: &PatientEvent) -> Vec<(Detail, usize)> {
        intake::DETAILS
            .into_iter()
            .filter(|(detail, ..)| self.stood.handed.contains(detail))
            .filter(|(_, fields, members)| {
                patient.given(message, fields, members) == Given::Nothing
            })
            .filter_map(|(detail, fields, _)| Some((detail, *fields.first()?)))
            .collect()
    }

    /// Notes what the index holds once it takes `patient`, the event of `message`,
    /// which the intake `accepted`.
    ///
    /// Of a repeated message the intake keeps the event it stored first, so what it
    /// took of this one is not known: the death counts as not given, and a detail as
    /// given.
    fn hand(&mut self, message: &Message, patient: &PatientEvent, accepted: Accepted) {
        if matches!(accepted, Accepted::Superseded | Accepted::Held) {
            return;
        }
        let stored = accepted == Accepted::Stored;
        if stored {
            self.next.given = self.next.death();
        }
        for (detail, fields, members) in intake::DETAILS {
            match patient.given(message, fields, members) {
                Given::Value => {
                    self.next.handed.insert(detail);
                }
                Given::Deleted | Given::Nothing if stored => {
                    self.next.handed.remove(&detail);
                }
                Given::Deleted | Given::Nothing => {}
            }
        }
    }
}

impl Face {
    /// Stores the patient events of `message`, whose maps wrote `bundle`, in the
    /// inbound intake before the message is answered, and returns what became of
    /// them with what the message does to the death of the patient. A message
    /// that has none, a face with no intake, or a [`Run::Trial`], stores none.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::NoDeath`] for a death the face cannot hand on or take
    /// back, [`Settled::Unidentified`] for a patient without a number,
    /// [`Settled::PatientBusy`] while another message about the patient is being stored,
    /// and [`Settled::Unstored`] when the intake or the state cannot be written.
    pub(super) async fn store_patient(
        &self,
        message: &Message,
        bundle: &Value,
        (routed, run): (&Routed, Run),
        (key, is_said_the_same): (&MessageKey, bool),
    ) -> Result<Admitted, Settled> {
        let visit = read::trigger(message);
        let cancels = matches!(
            visit,
            Some(read::Trigger::CancelDischarge | read::Trigger::CancelOpen)
        );
        let trigger = intake::trigger(message);
        if trigger.is_none() && !cancels {
            return Ok(Admitted::plain(Registration::None, Outcome::AsSaid));
        }
        let domains = routed.mllp().domains();
        let named = (trigger.unwrap_or(intake::Trigger::Death), &domains);
        let mut events = match intake::events(message, bundle, named, key) {
            Ok(events) => events,
            Err(_) if trigger.is_none() => {
                return Ok(Admitted::plain(Registration::None, Outcome::Unknown));
            }
            Err(_) if self.inbox.is_none() => Vec::new(),
            Err(unidentified) => return Err(Settled::Unidentified(unidentified)),
        };
        for event in &mut events {
            event.is_said_the_same = is_said_the_same;
        }
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let stated = times::recorded(message, &zones);
        let recorded = stated.and_then(|at| times::ordering(at, jiff::Timestamp::now()));
        let is_ahead = stated.is_some() && recorded.is_none();
        let speaks = cancels || death::said(message) != Said::Nothing;
        let row = match events.first() {
            Some(patient)
                if trigger != Some(intake::Trigger::Merge) && (speaks || self.inbox.is_some()) =>
            {
                let number = (patient.tenant.as_str(), patient.event.entity.as_str());
                Some(DeathRecord::key(self.facade.store(), number))
            }
            _ => None,
        };
        let (application, facility) = sender_of(routed);
        let sent = Sent {
            sender: format!("{application}^{facility}"),
            control: String::new(),
        };
        let held = Held::new(
            (key.contribution(self.facade.store()), sent),
            self.facade.store_handle(),
            None,
            self.order_wait,
        );
        let (_claim, known) = self.known(row, (&held, run)).await?;
        let about = self.about(message, routed, visit);
        let about = (about, trigger, recorded);
        let admitted = self
            .admit_patient(message, about, (events, known), (routed, run))
            .await
            .map(|admitted| Admitted {
                ahead: is_ahead.then(|| times::recorded_at(message, &zones)),
                ..admitted
            });
        // What may stand in the intake without its row stays claimed, until the same
        // message comes again or the claim is given up.
        let ended = match admitted {
            Err(Settled::Unstored) => Ended::Open,
            _ => Ended::Kept,
        };
        held.release(ended).await;
        admitted
    }

    /// Hands the registration in `message`, whose maps wrote `bundle` and which is refused, on to the
    /// patient index, which asks a data steward whose its number is. It is no delivery of the message,
    /// which is stored whole when it comes again after the answer.
    ///
    /// Nothing is noted under the number, since that is of the patient who has it: a death of the one
    /// would else go with the next message of the other. The registration says so, and a death it states
    /// is noted once the index took it. One that leaves out what the index holds, and
    /// one that registers nobody, asks nobody.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Face::store_patient`].
    pub(super) async fn ask_there(
        &self,
        message: &Message,
        bundle: &Value,
        (routed, key): (&Routed, &MessageKey),
    ) -> Result<(), Settled> {
        let trigger = intake::trigger(message).filter(|_| self.inbox.is_some());
        let Some(trigger @ (intake::Trigger::Upsert | intake::Trigger::Death)) = trigger else {
            return Ok(());
        };
        let read = (routed, Run::Trial);
        let read = self
            .store_patient(message, bundle, read, (key, false))
            .await?;
        if read.unsent.is_some() {
            return Ok(());
        }
        let domains = routed.mllp().domains();
        let named = (trigger, &domains);
        let mut events =
            intake::events(message, bundle, named, key).map_err(Settled::Unidentified)?;
        let about = self.about(message, routed, read::trigger(message));
        let discharge = about.visit.as_ref();
        let discharge = discharge.filter(|_| about.trigger == Some(read::Trigger::Discharge));
        for (index, patient) in events.iter_mut().enumerate() {
            patient.event.dedupe_key = intake::known_by("hl7v2-asks", key, index);
            note_asked(&mut patient.patient, discharge);
        }
        let zone = routed.mllp().zone();
        let recorded = times::recorded(message, &Zones::of(message, local(zone.as_ref())));
        let recorded = recorded.and_then(|at| times::ordering(at, jiff::Timestamp::now()));
        let recorded = recorded.map(|at| at.event().to_string());
        self.hand_on(&mut events, routed, recorded).await.map(drop)
    }

    /// Hands `events`, those of `message`, on to the intake with what stands of the
    /// death of the patient, writes what is `known` of the patient then, and returns
    /// what became of them.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Face::store_patient`].
    async fn admit_patient(
        &self,
        message: &Message,
        (about, trigger, recorded): (About, Option<intake::Trigger>, Option<Recorded>),
        (mut events, mut known): (Vec<PatientEvent>, Option<Known>),
        (routed, run): (&Routed, Run),
    ) -> Result<Admitted, Settled> {
        let visit = about.trigger;
        let mut outcome = Outcome::AsSaid;
        let mut left_out = Vec::new();
        let mut moved = false;
        if let (Some(known), Some(patient)) = (known.as_mut(), events.first_mut()) {
            outcome = death::decide(&mut known.next, &about, word(message, patient, recorded));
            patient.follow(known.next.death().as_ref());
            left_out = known.left_out(message, patient);
            moved = known.moved();
        }
        let mut registration = self.registration((trigger, visit), (outcome, moved))?;
        let mut unsent = None;
        if matches!(registration, Registration::Stored | Registration::Death)
            && let Some((_, field)) = left_out.first()
        {
            if moved {
                unsent = Some(Unsent::Lost(left_out));
            } else {
                unsent = Some(Unsent::Withheld(*field));
                registration = if registration == Registration::Stored {
                    Registration::Withheld
                } else {
                    Registration::None
                };
            }
        }
        let mut admitted = Admitted {
            registration,
            death: outcome,
            key: known.as_ref().map(|known| known.key.claim()),
            unsent,
            ahead: None,
        };
        if run == Run::Trial {
            return Ok(admitted);
        }
        if matches!(registration, Registration::Stored | Registration::Death) {
            let recorded = recorded.map(|at| at.event().to_string());
            let accepted = self.hand_on(&mut events, routed, recorded).await?;
            let held: Vec<usize> = (1..)
                .zip(&accepted)
                .filter_map(|(place, one)| (*one == Accepted::Held).then_some(place))
                .collect();
            if !held.is_empty() {
                admitted.unsent = Some(Unsent::Merges(held));
            }
            if let (Some(known), Some(patient), Some(accepted)) =
                (known.as_mut(), events.first(), accepted.first().copied())
            {
                let changed = known.stood.death() != known.next.death();
                match accepted {
                    Accepted::Stored | Accepted::Held => {}
                    Accepted::Superseded => {
                        admitted.unsent = Some(if changed && moved {
                            Unsent::Late
                        } else {
                            let zone = routed.mllp().zone();
                            let zones = Zones::of(message, local(zone.as_ref()));
                            Unsent::Older(times::recorded_at(message, &zones))
                        });
                    }
                    // What the first delivery handed on was told then, unless it failed half way.
                    Accepted::Repeated if changed => {}
                    Accepted::Repeated => admitted.unsent = None,
                }
                known.hand(message, patient, accepted);
            }
        }
        if let Some(known) = known.filter(|known| known.next != known.stood) {
            let store = self.facade.store();
            let written = placed::write(store, &known.key, &known.next, known.after).await;
            if !written.map_err(|error| unread(&error))? {
                tracing::warn!("another message about the same patient was stored meanwhile");
                return Err(Settled::Unstored);
            }
        }
        Ok(admitted)
    }

    /// Returns what becomes of the patient of a message that does `trigger` to it
    /// and `visit` to its visit, given its `outcome` for the death and whether that
    /// `moved` away from the one the index was last given.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::NoDeath`] for a death a face without an intake cannot hand
    /// on or take back.
    fn registration(
        &self,
        (trigger, visit): (Option<intake::Trigger>, Option<read::Trigger>),
        (outcome, moved): (Outcome, bool),
    ) -> Result<Registration, Settled> {
        let registration = match trigger {
            _ if outcome == Outcome::TakenBack => Registration::Death,
            _ if outcome == Outcome::Cancelled => Registration::None,
            None if moved => Registration::Death,
            Some(intake::Trigger::Death) if outcome == Outcome::DeniedSince && !moved => {
                Registration::None
            }
            None => Registration::None,
            Some(intake::Trigger::Death) => Registration::Death,
            Some(intake::Trigger::Upsert | intake::Trigger::Merge) => Registration::Stored,
        };
        match (&self.inbox, registration) {
            (None, Registration::Death)
                if outcome == Outcome::TakenBack || visit == Some(read::Trigger::Discharge) =>
            {
                Err(Settled::NoDeath)
            }
            (None, Registration::Death) => Ok(Registration::None),
            (None, Registration::Stored) => Ok(Registration::NoIntake),
            (_, registration) => Ok(registration),
        }
    }

    /// Stores `events`, recorded at `recorded`, in the intake, and returns what
    /// became of the last one.
    async fn hand_on(
        &self,
        events: &mut [PatientEvent],
        routed: &Routed,
        recorded: Option<String>,
    ) -> Result<Vec<Accepted>, Settled> {
        let mut became = Vec::with_capacity(events.len());
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(became);
        };
        let identity = self.facade.settings().subject.identity();
        let offers_search = identity.offers_patient_search();
        for patient in events {
            patient.event.stamp.clone_from(&recorded);
            let (tenant, event) = (&patient.tenant, &patient.event);
            let accepted = inbox
                .accept_with_body(routed.source.id, tenant, event, &patient.body(offers_search))
                .await
                .map_err(|error| {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a patient event could not be stored");
                    Settled::Unstored
                })?;
            became.push(accepted);
        }
        Ok(became)
    }

    /// Returns what the bridge knows of the patient of the row `key`, with the claim that
    /// keeps every other message about the patient waiting while it is held.
    ///
    /// Two messages about one patient at one moment are so read one after the other, and
    /// each hands on the death the other left. `held` claims the patient in every replica.
    /// One that cannot be claimed in time is not stored, so its sender sends the message
    /// again. A trial changes nothing and claims nothing.
    async fn known(
        &self,
        key: Option<Key>,
        (held, run): (&Held, Run),
    ) -> Result<(Claim<'_>, Option<Known>), Settled> {
        let claimed = key.iter().filter(|_| run == Run::Delivery).map(Key::claim);
        let claims = self.facade.claims();
        let claim = claims
            .claim_within(claimed.collect(), ORDER_WAIT)
            .await
            .map_err(|_held| Settled::PatientBusy)?;
        let Some(key) = key else {
            return Ok((claim, None));
        };
        if run == Run::Delivery {
            let client = self.facade.client();
            let stopped = held.take(client, &key.claim(), held.latest()).await;
            if stopped.map_err(|error| unread(&error))?.is_some() {
                tracing::warn!("another message about the same patient is still being stored");
                return Err(Settled::PatientBusy);
            }
        }
        let held = placed::read::<DeathRecord>(self.facade.store(), &key).await;
        let held = held.map_err(|error| unread(&error))?;
        let (after, stood) = held.map_or((None, DeathRecord::default()), |held| {
            (Some(held.revision), held.record)
        });
        let known = Known {
            key,
            after,
            next: stood.clone(),
            stood,
        };
        Ok((claim, Some(known)))
    }

    /// Returns what `message`, which does `trigger` to its visit, is about.
    fn about(&self, message: &Message, routed: &Routed, trigger: Option<read::Trigger>) -> About {
        let store = self.facade.store();
        let number = read::number(message, sender_of(routed)).ok();
        About {
            trigger,
            kept: stored::keeps(&self.facade),
            visit: number.map(|(issuer, number)| {
                Digest::of(Key::of::<VisitRecord>(store, issuer, number).digest())
            }),
        }
    }
}

/// Returns what `message`, whose event is `patient`, says of the death.
fn word(message: &Message, patient: &PatientEvent, recorded: Option<Recorded>) -> Word {
    Word {
        // A message without a time of its own is as new as its arrival.
        at: recorded.unwrap_or_else(|| jiff::Timestamp::now().into()),
        said: death::said(message),
        dated: match patient.died_at() {
            Some(at) => Dated::At(at.to_owned()),
            None if intake::deleted(message, intake::PID_29) => Dated::Deleted,
            None => Dated::Unsaid,
        },
    }
}

/// Returns how a message settles when what is known of its patient cannot be read or
/// written.
fn unread(error: &StoreError) -> Settled {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "what is known of a patient could not be read or written");
    Settled::Unstored
}
