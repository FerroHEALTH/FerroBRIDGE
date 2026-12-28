// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions between the onset of an allergy and an amount of time.
//!
//! CKM `EVALUATION.adverse_reaction_risk.v2` `at0133` takes a duration that is
//! "the age of the individual at the time of the onset; or the duration of time
//! since the onset occurred", and nothing in the record says which. An `Age` made
//! of it would be one nobody stated, so it goes out in words, and a received
//! `Age` is stored in words, which keep that it is one. No specification
//! defines the functions: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::age::Age;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::duration::TimeUnit;
use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;
use crate::engine::traverse::functions::SELF_PORT;

/// The function that quotes a duration that may be an age or a time since.
pub const QUOTED_DURATION: &str = "quotedOnsetDuration";

/// The function that stores a received `Age` in words.
pub const AGE_TO_TEXT: &str = "ageToText";

/// The one port of both.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The class of an age in words.
const TEXT: &str = "DV_TEXT";

/// Quotes the duration the node holds and says what the record leaves open.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// duration.
pub fn duration_to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held = port_value::<DvDuration>(QUOTED_DURATION, ports, SELF_PORT)?;
    Ok(held.map(|held| {
        Value::String(format!(
            "{} in the record, which does not say whether this is the age at the onset or the \
             time since the onset",
            said(held)
        ))
    }))
}

/// Writes an `Age` as a text that says it is one: `age at onset: 5 years`.
///
/// # Errors
///
/// Returns [`MappingCodeError::FhirDecode`] when the element is no `Age`.
pub fn age_to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let age: Age = decode(AGE_TO_TEXT, "Age", element)?;
    let Some(amount) = age.value.as_ref().and_then(|held| held.value.as_deref()) else {
        return Ok(Ports::new());
    };
    let code = age.code.as_ref().and_then(|held| held.value.as_deref());
    let sent = age.unit.as_ref().and_then(|held| held.value.as_deref());
    let said = match code.and_then(TimeUnit::from_ucum) {
        Some(unit) => counted(amount, unit),
        None => [Some(amount), sent.or(code)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
    };
    let comparator = age
        .comparator
        .as_ref()
        .and_then(|held| held.value.as_deref())
        .map_or_else(String::new, |comparator| format!("{comparator} "));
    let text = DvText::DvText(DvTextData {
        value: format!("age at onset: {comparator}{said}"),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    });
    Ok(Ports::new().with(SELF_PORT, datum(TEXT, &text)))
}

/// Says `held` in words, with its status when that is another than "=": `< 5 years`.
pub(in crate::engine) fn said(held: DvDuration) -> String {
    let said = in_words(&held.value).unwrap_or(held.value);
    match held.magnitude_status.as_deref() {
        Some(status) if status != "=" => format!("{status} {said}"),
        _ => said,
    }
}

/// Says each component of an ISO 8601 duration (`1 year 10 days`), `None` for a
/// text that is no plain one.
fn in_words(iso: &str) -> Option<String> {
    let mut said = Vec::new();
    let mut amount = String::new();
    let mut in_time = false;
    for sign in iso.strip_prefix('P')?.chars() {
        let unit = match (sign, in_time) {
            ('0'..='9' | '.', _) => {
                amount.push(sign);
                continue;
            }
            ('T', false) if amount.is_empty() => {
                in_time = true;
                continue;
            }
            ('Y', false) => TimeUnit::Year,
            ('M', false) => TimeUnit::Month,
            ('W', false) => TimeUnit::Week,
            ('D', false) => TimeUnit::Day,
            ('H', true) => TimeUnit::Hour,
            ('M', true) => TimeUnit::Minute,
            ('S', true) => TimeUnit::Second,
            _ => return None,
        };
        if amount.is_empty() {
            return None;
        }
        said.push(counted(&amount, unit));
        amount.clear();
    }
    (amount.is_empty() && !said.is_empty()).then(|| said.join(" "))
}

/// Says `amount` of `unit`: `1 year`, `5 years`.
fn counted(amount: &str, unit: TimeUnit) -> String {
    let one = match unit {
        TimeUnit::Second => "second",
        TimeUnit::Minute => "minute",
        TimeUnit::Hour => "hour",
        TimeUnit::Day => "day",
        TimeUnit::Week => "week",
        TimeUnit::Month => "month",
        TimeUnit::Year => "year",
    };
    let more = if amount == "1" { "" } else { "s" };
    format!("{amount} {one}{more}")
}
