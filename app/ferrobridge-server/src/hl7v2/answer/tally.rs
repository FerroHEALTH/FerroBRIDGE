// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one message produced beside its answer: the counts the log names, what
//! its sender is told, and what a person has to look at.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;

use crate::facade::ingest::arrived::Arrived;
use crate::facade::ingest::trial::Trial;
use crate::facade::ingest::{Ingested, Refused};
use crate::failures::same_patient::Decision;
use crate::hl7v2::correction::held::HeldBack;
use crate::hl7v2::known::beside::Looked;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::pending::Listing;
use crate::hl7v2::unsaid::UNSAID;
use crate::hl7v2::untold::fields::SOURCE;
use crate::hl7v2::{
    absent, answer, collection, correction, known, local_values, remarks, times, units, untold,
};
use crate::identity::store::Asked;

/// What a sender is told of a value or a specimen type that is stored, which is not said of
/// one that is not.
const OF_WHAT_IS_STORED: [&str; 5] = [
    absent::WORDS,
    units::NO_UNIT,
    local_values::WITHOUT_SYSTEM,
    local_values::WITHOUT_NAME,
    local_values::NO_CODE,
];

/// What one settled message produced, for the log.
#[derive(Debug, Default)]
pub struct Tally {
    /// The run's counted outcomes by kind, when the run completed.
    pub outcomes: BTreeMap<&'static str, usize>,
    /// The entries the ingest committed.
    pub committed: usize,
    /// The version of the first composition the message is stored in.
    pub composition: Option<String>,
    /// The entries the ingest skipped.
    pub skipped: usize,
    /// The places of what is kept as text beside a vaccination, each with that of
    /// its RXA.
    pub beside: Vec<(usize, Location)>,
    /// The digest of the two people that share its number, when its patient is another person.
    pub people: Option<String>,
    /// What was open about whose its number is before its own registration was handed on.
    pub(in crate::hl7v2) asked_before: Option<Asked>,
    /// What a message that was stored before is refused with when it would store more.
    pub(in crate::hl7v2) unsure: Option<Refused>,
    /// How many resources of each kind a message brings that is refused for its number.
    pub holds: Option<String>,
    /// How many resources of each kind a message brings, for one whose patient nobody knows.
    pub brings: Option<String>,
    /// What an operator said of a refused message: that both are one patient.
    pub(crate) said: Option<Decision>,
    /// The places of the amounts that are not known, and of the units beside them.
    pub unknown_amounts: Vec<Location>,
    /// The date (RXA-3) of each vaccination told from history that cannot be, which
    /// the message is read without.
    pub undated: Vec<Location>,
    /// The time (OBX-14) of each result that is none, which the message is read without.
    pub unread_times: Vec<Location>,
    /// The places of what the record does not hold of where a vaccination was given.
    pub places: Vec<Location>,
    /// Why the visit the message tells of is not kept, when it is not.
    pub visit_unkept: Option<&'static str>,
    /// Whether the message writes a visit and names no clinician by an identifier.
    pub is_unattended: bool,
    /// Why a person should look at the visit or the death the message tells of,
    /// each with its place.
    pub notices: Vec<(Location, &'static str)>,
    /// Why something the message says of a specimen is not kept, when it is not.
    pub specimen_unkept: Option<(Location, &'static str)>,
    /// Whether a report has results whose time nobody states.
    pub untimed: bool,
    /// Each responsible observer whose name is not stored, by the places of OBX-16 that name them
    /// in a report.
    pub other_observers: Vec<Vec<Location>>,
    /// The orders whose results name no clinician, each by its OBR-16, or by the OBX-16 of a
    /// result that stands in no order.
    pub unnamed: Vec<Location>,
    /// Whether the message brings a new allergy or changes one and names no clinician, so that
    /// the system which sent it is its composer.
    pub are_allergies_unnamed: bool,
    /// The vaccinations that name no clinician, each by its RXA-10.
    pub unnamed_vaccinations: Vec<Location>,
    /// Each OBX-19 that holds something and is no time.
    pub unread_analyses: Vec<Location>,
    /// What the sender is told of fields that are read otherwise than they were sent, or
    /// whose text is not stored.
    pub asides: Vec<correction::answer::Aside>,
    /// Each time that names its hour and no minute, stored or not.
    pub hours: Vec<Location>,
    /// The OBX of each result that is still to come and holds a text, from one.
    pub pending: BTreeSet<usize>,
    /// What the results the bridge knows say of those texts, and of the ones listed before.
    pub(in crate::hl7v2) listing: Listing,
    /// The final values that take a verified part of the result they replace away.
    pub(in crate::hl7v2) parts_gone: Vec<correction::listed::Replaced>,
    /// What the message says of a report that stands and the record does not
    /// take in, as its sender is told it.
    pub left_out: Option<String>,
    /// Each performing organisation that is another than the one a report stands
    /// under, by the places of OBX-23 that name it in it.
    pub other_laboratories: Vec<Vec<Location>>,
    /// What the sender is told of results that stood without a time and come again
    /// with one.
    pub again: Vec<correction::answer::Aside>,
    /// The results that are not stored while others of the message are.
    pub(in crate::hl7v2) held: Vec<HeldBack>,
    /// The reports that are final or corrected while a result is not final, by their
    /// `fullUrl`, each with what the sender is told and the places that say why.
    pub unfinished: Vec<(String, correction::answer::Aside)>,
    /// What the sender is told of a document or a vaccination that is stored.
    pub notes: Vec<(Location, known::Note)>,
    /// What of the message a person has to look at.
    pub open: Vec<Open>,
    /// What a person has to know of the patient, which stands when the rest of the
    /// message is refused too.
    pub patient: Vec<Open>,
    /// What an update took out of the record that no read shows, by name, with the segment
    /// of the message that made it.
    pub gone: Vec<(Vec<Location>, String)>,
    /// What the answer needs to tell what of the message is not in the record.
    pub about: untold::About,
    /// What of the message is not in the record.
    pub untold: Vec<untold::Aside>,
}

impl Tally {
    /// Notes what the rows of the message leave to tell its sender and a person.
    pub(in crate::hl7v2) fn look_at(&mut self, stored: Looked) {
        self.notes.extend(stored.notes);
        self.open.extend(stored.open);
        self.listing.settled.extend(stored.over);
    }

    /// Notes what the sender of `message` is told of what the record held before: of its
    /// `results`, of which the maps wrote `bundle`, and of its documents and
    /// vaccinations.
    pub(in crate::hl7v2) fn settled(
        &mut self,
        results: &correction::stored::Settling<'_>,
        known: &known::Settling<'_>,
        (message, bundle): (&Message, &Value),
    ) {
        self.listing = results.listing().clone();
        self.parts_gone = results.parts_gone().to_vec();
        self.specimen_unkept = results.unkept().map(|why| (self.of_a_specimen(), why));
        self.left_out = correction::answer::left_out(results.left_out());
        self.again = results.again();
        let remarked = self.remarked_of(results, bundle);
        self.again.extend(remarked);
        let files = self.files_of(results, bundle);
        self.again.extend(files);
        let outdated = results.outdated(bundle).into_iter();
        let at = |url| vec![self.order_of(url).with_field(16)];
        let outdated: Vec<_> = outdated
            .map(|url| (at(url), super::unnamed::GIVES_WAY))
            .collect();
        self.again.extend(outdated);
        self.held = results.held().to_vec();
        self.unfinished = self.unfinished_of(results, bundle);
        self.untimed = collection::is_untimed(&results.stated(bundle));
        let beside = self.beside.iter().map(|(_, at)| at);
        let told = beside.map(|at| (at.segment.to_string(), at.sequence));
        self.about.told.extend(told);
        self.about.told.extend(known.handled().iter().cloned());
        self.beside.retain(|(rxa, _)| !known.unkept().contains(rxa));
        self.unnamed_vaccinations
            .retain(|at| !known.unkept().contains(&at.sequence));
        self.notes = known.notes().to_vec();
        self.is_unattended |= self.are_allergies_unnamed && known.stores_an_allergy();
        self.are_allergies_unnamed &= known.stores_an_allergy();
        // The value of a result that is taken back is not one that is lost.
        let taken = results.dropped_results().iter();
        let taken = taken.map(|sequence| (String::from("OBX"), *sequence));
        self.about.told.extend(taken);
        // What is said of a result that is held back is said of its remark too.
        let held = self.held.iter().flat_map(HeldBack::results).copied();
        let remarks = remarks::below(message, &held.collect()).into_iter();
        let remarks = remarks.map(|sequence| (String::from("NTE"), sequence));
        self.about.told.extend(remarks);
        // A result that a newer message set, or that is held back, is not stored at all.
        let passed = results.passed_over();
        (self.about.valueless).retain(|sequence, _| !passed.contains(sequence));
        // The record knows the organism of a result that did not name it.
        let tied = results.panels.tied();
        for (places, why) in &mut self.asides {
            if *why == UNSAID {
                places.retain(|at| !tied.contains(&at.sequence));
            }
        }
        // What stands of a specimen is told by `specimen_unkept` alone when nothing changes it.
        let stores_specimen = self.specimen_unkept.is_none();
        for (places, why) in &mut self.asides {
            if OF_WHAT_IS_STORED.contains(why) {
                places.retain(|at| match &*at.segment {
                    "OBX" => !passed.contains(&at.sequence),
                    "SPM" => stores_specimen,
                    "OBR" if at.field == Some(SOURCE) => stores_specimen,
                    _ => true,
                });
            }
        }
        self.asides.retain(|(places, _)| !places.is_empty());
        self.open.extend(results.open().iter().cloned());
        // The date of these is told as one that cannot be, and not as one nobody states.
        let undated = &self.undated;
        (self.notes).retain(|(at, note)| *note != known::Note::Undated || !undated.contains(at));
        self.open.extend(known.open().iter().cloned());
    }

    /// Returns where the message names its specimen: in the first SPM, or in the first order
    /// when it has none.
    fn of_a_specimen(&self) -> Location {
        if self.about.carried.iter().any(|one| &*one.segment == "SPM") {
            Location::segment("SPM", 1)
        } else {
            Location::segment("OBR", 1).with_field(SOURCE)
        }
    }

    /// Returns what the sender is told of the remarks on its orders that change which ones
    /// stand, each at the OBR of the order. `bundle` is what the maps wrote.
    fn remarked_of(
        &self,
        results: &correction::stored::Settling<'_>,
        bundle: &Value,
    ) -> Vec<correction::answer::Aside> {
        let remarked = results.remarked(bundle).into_iter();
        remarked
            .map(|(url, why)| (vec![self.order_of(url)], why))
            .collect()
    }

    /// Returns the OBR of the report at `url`.
    pub(in crate::hl7v2) fn order_of(&self, url: &str) -> Location {
        let mut carried = self.about.carried.iter();
        let order = carried.find(|one| &*one.segment == "OBR" && &*one.full_url == url);
        Location::segment("OBR", order.map_or(1, |one| one.sequence))
    }

    /// Returns what the sender is told of the files of its reports that stand apart from the
    /// results beside them, each at the results that changed or are taken back, and at the
    /// OBR when the message names none. `bundle` is what the maps wrote.
    fn files_of(
        &self,
        results: &correction::stored::Settling<'_>,
        bundle: &Value,
    ) -> Vec<correction::answer::Aside> {
        let at = |sequence: usize| Location::segment("OBX", sequence).with_field(5);
        let result_of = |url: &String| {
            let mut carried = self.about.carried.iter();
            let result = carried.find(|one| &*one.segment == "OBX" && *one.full_url == **url);
            result.map(|one| at(one.sequence))
        };
        let files = results.files(bundle).into_iter();
        files
            .map(|(report, changed, why)| {
                let mut places: Vec<Location> = changed.iter().filter_map(result_of).collect();
                if places.is_empty() {
                    places.extend(results.dropped_results().iter().copied().map(at));
                }
                if places.is_empty() {
                    places.push(self.order_of(report));
                }
                (places, why)
            })
            .collect()
    }

    /// Returns the reports of `bundle` that are final or corrected while a result is
    /// not final, each with what the sender is told and the places of its status and
    /// of these results.
    fn unfinished_of(
        &self,
        results: &correction::stored::Settling<'_>,
        bundle: &Value,
    ) -> Vec<(String, correction::answer::Aside)> {
        let status_of = |urls: &BTreeSet<&str>| {
            let mut places: Vec<Location> = Vec::new();
            for one in &self.about.carried {
                let is_status = matches!((&*one.segment, one.field), ("OBR", 25) | ("OBX", 11));
                let at = Location::segment(&one.segment, one.sequence).with_field(one.field);
                if is_status && urls.contains(&*one.full_url) && !places.contains(&at) {
                    places.push(at);
                }
            }
            if places.is_empty() {
                places.push(Location::segment("OBR", 1).with_field(25));
            }
            places
        };
        let reports = results.unfinished(bundle).into_iter();
        reports
            .map(|(report, urls, why)| (report.to_owned(), (status_of(&urls), why)))
            .collect()
    }

    /// Counts what `ingested` stored. A visit a mapping of the site's own took is
    /// kept as well.
    pub(in crate::hl7v2) fn stored(&mut self, ingested: &Ingested) {
        self.committed = ingested.committed().count();
        self.skipped = ingested.skipped().count();
        let mut stored = ingested.committed();
        self.composition = stored
            .next()
            .map(|stored| stored.version.value().to_owned());
        for stored in ingested.committed() {
            let names = stored.taken_out();
            if names.is_empty() {
                continue;
            }
            let mut carried = self.about.carried.iter();
            let at = carried.find(|one| {
                // The patient and the event are of the whole message.
                *one.full_url == *stored.full_url && !["MSH", "EVN", "PID"].contains(&&*one.segment)
            });
            let at = at.map(|one| Location::segment(&one.segment, one.sequence));
            let names = Vec::from_iter(names).join(", ");
            self.gone
                .push((at.into_iter().collect(), answer::taken_out(&names)));
        }
        if ingested
            .committed()
            .any(|stored| stored.resource_type == "Encounter")
        {
            self.visit_unkept = None;
        }
    }

    /// Notes what a delivery of `message` would leave out, as its trial `found`.
    pub(in crate::hl7v2) fn tried(&mut self, message: &Message, found: &Trial) {
        let mut entries = found.entries.iter();
        if entries.any(|entry| entry.resource_type == "Encounter") {
            self.visit_unkept = None;
        }
        self.compare(message, &found.arrived);
    }

    /// Notes what `message` says that the compositions do not hold, as `arrived`
    /// says of them.
    pub(in crate::hl7v2) fn compare(&mut self, message: &Message, arrived: &Arrived) {
        if self.visit_unkept.is_some() {
            self.about.visit = untold::Visit::Answered;
        }
        if self.specimen_unkept.is_some() {
            self.about.told.insert((String::from("SPM"), 1));
        }
        let partial = std::mem::take(&mut self.unfinished).into_iter();
        // A report no mapping takes is not stored, so nothing is said of its status.
        let partial = partial.filter(|(report, _)| arrived.holds(report));
        self.again.extend(partial.map(|(_, told)| told));
        let hours = std::mem::take(&mut self.hours).into_iter();
        let hours: Vec<Location> = hours.filter(|at| self.about.stores(at, arrived)).collect();
        if !hours.is_empty() {
            self.asides.push((hours, times::FULL_HOUR));
        }
        self.untold = untold::untold(message, &self.about, arrived);
    }
}
