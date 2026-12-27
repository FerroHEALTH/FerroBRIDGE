// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The order of the dosages.
//!
//! R4 has one number, `Dosage.sequence`: dosages with one number, or without
//! any, are "treated as concurrent", and different numbers "are intended to be
//! sequential" (<https://hl7.org/fhir/R4/dosage-definitions.html>). openEHR has
//! two. `openEHR-EHR-CLUSTER.therapeutic_direction.v1` `at0057` orders the
//! directions in time ("(1) 1 tab daily for 3 days, (2) 1 tab twice daily for 4
//! days"), and `openEHR-EHR-CLUSTER.dosage.v2` `at0164` the dosages of one
//! direction within the day ("(1) 1 tab in the morning, (2) 2 tab at 2pm").
//!
//! So `sequence` is the number of the direction. A direction without one that
//! holds one dosage gives the number of that dosage, where [`to_openehr`]
//! stores a sequence. Any other number of a dosage is said in words. No
//! specification defines the pairing: our own design.

use fhir_types::r4::primitives::Integer;
use openehr_rm::v1_2::data_types::quantity::dv_count::DvCount;
use serde_json::Value;

use crate::engine::lens::Lens;
use crate::engine::lens::count::CountLens;
use crate::engine::library::cell;
use crate::engine::library::datum;
use crate::engine::library::datum_value;
use crate::engine::library::directions::ACTIVITY;
use crate::engine::library::directions::DIRECTION;
use crate::engine::library::directions::DIRECTION_SEQUENCE;
use crate::engine::library::directions::DIRECTIONS;
use crate::engine::library::directions::DOSAGE_SEQUENCE;
use crate::engine::library::directions::rhythm::node_id;
use crate::engine::library::directions::rhythm::nodes;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The archetype of a direction, without its version.
const DIRECTION_ARCHETYPE: &str = "openEHR-EHR-CLUSTER.therapeutic_direction";

/// The archetype of a dosage, without its version.
const DOSAGE_ARCHETYPE: &str = "openEHR-EHR-CLUSTER.dosage";

/// Returns the datum of the sequence `number`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the `DV_COUNT` cell refuses it.
pub(super) fn to_openehr(number: &Integer) -> Result<Datum, MappingCodeError> {
    let count: DvCount = CountLens
        .put(number, None)
        .map_err(|source| cell(DIRECTIONS, source))?;
    Ok(datum("DV_COUNT", &count))
}

/// Reads the sequence of a dosage, and says in `beside` the number of the
/// dosage that is none.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a number is none R4 `Dosage.sequence`
/// holds.
pub(super) fn to_fhir(
    ports: &Ports,
    beside: &mut Vec<String>,
) -> Result<Option<Integer>, MappingCodeError> {
    let direction = number(ports, DIRECTION_SEQUENCE)?;
    let dosage = number(ports, DOSAGE_SEQUENCE)?;
    let dosages = ports
        .get(DIRECTION)
        .map_or(0, |held| count(held.value(), DOSAGE_ARCHETYPE));
    let Some((sequence, order)) = direction else {
        if dosages <= 1 {
            return Ok(dosage.map(|(sequence, _)| sequence));
        }
        beside.extend(dosage.map(|(_, place)| format!("dosage {place} within the day")));
        let directions = ports
            .get(ACTIVITY)
            .and_then(|held| held.value().get("description"))
            .map_or(0, |held| count(held, DIRECTION_ARCHETYPE));
        if directions > 1 {
            beside.push(String::from("the order of the directions is not stated"));
        }
        return Ok(None);
    };
    beside.extend(dosage.map(|(_, place)| {
        format!("dosage {place} within the day, of direction {order} of the order")
    }));
    Ok(Some(sequence))
}

/// Returns the number at `port`, as R4 holds it and as it is said.
fn number(ports: &Ports, port: &str) -> Result<Option<(Integer, i64)>, MappingCodeError> {
    let Some(held) = ports.get(port) else {
        return Ok(None);
    };
    let count: DvCount = datum_value(DIRECTIONS, port, held)?;
    let sequence: Integer = CountLens
        .get(&count)
        .map_err(|source| cell(DIRECTIONS, source))?;
    Ok(Some((sequence, count.magnitude)))
}

/// Returns how many clusters of `archetype` stand in `structure`, a
/// specialisation of it counted as well.
fn count(structure: &Value, archetype: &str) -> usize {
    nodes(structure)
        .filter(|node| {
            node_id(node)
                .strip_prefix(archetype)
                .is_some_and(|rest| rest.starts_with(['.', '-']))
        })
        .count()
}
