// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result of a message with the entries the maps wrote of it.

use super::bundle::Entry;
use super::plan::Status;
use super::read::{Order, Unit};
use super::refusal::{Refusal, Unsettled, Why};
use crate::identity::placed::{Digest, Key};
use crate::identity::result::Mark;

/// A result of an order with its entries.
pub(super) struct Sent<'b> {
    /// What the message says of it.
    pub(super) unit: Unit,
    /// Its entries, none for one that is taken back without its value.
    pub(super) entries: Vec<Entry<'b>>,
    /// The entries of the result it replaces, which the message takes back.
    pub(super) replaced: Vec<Entry<'b>>,
}

impl Sent<'_> {
    /// Returns the `fullUrl` of each entry.
    pub(super) fn urls(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|(_, url, _)| (*url).to_owned())
            .collect()
    }

    /// Returns the place of each entry.
    pub(super) fn places(&self) -> impl Iterator<Item = usize> {
        self.entries.iter().map(|(place, _, _)| *place)
    }

    /// Returns the refusal `why` of this result, shown by its status.
    pub(super) fn refused(&self, why: Why) -> Unsettled {
        let sequence = self.sequence();
        Unsettled::Refused(Refusal {
            why,
            at: ("OBX", sequence, 11),
        })
    }

    /// Returns the place of its first segment among the OBX segments.
    pub(super) fn sequence(&self) -> usize {
        self.unit.segments.first().copied().unwrap_or(1)
    }

    /// Returns the name the sender knows it by.
    pub(super) fn name(&self) -> String {
        format!("OBX {}", self.sequence())
    }

    /// Whether it corrects one sent before.
    pub(super) fn corrects(&self) -> bool {
        self.unit.said.status == Status::Corrects
    }

    /// Whether it takes one sent before back.
    pub(super) fn withdraws(&self) -> bool {
        self.unit.said.status == Status::Withdraws
    }

    /// Returns the value the message gives of the result it takes back.
    pub(super) fn value_taken_back(&self) -> Option<&Digest> {
        match &self.unit.replaces {
            Some(replaced) => replaced.value.as_ref(),
            None => self.unit.said.value.as_ref().filter(|_| self.withdraws()),
        }
    }

    /// Whether it corrects or takes back one sent before.
    pub(super) fn reaches_back(&self) -> bool {
        self.unit.said.status.reaches_back()
    }

    /// Returns what tells the result it is about from another: that of the one
    /// it takes back, and its own without one.
    pub(super) fn names(&self) -> &Mark {
        let replaced = self.unit.replaces.as_ref();
        replaced.map_or(&self.unit.said.mark, |replaced| &replaced.mark)
    }

    /// Returns the `fullUrl` of each entry that is taken back, so that nothing
    /// of it is to stand.
    pub(super) fn gone(&self) -> impl Iterator<Item = String> {
        let own = self.entries.iter().filter(|_| self.withdraws());
        own.chain(&self.replaced)
            .map(|(_, url, _)| (*url).to_owned())
    }

    /// Whether the message takes the result it is about back, with or without
    /// another in its place.
    pub(super) fn takes_back(&self) -> bool {
        self.withdraws() || self.unit.replaces.is_some()
    }
}

/// Returns the results of `order` with their entries and its `key`, `None` when
/// they are stored as new ones and not remembered.
///
/// # Errors
///
/// Returns the refusal of a correction that is not told for certain.
pub(super) fn readable<'b>(
    order: &Order<'_>,
    key: Option<Key>,
    pairs: Option<&[Option<Entry<'b>>]>,
) -> Result<Option<(Vec<Sent<'b>>, Key)>, Unsettled> {
    let correction = order
        .units
        .iter()
        .find(|unit| unit.said.status.reaches_back());
    let Some(key) = key else {
        return correction.map_or(Ok(None), |_| {
            Err(Unsettled::Refused(Refusal {
                why: Why::Unnumbered,
                at: ("OBR", order.sequence, 3),
            }))
        });
    };
    let unclear = |unit: &Unit| {
        Unsettled::Refused(Refusal {
            why: Why::Unpaired,
            at: ("OBX", unit.segments.first().copied().unwrap_or(1), 3),
        })
    };
    let Some(pairs) = pairs else {
        return correction.map_or(Ok(None), |unit| Err(unclear(unit)));
    };
    let takes_back = order
        .units
        .iter()
        .any(|unit| unit.said.status == Status::Withdraws || unit.replaces.is_some());
    let entries_of = |segments: &[usize]| -> Vec<Entry<'b>> {
        segments
            .iter()
            .filter_map(|sequence| *pairs.get(sequence.checked_sub(1)?)?)
            .collect()
    };
    let mut sent = Vec::with_capacity(order.units.len());
    for unit in &order.units {
        let entries = entries_of(&unit.segments);
        // The maps leave out a result without a value, and one that is taken back needs none.
        if entries.len() == unit.segments.len() || unit.said.status == Status::Withdraws {
            let replaces = unit.replaces.as_ref();
            sent.push(Sent {
                unit: unit.clone(),
                entries,
                replaced: replaces.map_or_default(|one| entries_of(&one.segments)),
            });
        } else if unit.said.status == Status::Corrects || (takes_back && !entries.is_empty()) {
            return Err(unclear(unit));
        }
    }
    Ok((!sent.is_empty()).then_some((sent, key)))
}
