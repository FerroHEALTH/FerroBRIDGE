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
//! So `sequence` is the number of the direction, where [`to_openehr`] stores it.
//! Releases up to v0.0.44 stored it as the number of the dosage, one dosage to
//! a direction, and such a record gives the same `sequence`. The first dosage
//! of a direction is number 1, so directions that hold one dosage each, all of
//! them numbered 1 or not at all, do not say that they are taken together: no
//! `sequence` goes out, and the text says that their order is not stated. Any
//! other number of a dosage is said in words. No specification defines the
//! pairing: our own design.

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
use crate::engine::library::directions::rhythm::child;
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
/// dosage that is none, and that the order of the directions is not stated
/// when it is not.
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
    let own = ports.get(DIRECTION).map(|held| Direction::of(held.value()));
    let all: Vec<Direction> = ports
        .get(ACTIVITY)
        .and_then(|held| held.value().get("description"))
        .map_or_default(|held| {
            nodes(held)
                .filter(|node| is_of(node, DIRECTION_ARCHETYPE))
                .map(Direction::of)
                .collect()
        });
    let alone = all.len() <= 1 && own.is_none_or(|own| own.places.len() <= 1);
    if direction.is_none() && (alone || numbered_by_dosage(&all)) {
        return Ok(dosage.map(|(sequence, _)| sequence));
    }
    beside.extend(dosage.map(|(_, place)| match direction {
        Some((_, order)) => {
            format!("dosage {place} within the day, of direction {order} of the order")
        }
        None => format!("dosage {place} within the day"),
    }));
    if all.len() > 1 && all.iter().any(|one| !one.numbered) {
        beside.push(String::from("the order of the directions is not stated"));
    }
    Ok(direction.map(|(sequence, _)| sequence))
}

/// What a direction says of the order.
struct Direction {
    /// Whether it has a number among the directions.
    numbered: bool,
    /// The number of each of its dosages.
    places: Vec<Option<i64>>,
}

impl Direction {
    /// Reads the direction `cluster`.
    fn of(cluster: &Value) -> Self {
        Self {
            numbered: child(cluster, "at0057").is_some(),
            places: nodes(cluster)
                .filter(|node| is_of(node, DOSAGE_ARCHETYPE))
                .map(|dosage| child(dosage, "at0164")?.get("magnitude")?.as_i64())
                .collect(),
        }
    }
}

/// Whether the dosages of `directions` carry the order of the directions, as
/// FerroBRIDGE stored a sequence up to v0.0.44.
///
/// A dosage that stands alone in its direction is number 1 there, so another
/// number is the place of its direction.
fn numbered_by_dosage(directions: &[Direction]) -> bool {
    directions
        .iter()
        .all(|one| !one.numbered && one.places.len() <= 1)
        && directions
            .iter()
            .flat_map(|one| &one.places)
            .any(|place| place.is_some_and(|place| place > 1))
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

/// Whether `node` is a cluster of `archetype` or of a specialisation of it.
fn is_of(node: &Value, archetype: &str) -> bool {
    node_id(node)
        .strip_prefix(archetype)
        .is_some_and(|rest| rest.starts_with(['.', '-']))
}
