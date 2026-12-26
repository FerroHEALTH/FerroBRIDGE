// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was settled, for the message as a whole: how it is stored, what its
//! sender is told, and the rows it leaves.

use std::borrow::Cow;
use std::collections::BTreeSet;

use fhir_types::codec::Value;

use super::Settling;
use crate::facade::Facade;
use crate::facade::ingest::{Ingest, Ingested, Provenance, Refused, UnmappedEntries};
use crate::hl7v2::collection;
use crate::hl7v2::correction::bundle::restated;
use crate::hl7v2::correction::recorded::{committed, place, stored};
use crate::hl7v2::correction::withdrawn::Emptied;
use crate::identity::placed;
use crate::identity::result::Stored;
use crate::identity::store::StoreError;

/// What holds the time of a report in the record. The sender is not told that
/// the one that stands for a time nobody states is not stored.
const OF_THE_TIME: [&str; 3] = ["time", "origin", "start_time"];

impl Settling<'_> {
    /// Returns `bundle`, the message's, as it is stored: what was corrected
    /// before keeps the status of its correction, and a report whose time is
    /// known keeps it.
    #[must_use]
    pub fn stated<'b>(&self, bundle: &'b Value) -> Cow<'b, Value> {
        if self.kept.is_empty() && self.stands_in.is_empty() {
            return Cow::Borrowed(bundle);
        }
        let mut stated = restated(bundle, &self.kept);
        for place in &self.stands_in {
            collection::stand_in(&mut stated, *place);
        }
        Cow::Owned(stated)
    }

    /// Returns `ingest` doing what the message does: passing over what the
    /// record holds already and changing what stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        if self.passed.is_empty() && self.corrected.is_empty() {
            return ingest;
        }
        let emptied = self.emptied.iter().map(|one| one.container.clone());
        let checked = self.emptied.iter().filter_map(|one| one.checked.as_ref());
        ingest
            .with_results(self.passed.clone(), self.corrected.clone())
            .with_withdrawals(emptied.collect())
            .with_checked(checked.cloned().collect())
    }

    /// How many results the message takes back.
    #[must_use]
    pub fn taken_back(&self) -> usize {
        self.taken_back.len()
    }

    /// The compositions the message takes back whole.
    #[must_use]
    pub fn emptied(&self) -> &[Emptied] {
        &self.emptied
    }

    /// Whether nothing of the message is to be stored: the record holds every
    /// result of it already, or none of them is to stand.
    #[must_use]
    pub fn whole(&self) -> bool {
        !self.passed.is_empty() && self.corrected.is_empty() && self.results.is_subset(&self.passed)
    }

    /// Whether the message, which wrote `bundle`, holds results that stand at a
    /// time nobody states.
    #[must_use]
    pub fn is_untimed(&self, bundle: &Value) -> bool {
        let goes = self.whole() && !self.emptied.is_empty();
        !goes && collection::is_untimed(&self.stated(bundle))
    }

    /// Whether the message is about a result the bridge stored before.
    #[must_use]
    pub fn meets(&self) -> bool {
        !(self.passed.is_empty() && self.corrected.is_empty())
    }

    /// Lets go of the claim on the numbers, for a message that waits: another
    /// one about the same order is not held up by it, and what this one does is
    /// settled again after the wait.
    pub fn release(&mut self) {
        self.claim = None;
    }

    /// Holds what the message changes against what stands, asking `ingest`,
    /// which applies this ([`Settling::apply_to`]): a change that only adds to a
    /// report and adds nothing is passed over, and what the record would not
    /// hold of the message is noted.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a composition that cannot be read or does not
    /// hold a result where it was stored.
    pub async fn compare(
        &mut self,
        ingest: &Ingest<'_>,
        (bundle, unmapped, provenance): (&Value, UnmappedEntries, &Provenance),
    ) -> Result<(), Refused> {
        let bundle = self.stated(bundle).into_owned();
        for (place, mut found) in ingest.compare(&bundle, unmapped, provenance).await? {
            if self.untimed.contains(&place) {
                for names in [&mut found.new, &mut found.unkept] {
                    names.retain(|name| !OF_THE_TIME.contains(&name.as_str()));
                }
            }
            let superseded = self.additions.get(&place).is_some_and(|one| one.superseded);
            self.left_out
                .extend(if superseded { found.new } else { found.unkept });
            if found.changes && !superseded {
                continue;
            }
            if let Some(addition) = self.additions.remove(&place) {
                self.corrected.remove(&place);
                self.passed.insert(place);
                self.passed.extend(addition.entries);
                self.left_out.extend(addition.names);
            }
        }
        Ok(())
    }

    /// Returns the name of each thing the message says that the record does not
    /// take in: a segment of the message, or what it is in the record.
    #[must_use]
    pub const fn left_out(&self) -> &BTreeSet<String> {
        &self.left_out
    }

    /// Returns what of the message is not kept, when a specimen of a report the
    /// message is a part of is told more of.
    #[must_use]
    pub const fn unkept(&self) -> Option<&'static str> {
        if self.unkept {
            Some(
                "the record holds this specimen from an earlier message and keeps it as it is: what this message adds to it is not stored",
            )
        } else {
            None
        }
    }

    /// Records where `ingested` stored the results of the message, `None` when it
    /// only took results back.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub async fn record(
        self,
        facade: &Facade,
        ingested: Option<&Ingested>,
    ) -> Result<bool, StoreError> {
        // The claim is held until the rows are written.
        let _claim = self.claim;
        let mut rows = self.rows;
        let mut changed = BTreeSet::new();
        for set in self.set {
            let Some((entry, nodes)) = ingested.and_then(|ingested| stored(ingested, &set.urls))
            else {
                continue;
            };
            let Some(row) = rows.get_mut(set.row) else {
                continue;
            };
            changed.insert(set.row);
            place(
                &mut row.record,
                (entry, &set.test),
                (set.frame, set.whole),
                Stored {
                    what: set.unit.said.what,
                    value: set.unit.said.value,
                    content: set.unit.said.content,
                    mark: set.unit.said.mark,
                    finality: set.unit.said.status.finality(),
                    corrected: set.corrected,
                    at: set.unit.said.at,
                    until: set.unit.said.until,
                    timed: set.unit.timed,
                    nodes,
                },
            );
        }
        for one in self.taken_back {
            if let Some(row) = rows.get_mut(one.row) {
                changed.insert(one.row);
                one.mark(&mut row.record);
            }
        }
        // A message that only takes results back leaves a version too.
        for (index, row) in rows.iter_mut().enumerate() {
            if ingested.is_some_and(|ingested| committed(&mut row.record, ingested)) {
                changed.insert(index);
            }
        }
        for index in changed {
            if let Some(row) = rows.get(index)
                && !placed::write(facade.store(), &row.key, &row.record, row.after).await?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
