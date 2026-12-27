// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the terminology server says of the codes of an allergy: whether it knows
//! the allergen, and what HL7 calls a code of its own tables. No specification
//! governs what a receiver takes for an allergen: our own design, which holds no
//! list of codes or words.

use ferrobridge_hl7v2::parse::Segment;
use fhir_types::codec::Value;
use fhirconnect::engine::terminology::{TerminologyError, lookup_request};

use super::allergies::{SEVERITY, STATUS};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::said::component;
use crate::terminology::{Direction, Translator, refused_question};

/// Returns what the server calls `code` of `system`, `None` for a code it does not
/// know and with no server to ask.
async fn display(
    translator: &Translator,
    system: &str,
    code: &str,
) -> Result<Option<String>, TerminologyError> {
    let asked = lookup_request(system, code, None);
    let found = translator
        .run(Direction::ToOpenehr, |terms| terms.lookup(&asked))
        .await;
    match found {
        Ok(found) => Ok(found.and_then(|found| found.display.value)),
        Err(TerminologyError::NotConfigured) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Returns `code` of the HL7 table `table` with the display HL7 publishes for it,
/// or with the number of the table where the server gives none.
async fn of_table(translator: &Translator, table: &str, code: &str) -> String {
    let system = format!("http://terminology.hl7.org/CodeSystem/v2-{table}");
    match display(translator, &system, code).await {
        Ok(Some(display)) => format!("{code}, {display}"),
        // NOTE: no specification governs this: our own design; the code stands beside its table
        // where no server says more, and nothing of the allergy is lost.
        Ok(None) | Err(_) => format!("{code} (HL7 table {table})"),
    }
}

/// Returns what `sent` says of its severity and its clinical status, in words. A
/// code that comes alone gets the display of its HL7 table.
pub(super) async fn quoted((id, sent): (&str, &Segment), translator: &Translator) -> String {
    let mut quoted = Vec::new();
    for (name, field, table) in [
        ("Severity", SEVERITY, "0128"),
        ("Clinical status", STATUS, "0438"),
    ] {
        if field == STATUS && id != "IAM" {
            continue;
        }
        let part =
            |place| component(sent, field, place).filter(|part| !matches!(*part, "" | "\"\""));
        let is_of_table = part(3).is_none_or(|system| system == format!("HL7{table}"));
        let said = match (part(1), part(2)) {
            (Some(code), None) if is_of_table => of_table(translator, table, code).await,
            (code, text) => {
                let parts: Vec<&str> = code.into_iter().chain(text).collect();
                parts.join(", ")
            }
        };
        if !said.is_empty() {
            quoted.push(format!("{name} as sent ({id}-{field}): {said}"));
        }
    }
    quoted.join(". ")
}

/// Whether the terminology server knows one of the codings of `code`, the
/// `CodeableConcept` of an allergen. A server that refuses the question in another
/// way than "not found" does not say that it knows the code.
///
/// A name of a coding system that the registry did not settle is no address the
/// server can be asked about, so its code is not known.
///
/// # Errors
///
/// Returns [`Settled::TableMaps`] when the server does not answer, fails or refuses
/// the credentials of the bridge, so the sender sends the message again.
pub(super) async fn is_known(translator: &Translator, code: &Value) -> Result<bool, Settled> {
    let codings = code.get("coding").and_then(Value::as_array);
    for coding in codings.unwrap_or_default() {
        let text = |member: &str| coding.get(member).and_then(Value::as_str);
        let (Some(system), Some(code)) = (text("system"), text("code")) else {
            continue;
        };
        if !system.contains(':') {
            continue;
        }
        match display(translator, system, code).await {
            Ok(Some(_)) => return Ok(true),
            Ok(None) => {}
            Err(error) if refused_question(&error) => {
                tracing::warn!(error = %crate::indicators::reason(&error), "the terminology server refused to say whether it knows the code of an allergen, so the code counts as not known");
            }
            Err(error) => {
                tracing::warn!(error = %crate::indicators::reason(&error), "the terminology server did not say whether it knows the code of an allergen");
                return Err(Settled::TableMaps);
            }
        }
    }
    Ok(false)
}
