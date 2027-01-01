// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What passes a question about whose a number is, and what becomes of it once that is answered.
//!
//! While a person is asked whose a number is, the updates that are beyond doubt of the patient who
//! has it are applied, a death above all. Each keeps its record and its place. "One patient" has the
//! refused registration applied after them, which is older: so the newest of them is applied
//! again. Its name and birth date stay when its sender recorded it after the refused one, which can
//! be a typing error that was put right since; where the two times do not tell, the refused one
//! names the patient. The index is updated as a whole, so a death that stands under the number goes
//! along with what does not speak of one. No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::VecDeque;

use fhir_types::codec::Value;
use ihe_atna::user::OnBehalfOf;
use uuid::Uuid;

use super::apply::{Apply, held_by, local_of, minimised, typed, unavailable};
use super::bodies::clear_each;
use super::store::{Claimed, InboxStore, WorkKey};
use super::told::{
    Told, death_of, follow, is_merge, refused_of, says_death, speaks_of_death, with_members,
};
use super::worker::Failed;
use crate::failures::same_patient::OPEN_QUESTIONS;
use crate::hl7v2::death::{About, Dated, Said, Word, decide};
use crate::hl7v2::visit::read::Trigger;
use crate::identity::death::DeathRecord;
use crate::identity::placed;
use crate::identity_source::holder::{Compared, Stated};
use crate::identity_source::index::Keeps;
use crate::retry::Failure;
use crate::sources::Source;
use crate::sources::document::Tenant;

/// What an update is applied for.
#[derive(Clone, Copy)]
pub(super) struct Of<'a> {
    /// The sender.
    pub(super) source: &'a Source,
    /// The identifier system of the number.
    pub(super) tenant: &'a Tenant,
    /// The item of the patient.
    pub(super) item: &'a Claimed,
}

/// Returns the failure, for now, of a death that could not be read or noted under its number.
const fn unnoted() -> Failed {
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("death-unrecorded"),
    }
}

/// Notes in `record` the death that `one`, the registration of a message that was refused, states,
/// now that it is known to be of the patient who has the number.
fn note(record: &mut DeathRecord, one: &Told<'_>) {
    let Some(refused) = refused_of(&one.patient).filter(|_| says_death(&one.patient)) else {
        return;
    };
    let recorded = one.one.stamp.or_else(|| one.one.arrived());
    let about = About {
        trigger: (refused.discharge.is_some()).then_some(Trigger::Discharge),
        visit: refused.discharge,
        kept: false,
    };
    let time = one.patient.get("deceasedDateTime").and_then(Value::as_str);
    let word = Word {
        at: recorded.unwrap_or(jiff::Timestamp::MIN).into(),
        said: Said::Died,
        dated: time.map_or(Dated::Unsaid, |time| Dated::At(time.to_owned())),
    };
    // The visit of a refused message is not stored, so it holds no death.
    let visits = record.visits.clone();
    decide(record, &about, word);
    record.visits = visits;
}

/// The members that say who a patient is, in the order they are put back one after the other.
const WHO: [&[&str]; 3] = [&["name"], &["birthDate", "gender"], &["identifier"]];

/// Returns the updates that lead from `refused`, which the index has now, to who `newest` says the
/// patient is.
///
/// A patient index asks a person again when two of the given name, the birth date and a number
/// differ at once, or one of them in a message that says a death.
fn one_by_one(refused: &Value, newest: &Value) -> Vec<Value> {
    let mut steps = vec![refused.clone()];
    for members in WHO {
        let last = steps.last().unwrap_or(refused);
        let step = with_members(last, newest, members);
        if step != *last {
            steps.push(step);
        }
    }
    steps.split_off(1)
}

/// Returns the place of the newest of `later` that passed a question, `None` when none did.
fn newest_passed(later: &VecDeque<Told<'_>>) -> Option<usize> {
    later.iter().rposition(|one| one.is_passed)
}

impl Apply {
    /// Applies `next`, which is next of the patient, and returns once the index holds no less than
    /// it did of what passed it.
    ///
    /// # Errors
    /// Returns why it was refused, or the failure of something that may answer later.
    pub(super) async fn next(
        &self,
        of: Of<'_>,
        next: &Told<'_>,
        later: &mut VecDeque<Told<'_>>,
    ) -> Result<(), Failed> {
        if next.is_passed {
            return Ok(());
        }
        let key = &of.item.key;
        if is_merge(&next.patient) {
            return self.sent(of, next.one.event, &next.patient).await;
        }
        let passed = newest_passed(later);
        if self.is_asked_about(key, false).await? {
            return self.answered(of, next, (later, passed)).await;
        }
        let patient = self.completed(of, next, later).await?;
        self.sent(of, next.one.event, &patient).await?;
        if refused_of(&next.patient).is_some() {
            self.taken(of, (next.one.event, &next.patient), (&[next], true))
                .await?;
        }
        // Nobody was asked about it, so what came after it has the last word again.
        if passed.is_some() {
            self.stand_again(key, later).await?;
        }
        Ok(())
    }

    /// Applies `asked`, which a person was asked about, and after it the newest of `later` that
    /// passed it, at the place `passed`: as it is when it was recorded after `asked`, and under the
    /// name, the birth date and the sex of `asked` when that is not known.
    ///
    /// Only the registration as it came has the index say whether both are one patient, so it goes
    /// there first: with the death of the other one, a data steward would read that death of the
    /// wrong person. Where an operator here said so, the newest goes at once.
    async fn answered(
        &self,
        of: Of<'_>,
        asked: &Told<'_>,
        (later, passed): (&mut VecDeque<Told<'_>>, Option<usize>),
    ) -> Result<(), Failed> {
        let key = &of.item.key;
        let newest = passed.and_then(|at| later.get(at));
        let is_answered_here = newest.is_some()
            && self.identity.keeps_holder().await == Keeps::NotStated
            && self.is_said_the_same(key).await?;
        let is_newer = |newest: &&Told<'_>| {
            let times = newest.one.stamp.zip(asked.one.stamp);
            times.is_some_and(|(newest, asked)| newest > asked)
        };
        let stands = newest.filter(is_newer);
        if !is_answered_here {
            self.sent(of, asked.one.event, &asked.patient).await?;
            self.hold_on(of.item).await?;
            if let Some(newest) = stands {
                for step in one_by_one(&asked.patient, &newest.patient) {
                    match self.sent(of, newest.one.event, &step).await {
                        // It is asked about by itself, as below.
                        Err(why) if why.failure == Failure::Poisoned => {
                            return self.stand_again(key, later).await;
                        }
                        sent => sent?,
                    }
                    self.hold_on(of.item).await?;
                }
            }
        }
        let (event, form) = match (newest, stands) {
            (None, _) => (asked.one.event, asked.patient.clone()),
            (Some(newest), Some(_)) => (newest.one.event, newest.patient.clone()),
            (Some(newest), None) => {
                let named = WHO.iter().take(2).copied().flatten().copied();
                let named: Vec<&str> = named.collect();
                let form = with_members(&newest.patient, &asked.patient, &named);
                (newest.one.event, form)
            }
        };
        // What came in between is older than the newest, and adds a death to it at most.
        let is_older = |one: &&Told<'_>| {
            one.is_passed
                || asked.is_of_the_person(one)
                || one.is_of_the_person(asked)
                || newest.is_some_and(|newest| one.is_of_the_person(newest))
        };
        let between = later.iter().take(passed.unwrap_or_default());
        let between: Vec<&Told<'_>> = between.filter(is_older).collect();
        let mut told = vec![asked];
        told.extend(&between);
        let cleared: Vec<Uuid> = between.iter().map(|one| one.one.event).collect();
        // What passed is in the index as it is, where the refused one never went there.
        let is_sent = newest.is_none() || is_answered_here && stands.is_some();
        let taken = self.taken(of, (event, &form), (&told, is_sent)).await;
        match taken {
            // It is asked about by itself, and its death is told as one that waits.
            Err(why) if why.failure == Failure::Poisoned && !is_answered_here => {
                return self.stand_again(key, later).await;
            }
            taken => taken?,
        }
        if !cleared.is_empty() {
            let inbox = self.inbox.as_ref().ok_or_else(unavailable)?;
            let stored = clear_each(inbox.pool(), &cleared).await;
            stored.map_err(|_unwritten| unavailable())?;
            later.retain(|one| !cleared.contains(&one.one.event));
        }
        Ok(())
    }

    /// Settles what the correction `by` leaves of `later`, where it stood at `at`, now that the index
    /// took it: the death that stands goes along with it, and what it says again, or what passed
    /// before it, is done with. Returns the events whose records can be cleared, its own the first.
    ///
    /// # Errors
    /// Returns the failure of something that may answer later.
    pub(super) async fn put_right(
        &self,
        of: Of<'_>,
        (at, by): (usize, &Told<'_>),
        later: &mut VecDeque<Told<'_>>,
    ) -> Result<Vec<Uuid>, Failed> {
        self.taken(of, (by.one.event, &by.patient), (&[by], true))
            .await?;
        let mut through = vec![by.one.event];
        let mut place = 0;
        later.retain(|between| {
            let is_again =
                place < at && (between.is_passed || between.is_said_again(std::iter::once(by)));
            place = place.saturating_add(1);
            if is_again {
                through.push(between.one.event);
            }
            !is_again
        });
        if later.iter().any(|one| one.is_passed) {
            self.stand_again(&of.item.key, later).await?;
        }
        Ok(through)
    }

    /// Notes under the number the deaths that `told` state and that were not noted when they came,
    /// the oldest first, now that the index took them, and sends the index `form` of `event` with
    /// the death that stands, unless that says nothing else than what `is_sent` already.
    ///
    /// The index is sent it before the death is noted, and both are done again when one fails.
    pub(super) async fn taken(
        &self,
        of: Of<'_>,
        (event, form): (Uuid, &Value),
        (told, is_sent): (&[&Told<'_>], bool),
    ) -> Result<(), Failed> {
        let key = &of.item.key;
        let store = self.store.as_ref();
        let row = DeathRecord::key(store, (&key.tenant, &key.entity));
        let held = placed::read::<DeathRecord>(store, &row).await;
        let held = held.map_err(|_unread| unnoted())?;
        let (after, stood) = held.map_or((None, DeathRecord::default()), |held| {
            (Some(held.revision), held.record)
        });
        let mut next = stood.clone();
        for one in told.iter().copied() {
            note(&mut next, one);
        }
        let mut settled = form.clone();
        let (noted, others): (Vec<&Told<'_>>, Vec<&Told<'_>>) =
            (told.iter().copied()).partition(|one| refused_of(&one.patient).is_some());
        if !speaks_of_death(form) || noted.iter().any(|one| one.one.event == event) {
            // What came through the intake itself was noted then, unless nothing notes it.
            let unnoted = others.iter().rev().find_map(|one| death_of(&one.patient));
            let unnoted = unnoted.filter(|_| next.denied.is_none() && next.taken_back.is_none());
            follow(&mut settled, next.death().or(unnoted).as_ref());
        }
        if !is_sent || settled != *form {
            self.sent(of, event, &settled).await?;
            self.hold_on(of.item).await?;
        }
        if next == stood {
            return Ok(());
        }
        next.given = next.death();
        let written = placed::write(store, &row, &next, after).await;
        match written {
            Ok(true) => Ok(()),
            Ok(false) | Err(_) => Err(unnoted()),
        }
    }

    /// Returns the record of `next` with the death that stands under the number, when it
    /// says nothing of one and nobody is asked whose the number is: it can have waited since before
    /// the death was known. A death that one of `later` states is left to that one.
    async fn completed(
        &self,
        of: Of<'_>,
        next: &Told<'_>,
        later: &VecDeque<Told<'_>>,
    ) -> Result<Value, Failed> {
        let key = &of.item.key;
        let as_it_came = || next.patient.clone();
        let is_told_later = |one: &Told<'_>| !one.is_passed && says_death(&one.patient);
        if speaks_of_death(&next.patient) || later.iter().any(is_told_later) {
            return Ok(as_it_came());
        }
        let store = self.store.as_ref();
        let row = DeathRecord::key(store, (&key.tenant, &key.entity));
        let held = placed::read::<DeathRecord>(store, &row).await;
        let held = held.map_err(|_unread| unnoted())?;
        let Some(death) = held.and_then(|held| held.record.death()) else {
            return Ok(as_it_came());
        };
        if self.is_asked_about(key, true).await? {
            return Ok(as_it_came());
        }
        let number = local_of(of.tenant, &key.entity)?;
        let stated = Stated::of(&next.patient);
        let system = OnBehalfOf::System;
        let compared = self.identity.holder_compared(&number, &stated, &system);
        if held_by(compared.await)?.compared != Compared::Same {
            return Ok(as_it_came());
        }
        let mut patient = as_it_came();
        follow(&mut patient, Some(&death));
        Ok(patient)
    }

    /// Applies each of `later`, up to the next merge, that is beyond doubt of the patient who has the
    /// number, although `refused` was refused for `why`, a question about whose the number is.
    ///
    /// It has to say something else of its patient than the refused one does. One that the index
    /// refuses waits with the others.
    ///
    /// # Errors
    /// Returns the failure of something that may answer later.
    pub(super) async fn pass(
        &self,
        of: Of<'_>,
        (refused, why): (&Told<'_>, &str),
        later: &mut VecDeque<Told<'_>>,
    ) -> Result<(), Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(());
        };
        if !OPEN_QUESTIONS.contains(&why) || is_merge(&refused.patient) {
            return Ok(());
        }
        let asked = Stated::of(&refused.patient);
        let mut since = None;
        for next in later.iter_mut() {
            if next.lets_nothing_by() {
                break;
            }
            if next.is_passed {
                since = since.max(next.one.stamp);
                continue;
            }
            if next.is_older_than(since) || Stated::of(&next.patient).can_be(&asked) {
                continue;
            }
            if !self.is_applied_beside(of, next).await? {
                continue;
            }
            let stored = inbox.let_pass(&of.item.key, next.one.event).await;
            stored.map_err(|_unwritten| unavailable())?;
            next.is_passed = true;
            since = since.max(next.one.stamp);
        }
        Ok(())
    }

    /// Applies `next` beside an open question when it is beyond doubt of the patient who has the
    /// number, and returns whether it was applied: one that the index refuses is not.
    ///
    /// # Errors
    /// Returns the failure of something that may answer later.
    pub(super) async fn is_applied_beside(
        &self,
        of: Of<'_>,
        next: &Told<'_>,
    ) -> Result<bool, Failed> {
        if !self.is_surely_the_holder(of, &next.patient).await? {
            return Ok(false);
        }
        self.hold_on(of.item).await?;
        let passes = (next.one.event, &next.patient);
        match self.taken(of, passes, (&[], false)).await {
            Ok(()) => Ok(true),
            Err(why) if why.failure == Failure::Transient => Err(why),
            Err(_refused) => Ok(false),
        }
    }

    /// Whether `patient` is beyond doubt the one patient who has the number of the item.
    async fn is_surely_the_holder(&self, of: Of<'_>, patient: &Value) -> Result<bool, Failed> {
        let entity = of.item.key.entity.as_str();
        let number = local_of(of.tenant, entity)?;
        let patient = typed(&minimised(patient, of.tenant, entity))?;
        let system = OnBehalfOf::System;
        let sure = (self.identity).is_surely_the_holder(&number, &patient, &system);
        held_by(sure.await)
    }

    /// Whether `next` can be of the patient who has the number of the item, and not of the one that
    /// `refused` is about.
    pub(super) async fn can_be_the_holder(
        &self,
        of: Of<'_>,
        next: &Told<'_>,
        refused: &Told<'_>,
    ) -> Result<bool, Failed> {
        if !refused.can_be_replaced_by(next) {
            return Ok(true);
        }
        let number = local_of(of.tenant, of.item.key.entity.as_str())?;
        let (told, asked) = (Stated::of(&next.patient), Stated::of(&refused.patient));
        let system = OnBehalfOf::System;
        let can_be = (self.identity).can_be_the_holder(&number, (&told, &asked), &system);
        held_by(can_be.await)
    }

    /// Sends `patient` of `event`, as [`Apply::upsert_resolved`] does.
    async fn sent(&self, of: Of<'_>, event: Uuid, patient: &Value) -> Result<(), Failed> {
        let event = (of.item, Some(event));
        self.upsert_resolved(of.source, of.tenant, event, patient)
            .await
    }

    /// Has what passed a question stand in `later` as what was not applied yet: each has its turn
    /// again.
    pub(super) async fn stand_again(
        &self,
        key: &WorkKey,
        later: &mut VecDeque<Told<'_>>,
    ) -> Result<(), Failed> {
        let inbox = self.inbox.as_ref().ok_or_else(unavailable)?;
        let stored = inbox.stand_again(key).await;
        stored.map_err(|_unwritten| unavailable())?;
        for one in later {
            one.is_passed = false;
        }
        Ok(())
    }
}

impl InboxStore {
    /// Notes that `event` of the item `key` was applied while a person is asked about one before it.
    /// It keeps its record and its place, and its time orders nothing yet: a correction of the one
    /// in question can have been recorded before it.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    async fn let_pass(&self, key: &WorkKey, event: Uuid) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        sqlx::query("UPDATE inbound_event SET passed_at = now() WHERE id = $1")
            .bind(event)
            .execute(&mut *tx)
            .await?;
        // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so the greatest came last.
        sqlx::query(
            "UPDATE inbound_work SET applied_event_id = GREATEST(applied_event_id, $4), \
               changes = changes + 1 \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(event)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    /// Takes back of every event of `key` that it passed a question.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    async fn stand_again(&self, key: &WorkKey) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE inbound_event SET passed_at = NULL \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND passed_at IS NOT NULL",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}
