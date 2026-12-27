// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One result of a message with the entries the maps wrote for it.

use super::bundle::Entry;
use super::plan::Status;
use super::read::Unit;
use super::refusal::{Refusal, Unsettled, Why};

/// A result of an order with its entries.
pub(super) struct Sent<'b> {
    /// What the message says of it.
    pub(super) unit: Unit,
    /// Its entries.
    pub(super) entries: Vec<Entry<'b>>,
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
}
