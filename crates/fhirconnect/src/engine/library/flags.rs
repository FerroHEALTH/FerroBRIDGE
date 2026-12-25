// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function that keeps every concept of a list in one openEHR text.
//!
//! A result may carry several flags, such as critically high and rising (HL7
//! v2.5.1 §7.4.2.8, R4 `Observation.interpretation` 0..*), and
//! `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1` `at0004` holds one text or
//! code. One concept converts through the engine's own cell
//! ([`MappingFunctions::leaves_one_to_the_cell`]). Several stand in one
//! `DV_TEXT` in the order sent, with a `TERM_MAPPING` for each code, and are
//! refused where the template holds a code alone. The text says more than any
//! one of the codes, so each mapping's `match` is `>`, "the mapping is to a
//! broader term" (openEHR RM 1.1.0 data types, `TERM_MAPPING`). Coming out,
//! each code is a concept of its own again. No specification defines the
//! function: our own design.
//!
//! [`MappingFunctions::leaves_one_to_the_cell`]: crate::engine::traverse::functions::MappingFunctions::leaves_one_to_the_cell

use fhir_types::codec::Value;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::primitives;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;
use openehr_rm::v1_2::data_types::text::term_mapping::TermMapping;

use crate::engine::lens::Lens;
use crate::engine::lens::code_phrase::CodePhraseLens;
use crate::engine::lens::coded_text::CodedTextLens;
use crate::engine::lens::text::TextLens;
use crate::engine::library::cell;
use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::encode;
use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const JOINED_CONCEPTS: &str = "joinedConcepts";

/// The node the mapping itself names.
const SELF_PORT: &str = "";

/// The ports of the function.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The class it writes.
const DV_TEXT: &str = "DV_TEXT";

/// The `match` of a mapping to a term broader than the text.
const BROADER: char = '>';

/// Writes the concepts `element` lists as one `DV_TEXT`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when an entry is no `CodeableConcept`, and
/// whatever the cell refuses of one, such as a concept with neither a text nor
/// a code.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let entries = match element {
        Value::Array(items) => items.as_slice(),
        single => core::slice::from_ref(single),
    };
    let mut texts = Vec::with_capacity(entries.len());
    for entry in entries {
        let concept: CodeableConcept = decode(JOINED_CONCEPTS, "CodeableConcept", entry)?;
        let text: DvTextData = TextLens
            .put(&concept, None)
            .map_err(|source| cell(JOINED_CONCEPTS, source))?;
        texts.push(text);
    }
    let text = match texts.len() {
        0 => return Ok(Ports::new()),
        1 => texts.pop(),
        _ => Some(joined(texts)),
    };
    Ok(text
        .map_or_default(|text| Ports::new().with(SELF_PORT, datum(DV_TEXT, &DvText::DvText(text)))))
}

/// Returns the one text of `texts`.
///
/// Each is a line of it when each has one code, so a line and the code at its
/// place belong together. Otherwise the words stand on one line, since nothing
/// would say which of them a code belongs to.
fn joined(texts: Vec<DvTextData>) -> DvTextData {
    let paired = texts.iter().all(|text| {
        !text.value.contains('\n') && text.mappings.as_ref().is_some_and(|codes| codes.len() == 1)
    });
    let mut lines = Vec::with_capacity(texts.len());
    let mut mappings = Vec::new();
    for text in texts {
        lines.push(text.value.replace('\n', " "));
        mappings.extend(
            text.mappings
                .into_iter()
                .flatten()
                .map(|mapping| TermMapping {
                    r#match: BROADER,
                    ..mapping
                }),
        );
    }
    DvTextData {
        value: lines.join(if paired { "\n" } else { "; " }),
        hyperlink: None,
        formatting: None,
        mappings: NonEmptyVec::new(mappings).ok(),
        language: None,
        encoding: None,
    }
}

/// Reads the text back as the concepts it was written from: one for each code
/// it maps to as a broader term, or the text as one concept.
///
/// A line belongs to the code at its place where the text has several lines and
/// as many codes, as [`to_openehr`] writes them. Otherwise the whole text is a
/// concept beside the codes, so no code gets the words of another.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the node holds a value that is no text,
/// and whatever the cell refuses.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let Some(held) = port_value::<DvText>(JOINED_CONCEPTS, ports, SELF_PORT)? else {
        return Ok(None);
    };
    let concepts: Vec<CodeableConcept> = match held {
        DvText::DvCodedText(coded) => {
            vec![
                CodedTextLens::unbound()
                    .get(&coded)
                    .map_err(|source| cell(JOINED_CONCEPTS, source))?,
            ]
        }
        DvText::DvText(text) => {
            let codes: Vec<&TermMapping> = text
                .mappings
                .iter()
                .flatten()
                .filter(|mapping| mapping.r#match == BROADER)
                .collect();
            if codes.is_empty() {
                vec![
                    TextLens
                        .get(&text)
                        .map_err(|source| cell(JOINED_CONCEPTS, source))?,
                ]
            } else {
                separate(&text.value, &codes)?
            }
        }
    };
    let concepts = concepts
        .iter()
        .map(|concept| encode(JOINED_CONCEPTS, concept))
        .collect::<Result<Vec<Value>, _>>()?;
    Ok(Some(Value::Array(concepts)))
}

/// Returns a concept for each of `codes`, with its line of `text`.
fn separate(text: &str, codes: &[&TermMapping]) -> Result<Vec<CodeableConcept>, MappingCodeError> {
    let lines: Vec<&str> = text.split('\n').collect();
    let named = |text: &str| Some(primitives::String::from(text));
    let paired = codes.len() > 1 && lines.len() == codes.len();
    let mut concepts = Vec::with_capacity(codes.len().saturating_add(1));
    if !paired {
        concepts.push(CodeableConcept {
            text: named(text),
            ..CodeableConcept::default()
        });
    }
    for (place, mapping) in codes.iter().enumerate() {
        concepts.push(CodeableConcept {
            coding: vec![
                CodePhraseLens
                    .get(&mapping.target)
                    .map_err(|source| cell(JOINED_CONCEPTS, source))?,
            ],
            text: lines
                .get(place)
                .filter(|_| paired)
                .and_then(|line| named(line)),
            ..CodeableConcept::default()
        });
    }
    Ok(concepts)
}
