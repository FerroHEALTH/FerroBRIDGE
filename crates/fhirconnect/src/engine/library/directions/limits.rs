// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The maximum doses.
//!
//! R4 states the "Upper limit on medication per unit of time" as a `Ratio`
//! (<https://hl7.org/fhir/R4/datatypes-definitions.html#Dosage.maxDosePerPeriod>),
//! one to a dosage. `openEHR-EHR-INSTRUCTION.medication_order.v3` holds any
//! number of them on the order (`at0051`), each an amount (`at0130`) over a
//! period (`at0053`). No specification defines the pairing: our own design.

use fhir_types::r4::dosage::Dosage;
use fhir_types::r4::quantity::Quantity;
use fhir_types::r4::ratio::Ratio;
use openehr_its::json::from_canonical_value;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::quantity::dv_quantity::DvQuantity;
use serde_json::Value;

use crate::engine::library::datum;
use crate::engine::library::directions::DIRECTIONS;
use crate::engine::library::directions::LIMIT_AMOUNT;
use crate::engine::library::directions::LIMIT_PERIOD;
use crate::engine::library::directions::LIMITS;
use crate::engine::library::directions::rhythm::child;
use crate::engine::library::directions::words;
use crate::engine::library::duration;
use crate::engine::library::duration::TimeUnit;
use crate::engine::library::dv_quantity;
use crate::engine::library::quantity_of;
use crate::engine::library::refused;
use crate::engine::library::ucum_amount;
use crate::engine::library::ucum_quantity;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// A maximum dose over a period, as the order holds it.
#[derive(PartialEq)]
pub(super) struct Limit {
    /// The amount.
    most: Datum,
    /// The period.
    period: Datum,
}

/// Reads the maximum dose over a period that `dosage` states.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the ratio names one side alone (R4
/// `rat-1`), an amount the `DV_QUANTITY` cell refuses, or a period in no unit
/// of time: a maximum that is not kept is a dose without its limit.
pub(super) fn over_a_period(dosage: &Dosage) -> Result<Option<Limit>, MappingCodeError> {
    let Some(ref ratio) = dosage.max_dose_per_period else {
        return Ok(None);
    };
    let (Some(most), Some(over)) = (ratio.numerator.as_ref(), ratio.denominator.as_ref()) else {
        return Err(refused(
            DIRECTIONS,
            "a maximum dose names both an amount and a period (R4 `rat-1`)",
        ));
    };
    // The code says the unit, and its label may be a word: `1 day`, code `d`.
    let over = Quantity {
        unit: None,
        ..over.clone()
    };
    let (value, units) = ucum_amount(DIRECTIONS, &over)?;
    let unit = TimeUnit::from_ucum(units).ok_or_else(|| {
        refused(
            DIRECTIONS,
            format!("the period of the maximum dose is in `{units}`, which is no unit of time"),
        )
    })?;
    let period = duration::to_iso(DIRECTIONS, value, unit)?;
    Ok(Some(Limit {
        most: datum("DV_QUANTITY", &dv_quantity(DIRECTIONS, most)?),
        period: datum("DV_DURATION", &period),
    }))
}

/// Says a maximum dose over a period: `at most 30 mg per 1 d`.
pub(super) fn said(limit: &Limit) -> String {
    amount_over(limit.most.value(), limit.period.value())
}

/// Says the amount `most` over `period`.
fn amount_over(most: &Value, period: &Value) -> String {
    format!(
        "at most {} per {}",
        words::value(Some(most)),
        words::value(Some(period))
    )
}

/// Writes the maximum over a period in its place, and says in `beside` the
/// maximum of one administration and of a lifetime.
///
/// The order holds the maximum for all its dosages, so a dosage that names
/// none states so. One that is not theirs together stands in the text of its
/// dosage by then ([`super::among`]).
///
/// # Errors
///
/// The errors of [`over_a_period`].
pub(super) fn to_openehr(
    dosage: &Dosage,
    ports: Ports,
    beside: &mut Vec<String>,
) -> Result<Ports, MappingCodeError> {
    others(dosage, beside);
    Ok(match over_a_period(dosage)? {
        Some(Limit { most, period }) => ports.with(LIMIT_AMOUNT, most).with(LIMIT_PERIOD, period),
        None => ports.with_none(LIMIT_AMOUNT).with_none(LIMIT_PERIOD),
    })
}

/// Says in `beside` the maximum of one administration and of a lifetime.
pub(super) fn others(dosage: &Dosage, beside: &mut Vec<String>) {
    for (held, over) in [
        (
            dosage.max_dose_per_administration.as_ref(),
            "per administration",
        ),
        (dosage.max_dose_per_lifetime.as_ref(), "in a lifetime"),
    ] {
        beside.extend(held.map(|most| format!("at most {} {over}", quantity(most))));
    }
}

/// Reads the maximum doses of the order: a single one over a period in its
/// place, and several, or one with no period, in `beside`.
pub(super) fn to_fhir(ports: &Ports, dosage: &mut Dosage, beside: &mut Vec<String>) {
    let mut limits: Vec<(Option<&Value>, Option<&Value>)> = Vec::new();
    for held in ports.all(LIMITS) {
        let limit = (child(held.value(), "at0130"), child(held.value(), "at0053"));
        if limit != (None, None) && !limits.contains(&limit) {
            limits.push(limit);
        }
    }
    if let [(Some(most), Some(over))] = *limits.as_slice()
        && let Some(ratio) = ratio(most, over)
    {
        dosage.max_dose_per_period = Some(ratio);
        return;
    }
    beside.extend(limits.into_iter().map(|(most, over)| match (most, over) {
        (Some(most), Some(period)) => amount_over(most, period),
        (Some(most), None) => format!(
            "at most {}, over a period the order does not state",
            words::value(Some(most))
        ),
        (None, over) => format!(
            "a maximum dose per {}, whose amount the order does not state",
            words::value(over)
        ),
    }));
}

/// Returns the ratio of an amount over a period, `None` when a `Ratio` cannot
/// say it and the words have to.
fn ratio(most: &Value, over: &Value) -> Option<Ratio> {
    // NOTE: the answer of each refusal is that the ratio has no place for the value, so the
    // caller says the maximum in words.
    let most: DvQuantity = from_canonical_value(most).ok()?;
    let over: DvDuration = from_canonical_value(over).ok()?;
    let (value, unit) = duration::from_iso(DIRECTIONS, &over).ok()?;
    Some(Ratio {
        numerator: Some(quantity_of(DIRECTIONS, &most).ok()?),
        denominator: Some(ucum_quantity(&value, unit.ucum())),
        ..Ratio::default()
    })
}

/// Says a FHIR quantity, its comparator and its unit or its code.
pub(super) fn quantity(held: &Quantity) -> String {
    let comparator = words::code_of(held.comparator.as_ref())
        .map_or_default(|comparator| format!("{comparator} "));
    let unit = held
        .unit
        .as_ref()
        .and_then(|unit| unit.value.as_deref())
        .or_else(|| words::code_of(held.code.as_ref()))
        .unwrap_or_default();
    format!(
        "{comparator}{} {unit}",
        words::amount(held.value.as_ref()).unwrap_or_default()
    )
}
