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

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Location, Parsed, Segment};
use fhir_types::codec::Value;

use crate::config::hl7v2::Sender;
use crate::facade::engine::Attribution;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::author::{Authors, about, authors};
use crate::hl7v2::origin;
use crate::sources::document::{Mllp, Origin};

/// Who is responsible for a message's compositions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Responsible {
    /// What the composition of each entry names, by its `fullUrl`.
    pub(super) by_entry: BTreeMap<String, Attribution>,
    /// Each responsible observer who is not the author of a report, by the
    /// places that name them ([`Authors::others`]), none for a device.
    pub(super) others: Vec<Vec<Location>>,
}

/// Returns who is responsible for what the entries of `bundle` become, which the
/// maps made of `parsed` from the segments `origins` has, as the source `mllp`
/// reads it. An act of a device has that device as its composer and as the
/// system it originated in.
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
    let Authors {
        by_entry: mut composers,
        others,
    } = match device {
        Some(_) => Authors::default(),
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
            let attribution = Attribution {
                facility: facility_of(&one.places).map(|facility| facility.party),
                provider: origin::performing_organisation(&segments),
                originating: named.map(|id| id.id.clone()),
                composer: device.or_else(|| composers.remove(one.url)),
            };
            (one.url.to_owned(), attribution)
        })
        .collect();
    Ok(Responsible { by_entry, others })
}
