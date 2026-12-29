// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An allergen, a problem or a medicine that its sender states in words alone.
//!
//! R4 lets `AllergyIntolerance.code` be "either a positive or a negated/excluded
//! statement", and the IPS guide does the same for a problem and a medicine (2.0.1, Empty
//! Sections and Missing Data). Words do not say which of the two they are to a program, so
//! "No known medication" is stored as a medicine of that name. It is stored, since a true one
//! that was left out would harm, and its sender is told. No list of such words is kept. No
//! specification governs the warning: our own design.

use fhir_types::codec::Value;

use super::contained;
use super::covers;
use super::local;
use super::paths_of;
use super::turned::Taken;
use super::turned::taken;
use crate::engine::arrival::Arrival;
use crate::engine::medicine;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;

/// Returns the warning for what `document` is about, when it states that in words alone.
///
/// `entry` answers the resource a literal reference names, for a medicine that `document`
/// does not contain.
#[must_use]
pub fn in_words<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
) -> Option<Warning> {
    let (path, loss, concept, _) = about(document, entry)?;
    is_in_words(concept).then(|| Warning::new(loss, Location::default().with_fhir(path)))
}

/// Returns the warning of [`in_words`] for each resource a run took whose words `arrived`
/// says the composition holds, and for each condition of a specimen in words that it does not hold.
#[must_use]
pub fn of_a_run<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    arrived: &[Arrival],
) -> Vec<Warning> {
    let taken = taken(document, entry, arrived);
    let of = |literal: &str| entry(literal).map(|(_, resource)| resource);
    let mut told: Vec<Warning> = (taken.iter())
        .filter_map(|one| {
            by_its_concept(one, &of, arrived).or_else(|| by_another_name(one, &of, arrived))
        })
        .collect();
    told.extend(taken.iter().flat_map(|one| conditions(one, arrived)));
    told
}

/// Returns the warning for what `one` is about, when its concept has words and no code and
/// `arrived` says that the composition holds them.
fn by_its_concept<'a>(
    one: &Taken<'a>,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
    arrived: &[Arrival],
) -> Option<Warning> {
    let (path, loss, concept, through) = about(one.resource, entry)?;
    let (held, below) = match through {
        Some(literal) => (paths_of(arrived, Some(literal)), "Medication.code"),
        None => (paths_of(arrived, one.reference.as_deref()), path),
    };
    let is_held = held.iter().any(|held| covers(below, held));
    (is_in_words(concept) && is_held).then(|| Warning::new(loss, place(one.resource, path)))
}

/// Returns the warning for the medicine of `one` that has no code, when `arrived` says that the
/// composition holds the name another element gives it: the product name, the words of the
/// reference or the ingredients ([`medicine`]).
fn by_another_name<'a>(
    one: &Taken<'a>,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
    arrived: &[Arrival],
) -> Option<Warning> {
    let path = medication(one.resource.get("resourceType")?.as_str()?)?;
    let label = medicine::label_of(one.resource.get("medicationReference")?.as_object()?);
    let found = medicine_of(one.resource, entry);
    if found.is_some_and(|(_, medicine)| medicine.get("code").is_some_and(is_coded)) {
        return None;
    }
    let holds = |reference: Option<&str>, outer: &str| {
        let held = paths_of(arrived, reference);
        held.iter().any(|path| covers(outer, path))
    };
    let by_its_resource = found.is_some_and(|(literal, medicine)| {
        medicine::named(medicine, label).is_some() && holds(Some(literal), "Medication.code")
    });
    let by_its_reference = holds(one.reference.as_deref(), &format!("{path}.display"));
    let loss = Loss::StatedInWords {
        about: String::from("medicine"),
    };
    (by_its_resource || by_its_reference).then(|| Warning::new(loss, place(one.resource, path)))
}

/// Returns the element of a resource of the type `kind` that names its medicine.
fn medication(kind: &str) -> Option<&'static str> {
    match kind {
        "MedicationRequest" => Some("MedicationRequest.medication"),
        "MedicationStatement" => Some("MedicationStatement.medication"),
        _ => None,
    }
}

/// Returns `path`, an element of `resource`, as a place of it.
fn place(resource: &Value, path: &str) -> Location {
    let member = |name: &str| resource.get(name).and_then(Value::as_str);
    let at = Location::default().with_fhir(path);
    match member("resourceType").zip(member("id")) {
        Some((kind, id)) => at.with_resource(format!("{kind}/{id}")),
        None => at,
    }
}

/// Returns the warning for each condition of the specimen `one` that is in words alone and of which
/// `arrived` says nothing: the place of a condition can take a code alone.
fn conditions(one: &Taken<'_>, arrived: &[Arrival]) -> Vec<Warning> {
    let is_specimen = one.resource.get("resourceType").and_then(Value::as_str) == Some("Specimen");
    let conditions = one.resource.get("condition").and_then(Value::as_array);
    let conditions = conditions.filter(|_| is_specimen).unwrap_or_default();
    let held = paths_of(arrived, one.reference.as_deref());
    let paths = (0_usize..).map(|index| format!("Specimen.condition[{index}]"));
    let lost = paths.zip(conditions).filter(|(path, condition)| {
        is_in_words(condition) && !held.iter().any(|held| covers(path, held))
    });
    lost.map(|(path, _)| Warning::new(Loss::NotStored, place(one.resource, &path)))
        .collect()
}

/// Returns the element that says what `document` is about, what is told of it in words, its
/// concept, and the literal reference to the resource that holds the concept.
pub(super) fn about<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
) -> Option<(&'static str, Loss, &'a Value, Option<&'a str>)> {
    let worded = |about: &str| Loss::StatedInWords {
        about: String::from(about),
    };
    match document.get("resourceType").and_then(Value::as_str)? {
        "AllergyIntolerance" => Some((
            "AllergyIntolerance.code",
            Loss::InWords,
            document.get("code")?,
            None,
        )),
        "Condition" => Some((
            "Condition.code",
            worded("problem"),
            document.get("code")?,
            None,
        )),
        kind => {
            let path = medication(kind)?;
            if let Some(concept) = document.get("medicationCodeableConcept") {
                return Some((path, worded("medicine"), concept, None));
            }
            let (literal, medicine) = medicine_of(document, entry)?;
            Some((
                path,
                worded("medicine"),
                medicine.get("code")?,
                Some(literal),
            ))
        }
    }
}

/// Returns the literal reference of `document` to its medicine, and the resource it names.
pub(super) fn medicine_of<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<&'a Value>,
) -> Option<(&'a str, &'a Value)> {
    let literal = document
        .get("medicationReference")?
        .get("reference")?
        .as_str()?;
    let medicine = contained(document)
        .iter()
        .find(|one| local(one).as_deref() == Some(literal))
        .or_else(|| entry(literal))?;
    Some((literal, medicine))
}

/// Whether `concept` names something: by a text, or by the code or the display of a coding.
pub(crate) fn is_named(concept: &Value) -> bool {
    let codings = concept.get("coding").and_then(Value::as_array);
    let codings = codings.unwrap_or_default().iter();
    (codings.flat_map(|coding| [coding.get("code"), coding.get("display")]))
        .chain([concept.get("text")])
        .filter_map(|words| words.and_then(Value::as_str))
        .any(|words| !words.trim().is_empty())
}

/// Whether a coding of `concept` has a code.
fn is_coded(concept: &Value) -> bool {
    let codings = concept.get("coding").and_then(Value::as_array);
    (codings.unwrap_or_default().iter()).any(|coding| coding.get("code").is_some())
}

/// Whether `concept` has words, a text or the display of a coding, and no code.
fn is_in_words(concept: &Value) -> bool {
    let codings = concept.get("coding").and_then(Value::as_array);
    let codings = codings.unwrap_or_default();
    let mut words = std::iter::once(concept.get("text"))
        .chain(codings.iter().map(|coding| coding.get("display")))
        .filter_map(|words| words.and_then(Value::as_str));
    !is_coded(concept) && words.any(|words| !words.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::tests::read;
    use super::in_words;
    use super::of_a_run;
    use crate::engine::arrival::Arrival;

    /// What is told of `text`, by the element it names.
    fn told(text: &str) -> Vec<(String, String)> {
        in_words(&read(text), &|_| None)
            .into_iter()
            .map(|warning| {
                let path = warning.location().fhir().unwrap_or_default().to_owned();
                (path, warning.to_string())
            })
            .collect()
    }

    #[test]
    fn a_problem_and_a_medicine_in_words_are_told_and_coded_ones_are_not() {
        let words = r#"{"text":"No known synthetic thing"}"#;
        let coded = r#"{"coding":[{"system":"urn:local","code":"1"}],"text":"Synthetic"}"#;
        for (concept, count) in [(words, 1), (coded, 0), (r#"{"text":" "}"#, 0)] {
            for (text, path) in [
                (
                    format!(r#"{{"resourceType":"Condition","code":{concept}}}"#),
                    "Condition.code",
                ),
                (
                    format!(r#"{{"resourceType":"AllergyIntolerance","code":{concept}}}"#),
                    "AllergyIntolerance.code",
                ),
                (
                    format!(
                        r#"{{"resourceType":"MedicationRequest",
                            "medicationCodeableConcept":{concept}}}"#
                    ),
                    "MedicationRequest.medication",
                ),
                (
                    format!(
                        r#"{{"resourceType":"MedicationStatement",
                            "medicationCodeableConcept":{concept}}}"#
                    ),
                    "MedicationStatement.medication",
                ),
                (
                    format!(
                        r##"{{"resourceType":"MedicationStatement",
                            "contained":[{{"resourceType":"Medication","id":"m","code":{concept}}}],
                            "medicationReference":{{"reference":"#m"}}}}"##
                    ),
                    "MedicationStatement.medication",
                ),
            ] {
                let told = told(&text);
                assert_eq!(count, told.len(), "{text}: {told:?}");
                for (at, said) in told {
                    assert_eq!(path, at, "{text}");
                    assert!(said.contains("stored in words alone"), "{said}");
                    assert!(!said.contains("synthetic"), "a value is told: {said}");
                }
            }
        }
    }

    #[test]
    fn a_condition_of_a_specimen_in_words_is_told_when_the_run_left_it() {
        let sent = read(
            r#"{"resourceType":"Specimen","id":"s","condition":[{"text":"Synthetic"},
                {"coding":[{"system":"urn:local","code":"1"}]}]}"#,
        );
        for (stored, count) in [
            ("Specimen.condition[1]", 1),
            ("Specimen.condition[0].text", 0),
        ] {
            let told = of_a_run(&sent, &|_| None, &[Arrival::of_own(stored)]);
            assert_eq!(count, told.len(), "{stored}: {told:?}");
            for warning in told {
                assert_eq!(Some("Specimen.condition[0]"), warning.location().fhir());
                assert_eq!(Some("Specimen/s"), warning.location().resource());
            }
        }
    }

    #[test]
    fn a_run_tells_of_the_words_it_stored_alone() {
        let sent = read(r#"{"resourceType":"Condition","id":"c","code":{"text":"None"}}"#);
        for (stored, count) in [("Condition.code.text", 1), ("Condition.recordedDate", 0)] {
            let told = of_a_run(&sent, &|_| None, &[Arrival::of_own(stored)]);
            assert_eq!(count, told.len(), "{stored}: {told:?}");
            for warning in told {
                assert_eq!(Some("Condition/c"), warning.location().resource());
            }
        }
    }
}
