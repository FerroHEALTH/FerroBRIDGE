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

use ferrobridge_hl7v2::parse::{Location, Parsed, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::Party;

use crate::config::hl7v2::Sender;
use crate::facade::engine::Attribution;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::author::{About, Authors, about, authors, beside_a_device, is_mapped};
use crate::hl7v2::origin::{self, Facility};
use crate::sources::document::{Mllp, Origin};

/// Who is responsible for a message's compositions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Responsible {
    /// What the composition of each entry names, by its `fullUrl`.
    pub(super) by_entry: BTreeMap<String, Attribution>,
    /// Each responsible observer who is not the author of a report, by the
    /// places that name them ([`Authors::others`]). The report of a device has the device as
    /// its author, so each observer is one.
    pub(super) others: Vec<Vec<Location>>,
    /// Each performing organisation that is another than the one a report stands
    /// under, by the places that name it in that report.
    pub(super) laboratories: Vec<Vec<Location>>,
}

/// Returns who is responsible for what the entries of `bundle` become, which the
/// maps made of `parsed` from the segments `origins` has, as the source `mllp`
/// reads it. An act of a device has that device as its composer and as the
/// system it originated in. A visit whose message names nobody has the system that
/// sent it as its composer.
///
/// # Errors
///
/// Returns [`Settled::Facility`] for a facility no route of the source names,
/// and [`Settled::NoClinician`] for a result naming no clinician from a source
/// that is no device.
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
    if !named && origin::carries_results(message) {
        return Err(Settled::NoClinician);
    }
    let registering = origin::registering_system(message, mllp.device_identifier_issuer.as_deref());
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
    let by_entry = entries
        .iter()
        .map(|one| {
            let segments: Vec<&Segment> = (one.places.iter())
                .filter_map(|place| message.segments().get(*place))
                .collect();
            let device = device.and_then(|issuer| origin::device(message, &segments, issuer));
            let named = device.as_ref().and_then(|device| device.id.as_ref());
            let facility = facility_of(&one.places);
            let attribution = Attribution {
                place_filled: facility.as_ref().is_some_and(Facility::only_sent),
                facility: facility.map(|facility| facility.party),
                provider: origin::performing_organisation(&segments),
                originating: named.map(|id| id.id.clone()),
                composer: device
                    .or_else(|| composers.remove(one.url))
                    .or_else(|| registering.clone().filter(|_| is_visit(one.resource))),
            };
            (one.url.to_owned(), attribution)
        })
        .collect();
    Ok(Responsible {
        by_entry,
        others,
        laboratories: other_laboratories(parsed, &entries),
    })
}

/// Whether `resource` is a visit, which its system registers when nobody is named.
fn is_visit(resource: &Value) -> bool {
    resource.get("resourceType").and_then(Value::as_str) == Some("Encounter")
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
