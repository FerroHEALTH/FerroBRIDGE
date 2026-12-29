// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The name a sender gives a medicine that is a `Medication`.
//!
//! The HL7 Europe guides name a medicine without a code. `Medication.code` is 0..1 in
//! `medication-obl-eu-hdr` (HDR 1.0.0) and in `Medication-eu-mpd` (MPD 1.0.0), a brand stands in
//! the extension `ihe-ext-medication-productname` ("Name of the medicinal product", which HDR
//! gives `SHALL:display`), and a generic or compounded medicine in `Medication.ingredient`. The
//! words of the code go first, then the product name, the words of the reference (R4
//! `Reference.display`) and the ingredients. No guide states an order, nor how ingredients read
//! as a name: both are our own design. The code of an ingredient or a class is never the code
//! of the medicine.

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::engine::kept::worded::is_named;

/// The extension that holds the product name, by its canonical URL.
const PRODUCT_NAME: &str =
    "https://profiles.ihe.net/PHARM/MPD/StructureDefinition/ihe-ext-medication-productname";

/// The extension of a strength that names the substance it counts, by its canonical URL.
const STRENGTH_SUBSTANCE: &str =
    "https://profiles.ihe.net/PHARM/MPD/StructureDefinition/ihe-ext-medication-strengthsubstance";

/// What stands for an ingredient that the resource gives no words.
const UNNAMED: &str = "another ingredient, not named";

/// Returns the name of `medicine`, a `Medication` whose reference has the words `label`, and
/// `None` when nothing names it.
#[must_use]
pub fn named(medicine: &Value, label: Option<&str>) -> Option<String> {
    let code = medicine.get("code");
    code.and_then(words)
        .map(str::to_owned)
        .or_else(|| product(medicine).map(|(_, name)| name.to_owned()))
        .or_else(|| label.and_then(filled).map(str::to_owned))
        .or_else(|| ingredients(medicine))
        .or_else(|| code.and_then(bare_code).map(str::to_owned))
}

/// Returns the product name of `medicine` and its place among the extensions.
#[must_use]
pub fn product(medicine: &Value) -> Option<(usize, &str)> {
    let extensions = medicine.get("extension")?.as_array()?;
    (extensions.iter().enumerate())
        .filter(|(_, one)| one.get("url").and_then(Value::as_str) == Some(PRODUCT_NAME))
        .find_map(|(place, one)| Some((place, filled(one.get("valueString")?.as_str()?)?)))
}

/// Writes the name of `medicine` as the text of its code, where the code has no words, and
/// returns whether it did.
///
/// A medicine without a code or a product name keeps the words of its reference for the mapping
/// that reads those.
pub(super) fn complete(medicine: &mut Value, label: Option<&str>) -> bool {
    let code = medicine.get("code");
    if code.is_some_and(|code| first_words(code).is_some()) {
        return false;
    }
    let is_of_the_reference = !code.is_some_and(is_named) && product(medicine).is_none();
    if is_of_the_reference && label.and_then(filled).is_some() {
        return false;
    }
    let name = named(medicine, label);
    let Some(name) = name.filter(|name| code.and_then(bare_code) != Some(name)) else {
        return false;
    };
    let mut code = code.and_then(Value::as_object).cloned().unwrap_or_default();
    code.insert(String::from("text"), Value::String(name));
    let Value::Object(ref mut held) = *medicine else {
        return false;
    };
    held.insert(String::from("code"), Value::Object(code));
    true
}

/// Returns `text` without the spaces around it, `None` when nothing is left.
fn filled(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

/// Returns the words the data-type cell takes of `concept`: its text, or the display of its first
/// coding.
fn first_words(concept: &Value) -> Option<&str> {
    let first = || concept.get("coding")?.as_array()?.first()?.get("display");
    let words = |held: Option<&'_ Value>| held.and_then(Value::as_str).and_then(filled).is_some();
    if words(concept.get("text")) {
        return concept.get("text")?.as_str();
    }
    first().filter(|held| words(Some(held)))?.as_str()
}

/// Returns the words of `concept`, of whichever coding has them.
fn words(concept: &Value) -> Option<&str> {
    first_words(concept).or_else(|| {
        (concept.get("coding")?.as_array()?.iter())
            .find_map(|coding| filled(coding.get("display")?.as_str()?))
    })
}

/// Returns the first code of `concept`.
fn bare_code(concept: &Value) -> Option<&str> {
    (concept.get("coding")?.as_array()?.iter())
        .find_map(|coding| filled(coding.get("code")?.as_str()?))
}

/// Returns the ingredients of `medicine` with their strengths, and its form: two medicines of one
/// substance differ in these alone.
fn ingredients(medicine: &Value) -> Option<String> {
    let all = medicine.get("ingredient")?.as_array()?;
    let is_inactive = |one: &&Value| one.get("isActive") == Some(&Value::Bool(false));
    let active: Vec<&Value> = all.iter().filter(|one| !is_inactive(one)).collect();
    let listed = if active.is_empty() {
        all.iter().collect()
    } else {
        active
    };
    let names: Vec<Option<String>> = listed.into_iter().map(ingredient).collect();
    if names.iter().all(Option::is_none) {
        return None;
    }
    let names: Vec<String> = (names.into_iter())
        .map(|name| name.unwrap_or_else(|| String::from(UNNAMED)))
        .collect();
    let mut said = names.join(" + ");
    if let Some(form) = medicine.get("form").and_then(words) {
        said.push_str(", ");
        said.push_str(form);
    }
    Some(said)
}

/// Returns the words of the ingredient `held` with its strength.
fn ingredient(held: &Value) -> Option<String> {
    let concept = held.get("itemCodeableConcept");
    let named = concept
        .and_then(|concept| words(concept).or_else(|| bare_code(concept)))
        .or_else(|| filled(held.get("itemReference")?.get("display")?.as_str()?))?;
    let Some(strength) = held.get("strength") else {
        return Some(named.to_owned());
    };
    let part = |name: &str| quantity(strength.get(name)?);
    let mut said = named.to_owned();
    if let Some(amount) = part("numerator") {
        said.push(' ');
        said.push_str(&amount);
        if let Some(of) = part("denominator") {
            said.push_str(" / ");
            said.push_str(&of);
        }
    }
    let counted = (strength.get("extension").and_then(Value::as_array))
        .and_then(|held| held.iter().find(|one| is_strength_substance(one)))
        .and_then(|one| words(one.get("valueCodeableConcept")?));
    if let Some(substance) = counted {
        said.push_str(" (strength as ");
        said.push_str(substance);
        said.push(')');
    }
    Some(said)
}

/// Whether `extension` names the substance a strength counts.
fn is_strength_substance(extension: &Value) -> bool {
    extension.get("url").and_then(Value::as_str) == Some(STRENGTH_SUBSTANCE)
}

/// Returns `held`, a `Quantity`, as its sender writes it.
fn quantity(held: &Value) -> Option<String> {
    let Some(Value::Number(value)) = held.get("value") else {
        return None;
    };
    let text = |name: &str| filled(held.get(name)?.as_str()?);
    let mut said = text("comparator").map_or_else(String::new, str::to_owned);
    said.push_str(&value.to_string());
    if let Some(unit) = text("unit").or_else(|| text("code")) {
        said.push(' ');
        said.push_str(unit);
    }
    Some(said)
}

/// Whether the words `label` of a reference say something else than `name`, the one that is
/// stored.
#[must_use]
pub fn says_otherwise(label: &str, name: &str) -> bool {
    let plain = |text: &str| {
        let steps: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        steps.join(" ")
    };
    !label.trim().is_empty() && plain(label) != plain(name)
}

/// Returns the words of `reference`, a `Reference`.
#[must_use]
pub fn label_of(reference: &Object) -> Option<&str> {
    filled(reference.get("display")?.as_str()?)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::complete;
    use super::named;
    use super::says_otherwise;

    /// Reads one JSON document.
    fn read(text: &str) -> Value {
        serde_json::from_str(text).expect("the document parses")
    }

    /// A medicine of one ingredient, with the members `more`.
    fn generic(more: &str) -> String {
        format!(
            r#"{{"resourceType":"Medication"{more},
                "form":{{"coding":[{{"display":"Synthetic cream"}}]}},
                "ingredient":[{{"itemCodeableConcept":{{"coding":[{{"display":"Synthazole"}}]}},
                    "strength":{{"numerator":{{"value":10,"unit":"mg"}},
                                 "denominator":{{"value":1,"unit":"g"}}}}}}]}}"#
        )
    }

    #[test]
    fn the_first_name_a_sender_gives_is_the_name() {
        let product = r#","extension":[{"url":"https://profiles.ihe.net/PHARM/MPD/StructureDefinition/ihe-ext-medication-productname","valueString":"Synthabrand"}]"#;
        let bare = r#","code":{"coding":[{"code":"X01"}]}"#;
        let coded = r#","code":{"coding":[{"code":"X01"},{"display":"synthazole"}]}"#;
        for (more, label, name) in [
            (coded.to_owned() + product, Some("Label"), "synthazole"),
            (bare.to_owned() + product, Some("Label"), "Synthabrand"),
            (String::from(bare), Some("Label"), "Label"),
            (
                String::from(bare),
                None,
                "Synthazole 10 mg / 1 g, Synthetic cream",
            ),
            (
                String::new(),
                Some(" "),
                "Synthazole 10 mg / 1 g, Synthetic cream",
            ),
        ] {
            let medicine = read(&generic(&more));
            assert_eq!(Some(name), named(&medicine, label).as_deref(), "{more}");
        }
        let code_alone = read(r#"{"code":{"coding":[{"code":"X01"}]}}"#);
        assert_eq!(Some("X01"), named(&code_alone, None).as_deref());
        assert_eq!(None, named(&read(r#"{"code":{"text":" "}}"#), None));
    }

    #[test]
    fn an_ingredient_without_words_is_never_passed_over() {
        let medicine = read(
            r#"{"ingredient":[{"itemCodeableConcept":{"text":"Synthazole"}},
                {"itemReference":{"reference":"Medication/1"}},
                {"itemCodeableConcept":{"text":"Synthetic starch"},"isActive":false}]}"#,
        );
        assert_eq!(
            Some("Synthazole + another ingredient, not named"),
            named(&medicine, None).as_deref()
        );
    }

    #[test]
    fn the_words_of_the_reference_alone_stay_with_the_reference() {
        let mut medicine = read(&generic(""));
        assert!(!complete(&mut medicine, Some("Label")));
        assert!(medicine.get("code").is_none());
        assert!(complete(&mut medicine, None));
    }

    #[test]
    fn words_that_differ_in_case_alone_say_the_same() {
        assert!(!says_otherwise("Synthazole  10 mg", "synthazole 10 MG"));
        assert!(says_otherwise("Synthazole 10 mg", "synthazole"));
        assert!(!says_otherwise(" ", "synthazole"));
    }
}
