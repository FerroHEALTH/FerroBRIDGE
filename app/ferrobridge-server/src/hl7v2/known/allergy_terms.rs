// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the terminology server says of the codes of an allergy: whether a
//! published coding system holds the allergen, and what HL7 calls a code of its
//! own tables. No specification governs what a receiver takes for an allergen:
//! our own design, which holds no list of codes or words.

use ferrobridge_hl7v2::parse::Segment;
use fhir_types::codec::Value;
use fhirconnect::engine::terminology::{TerminologyError, lookup_request};

use super::allergies::{SEVERITY, STATUS};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::said::component;
use crate::terminology::{Direction, Translator};

/// The names of the coding systems (HL7 table 0396).
const CODING_SYSTEMS: &str = "http://terminology.hl7.org/CodeSystem/v2-0396";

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

/// Whether a published coding system holds one of the codings of `code`, the
/// `CodeableConcept` of an allergen.
///
/// | The system | holds the code when |
/// |---|---|
/// | an address | the server knows the code, or registers the system and holds no codes of it |
/// | a name no registry settled | HL7 table 0396 has the name, and it is no local one |
///
/// # Errors
///
/// Returns [`Settled::TableMaps`] when the server does not answer, so the sender
/// sends the message again.
// NOTE: HL7 v2.5.1 table 0396: `L` and `99zzz` are local general codes.
pub(super) async fn is_published(translator: &Translator, code: &Value) -> Result<bool, Settled> {
    let codings = code.get("coding").and_then(Value::as_array);
    for coding in codings.unwrap_or_default() {
        let text = |member: &str| coding.get(member).and_then(Value::as_str);
        let (Some(system), Some(code)) = (text("system"), text("code")) else {
            continue;
        };
        let is_held = if system.contains(':') {
            is_held(translator, system, code).await?
        } else {
            system != "L"
                && !system.starts_with("99")
                && (display(translator, CODING_SYSTEMS, system).await)
                    .map_err(|error| unanswered(&error))?
                    .is_some()
        };
        if is_held {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the code system at the address `system` holds `code`, as far as the
/// server can tell.
async fn is_held(translator: &Translator, system: &str, code: &str) -> Result<bool, Settled> {
    let known = display(translator, system, code).await;
    if known.map_err(|error| unanswered(&error))?.is_some() {
        return Ok(true);
    }
    let Some(client) = translator.client() else {
        return Ok(false);
    };
    let served = client.code_system_count(system).await;
    if served.map_err(|error| unanswered(&error))? > 0 {
        return Ok(false);
    }
    let registered = client.registered_code_system_count(system).await;
    Ok(registered.map_err(|error| unanswered(&error))? > 0)
}

/// Returns how a message settles whose codes the server did not answer for.
fn unanswered<E: std::error::Error + 'static>(error: &E) -> Settled {
    tracing::warn!(error = %crate::indicators::reason(error), "the terminology server did not say whether an allergen is one of a published coding system");
    Settled::TableMaps
}
