// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the maps made of a message, once its patient, its times and its results
//! are known to be ones the bridge can store.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::lines::Lines;
use ferrobridge_hl7v2::map::terminology::Contradicted;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::map::{Mapped, Outcome};
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::MessageType;

use crate::hl7v2::answer::authority::{Unsettled, unsettled};
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::{Settled, lost};
use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::correction::held::{self, Fault};
use crate::hl7v2::exchange::local;
use crate::hl7v2::intake::{self, Trigger};
use crate::hl7v2::{
    Face, absent, author, collection, local_values, message_type_of, number, origin, panels,
    pending, remarks, spelled, status, times, units, unsaid,
};
use crate::sources::document::Mllp;

/// A mapped message, of whose patients each that has a number in a domain of the
/// source has no number without a system.
pub(super) struct Checked {
    /// The message type.
    pub(super) message_type: MessageType,
    /// The message Bundle.
    pub(super) bundle: Value,
    /// Where the first value of each entry the maps wrote came from, by its
    /// `fullUrl`: an entry can be taken out later.
    pub(super) origins: BTreeMap<String, Location>,
    /// Where each result is whose value the run lost.
    pub(super) lost: Vec<Location>,
    /// What the message alone shows to be wrong with some of its results, while it has
    /// others.
    pub(super) faults: Vec<Fault>,
    /// The types of its specimens as the maps wrote them, where the bridge changed one.
    pub(super) types: local_values::Types,
}

/// What the sender is told of a text that is no line of the one before it for certain.
const TEXTS_APART: &str = "this text has the test (OBX-3) of the text before it and is stored as a result of its own, since nothing says for certain that the two are lines of one text: another field differs (such as the sub-ID, OBX-4), a comment (NTE) stands with one of them, one holds a number, or a line between them deletes its value (`\"\"`). The lines of one text have everything but OBX-1 and OBX-5 in common, so give all of them the same OBX-4";

/// The fields of an OBX that hold its value and what a reader judges it by: the value
/// (OBX-5), its unit, its range and its flags.
const OF_THE_VALUE: [usize; 4] = [5, 6, 7, 8];

/// Returns where each result of `message` is whose value the run with these `outcomes` lost,
/// its times read as the source of `mllp` says.
///
/// The value of a result that is taken back is never stored, and the words of a test that
/// gives none are stored as a comment, whatever their type says of them.
pub(super) fn lost_in(message: &Message, outcomes: &[Outcome], mllp: &Mllp) -> Vec<Location> {
    let zone = mllp.zone();
    let words = absent::words(message, &Zones::of(message, local(zone.as_ref())));
    let mut lost = lost(outcomes);
    lost.retain(|at| {
        let is_value = at.segment == "OBX" && at.field == Some(5);
        !(origin::is_withdrawn(message, at) || (is_value && words.contains_key(&at.sequence)))
    });
    lost
}

impl Face {
    /// Returns what the maps make of `inbound` with an `Observation` for each result whose
    /// value `mapped` lost, while the message has others, and where those are ([`lost_in`]).
    ///
    /// R4 has no `Observation` without a status, so the maps leave out a result that has none
    /// or one that nobody knows, and nothing would name its test. It is read once more as a
    /// result that is still to come and has no value.
    ///
    /// # Errors
    ///
    /// Returns [`Settled`] for a run the guide refused.
    // NOTE: no specification governs this: our own design; HL7 table 0085, `I`: "Specimen in lab;
    // results pending".
    pub(super) async fn named(
        &self,
        inbound: &Inbound,
        mapped: Mapped,
        mllp: &Mllp,
    ) -> Result<(Mapped, Vec<Location>), Settled> {
        let message = inbound.parsed().message();
        let lost = lost_in(message, mapped.outcomes(), mllp);
        let is_document = message.segments().iter().any(|one| one.id() == "TXA");
        if lost.is_empty()
            || is_document
            || !origin::carries_results(message)
            || !self.takes_part(message, &[Fault::Lost(lost.clone())])
        {
            return Ok((mapped, lost));
        }
        let of = |field: usize| {
            let lines = lost.iter().map(|at| at.sequence);
            lines.map(move |line| Location::segment("OBX", line).with_field(field))
        };
        let values: Vec<Location> = OF_THE_VALUE.into_iter().flat_map(of).collect();
        let statuses: Vec<Location> = of(11).collect();
        let pending = inbound.clone().without(&values);
        let pending = pending.with_text(&statuses, "I");
        Ok((self.run_maps(&pending, mllp).await?, lost))
    }

    /// Whether the message can be stored without the results that `faults` name: it has
    /// others, and the failures queue is there to list those that are held back.
    pub(super) fn takes_part(&self, message: &Message, faults: &[Fault]) -> bool {
        self.failures.is_some() && held::leaves_some(message, faults)
    }
}

/// What the identifier registry holds for the authorities of a message.
struct Authorities {
    /// Those of PID-3 it did not settle.
    unsettled: Vec<Unsettled>,
    /// The place of each number of an authority it did not settle.
    unsettled_at: Vec<Location>,
    /// The systems it holds for the authority of a number it did not read as one.
    named: Vec<(Location, Vec<String>)>,
    /// Those whose name it holds for another system than the universal id names.
    contradicted: Vec<(Location, Contradicted)>,
}

impl Authorities {
    /// Returns what the `outcomes` of a run say of them.
    fn of(outcomes: &[Outcome]) -> Self {
        Self {
            unsettled: unsettled(outcomes),
            unsettled_at: number::unsettled_at(outcomes),
            named: spelled::named(outcomes),
            contradicted: number::contradicted(outcomes),
        }
    }

    /// Settles in `bundle` which numbers of `message` say who the patient is, and returns
    /// what its sender is told of the others.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Misnamed`], [`Settled::Contradicted`], [`Settled::PatientNumber`]
    /// or [`Settled::Unregistered`] for a number that cannot say it.
    fn identify(
        mut self,
        bundle: &mut Value,
        message: &Message,
        (mllp, origins): (&Mllp, &BTreeMap<String, Location>),
    ) -> Result<Vec<Aside>, Settled> {
        number::without_blanks(bundle, message, origins);
        let mut asides = Vec::new();
        let domains = mllp.domains();
        let of_source = (origins, &domains);
        let read =
            spelled::read(bundle, message, of_source, &self.named).map_err(Settled::Misnamed)?;
        spelled::settle(&read, &mut self.unsettled_at, &mut self.contradicted);
        let without_id = number::without_id(&self.contradicted, &domains);
        if !without_id.is_empty() {
            return Err(Settled::Contradicted(without_id));
        }
        let system = mllp.patient_number_system.as_deref();
        number::identify(bundle, message, system, origins).map_err(Settled::PatientNumber)?;
        let beside = number::set_aside(bundle, message, of_source, &self.unsettled_at);
        if !beside.is_known && !self.unsettled.is_empty() {
            return Err(Settled::Unregistered(self.unsettled));
        }
        asides.extend(number::told(beside.at, number::ASIDE));
        let contradicted = self.contradicted.into_iter().map(|(at, _)| at).collect();
        asides.extend(number::told(contradicted, number::CONTRADICTED));
        let mut untyped = number::untyped(message);
        untyped.retain(|place| !read.iter().any(|(at, _)| at == place));
        asides.extend(number::told(untyped, number::UNTYPED));
        let prior = intake::prior_beside_a_visit(message);
        asides.extend(number::told(prior, number::PRIOR));
        if let Some(trigger @ (Trigger::Upsert | Trigger::Merge)) = intake::trigger(message) {
            let foreign = number::foreign(bundle, message, of_source);
            asides.extend(number::told(foreign, number::FOREIGN));
            if trigger == Trigger::Merge {
                let unmerged = intake::unmerged(message, bundle, &domains);
                asides.extend(number::told(unmerged, number::UNMERGED));
            }
        }
        Ok(asides)
    }
}

/// Counts the outcomes of the guide's run over `inbound` in `tally` and
/// returns what the message holds, whose values at `lost` the run lost ([`lost_in`]).
///
/// # Errors
///
/// Returns [`Settled::Unregistered`] for a patient no number of a known authority
/// names, when the identifier registry left one of PID-3 unsettled,
/// [`Settled::Contradicted`] for a patient number that is of a domain of the source by
/// the name of its authority and not by the universal id, [`Settled::Misnamed`] for one
/// whose universal id is a domain of the source and has a type that does not say so,
/// [`Settled::Time`] for the time of a
/// result that is none, for one whose zone neither the message nor its source
/// names, for one from after its own message and for a vaccination from before the
/// birth of its patient, [`Settled::PatientNumber`]
/// for a patient number the source does not take, and [`Settled::Unkeyed`]
/// for a message whose type cannot be read.
pub(super) fn checked(
    inbound: &Inbound,
    (mapped, lost): (Mapped, Vec<Location>),
    mllp: &Mllp,
    tally: &mut Tally,
) -> Result<Checked, Settled> {
    tally.outcomes = mapped.counts();
    let authorities = Authorities::of(mapped.outcomes());
    if let Some(at) = times::unreadable(inbound.parsed().message()) {
        return Err(Settled::Time(times::Fault::Unreadable(at)));
    }
    if let Some(at) = times::without_zone(mapped.outcomes()) {
        return Err(Settled::Time(times::Fault::NoZone(at)));
    }
    let zone = mllp.zone();
    let zones = Zones::of(inbound.parsed().message(), local(zone.as_ref()));
    if let Some(at) = times::ahead(inbound.parsed().message(), &zones) {
        return Err(Settled::Time(times::Fault::Ahead(at)));
    }
    if let Some(at) = times::before_birth(inbound.parsed().message()) {
        return Err(Settled::Time(times::Fault::BeforeBirth(at)));
    }
    let message_type = message_type_of(inbound).ok_or(Settled::Unkeyed)?;
    let origins = author::by_entry(mapped.bundle(), mapped.origins());
    let message = inbound.parsed().message();
    let texts = pending::texts(message, &zones);
    tally.about.valueless = status::valueless(message, &zones);
    let (words, judged) = (absent::words(message, &zones), absent::judged(message));
    let is_bare = |place: &usize| words.contains_key(place) || judged.contains_key(place);
    let bare = absent::resources(is_bare, mapped.carried());
    tally.about.judged = judged.keys().copied().collect();
    let pending = pending::resources(&texts, mapped.carried());
    tally.asides = times::unread_precisions(inbound.parsed());
    tally
        .asides
        .extend(times::without_an_hour(mapped.outcomes()));
    tally.asides.extend(pending::told(&texts));
    tally.asides.extend(absent::told(&words, &judged));
    let apart = Lines::of(message).apart().to_vec();
    let apart = apart
        .into_iter()
        .map(|line| Location::segment("OBX", line).with_field(3));
    let apart: Vec<Location> = apart.collect();
    tally
        .asides
        .extend((!apart.is_empty()).then_some((apart, TEXTS_APART)));
    tally.pending = texts;
    tally.unread_analyses = times::unread_analyses(message);
    tally.hours = times::hours_alone(mapped.outcomes());
    let unitless = units::not_given(message, mapped.carried());
    let remarks = remarks::read(message);
    let placed = remarks::placed(&remarks, mapped.carried());
    let mut bundle = mapped.into_bundle();
    remarks::state(&mut bundle, &remarks, &placed);
    tally.asides.extend(unsaid::told(message));
    tally.about.carried.extend(placed);
    // An empty line of a remark says nothing that is lost.
    let empty = remarks.iter().flat_map(|remark| &remark.empty);
    let empty = empty.map(|note| (String::from("NTE"), *note));
    tally.about.told.extend(empty);
    pending::leave_out(&mut bundle, &pending);
    absent::state(&mut bundle, &bare, (&words, &judged));
    let numbers = authorities.identify(&mut bundle, message, (mllp, &origins))?;
    tally.asides.extend(numbers);
    tally
        .asides
        .extend(units::state(&mut bundle, message, &unitless));
    if let Some(at) = panels::unplaced(message, &bundle) {
        return Err(Settled::Grouped(at));
    }
    let made = message.header().and_then(|header| header.text(7));
    let made = made.and_then(|made| times::instant(made, &zones));
    tally.untimed = collection::place(
        &mut bundle,
        (message, &zones),
        made.unwrap_or_else(jiff::Timestamp::now),
    );
    Ok(Checked {
        message_type,
        bundle,
        origins,
        lost,
        faults: (!tally.unread_times.is_empty())
            .then(|| Fault::Time(tally.unread_times.clone()))
            .into_iter()
            .collect(),
        types: local_values::Types::new(),
    })
}
