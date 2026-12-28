// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue lists of a result that is stored and not found again, and of
//! one that stands beside such a one.
//!
//! The person who can correct the record is at the hospital, and the sender alone is told
//! in the acknowledgment. No specification governs a failures queue: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;

use super::answer::{BESIDE_UNFOUND, NOT_FOUND_AGAIN};
use super::recorded::{holder, unfound};
use super::refusal::Unsettled;
use super::sent::Sent;
use super::stored::Settling;
use crate::facade::Facade;
use crate::facade::ingest::Ingested;
use crate::hl7v2::known::open::Open;
use crate::identity::FhirResourceId;

/// A result that is stored beside the same one, which is not found again.
#[derive(Debug)]
pub(super) struct Beside {
    /// The place of its row.
    row: usize,
    /// The test, by its digest.
    what: String,
    /// The place of its first OBX, from one.
    sequence: usize,
    /// The `fullUrl` of each of its entries.
    urls: Vec<String>,
    /// The compositions that hold it already.
    earlier: BTreeSet<String>,
}

impl Settling<'_> {
    /// Notes for the queue that `one`, of the row at `row`, stands beside itself in each of
    /// `lost`, the type and the id of a report.
    pub(super) async fn stands_twice(
        &mut self,
        facade: &Facade,
        (row, one): (usize, &Sent<'_>),
        lost: BTreeSet<(String, String)>,
    ) -> Result<(), Unsettled> {
        let mut earlier = BTreeSet::new();
        for (kind, id) in lost {
            // NOTE: no specification governs this: our own design; a report the map does not know
            // legitimately has no composition to name, and the entry still names the new one.
            let Ok(named) = FhirResourceId::new(&id) else {
                continue;
            };
            if let Some(binding) = facade.store().binding_of(&kind, &named).await? {
                earlier.insert(binding.container(&named)?.value().to_owned());
            }
        }
        self.beside.push(Beside {
            row,
            what: one.unit.said.what.to_string(),
            sequence: one.sequence(),
            urls: one.urls(),
            earlier,
        });
        Ok(())
    }

    /// Returns what the queue lists of the results `ingested` holds and that stand twice or
    /// are not found again: one entry for each order and test, whatever message brings it.
    pub(in crate::hl7v2) fn misplaced(&self, ingested: &Ingested) -> Vec<Open> {
        let key = |kind: &str, row: usize, what: &str| {
            let row = self.rows.get(row)?;
            Some(format!("{kind}/{}/{what}", row.key.claim()))
        };
        let twice = self.beside.iter().filter_map(|one| {
            let composition = holder(ingested, &one.urls)?.version.value().to_owned();
            let earlier: Vec<&str> = one.earlier.iter().map(String::as_str).collect();
            let named = if earlier.is_empty() {
                String::new()
            } else {
                format!(". The earlier one is in {}", earlier.join(" and "))
            };
            Some(Open {
                key: key("result-stands-twice", one.row, &one.what)?,
                code: "result-stands-twice",
                reason: Cow::Owned(format!(
                    "{}: {BESIDE_UNFOUND}{named}",
                    Location::segment("OBX", one.sequence)
                )),
                composition: Some(composition),
                asks: Vec::new(),
            })
        });
        let lost = self.set.iter().filter_map(|set| {
            let entry = unfound(ingested, &set.urls)?;
            let first = set.unit.segments.first().copied().unwrap_or(1);
            Some(Open {
                key: key(
                    "result-not-found-again",
                    set.row,
                    &set.unit.said.what.to_string(),
                )?,
                code: "result-not-found-again",
                reason: Cow::Owned(format!(
                    "{}: {NOT_FOUND_AGAIN}",
                    Location::segment("OBX", first)
                )),
                composition: Some(entry.version.value().to_owned()),
                asks: Vec::new(),
            })
        });
        twice.chain(lost).collect()
    }
}
