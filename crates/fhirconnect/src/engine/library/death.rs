// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that keep the death of a person.
//!
//! `Patient.deceased[x]` is a `boolean` or a `dateTime` (FHIR R4
//! `patient-definitions.html#Patient.deceased[x]`). The patient definition of the
//! reference CDR holds both in one cluster, a flag that is always there and a
//! date, "true with no date when it is known that the patient died and not when".
//! So a date writes the flag as well, and one of the two comes out: the date when
//! the record is sure of one, or else the flag. A date a record gives as
//! approximate comes out as the flag, since a `dateTime` would read as exact. No
//! specification defines the functions: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::primitives::DateTime;
use openehr_rm::v1_2::data_types::basic::dv_boolean::DvBoolean;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;

use crate::engine::lens::Lens as _;
use crate::engine::lens::date::DateLens;
use crate::engine::lens::date_time::DateTimeLens;
use crate::engine::library::cell;
use crate::engine::library::class_at;
use crate::engine::library::datum;
use crate::engine::library::port_value;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function between `deceasedBoolean` and the death.
pub const DECEASED_FLAG: &str = "deceasedFlag";

/// The name of the function between `deceasedDateTime` and the death.
pub const DECEASED_DATE: &str = "deceasedDate";

/// Whether the person has died.
const FLAG: &str = "items[id68]";

/// When the person died.
const DATE: &str = "items[id69]";

/// The ports of both functions.
pub const PORTS: &[&str] = &[FLAG, DATE];

/// The class of [`FLAG`].
const DV_BOOLEAN: &str = "DV_BOOLEAN";

/// The class of a [`DATE`] with no time of day.
const DV_DATE: &str = "DV_DATE";

/// The class of a [`DATE`] with one.
const DV_DATE_TIME: &str = "DV_DATE_TIME";

/// What a record says of the death, as one form of `deceased[x]`.
enum Stated {
    /// Whether the person has died.
    Flag(bool),
    /// The FHIR `dateTime` they died at.
    At(String),
}

/// Writes `deceasedBoolean` as the flag alone.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when the element is no boolean.
pub fn flag_to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let Value::Bool(value) = *element else {
        return Err(refused(DECEASED_FLAG, "`deceasedBoolean` is no boolean"));
    };
    Ok(Ports::new().with(FLAG, datum(DV_BOOLEAN, &DvBoolean { value })))
}

/// Writes `deceasedDateTime` as the flag and the date, which is a `DV_DATE` when
/// the element has no time of day.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when the element is no `dateTime`.
pub fn date_to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let code = DECEASED_DATE;
    let sent = element
        .as_str()
        .filter(|text| DateTime::check(text).is_ok())
        .ok_or_else(|| refused(code, "`deceasedDateTime` is no dateTime"))?;
    let date = if sent.contains('T') {
        let held: DvDateTime = DateTimeLens
            .put(&DateTime::from(sent), None)
            .map_err(|source| cell(code, source))?;
        datum(DV_DATE_TIME, &held)
    } else {
        let held: DvDate = DateLens
            .put(&sent.into(), None)
            .map_err(|source| cell(code, source))?;
        datum(DV_DATE, &held)
    };
    Ok(Ports::new()
        .with(FLAG, datum(DV_BOOLEAN, &DvBoolean { value: true }))
        .with(DATE, date))
}

/// Reads the death as `deceasedBoolean`, nothing when [`date_to_fhir`] gives it.
///
/// # Errors
///
/// Returns the errors of [`date_to_fhir`].
pub fn flag_to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    Ok(match stated(DECEASED_FLAG, ports)? {
        Some(Stated::Flag(died)) => Some(Value::Bool(died)),
        Some(Stated::At(_)) | None => None,
    })
}

/// Reads the death as `deceasedDateTime`, nothing when [`flag_to_fhir`] gives it.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a value is of another class, when the date
/// is none FHIR has a form for, and when the record holds a date of death and says
/// that the person has not died.
pub fn date_to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    Ok(match stated(DECEASED_DATE, ports)? {
        Some(Stated::At(date)) => Some(Value::String(date)),
        Some(Stated::Flag(_)) | None => None,
    })
}

/// Returns what the record says of the death, `None` when it says nothing.
fn stated(code: &str, ports: &Ports) -> Result<Option<Stated>, MappingCodeError> {
    let died = port_value::<DvBoolean>(code, ports, FLAG)?.map(|flag| flag.value);
    let (date, exact) = match class_at(ports, DATE) {
        None => return Ok(died.map(Stated::Flag)),
        Some(DV_DATE_TIME) => port_value::<DvDateTime>(code, ports, DATE)?.map(|held| {
            let exact = is_exact(held.magnitude_status.as_deref(), held.accuracy.is_some());
            (held.value, exact)
        }),
        Some(_) => port_value::<DvDate>(code, ports, DATE)?.map(|held| {
            let exact = is_exact(held.magnitude_status.as_deref(), held.accuracy.is_some());
            (held.value, exact)
        }),
    }
    .ok_or_else(|| refused(code, "the date of death holds no value"))?;
    if died == Some(false) {
        return Err(refused(
            code,
            "the record holds a date of death and says that the person has not died, so neither is given",
        ));
    }
    if !exact {
        return Ok(Some(Stated::Flag(true)));
    }
    // NOTE: R4 datatypes.html, `dateTime`: a time of day has its seconds and an offset, and a
    // record's may lack either, so the day is given and nothing is made up.
    let day = date.split('T').next().unwrap_or_default();
    [date.as_str(), day]
        .into_iter()
        .find(|text| DateTime::check(text).is_ok())
        .map(|text| Some(Stated::At(String::from(text))))
        .ok_or_else(|| refused(code, "the date of death has no form of a FHIR dateTime"))
}

/// Whether a date with this `status` of its magnitude is the date itself, and not
/// one near it (RM Data Types IM, `DV_QUANTIFIED.magnitude_status`).
fn is_exact(status: Option<&str>, has_accuracy: bool) -> bool {
    status.is_none_or(|status| status == "=") && !has_accuracy
}
