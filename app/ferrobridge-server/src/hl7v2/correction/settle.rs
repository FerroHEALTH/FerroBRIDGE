// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Settles the results of a message, one order after the other, and once more without
//! each one that is held back (`Held`).

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::lines::Lines;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::bundle::{Entry, of_kind, paired};
use super::fault::Fault;
use super::held::{self, Held};
use super::moment;
use super::patient::Patient;
use super::read::{Order, STATUS_ALONE, Unit, orders};
use super::refusal::{Reach, Refusal, Unsettled, Why};
use super::sent::Sent;
use super::stored::{ORDER_WAIT, REPORT, RESULT, Settling};
use super::withdrawn::{all_ordered, changed_before, message_of};
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::local_values::Types;
use crate::hl7v2::measured::unstored;
use crate::hl7v2::origin;
use crate::hl7v2::panels::Panels;
use crate::identity::message::MessageKey;
use crate::identity::placed::Key;
use crate::identity::result::ResultRecord;

/// Returns the results of a `message` that say that one sent before is final now and
/// nothing else, with or without a value beside it, as a [`held::Fault`] when there is one.
pub(in crate::hl7v2) fn status_alone(message: &Message) -> Option<held::Fault> {
    origin::with_status(message, &[STATUS_ALONE])?;
    let results = message.segments().iter().filter(|one| one.id() == "OBX");
    let alone = (1_usize..).zip(results);
    let alone = alone.filter(|(_, result)| result.text(11) == Some(STATUS_ALONE));
    let alone: Vec<usize> = alone.map(|(sequence, _)| sequence).collect();
    (!alone.is_empty()).then_some(held::Fault::StatusAlone(alone))
}

/// Settles what the results of `message`, whose maps wrote `bundle`, do to the
/// ones `facade` stored before, asking `ingest` whose record they stand in.
///
/// `sender` is the sending application and facility of the message's route, and
/// `key` what an earlier delivery of the message is known by. A
/// [`Run::Trial`] claims no order and asks for no pseudonym. A delivery waits
/// for another message about the same order, [`ORDER_WAIT`] at most.
///
/// `faults` are what the message alone shows of its results. A result that is refused is
/// held back and the others are settled again without it, when the message `is_parted`:
/// the failures queue is there to list it (`Held`).
///
/// # Errors
///
/// Returns [`Unsettled`] for a message a person or its sender has to look at,
/// and for a map, an index or a CDR that did not answer. Nothing is stored
/// then.
pub(in crate::hl7v2) async fn settle<'f>(
    facade: &'f Facade,
    ingest: &Ingest<'_>,
    (message, (bundle, types), zones): (&Message, (&Value, &Types), &Zones<'_>),
    (sender, key, run): ((&str, &str), Option<&MessageKey>, Run),
    (faults, is_parted): (&[held::Fault], bool),
) -> Result<Settling<'f>, Unsettled> {
    let panels = Panels::of(message, bundle).unwrap_or_default();
    let found = orders(message, sender, facade.store(), zones);
    let results = of_kind(bundle, RESULT);
    let pairs = paired(message, &results);
    let mut held = Held::new(message, &found, facade.store());
    let is_listed = is_parted;
    let is_parted = is_parted && held.is_possible(pairs.as_deref());
    let mut first = None;
    if let Some(fault) = faults.first() {
        if !is_parted || !faults.iter().all(|fault| held.fault(fault)) {
            return Err(Unsettled::Unstorable(fault.clone(), None));
        }
        // Without its line the report would read as complete.
        if !held.is_named(pairs.as_deref()) {
            return Err(Unsettled::Unstorable(fault.clone(), None));
        }
        first = Some(Unsettled::Unstorable(fault.clone(), None));
    }
    all_ordered(message, &found)?;
    if found.is_empty() {
        let mut settling = Settling::new(bundle);
        settling.panels = panels;
        return Ok(settling);
    }
    let (mut before, mut of_message) = (BTreeSet::new(), None);
    if let Some(key) = key.filter(|_| found.iter().any(|order| !order.withdrawn.is_empty())) {
        before = changed_before(facade.store(), bundle, key).await?;
        of_message = Some(message_of(facade.store(), key));
    }
    let keys = found.iter().filter_map(|order| key_of(facade, order));
    let claimed: BTreeSet<String> = keys.map(|key| key.claim()).collect();
    let mut claim = None;
    if run == Run::Delivery {
        let sequence = found.first().map_or(1, |order| order.sequence);
        let claimed = facade.claims().claim_within(claimed, ORDER_WAIT).await;
        claim =
            Some(claimed.map_err(|_held| {
                Unsettled::Refused(Refusal::new(Why::Busy, ("OBR", sequence, 3)))
            })?);
    }
    let further: BTreeSet<usize> = Lines::of(message).further().into_keys().collect();
    let mut patient = Patient::Unasked(run);
    let mut rows = Vec::new();
    // Each pass holds more back or is the last.
    let (mut settling, refused) = loop {
        let mut settling = Settling::new(bundle);
        settling.changed_before.clone_from(&before);
        settling.message.clone_from(&of_message);
        settling.key = key.cloned();
        settling.further.clone_from(&further);
        settling.types.clone_from(types);
        settling.panels.clone_from(&panels);
        settling.unstored_times = unstored(message, zones).into_keys().collect();
        settling.rows = std::mem::take(&mut rows);
        settling.hold(&held, (bundle, pairs.as_deref()))?;
        let asked = (ingest, bundle, &mut patient);
        let settled = settling.pass(facade, asked, held.settled(), pairs.as_deref());
        match (Box::pin(settled).await, first.take()) {
            (Ok(()), refused) => {
                let is_met = held.meets(&settling.stood);
                // Another copy of what the bridge does not find again would come with each message.
                let is_whole = !settling.beside.is_empty() || (is_met && held.left().is_empty());
                match refused {
                    Some(refused) if is_whole => break (settling, refused),
                    refused => first = refused,
                }
                if is_met {
                    rows = settling.rows_again();
                    continue;
                }
                settling.results = results.iter().map(|(place, _, _)| *place).collect();
                if run == Run::Delivery {
                    let asked = (ingest, bundle, &mut patient);
                    Box::pin(settling.dispute(facade, asked, &held)).await?;
                }
                settling.claim = claim;
                settling.held = held.results;
                return Ok(settling);
            }
            (Err(Unsettled::Refused(refusal)), refused) if is_listed => {
                let is_held = held.refusal(&refusal) && is_parted;
                let is_of_message = refusal.reach == Reach::Message;
                let refusal = Unsettled::Refused(refusal);
                if !is_held {
                    let refused = refused.unwrap_or(refusal);
                    if is_of_message {
                        return Err(refused);
                    }
                    break (settling, refused);
                }
                first = Some(refused.unwrap_or(refusal));
                rows = settling.rows_again();
            }
            (Err(error), _) => return Err(error),
        }
    };
    if run == Run::Trial {
        return Err(refused);
    }
    settling.rows = settling.rows_again();
    let asked = (ingest, bundle, &mut patient);
    Err(Box::pin(settling.refuse(facade, asked, held, refused)).await)
}

/// Returns what the row of `order` is found by, `None` without a filler number.
fn key_of(facade: &Facade, order: &Order<'_>) -> Option<Key> {
    let (issuer, number) = order.number?;
    Some(Key::of::<ResultRecord>(facade.store(), issuer, number))
}

/// Returns the results of `order` with their entries and its `key`, `None` when
/// they are stored as new ones and not remembered. `pairs` are the entries of each OBX, which
/// those at the places `further` have none of.
///
/// # Errors
///
/// Returns the refusal of a correction that is not told for certain.
fn readable<'b>(
    order: &Order<'_>,
    key: Option<Key>,
    (pairs, further): (Option<&[Option<Entry<'b>>]>, &BTreeSet<usize>),
) -> Result<Option<(Vec<Sent<'b>>, Key)>, Unsettled> {
    let correction = order.units.iter().find(|unit| unit.said.status.corrects());
    let Some(key) = key else {
        return correction.map_or(Ok(None), |_| {
            Err(Unsettled::Refused(Refusal::new(
                Why::Unnumbered,
                ("OBR", order.sequence, 3),
            )))
        });
    };
    let unclear = |unit: &Unit| {
        Unsettled::Refused(Refusal::new(
            Why::Unpaired,
            ("OBX", unit.segments.first().copied().unwrap_or(1), 3),
        ))
    };
    let Some(pairs) = pairs else {
        return correction.map_or(Ok(None), |unit| Err(unclear(unit)));
    };
    let mut sent = Vec::with_capacity(order.units.len());
    for unit in &order.units {
        let entries: Vec<Entry<'b>> = unit
            .segments
            .iter()
            .filter_map(|sequence| *pairs.get(sequence.checked_sub(1)?)?)
            .collect();
        let lines = unit
            .segments
            .iter()
            .filter(|place| !further.contains(place));
        if entries.len() == lines.count() {
            let unit = unit.clone();
            sent.push(Sent { unit, entries });
        } else if unit.said.status.corrects() {
            return Err(unclear(unit));
        }
    }
    Ok((!sent.is_empty()).then_some((sent, key)))
}

impl<'f> Settling<'f> {
    /// Settles what each of `orders` does, asking `ingest` whose record its results stand
    /// in. `pairs` are the entries of each OBX in `bundle`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the first result that is refused.
    async fn pass(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        orders: Vec<Order<'_>>,
        pairs: Option<&[Option<Entry<'_>>]>,
    ) -> Result<(), Unsettled> {
        for mut order in orders {
            let key = key_of(facade, &order);
            if let Some(key) = key.clone().filter(|_| order.child.is_some()) {
                let row = self.row(facade, key).await?;
                let row = self.rows.get(row);
                order.test = order.test_in(row.map_or(&[], |row| &row.record.reports));
            }
            if let Some(key) = key.clone() {
                let row = self.row(facade, key).await?;
                if let Some(row) = self.rows.get(row) {
                    let unstored = moment::join(&mut order, &row.record);
                    self.unstored_times.extend(unstored);
                }
            }
            self.drop_entries(&order, pairs)?;
            let told = readable(&order, key.clone(), (pairs, &self.further))?;
            let withdrawal = if order.withdrawn.is_empty() {
                None
            } else {
                let unnumbered = Why::Withdrawal(Fault::Unnumbered);
                let unnumbered = Refusal::new(unnumbered, ("OBR", order.sequence, 3));
                let key = key.ok_or(Unsettled::Refused(unnumbered))?;
                let row = self.row(facade, key).await?;
                self.find_devices(row, &order.test, order.withdrawn.iter_mut().collect())?;
                let asked = (ingest, bundle, &mut *patient);
                let entries = pairs.unwrap_or_default();
                Some(Box::pin(self.meant(facade, asked, (row, &order), entries)).await?)
            };
            if let Some((mut sent, key)) = told {
                self.restate(&sent);
                let row = self.row(facade, key).await?;
                let units = sent.iter_mut().map(|one| &mut one.unit).collect();
                self.find_devices(row, &order.test, units)?;
                let asked = (ingest, bundle, &mut *patient);
                Box::pin(self.apply(facade, asked, (row, &order), sent)).await?;
            }
            if let Some(withdrawal) = withdrawal {
                let reports = of_kind(bundle, REPORT);
                Box::pin(self.take_back(facade, (ingest, bundle), withdrawal, &reports)).await?;
            }
        }
        self.pass_held(bundle);
        Ok(())
    }
}
