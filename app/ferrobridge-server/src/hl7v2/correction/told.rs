// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender of results is told of what became of them.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::answer::{
    Aside, DEVICE_LEFT_OUT, FILE_REPLACED_ALONE, FILE_STAYS, NOT_FOUND_AGAIN, REMARK_BESIDE,
    REMARK_REPLACED, UNIT_STAYS,
};
use super::bundle::{corrected, listed, of_kind, open_results};
use super::changes::Planned;
use super::held::HeldBack;
use super::listed::Replaced;
use super::moment::TIME_UNSTORED;
use super::plan::Plan;
use super::recorded::unfound;
use super::sent::Sent;
use super::stored::{REPORT, RESULT, Settling};
use crate::facade::ingest::Ingested;
use crate::facade::ingest::files::Apart;
use crate::facade::ingest::remarks::Remarked;
use crate::hl7v2::pending::Listing;
use crate::hl7v2::status::{CORRECTED_UNFINISHED, UNFINISHED};
use crate::identity::result::Report;
use crate::identity::wording::Likeness;

/// A report with a result that is not final: its `fullUrl`, its own and those of these
/// results, and what its sender is told.
pub type Unfinished<'b> = (&'b str, BTreeSet<&'b str>, &'static str);

impl Settling<'_> {
    /// Notes `why` for the sender at those of the results `sent` that `report` has.
    pub(super) fn note(&mut self, report: &Report, sent: &[Sent<'_>], why: &'static str) {
        let stands = |one: &&Sent<'_>| {
            let mut results = report.results.iter();
            results.any(|stored| stored.what == one.unit.said.what)
        };
        let again = sent.iter().filter(stands);
        let places = again.map(|one| Location::segment("OBX", one.sequence()));
        self.again.push((places.collect(), why));
    }

    /// Notes for the sender each of `sent` that names no device while the one of `report`
    /// it takes the place of does.
    pub(super) fn note_devices(&mut self, report: &Report, sent: &[Sent<'_>]) {
        let unnamed = sent.iter().filter(|one| {
            one.unit.said.mark.device.is_none()
                && report
                    .results
                    .iter()
                    .any(|stored| stored.what == one.unit.said.what && stored.mark.device.is_some())
        });
        let places = unnamed.map(|one| Location::segment("OBX", one.sequence()).with_field(18));
        let places: Vec<Location> = places.collect();
        if !places.is_empty() {
            self.again.push((places, DEVICE_LEFT_OUT));
        }
    }

    /// Notes for the sender each of `planned` that leaves the unit out of a number that stands
    /// with one and stays as it is.
    pub(super) fn note_units(&mut self, planned: &[Planned<'_, '_>]) {
        let stays = planned.iter().filter(|(one, stood, plan)| {
            matches!(plan, Some(Plan::Same | Plan::Kept))
                && stood.is_some_and(|stored| {
                    let said = one.unit.said.wording();
                    said.likeness(stored.wording()) == Likeness::LeavesUnitOut
                })
        });
        let places: Vec<usize> = stays
            .flat_map(|(one, _, _)| one.unit.segments.iter().copied())
            .collect();
        if places.is_empty() {
            return;
        }
        let at = |sequence: &usize| Location::segment("OBX", *sequence).with_field(6);
        self.again
            .push((places.iter().map(at).collect(), UNIT_STAYS));
        // It is not told as a number that is stored as a text.
        self.listing.past.extend(places);
    }

    /// Returns what the sender is told of the results `ingested` holds and that are not
    /// found again in their composition.
    #[must_use]
    pub fn unfound(&self, ingested: &Ingested) -> Option<Aside> {
        let lost = self
            .set
            .iter()
            .filter(|set| unfound(ingested, &set.urls).is_some());
        let places = lost.flat_map(|set| &set.unit.segments);
        let places: Vec<Location> = places
            .map(|sequence| Location::segment("OBX", *sequence))
            .collect();
        (!places.is_empty()).then_some((places, NOT_FOUND_AGAIN))
    }

    /// Returns the place of each OBX of a result that a newer message set, or that is held
    /// back, or whose number stands already with its unit, so nothing of it is stored.
    #[must_use]
    pub const fn passed_over(&self) -> &BTreeSet<usize> {
        &self.listing.past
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

    /// Returns what the sender is told of the results that stood without a time and
    /// come again with one, of those that are not final and meet one that is, of those
    /// that are taken back, and of those that take a verified part away, each with the
    /// places of them.
    #[must_use]
    pub fn again(&self) -> Vec<Aside> {
        let outranked = self.outranked.iter().map(|one| one.told.clone());
        let told = self.told.iter().chain(&self.again).cloned();
        let gone = self.parts_gone.iter().map(Replaced::told);
        told.chain(outranked)
            .chain(gone)
            .chain(self.time_unstored())
            .collect()
    }

    /// Returns what the sender is told of the times that the record does not hold, `None` when
    /// it holds each. One of a result that is not stored is no time that is lost.
    fn time_unstored(&self) -> Option<Aside> {
        let held: BTreeSet<usize> = self
            .held
            .iter()
            .flat_map(HeldBack::results)
            .copied()
            .collect();
        let times = self.unstored_times.difference(&held);
        let times = times.filter(|place| !self.dropped_results.contains(place));
        let at: Vec<Location> = times
            .map(|place| Location::segment("OBX", *place).with_field(14))
            .collect();
        (!at.is_empty()).then_some((at, TIME_UNSTORED))
    }

    /// Returns the `fullUrl` of each report of `bundle`, the message's, that changes which
    /// remarks on an order stand, with what its sender is told.
    #[must_use]
    pub fn remarked<'b>(&self, bundle: &'b Value) -> Vec<(&'b str, &'static str)> {
        let reports = of_kind(bundle, REPORT).into_iter();
        reports
            .filter_map(|(place, url, _)| {
                let why = match self.remarked.get(&place)? {
                    Remarked::Beside => REMARK_BESIDE,
                    Remarked::Replaced => REMARK_REPLACED,
                };
                Some((url, why))
            })
            .collect()
    }

    /// Returns the `fullUrl` of each report of `bundle`, the message's, whose stated author
    /// gives way to who ordered the test.
    pub(in crate::hl7v2) fn outdated<'b>(&self, bundle: &'b Value) -> Vec<&'b str> {
        let reports = of_kind(bundle, REPORT).into_iter();
        reports
            .filter(|(place, _, _)| self.outdated.contains(place))
            .map(|(_, url, _)| url)
            .collect()
    }

    /// Returns what the sender is told of the files of the reports of `bundle`, the
    /// message's, that stand apart from the results beside them now, each with the `fullUrl`
    /// of the report and those of the results that changed.
    #[must_use]
    pub fn files<'b>(&self, bundle: &'b Value) -> Vec<(&'b str, &[String], &'static str)> {
        let reports = of_kind(bundle, REPORT).into_iter();
        reports
            .filter_map(|(place, url, _)| {
                let told = self.files.get(&place)?;
                let why = match told.apart {
                    Apart::File => FILE_STAYS,
                    Apart::Results => FILE_REPLACED_ALONE,
                };
                Some((url, told.changed.as_slice(), why))
            })
            .collect()
    }

    /// Returns what the message means for the texts of pending results the queue lists.
    pub(in crate::hl7v2) const fn listing(&self) -> &Listing {
        &self.listing
    }

    /// Returns the final values that take a verified part away.
    pub(in crate::hl7v2) fn parts_gone(&self) -> &[Replaced] {
        &self.parts_gone
    }

    /// Returns the results of `bundle`, the message's, that are not final and meet no
    /// final one, by their `fullUrl`. One that is not stored is none of them.
    pub(super) fn open_results<'b>(&self, bundle: &'b Value) -> BTreeSet<&'b str> {
        let mut open = open_results(bundle);
        let outranked = self.outranked.iter().flat_map(|one| &one.places);
        let outranked: BTreeSet<usize> = outranked.copied().collect();
        for (place, url, _) in of_kind(bundle, RESULT) {
            if outranked.contains(&place) || self.dropped.contains(&place) {
                open.remove(url);
            }
        }
        open
    }

    /// Returns the `fullUrl` of each report of `bundle`, the message's, that is final or
    /// corrected while a result is not final, each with its own and those of its
    /// results that are stored as such, and what its sender is told.
    #[must_use]
    pub fn unfinished<'b>(&self, bundle: &'b Value) -> Vec<Unfinished<'b>> {
        let open = self.open_results(bundle);
        of_kind(bundle, REPORT)
            .into_iter()
            .filter(|(place, _, _)| self.unfinished.contains(place))
            .map(|(place, url, report)| {
                let results = listed(report).filter(|result| open.contains(result));
                let stays = self.kept.contains_key(&place) || corrected(report).is_some();
                let why = if stays {
                    CORRECTED_UNFINISHED
                } else {
                    UNFINISHED
                };
                (url, results.chain([url]).collect(), why)
            })
            .collect()
    }
}
