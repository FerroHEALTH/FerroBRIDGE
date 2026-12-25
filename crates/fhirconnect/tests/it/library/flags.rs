// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `joinedConcepts`, every flag of a result in one `DV_TEXT` and back.

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;

use super::element;
use super::held;

/// The function.
const JOINED: &str = "joinedConcepts";

/// The code system of the flags HL7 has.
const FLAGS: &str = "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation";

/// Returns the flag `code`, in the words `text`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn flag(code: &str, text: &str) -> serde_json::Value {
    serde_json::json!({"coding": [{"system": FLAGS, "code": code}], "text": text})
}

#[test]
fn a_critical_flag_and_a_rising_one_are_both_kept_in_either_order() -> Result<(), Box<dyn Error>> {
    // HL7 v2.5.1 §7.4.2.8: OBX-8 may repeat, as `HH~U`.
    let critical = flag("HH", "Critically high");
    let rising = flag("U", "Rising");
    for sent in [
        serde_json::json!([critical, rising]),
        serde_json::json!([rising, critical]),
    ] {
        let ports = Library.to_openehr(JOINED, &element(sent.clone()))?;
        let text = held(&ports, "", "DV_TEXT").ok_or("the text is written")?;
        let codes: Vec<(&str, &str)> = text["mappings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|mapping| {
                Some((
                    mapping["match"].as_str()?,
                    mapping["target"]["code_string"].as_str()?,
                ))
            })
            .collect();
        let expected: Vec<(&str, &str)> = sent
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|one| Some((">", one["coding"][0]["code"].as_str()?)))
            .collect();
        assert_eq!(expected, codes, "{text}");
        assert_eq!(
            Some(element(sent)),
            Library.to_fhir(JOINED, &ports)?,
            "each flag comes back on its own"
        );
    }
    Ok(())
}

#[test]
fn one_flag_converts_as_the_cell_does() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([flag("HH", "Critically high")]);
    let ports = Library.to_openehr(JOINED, &element(sent.clone()))?;
    let text = held(&ports, "", "DV_TEXT").ok_or("the text is written")?;
    assert_eq!("Critically high", text["value"], "{text}");
    assert_eq!("=", text["mappings"][0]["match"], "{text}");
    assert_eq!(Some(element(sent)), Library.to_fhir(JOINED, &ports)?);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_flag_with_no_code_stays_in_the_words() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([flag("HH", "Critically high"), {"text": "Check again"}]);
    let ports = Library.to_openehr(JOINED, &element(sent))?;
    let back = Library.to_fhir(JOINED, &ports)?;
    assert_eq!(
        Some(element(serde_json::json!([
            {"text": "Critically high; Check again"},
            {"coding": [{"system": FLAGS, "code": "HH"}]}
        ]))),
        back,
        "no flag is lost"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_code_never_gets_the_words_of_another_flag() -> Result<(), Box<dyn Error>> {
    // Two codes of one flag beside a flag with none: as many flags as codes.
    let sent = serde_json::json!([
        {
            "coding": [
                {"system": FLAGS, "code": "HH"},
                {"system": "http://example.org/fhir/sid/ferrobridge-flags", "code": "PANIC"}
            ],
            "text": "Critically high"
        },
        {"text": "Rising"}
    ]);
    let ports = Library.to_openehr(JOINED, &element(sent))?;
    let back = Library.to_fhir(JOINED, &ports)?;
    assert_eq!(
        Some(element(serde_json::json!([
            {"text": "Critically high; Rising"},
            {"coding": [{"system": FLAGS, "code": "HH"}]},
            {"coding": [{
                "system": "http://example.org/fhir/sid/ferrobridge-flags", "code": "PANIC"
            }]}
        ]))),
        back
    );
    Ok(())
}
