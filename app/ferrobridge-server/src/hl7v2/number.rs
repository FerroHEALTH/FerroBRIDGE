// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient number that names no assigning authority (PID-3, CX.4 empty).
//!
//! HL7 v2 makes the authority optional, and an analyser sends the bare
//! number a person typed or scanned. The source says which identifier system
//! such a number belongs to and what one looks like, so a free text never
//! reaches the identity source and a number is never guessed into a domain.
//! No specification governs the setting: our own design. No refusal holds
//! the number.

use ferrobridge_hl7v2::parse::{Component, Message};
use fhir_types::codec::Value;
use serde::Deserialize;

use crate::hl7v2::origin;

/// The patient numbers of a source whose messages name no authority.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientNumber {
    /// The identifier system the numbers belong to.
    pub system: String,
    /// The fewest characters of a number.
    pub min_length: usize,
    /// The most characters of a number.
    pub max_length: usize,
    /// The characters a number is made of.
    #[serde(default)]
    pub characters: Characters,
    /// The scheme of the check digit a number ends with, when it has one.
    #[serde(default)]
    pub check_digit: Option<CheckDigit>,
}

/// The characters of a patient number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Characters {
    /// The ASCII digits.
    #[default]
    Digits,
    /// The ASCII letters and digits.
    LettersAndDigits,
}

/// A check digit scheme of HL7 table 0061 whose algorithm HL7 v2.5.1 states
/// with the `CX` data type (chapter 2A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum CheckDigit {
    /// `M10`, the Mod 10 algorithm.
    M10,
    /// `M11`, the Mod 11 algorithm.
    M11,
}

/// Why the patient number of a message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The message carries a result and names no patient.
    Missing,
    /// The number names no authority and the source no system for it.
    NoSystem,
    /// The number has not the form the source gives.
    Malformed,
}

/// The refusal of a patient number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The segment and the field.
    pub at: (&'static str, usize),
    /// Why.
    pub why: Why,
}

impl PatientNumber {
    /// Returns what makes the setting unusable, `None` when nothing does.
    #[must_use]
    pub fn fault(&self) -> Option<&'static str> {
        let digits = self.characters == Characters::Digits;
        if url::Url::parse(&self.system).is_err() {
            Some("patient_number.system is no absolute URI")
        } else if self.min_length == 0 || self.min_length > self.max_length {
            Some("patient_number.min_length is from 1 to max_length")
        } else if self.check_digit.is_some() && (!digits || self.min_length < 2) {
            Some("patient_number.check_digit needs numbers of two digits or more")
        } else {
            None
        }
    }

    /// Returns whether `text` has the form of a number of this source, as it
    /// is written: a space beside it is no part of a number.
    #[must_use]
    pub fn admits(&self, text: &str) -> bool {
        let made_of = match self.characters {
            Characters::Digits => text.bytes().all(|byte| byte.is_ascii_digit()),
            Characters::LettersAndDigits => text.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        };
        made_of
            && (self.min_length..=self.max_length).contains(&text.len())
            && self.check_digit.is_none_or(|scheme| scheme.holds(text))
    }
}

impl CheckDigit {
    /// Returns whether the last digit of `number` is the check digit of the
    /// digits before it.
    fn holds(self, number: &str) -> bool {
        let digits: Option<Vec<u32>> = number
            .chars()
            .rev()
            .map(|digit| digit.to_digit(10))
            .collect();
        let Some((check, body)) = digits.as_deref().and_then(<[u32]>::split_first) else {
            return false;
        };
        let expected = match self {
            Self::M10 => mod10(body),
            Self::M11 => mod11(body),
        };
        !body.is_empty() && expected == *check
    }
}

/// Returns the Mod 10 check digit of `digits`, the units first: the digits at
/// the odd positions doubled, and the digits of all of them added.
fn mod10(digits: &[u32]) -> u32 {
    let sum: u32 = digits
        .chunks(2)
        .map(|pair| {
            let doubled = pair.first().map_or(0, |digit| digit.saturating_mul(2));
            let carried = if doubled > 9 {
                doubled.saturating_sub(9)
            } else {
                doubled
            };
            carried.saturating_add(pair.get(1).copied().unwrap_or_default())
        })
        .sum();
    (10_u32.saturating_sub(sum % 10)) % 10
}

/// Returns the Mod 11 check digit of `digits`, the units first, weighted 2 to
/// 7 over and over.
fn mod11(digits: &[u32]) -> u32 {
    let sum: u32 = digits
        .iter()
        .zip((2_u32..=7).cycle())
        .map(|(digit, weight)| digit.saturating_mul(weight))
        .sum();
    (11_u32.saturating_sub((sum % 11).max(1))) % 10
}

/// Writes the system of `number` into each patient identifier of `bundle`
/// that `message` gives without an authority.
///
/// A number that names an authority is left as the maps wrote it.
///
/// # Errors
///
/// Returns [`Refusal`] for a number without an authority, in PID-3 or MRG-1,
/// that the source names no system for or that has not its form, and for a
/// message that carries a result and names no patient.
pub fn identify(
    bundle: &mut Value,
    message: &Message,
    number: Option<&PatientNumber>,
) -> Result<(), Refusal> {
    let mut bare = Vec::new();
    for at in [("PID", 3), ("MRG", 1)] {
        for text in unassigned(message, at) {
            let refused = |why| Err(Refusal { at, why });
            match number {
                _ if text.trim().is_empty() => return refused(Why::Missing),
                None => return refused(Why::NoSystem),
                Some(number) if !number.admits(text) => return refused(Why::Malformed),
                Some(_) => bare.push(text),
            }
        }
    }
    let mut named = false;
    for identifier in identifiers(bundle) {
        named = true;
        let Value::Object(members) = identifier else {
            continue;
        };
        let is_bare = !members.contains_key("system")
            && members
                .get("value")
                .and_then(Value::as_str)
                .is_some_and(|value| bare.contains(&value));
        if let Some(number) = number.filter(|_| is_bare) {
            let system = Value::String(number.system.clone());
            members.insert(String::from("system"), system);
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
        .flat_map(|field| field.repetitions())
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

    use super::{Characters, CheckDigit, PatientNumber, Refusal, Value, Why, identify};

    const SYSTEM: &str = "https://example.org/fhir/sid/mrn";

    fn digits(min_length: usize, max_length: usize) -> PatientNumber {
        PatientNumber {
            system: String::from(SYSTEM),
            min_length,
            max_length,
            characters: Characters::Digits,
            check_digit: None,
        }
    }

    /// Identifies the patient of a result whose PID-3 is `written`, and
    /// returns the system the Bundle holds for the number then.
    fn identified(
        written: &str,
        number: Option<&PatientNumber>,
    ) -> Result<Option<String>, Refusal> {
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
        identify(&mut bundle, &message, number)?;
        Ok(super::identifiers(&mut bundle)
            .first()
            .and_then(|identifier| identifier.get("system"))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    fn why(written: &str, number: Option<&PatientNumber>) -> Option<Why> {
        identified(written, number).err().map(|refusal| refusal.why)
    }

    #[test]
    fn a_bare_number_takes_the_system_of_its_source() {
        let number = digits(4, 8);
        assert_eq!(
            identified("10234", Some(&number)),
            Ok(Some(String::from(SYSTEM)))
        );
        assert_eq!(why("10234", None), Some(Why::NoSystem));
    }

    #[test]
    fn a_number_that_names_its_authority_is_left_as_it_is() {
        let number = digits(4, 8);
        assert_eq!(identified("H-1^^^NORTHLAB^MR", Some(&number)), Ok(None));
    }

    #[test]
    fn a_text_a_space_and_a_wrong_length_are_no_number() {
        let number = digits(4, 8);
        for text in [
            "Test patient",
            "10234 ",
            " 10234",
            "123",
            "123456789",
            "1-2345",
        ] {
            assert_eq!(why(text, Some(&number)), Some(Why::Malformed), "{text:?}");
        }
    }

    #[test]
    fn a_result_of_nobody_is_refused() {
        let number = digits(4, 8);
        for written in ["", " ", "   "] {
            assert_eq!(
                why(written, Some(&number)),
                Some(Why::Missing),
                "{written:?}"
            );
            assert_eq!(why(written, None), Some(Why::Missing), "{written:?}");
        }
    }

    // NOTE: HL7 v2.5.1 chapter 2A, `CX`: 12345, 401, 9999 and 99999999 have the Mod 10 check
    // digits 5, 0, 4 and 8, and 1234567 has the Mod 11 check digit 4.
    #[test]
    fn a_check_digit_is_the_one_hl7_states() {
        let checked = |scheme, text: &str| {
            PatientNumber {
                check_digit: Some(scheme),
                ..digits(2, 12)
            }
            .admits(text)
        };
        for held in ["123455", "4010", "99994", "999999998"] {
            assert!(checked(CheckDigit::M10, held), "{held}");
        }
        assert!(checked(CheckDigit::M11, "12345674"));
        for (scheme, mistyped) in [
            (CheckDigit::M10, "123465"),
            (CheckDigit::M10, "132455"),
            (CheckDigit::M11, "12345684"),
            (CheckDigit::M11, "21345674"),
        ] {
            assert!(!checked(scheme, mistyped), "{scheme:?} {mistyped}");
        }
    }

    #[test]
    fn a_setting_that_admits_nothing_is_a_fault() {
        assert_eq!(digits(4, 8).fault(), None);
        assert!(digits(0, 8).fault().is_some());
        assert!(digits(9, 8).fault().is_some());
        let relative = PatientNumber {
            system: String::from("mrn"),
            ..digits(4, 8)
        };
        assert!(relative.fault().is_some());
        let lettered = PatientNumber {
            characters: Characters::LettersAndDigits,
            check_digit: Some(CheckDigit::M10),
            ..digits(4, 8)
        };
        assert!(lettered.fault().is_some());
    }
}
