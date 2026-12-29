// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who and what each composition of a message names beside its author: the
//! health care facility, the performing organisation and the device.
//!
//! The ordering facility (ORC-21) is of one order, and the performing
//! organisation (OBX-23) and the equipment (OBX-18) are of one result (HL7
//! v2.5.1 §4.5.1.21, §7.4.2.23 and §7.4.2.18). So each composition takes them
//! from the group its resource was written from, as it takes its author
//! ([`crate::hl7v2::author`]), and never from another one.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message, Parsed, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::Party;

use crate::config::hl7v2::Sender;
use crate::facade::engine::{Attribution, Composer};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::author::{About, Authors, about, authors, beside_a_device, is_mapped, is_same};
use crate::hl7v2::known::allergies::ALLERGY;
use crate::hl7v2::origin::{self, Facility};
use crate::sources::document::{Mllp, Origin};

/// Who is responsible for a message's compositions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Responsible {
    /// What the composition of each entry names, by its `fullUrl`.
    pub(super) by_entry: BTreeMap<String, Attribution>,
    /// Each responsible observer whose name is not stored, by the places that name them
    /// ([`Authors::others`]).
    pub(super) others: Vec<Vec<Location>>,
    /// Each performing organisation that is another than the one a report stands
    /// under, by the places that name it in that report.
    pub(super) laboratories: Vec<Vec<Location>>,
    /// Where each order whose results name no clinician has none: its OBR-16, or the
    /// OBX-16 of a result that stands in no order.
    pub(super) unnamed: Vec<Location>,
    /// Whether the allergies of the message name no clinician, so that the system which sent it
    /// is their composer.
    pub(super) are_allergies_unnamed: bool,
    /// Where each vaccination that names no clinician has none: its RXA-10.
    pub(super) unnamed_vaccinations: Vec<Location>,
    /// The place of each OBR, from one, whose interpreter is the author of its report.
    pub(super) interpreted: BTreeSet<usize>,
    /// The place of each OBX, from one, whose first observer is the author of its report.
    pub(super) observed: BTreeSet<usize>,
}

impl Responsible {
    /// Notes in `tally` what the sender is told of who is responsible.
    pub(super) fn tell(&self, tally: &mut Tally) {
        tally.other_observers.clone_from(&self.others);
        tally.other_laboratories.clone_from(&self.laboratories);
        tally.unnamed.clone_from(&self.unnamed);
        tally.are_allergies_unnamed = self.are_allergies_unnamed;
        tally
            .unnamed_vaccinations
            .clone_from(&self.unnamed_vaccinations);
        tally.about.interpreted.clone_from(&self.interpreted);
        tally.about.observed.clone_from(&self.observed);
    }
}

/// Returns who is responsible for what the entries of `bundle` become, which the
/// maps made of `parsed` from the segments `origins` has, as the source `mllp`
/// reads it. An act of a device has that device as its composer and as the
/// system it originated in. What names nobody has the system that sent the message as its
/// composer ([`is_registered`]).
///
/// # Errors
///
/// Returns [`Settled::Facility`] for a facility no route of the source names,
/// and [`Settled::NoClinician`] for a letter or an order with an OBX that names no
/// clinician, from a source that is no device.
pub(super) fn responsible(
    parsed: &Parsed,
    (bundle, origins): (&Value, &BTreeMap<String, Location>),
    mllp: &Mllp,
) -> Result<Responsible, Settled> {
    let message = parsed.message();
    let senders: Vec<Sender> = mllp
        .routes
        .iter()
        .map(|route| Sender::of(&route.sending_facility))
        .collect();
    let device = match (mllp.origin, mllp.device_identifier_issuer.as_deref()) {
        (Origin::Device, Some(issuer)) => Some(issuer),
        _ => None,
    };
    let entries = about(parsed, bundle, origins);
    let facility_of = |places: &[usize]| {
        origin::facility(parsed, places, mllp.facility_identifier_issuer.as_deref())
    };
    let unlisted = entries
        .iter()
        .filter_map(|one| facility_of(&one.places))
        .filter(|facility| !facility.listed(&senders))
        .min_by(|one, other| one.at.cmp(&other.at));
    if let Some(facility) = unlisted {
        return Err(Settled::Facility(Box::new(facility)));
    }
    let named = match device {
        Some(issuer) => {
            let all: Vec<&Segment> = message.segments().iter().collect();
            origin::device(message, &all, issuer).is_some()
        }
        None => origin::clinician(message).is_some(),
    };
    let registering = origin::registering_system(message, mllp.device_identifier_issuer.as_deref());
    // NOTE: openEHR RM EHR IM, `COMPOSITION.composer` is mandatory, and HL7 v2.5.1 leaves OBX-16,
    // ORC-12 and OBR-16 optional; that the sending system fills it in is our own design.
    let is_reporting = registering.is_some() && origin::reports_results(message);
    if !named && !is_reporting && origin::carries_results(message) {
        return Err(Settled::NoClinician);
    }
    let Authors {
        by_entry: mut composers,
        others,
    } = match device {
        Some(_) => Authors {
            others: beside_a_device(parsed, &entries),
            ..Authors::default()
        },
        None => authors(parsed, bundle, origins),
    };
    let mut unnamed = BTreeSet::new();
    let mut are_allergies_unnamed = false;
    let mut vaccinations = BTreeSet::new();
    let mut interpreted = BTreeSet::new();
    let mut observed = BTreeSet::new();
    let by_entry = entries
        .iter()
        .map(|one| {
            let segments: Vec<&Segment> = (one.places.iter())
                .filter_map(|place| message.segments().get(*place))
                .collect();
            let device = device.and_then(|issuer| origin::device(message, &segments, issuer));
            let originating = (device.as_ref())
                .and_then(|device| device.id.as_ref())
                .map(|id| id.id.clone());
            let facility = facility_of(&one.places);
            let mut composer = device.or_else(|| composers.remove(one.url));
            if composer.is_none() && is_registered(one.resource, is_reporting) {
                composer.clone_from(&registering);
                let is_filled = composer.is_some();
                are_allergies_unnamed |= is_filled && is_of(one.resource, ALLERGY);
                let place = unnamed_at(message, one).filter(|_| is_filled);
                if is_of(one.resource, VACCINATION) {
                    vaccinations.extend(place);
                } else if is_result(one.resource) && is_mapped(one.resource) {
                    unnamed.extend(place);
                }
            }
            if let Some(composer) = &composer {
                interpreted.extend(interpreted_by(composer, parsed, one));
                observed.extend(observed_by(composer, parsed, one));
            }
            let attribution = Attribution {
                place_filled: facility.as_ref().is_some_and(Facility::only_sent),
                facility: facility.map(|facility| facility.party),
                provider: origin::performing_organisation(&segments),
                observer: observer_of(message, one),
                originating,
                composer,
            };
            (one.url.to_owned(), attribution)
        })
        .collect();
    Ok(Responsible {
        by_entry,
        others,
        laboratories: other_laboratories(parsed, &entries),
        interpreted,
        observed,
        unnamed: at_field(parsed, &unnamed, 16),
        unnamed_vaccinations: at_field(parsed, &vaccinations, 10),
        are_allergies_unnamed,
    })
}

/// Returns the `field` of each of the segments of `parsed` at `places`.
fn at_field(parsed: &Parsed, places: &BTreeSet<usize>, field: usize) -> Vec<Location> {
    let at = |place: &usize| parsed.location(*place).with_field(field);
    places.iter().map(at).collect()
}

/// Returns the place of each OBR among the segments of `one`, from one, whose interpreter
/// (OBR-32) is `author`.
fn interpreted_by(author: &Composer, parsed: &Parsed, one: &About<'_>) -> BTreeSet<usize> {
    let has_them = |place: &usize| {
        let segment = parsed.message().segments().get(*place);
        segment.is_some_and(|segment| origin::is_interpreted_by(segment, author))
    };
    let places = one.places.iter().copied().filter(has_them);
    places
        .map(|place| parsed.location(place).sequence)
        .collect()
}

/// Returns the place of each OBX among the results of `one`, from one, whose first responsible
/// observer (OBX-16) is `author`.
fn observed_by(author: &Composer, parsed: &Parsed, one: &About<'_>) -> BTreeSet<usize> {
    let is_own = |place: &usize| {
        let field = parsed.message().segments().get(*place)?.field(16)?;
        let first = origin::person(field.repetitions().first()?)?;
        is_same(author, &first).then(|| parsed.location(*place).sequence)
    };
    one.results.iter().filter_map(is_own).collect()
}

/// Returns the first responsible observer (OBX-16) of `one`, an entry that is one result of
/// `message`.
// NOTE: HL7 v2.5.1 §7.4.2.16: OBX-16 is "the individual directly responsible for the observation",
// and v2-to-FHIR maps it to `Observation.performer`.
fn observer_of(message: &Message, one: &About<'_>) -> Option<Party> {
    let place = one
        .results
        .first()
        .filter(|_| is_of(one.resource, "Observation"))?;
    let named = message.segments().get(*place)?.field(16)?;
    origin::observer(named.repetitions().first()?)
}

/// Whether `resource` is a result or the report of some.
fn is_result(resource: &Value) -> bool {
    let kind = resource.get("resourceType").and_then(Value::as_str);
    matches!(kind, Some("DiagnosticReport" | "Observation"))
}

/// Returns where the results or the vaccination `one` is of could name a clinician and do not, as
/// the place in `message` of the segment whose field is empty: the RXA (RXA-10), the OBR of the
/// order of the results (OBR-16), or the first OBX when they stand in none (OBX-16).
fn unnamed_at(message: &Message, one: &About<'_>) -> Option<usize> {
    let first = |id: &str| {
        let is_one = |place: &usize| {
            let segment = message.segments().get(*place);
            segment.is_some_and(|segment| segment.id() == id)
        };
        one.places.iter().copied().find(is_one)
    };
    let of_results = || first("OBR").or_else(|| first("OBX"));
    first("RXA").or_else(of_results)
}

/// The type of a vaccination.
const VACCINATION: &str = "Immunization";

/// Whether the system that sent `resource` stands in for its author when nobody is named: a
/// visit, an allergy and a vaccination, and a result in a message that reports results.
// NOTE: HL7 v2.5.1 §3.4.6 has no field for who recorded an allergy, and §4.14.7.10 leaves RXA-10
// optional, as §7.4.2.16 leaves OBX-16; that the sending system stands in is our own design.
fn is_registered(resource: &Value, is_reporting: bool) -> bool {
    ["Encounter", ALLERGY, VACCINATION]
        .iter()
        .any(|kind| is_of(resource, kind))
        || is_reporting && is_result(resource)
}

/// Whether `resource` is of the type `kind`.
fn is_of(resource: &Value, kind: &str) -> bool {
    resource.get("resourceType").and_then(Value::as_str) == Some(kind)
}

/// Returns where the reports among `entries`, which are of `parsed`, name each
/// performing organisation (OBX-23) but their first, in message order.
fn other_laboratories(parsed: &Parsed, entries: &[About<'_>]) -> Vec<Vec<Location>> {
    let segments = parsed.message().segments();
    let mut told = BTreeSet::new();
    let mut others = BTreeSet::new();
    for one in entries.iter().filter(|one| is_mapped(one.resource)) {
        let mut named: Vec<(Party, Vec<usize>)> = Vec::new();
        for place in &one.results {
            let result = segments.get(*place);
            let Some(party) = result.and_then(|one| origin::performing_organisation(&[one])) else {
                continue;
            };
            match named.iter_mut().find(|(known, _)| is_one(known, &party)) {
                Some((_, places)) => places.push(*place),
                None => named.push((party, vec![*place])),
            }
        }
        for (_, mut places) in named.into_iter().skip(1) {
            // A report and a result of it that a mapping takes too name one place.
            places.retain(|place| told.insert(*place));
            if !places.is_empty() {
                others.insert(places);
            }
        }
    }
    let at = |place: &usize| parsed.location(*place).with_field(23);
    others
        .iter()
        .map(|places| places.iter().map(at).collect())
        .collect()
}

/// Whether two names are of one organisation: by their identifiers when both have
/// one, whose issuer counts when both name it.
fn is_one(one: &Party, other: &Party) -> bool {
    match (one.identifiers.first(), other.identifiers.first()) {
        (Some(one), Some(other)) => {
            one.id == other.id
                && (one.issuer == other.issuer || one.issuer.is_none() || other.issuer.is_none())
        }
        _ => one.name == other.name,
    }
}
