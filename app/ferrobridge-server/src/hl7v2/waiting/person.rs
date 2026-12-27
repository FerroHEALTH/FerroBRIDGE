// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient a kept message names is the one the index holds by the
//! number now.
//!
//! The number was nobody's when the message came, so it can be given to
//! another person since. The birth date is equal, always. The name is equal
//! without its case, its spacing, its accent marks, its hyphens and its
//! apostrophes, and one of the two may state a further given name. A sex that one of them leaves out
//! passes then, and so does a place among twins. Anything else is for a person:
//! the bridge weighs no likeness. No specification governs it: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::patient::{Patient, PatientMultipleBirth};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use unicode_normalization::UnicodeNormalization as _;

use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::waits::Waits;
use crate::hl7v2::exchange::Ready;

/// The name of the patient (PID-5).
const PID_5: usize = 5;

/// Their birth date (PID-7).
const PID_7: usize = 7;

/// Their sex (PID-8).
const PID_8: usize = 8;

/// Whether they are one of several born together (PID-24).
const PID_24: usize = 24;

/// Their place among those (PID-25).
const PID_25: usize = 25;

/// What an apostrophe is written as: O'Brien is one name in every form of it, and
/// without it.
const APOSTROPHES: [char; 10] = [
    '\'', '`', '\u{b4}', '\u{2bb}', '\u{2bc}', '\u{2018}', '\u{2019}', '\u{201b}', '\u{2032}',
    '\u{ff07}',
];

/// The sex that states none (HL7 table 0001 `U`, FHIR `unknown`).
const NOT_KNOWN: &str = "unknown";

impl Face {
    /// Returns once the patient of a message that is `ready` is the one the index
    /// holds by `number`.
    ///
    /// # Errors
    ///
    /// Returns [`Waits::Unlike`] with the fields that differ or that one of the
    /// two leaves out, and [`Waits::Uncompared`] when the index does not answer.
    pub(in crate::hl7v2) async fn same_person(
        &self,
        ready: &Ready,
        number: &SourceIdentifier,
    ) -> Result<(), Settled> {
        let all = || Settled::Waits(Waits::Unlike(vec![PID_5, PID_7, PID_8]));
        let identity = ready.settings.subject.identity();
        // An index that is no Patient Demographics Supplier states nothing to compare with.
        if !identity.asks_about_merges() {
            return Err(all());
        }
        let known = match identity.demographics(number, &OnBehalfOf::System).await {
            Ok(known) => known,
            Err(error) if error.transient() => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "the patient of a kept message could not be compared");
                return Err(Settled::Waits(Waits::Uncompared));
            }
            Err(_) => return Err(all()),
        };
        let unlike = super::patient_of(&ready.bundle)
            .map_or_else(|| vec![PID_5, PID_7, PID_8], |sent| unlike(sent, &known));
        if unlike.is_empty() {
            Ok(())
        } else {
            Err(Settled::Waits(Waits::Unlike(unlike)))
        }
    }
}

/// Returns the PID fields in which `sent`, the Patient of the message, and
/// `known` differ, or which one of them has to state and leaves out.
fn unlike(sent: &Value, known: &Patient) -> Vec<usize> {
    let text = |member: &str| sent.get(member).and_then(Value::as_str);
    let names = sent.get("name").and_then(Value::as_array);
    let is_named = names.unwrap_or_default().iter().any(|name| {
        let family = words(name.get("family").and_then(Value::as_str));
        let given = name.get("given").and_then(Value::as_array);
        let given = words(given.unwrap_or_default().iter().filter_map(Value::as_str));
        known.name.iter().any(|other| {
            let of = other.family.as_ref();
            let other_family = words(of.and_then(|family| family.value.as_deref()));
            let other_given = other
                .given
                .iter()
                .filter_map(|given| given.value.as_deref());
            !family.is_empty() && family == other_family && begins(&given, &words(other_given))
        })
    });
    let born = known
        .birth_date
        .as_ref()
        .and_then(|date| date.value.as_ref());
    let is_born = born.is_some_and(|born| text("birthDate") == Some(born.as_str()));
    let stated = known.gender.as_ref().and_then(|code| code.value.as_ref());
    let stated = stated
        .map(ToString::to_string)
        .filter(|sex| sex != NOT_KNOWN);
    let sex = text("gender").filter(|sex| *sex != NOT_KNOWN);
    let is_sexed = sex
        .zip(stated.as_deref())
        .is_none_or(|(one, other)| one == other);
    let (of_several, order) = match &known.multiple_birth {
        Some(PatientMultipleBirth::Boolean(several)) => (several.value, None),
        Some(PatientMultipleBirth::Integer(order)) => (Some(true), order.value.map(i64::from)),
        None => (None, None),
    };
    let sent_order = match sent.get("multipleBirthInteger") {
        Some(Value::Number(order)) => order.as_i64(),
        _ => None,
    };
    let sent_of_several = match sent.get("multipleBirthBoolean") {
        Some(Value::Bool(several)) => Some(*several),
        _ => sent_order.map(|_| true),
    };
    let is_of_several = sent_of_several
        .zip(of_several)
        .is_none_or(|(one, other)| one == other);
    let is_in_order = sent_order
        .zip(order)
        .is_none_or(|(one, other)| one == other);
    [
        (PID_5, is_named),
        (PID_7, is_born),
        (PID_8, is_sexed),
        (PID_24, is_of_several),
        (PID_25, is_in_order),
    ]
    .into_iter()
    .filter(|(_, same)| !same)
    .map(|(field, _)| field)
    .collect()
}

/// Returns the words of the names in `text` as two are compared: without their
/// case, their accent marks, their hyphens and their apostrophes.
fn words<'a>(text: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let names = text.into_iter().flat_map(|name| {
        name.split(|at: char| at.is_whitespace() || matches!(at, '-' | '\u{2010}' | '\u{2011}'))
    });
    names
        .map(|word| {
            // The accent marks are the combining ones, which stand alone once decomposed.
            word.nfd()
                .filter(|letter| {
                    !('\u{300}'..='\u{36f}').contains(letter) && !APOSTROPHES.contains(letter)
                })
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Whether one of the given names `one` and `other` begins with all of the
/// other, and both state any.
fn begins(one: &[String], other: &[String]) -> bool {
    let both = one.iter().zip(other);
    both.len() > 0 && both.into_iter().all(|(one, other)| one == other)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::{Json as _, Path, Value};
    use fhir_types::r4::patient::Patient;

    use super::unlike;

    /// A Patient as JSON, of these members.
    fn patient([family, given]: [&str; 2], birth: &str, others: &str) -> Value {
        let text = format!(
            r#"{{"resourceType":"Patient","name":[{{"family":"{family}","given":["{given}"]}}],"birthDate":"{birth}"{others}}}"#
        );
        serde_json::from_str(&text).expect("the case is JSON")
    }

    /// The fields in which the two differ.
    fn differ(sent: &Value, known: &Value) -> Vec<usize> {
        let Value::Object(known) = known else {
            panic!("a Patient is an object");
        };
        let known = Patient::from_json(known, &mut Path::root("Patient"));
        unlike(sent, &known.expect("the case is a Patient"))
    }

    const DAY: &str = "1980-01-01";

    /// No field differs.
    const NONE: Vec<usize> = Vec::new();

    #[test]
    fn a_name_is_equal_without_its_accents_its_hyphens_and_a_further_given_name() {
        let known = patient(["Synth\u{e9}-Tic", "Sam Lee"], DAY, "");
        for name in [
            ["SYNTHE TIC", "Sam-Lee"],
            ["Synthe\u{301}-Tic", "sam"],
            ["Synthe-Tic", "Sam Lee Kim"],
        ] {
            let sent = patient(name, DAY, "");
            assert_eq!(NONE, differ(&sent, &known), "{name:?}");
        }
        for name in [
            ["Synthe", "Sam"],
            ["Synthe-Tic", "Lee"],
            ["Synthe-Tic", "Samuel"],
            ["Synthe-Tic", ""],
            ["", "Sam"],
            ["Tic-Synthe", "Sam"],
        ] {
            assert_eq!(vec![5], differ(&patient(name, DAY, ""), &known), "{name:?}");
        }
    }

    #[test]
    fn an_apostrophe_is_no_part_of_a_name() {
        let known = patient(["O\u{2019}Brien", "Sam"], DAY, "");
        for family in [
            "O'Brien",
            "OBRIEN",
            "O`Brien",
            "O\u{2bc}Brien",
            "O\u{b4}Brien",
        ] {
            assert_eq!(
                NONE,
                differ(&patient([family, "Sam"], DAY, ""), &known),
                "{family}"
            );
        }
        assert_eq!(
            vec![5],
            differ(&patient(["O Brien", "Sam"], DAY, ""), &known)
        );
    }

    #[test]
    fn a_birth_date_is_always_equal_and_a_sex_never_contradicts() {
        let of = |birth, others| patient(["Synthetic", "Sam"], birth, others);
        let male = r#","gender":"male""#;
        let known = of(DAY, male);
        assert_eq!(vec![7], differ(&of("1980-01-10", male), &known));
        assert_eq!(vec![7], differ(&of("1980", male), &known));
        for sex in ["", r#","gender":"unknown""#] {
            assert_eq!(NONE, differ(&of(DAY, sex), &known));
            assert_eq!(NONE, differ(&known, &of(DAY, sex)));
        }
        assert_eq!(vec![8], differ(&of(DAY, r#","gender":"female""#), &known));
    }

    #[test]
    fn one_of_twins_is_not_the_other() {
        let of = |birth: &str| patient(["Synthetic", "Baby"], DAY, birth);
        let first = of(r#","multipleBirthInteger":1"#);
        let single = of(r#","multipleBirthBoolean":false"#);
        assert_eq!(
            vec![25],
            differ(&first, &of(r#","multipleBirthInteger":2"#))
        );
        assert_eq!(vec![24], differ(&first, &single));
        assert_eq!(vec![24], differ(&single, &first));
        assert_eq!(NONE, differ(&first, &of(r#","multipleBirthBoolean":true"#)));
        assert_eq!(NONE, differ(&first, &of("")), "one does not state it");
    }
}
