// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function between R4 `Dosage.maxDosePerPeriod` and the maximum dose of
//! `openEHR-EHR-INSTRUCTION.medication_order.v3` (`at0051`).
//!
//! R4 states the "Upper limit on medication per unit of time" as a `Ratio`
//! (<https://hl7.org/fhir/R4/datatypes-definitions.html#Dosage.maxDosePerPeriod>),
//! and the archetype as a maximum amount (`at0130`) over an allowed period
//! (`at0053`). No specification defines the function: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::ratio::Ratio;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::quantity::dv_quantity::DvQuantity;

use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::duration;
use crate::engine::library::duration::TimeUnit;
use crate::engine::library::dv_quantity;
use crate::engine::library::encode;
use crate::engine::library::port_value;
use crate::engine::library::quantity_of;
use crate::engine::library::refused;
use crate::engine::library::ucum_amount;
use crate::engine::library::ucum_quantity;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const MAXIMUM_DOSE: &str = "maxDosePerPeriodToMaximumDose";

/// The maximum amount.
const AMOUNT: &str = "items[at0130]";

/// The allowed period.
const PERIOD: &str = "items[at0053]";

/// The ports of the function.
pub const PORTS: &[&str] = &[AMOUNT, PERIOD];

/// Writes a `Ratio` as the maximum amount and the period it is allowed over.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Ratio`, names one side
/// alone (R4 `rat-1`), an amount the `DV_QUANTITY` cell refuses, or a period in
/// no unit of time: a maximum that is not kept is a dose without its limit.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let code = MAXIMUM_DOSE;
    let ratio: Ratio = decode(code, "Ratio", element)?;
    let (Some(most), Some(over)) = (ratio.numerator.as_ref(), ratio.denominator.as_ref()) else {
        return Err(refused(
            code,
            "a ratio names both a numerator and a denominator (R4 `rat-1`)",
        ));
    };
    let (value, units) = ucum_amount(code, over)?;
    let unit = TimeUnit::from_ucum(units).ok_or_else(|| {
        refused(
            code,
            format!("the period's unit `{units}` is no unit of time"),
        )
    })?;
    let period = duration::to_iso(code, value, unit)?;
    Ok(Ports::new()
        .with(AMOUNT, datum("DV_QUANTITY", &dv_quantity(code, most)?))
        .with(PERIOD, datum("DV_DURATION", &period)))
}

/// Reads the maximum amount and its period back as a `Ratio`.
///
/// An amount with no period is not written: R4 has no limit without one, and
/// the run names the element as unread.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a port holds a value of another class, or
/// one its cell refuses.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let code = MAXIMUM_DOSE;
    let (Some(most), Some(over)) = (
        port_value::<DvQuantity>(code, ports, AMOUNT)?,
        port_value::<DvDuration>(code, ports, PERIOD)?,
    ) else {
        return Ok(None);
    };
    let (value, unit) = duration::from_iso(code, &over)?;
    let ratio = Ratio {
        numerator: Some(quantity_of(code, &most)?),
        denominator: Some(ucum_quantity(&value, unit.ucum())),
        ..Ratio::default()
    };
    encode(code, &ratio).map(Some)
}
