// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient number that names no assigning authority (PID-3, CX.4 empty).
//!
//! HL7 v2 makes the authority optional, and an analyser sends the bare
//! number a person typed or scanned. The source says which identifier system
//! such a number belongs to, and the identity source alone says whether it
//! knows it: the bridge judges no number. No specification governs the
//! setting: our own design. No refusal holds the number.

use ferrobridge_hl7v2::parse::{Component, Field, Message};
use fhir_types::codec::Value;

use crate::hl7v2::origin;

/// Why the patient number of a message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The message carries a result and names no patient.
    Missing,
    /// The number names no authority and the source no system for it.
    NoSystem,
}

/// The refusal of a patient number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The segment and the field.
    pub at: (&'static str, usize),
    /// Why.
    pub why: Why,
}

/// Writes `system` into each patient identifier of `bundle` that `message`
/// gives without an authority.
///
/// A number that names an authority is left as the maps wrote it. Trailing
/// blanks are no part of a bare one, since `CX.1` is an `ST`, "left justified
/// with trailing blanks optional" (HL7 v2.5.1 §2.A.1.74); the rest goes on
/// as it came.
///
/// # Errors
///
/// Returns [`Refusal`] for a number without an authority, in PID-3 or MRG-1,
/// when `system` is `None`, and for a message that carries a result and names
/// no patient.
pub fn identify(
    bundle: &mut Value,
    message: &Message,
    system: Option<&str>,
) -> Result<(), Refusal> {
    let mut bare = Vec::new();
    for at in [("PID", 3), ("MRG", 1)] {
        for text in unassigned(message, at) {
            if text.trim_end_matches(' ').is_empty() {
                return Err(Refusal {
                    at,
                    why: Why::Missing,
                });
            }
            if system.is_none() {
                return Err(Refusal {
                    at,
                    why: Why::NoSystem,
                });
            }
            bare.push(text);
        }
    }
    let mut named = false;
    for identifier in identifiers(bundle) {
        named = true;
        let Value::Object(members) = identifier else {
            continue;
        };
        if members.contains_key("system") {
            continue;
        }
        let number = members
            .get("value")
            .and_then(Value::as_str)
            .filter(|value| bare.contains(value))
            .map(|value| value.trim_end_matches(' ').to_owned());
        if let (Some(system), Some(number)) = (system, number) {
            members.insert(String::from("system"), Value::String(system.to_owned()));
            members.insert(String::from("value"), Value::String(number));
        }
    }
    if !named && origin::carries_results(message) {
        return Err(Refusal {
            at: ("PID", 3),
            why: Why::Missing,
        });
    }
    Ok(())
}

/// Returns the first component of each valued repetition of the field at
/// `position` of each segment `id` that names no assigning authority (CX.4).
fn unassigned<'m>(
    message: &'m Message,
    (id, position): (&'static str, usize),
) -> impl Iterator<Item = &'m str> {
    message
        .segments()
        .iter()
        .filter(move |segment| segment.id() == id)
        .filter_map(move |segment| segment.field(position))
        .flat_map(Field::repetitions)
        .filter(|repetition| {
            repetition.is_valued() && !repetition.component(4).is_some_and(Component::is_valued)
        })
        .map(|repetition| repetition.text().unwrap_or_default())
}

/// Returns each identifier of each `Patient` of `bundle`.
fn identifiers(bundle: &mut Value) -> Vec<&mut Value> {
    let Value::Object(document) = bundle else {
        return Vec::new();
    };
    let Some(Value::Array(entries)) = document.get_mut("entry") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries {
        if let Value::Object(entry) = entry
            && let Some(Value::Object(resource)) = entry.get_mut("resource")
            && resource.get("resourceType").and_then(Value::as_str) == Some("Patient")
            && let Some(Value::Array(identifiers)) = resource.get_mut("identifier")
        {
            found.extend(identifiers);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Refusal, Value, Why, identify};

    const SYSTEM: &str = "https://example.org/fhir/sid/mrn";

    /// Identifies the patient of a result whose PID-3 is `written`, and
    /// returns the system and the value the Bundle holds then.
    fn identified(
        written: &str,
        system: Option<&str>,
    ) -> Result<(Option<String>, Option<String>), Refusal> {
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|||20260925143000||ORU^R01|1|P|2.4\r\
             PID|1||{written}\r\
             OBX|1|ST|Chol||5.4\r"
        );
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let value = written.split('^').next().unwrap_or_default();
        let identifier = if value.is_empty() {
            String::new()
        } else {
            format!(r#","identifier":[{{"value":"{value}"}}]"#)
        };
        let mut bundle: Value = serde_json::from_str(&format!(
            r#"{{"resourceType":"Bundle","entry":[{{"resource":{{"resourceType":"Patient"{identifier}}}}}]}}"#
        ))
        .expect("a JSON document");
        identify(&mut bundle, &message, system)?;
        let held = super::identifiers(&mut bundle);
        let member = |name| {
            held.first()
                .and_then(|identifier| identifier.get(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        Ok((member("system"), member("value")))
    }

    #[test]
    fn a_bare_number_takes_the_system_of_its_source_whatever_it_looks_like() {
        for written in [
            "7",
            "10234",
            "9434765919",
            "1-2345",
            " 10234",
            "Test patient",
        ] {
            assert_eq!(
                identified(written, Some(SYSTEM)),
                Ok((Some(String::from(SYSTEM)), Some(String::from(written)))),
                "{written:?}"
            );
        }
    }

    // NOTE: HL7 v2.5.1 §2.A.1.74: an `ST` has "trailing blanks optional", so they say nothing.
    #[test]
    fn a_trailing_blank_is_no_part_of_a_number() {
        assert_eq!(
            identified("10234  ", Some(SYSTEM)),
            Ok((Some(String::from(SYSTEM)), Some(String::from("10234"))))
        );
    }

    #[test]
    fn a_number_that_names_its_authority_is_left_as_it_is() {
        assert_eq!(
            identified("H-1^^^NORTHLAB^MR", Some(SYSTEM)),
            Ok((None, Some(String::from("H-1"))))
        );
    }

    #[test]
    fn a_number_of_no_domain_and_a_result_of_nobody_are_refused() {
        let why = |written, system| identified(written, system).err().map(|refusal| refusal.why);
        assert_eq!(why("10234", None), Some(Why::NoSystem));
        for written in ["", " ", "   "] {
            assert_eq!(
                why(written, Some(SYSTEM)),
                Some(Why::Missing),
                "{written:?}"
            );
            assert_eq!(why(written, None), Some(Why::Missing), "{written:?}");
        }
    }
}
