// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function that keeps every text of a list in one openEHR text.
//!
//! FHIRconnect maps the last entry of a list that ends in one value
//! (`recurrence/TransformingList.adoc`), so of two notes, or of the steps of
//! a course that is reduced, one would be left. Where the archetype has one
//! text for the whole, as `openEHR-EHR-INSTRUCTION.medication_order.v3`
//! `at0009`, "Complete narrative description about how the ordered item is
//! to be used", the texts stand in it together: one line each, in the order
//! sent. A `DV_TEXT` "may contain newlines" (openEHR RM 1.1.0 data types,
//! `DV_TEXT.formatting`). Coming out, the text is one entry of the list. No
//! specification defines the function: our own design.

use fhir_types::codec::Value;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::library::datum;
use crate::engine::library::port_value;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function.
pub const JOINED_TEXTS: &str = "joinedTexts";

/// The node the mapping itself names.
const SELF_PORT: &str = "";

/// The ports of the function.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The class it writes.
const DV_TEXT: &str = "DV_TEXT";

/// Writes the texts `element` lists as one `DV_TEXT`, a line each.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when an entry is no text.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let texts: Vec<&str> = match element {
        Value::Array(items) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .ok_or_else(|| refused(JOINED_TEXTS, "an entry of the list is no text"))
            })
            .collect::<Result<_, _>>()?,
        single => vec![
            single
                .as_str()
                .ok_or_else(|| refused(JOINED_TEXTS, "the element is no text"))?,
        ],
    };
    if texts.is_empty() {
        return Ok(Ports::new());
    }
    let text = DvText::DvText(DvTextData {
        value: texts.join("\n"),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    });
    Ok(Ports::new().with(SELF_PORT, datum(DV_TEXT, &text)))
}

/// Reads the text back as one entry of the list.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held: Option<DvText> = port_value(JOINED_TEXTS, ports, SELF_PORT)?;
    Ok(held.map(|text| {
        Value::Array(vec![Value::String(match text {
            DvText::DvText(text) => text.value,
            DvText::DvCodedText(coded) => coded.value,
        })])
    }))
}
