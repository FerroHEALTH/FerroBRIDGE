// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `translate` asked of the OHDSI vocabulary (docs/architecture.md section
//! 5.6): each question carries the vocabulary keys of its code, the element
//! stays null until the caller answers, and every refusal.

use std::error::Error;

use ferrobridge_server::structuremap::engine::vocabulary::{Question, Systems};
use ferrobridge_server::structuremap::engine::{Engine, MapError, Output};
use ferrobridge_server::structuremap::model::Known;
use ferrobridge_server::structuremap::parse::parse;
use fhir_types::codec::Value;
use omop_cdm::vocabulary::{ConceptCode, ConceptId, SourceKey, VocabularyId};
use serde_json::json;

/// The map's URL.
const URL: &str = "http://example.org/StructureMap/vocabulary";

/// The code system the cases code in, read as the vocabulary `TEST`.
const SYSTEM: &str = "http://example.org/CodeSystem/test";

/// A logical model named `name` with the elements `elements`, each a path
/// below the type and its type code.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn model(name: &str, elements: &[(&str, &str)]) -> Value {
    let mut listed = vec![json!({"path": name})];
    listed.extend(elements.iter().map(|(path, code)| {
        json!({"path": format!("{name}.{path}"), "max": "1", "type": [{"code": code}]})
    }));
    Value::from_serde_json(json!({
        "resourceType": "StructureDefinition",
        "kind": "logical",
        "name": name,
        "snapshot": {"element": listed}
    }))
}

/// Runs `rules` from a `VSource` holding a `Coding`, a `CodeableConcept`
/// and a bare code into a `VTarget` row of integer concept columns.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn run(rules: &str) -> Result<Output, MapError> {
    let mut known = Known::default();
    for definition in [
        model(
            "VSource",
            &[
                ("coding", "Coding"),
                ("concept", "CodeableConcept"),
                ("bare", "code"),
            ],
        ),
        model(
            "VTarget",
            &[
                ("first", "integer"),
                ("second", "integer"),
                ("text", "string"),
            ],
        ),
    ] {
        known
            .logical
            .add(&definition)
            .map_err(|_refused| MapError::NoMap(String::from("the models")))?;
    }
    let map = parse(&format!(
        "/// url = '{URL}'\n/// name = 'vocabulary'\n\
         group vocabulary(source src : VSource, target tgt : VTarget) {{\n{rules}\n}}"
    ))
    .map_err(|_refused| MapError::NoMap(String::from("the map")))?;
    let engine =
        Engine::new(vec![map], known).with_vocabulary(Systems::default().with(SYSTEM, "TEST"));
    let source = json!({
        "coding": {"system": SYSTEM, "code": "c-1"},
        "concept": {"coding": [{"system": "http://example.org/unknown", "code": "u"},
                               {"system": SYSTEM, "code": "c-2"}]},
        "bare": "c-3"
    });
    engine.transform(URL, &[Value::from_serde_json(source)], "VTarget")
}

/// The key of `code` in the vocabulary `TEST`.
fn key(code: &str) -> Result<SourceKey, Box<dyn Error>> {
    Ok(SourceKey::new(
        VocabularyId::new("TEST")?,
        ConceptCode::new(code)?,
    ))
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn each_translate_asks_the_keys_of_its_code_and_is_answered_after_the_run()
-> Result<(), Box<dyn Error>> {
    let mut output = run("src.coding as c then {\n\
           c.code as code -> tgt.first = translate(code, 'urn:map:a', 'code');\n\
         };\n\
         src.concept as cc -> tgt.second = translate(cc, 'urn:map:b', 'code');")?;
    assert_eq!(
        vec![
            vec![Some(vec![key("c-1")?])],
            vec![None, Some(vec![key("c-2")?])]
        ],
        output
            .questions
            .iter()
            .map(|question| {
                question
                    .codes()
                    .iter()
                    .map(|asked| asked.keys.clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(
        vec!["urn:map:a", "urn:map:b"],
        output
            .questions
            .iter()
            .map(Question::map)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        json!({"first": null, "second": null}),
        serde_json::to_value(&output.target)?
    );
    output.answer(&[
        ConceptId::new(11).into(),
        ConceptId::NO_MATCHING_CONCEPT.into(),
    ])?;
    assert_eq!(0, output.questions.len());
    assert_eq!(
        json!({"first": 11, "second": 0}),
        serde_json::to_value(&output.target)?
    );
    Ok(())
}

#[test]
fn a_code_with_no_system_asks_with_no_key() -> Result<(), Box<dyn Error>> {
    let output = run("src.bare as b -> tgt.first = translate(b, 'urn:map:a', 'code');")?;
    let [question] = output.questions.as_slice() else {
        return Err("one question".into());
    };
    let [asked] = question.codes() else {
        return Err("the code itself is kept".into());
    };
    assert_eq!(None, asked.keys);
    Ok(())
}

#[test]
fn answers_that_do_not_match_the_questions_are_refused() -> Result<(), Box<dyn Error>> {
    let mut output = run("src.bare as b -> tgt.first = translate(b, 'urn:map:a', 'code');")?;
    assert_eq!(
        Err(MapError::Answers {
            asked: 1,
            answered: 2
        }),
        output.answer(&[ConceptId::new(1).into(), ConceptId::new(2).into()])
    );
    Ok(())
}

#[test]
fn an_output_other_than_the_code_and_a_translate_into_no_element_are_refused() {
    assert_eq!(
        Err(MapError::Transform {
            name: String::from("translate"),
            reason: "asks the OHDSI vocabulary for a concept id, which only the output code names",
        }),
        run("src.coding as c -> tgt.text = translate(c, 'urn:map:a', 'display');")
    );
    assert_eq!(
        Err(MapError::Transform {
            name: String::from("translate"),
            reason: "asks the OHDSI vocabulary only for a concept id an element holds",
        }),
        run("src.coding as c -> translate(c, 'urn:map:a', 'code') as t;")
    );
}

#[test]
fn a_second_different_value_in_one_element_is_recorded() -> Result<(), Box<dyn Error>> {
    let twice = run("src.coding as c -> tgt.text = 'a'; src.coding as c -> tgt.text = 'b';")?;
    assert_eq!(
        vec!["text"],
        twice.overwritten.iter().collect::<Vec<_>>(),
        "the last value alone is in the target"
    );
    let same = run("src.coding as c -> tgt.text = 'a'; src.coding as c -> tgt.text = 'a';")?;
    assert!(same.overwritten.is_empty(), "{:?}", same.overwritten);
    Ok(())
}
