// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that keep every text of a list in one openEHR text.
//!
//! FHIRconnect maps the last entry of a list that ends in one value
//! (`recurrence/TransformingList.adoc`), so of two notes, or of the steps of
//! a course that is reduced, one would be left. Where the archetype has one
//! text for the whole, as `openEHR-EHR-INSTRUCTION.medication_order.v3`
//! `at0009`, "Complete narrative description about how the ordered item is
//! to be used", the texts stand in it together: one line each, in the order
//! sent. A `DV_TEXT` "may contain newlines" (openEHR RM 1.1.0 data types,
//! `DV_TEXT.formatting`). Coming out, the text is one entry of the list.
//!
//! [`GATHERED_TEXTS`] does so for a text that several resources share: the
//! results of one event, whose archetype has one comment for them all. Each
//! text stands in it once. No specification defines the functions: our own
//! design.

use std::collections::BTreeSet;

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

/// The name of the function whose text several resources share.
pub const GATHERED_TEXTS: &str = "gatheredTexts";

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
    let held = words(JOINED_TEXTS, ports)?;
    Ok(held.map(|text| Value::Array(vec![Value::String(text)])))
}

/// Returns the words of the text the node holds.
fn words(code: &str, ports: &Ports) -> Result<Option<String>, MappingCodeError> {
    let held: Option<DvText> = port_value(code, ports, SELF_PORT)?;
    Ok(held.map(|text| match text {
        DvText::DvText(text) => text.value,
        DvText::DvCodedText(coded) => coded.value,
    }))
}

/// Returns the one text of `held`, what the resources before this one said, and of
/// the texts `told`, each on a line of its own and none of them twice.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when an entry is no text.
pub fn gather(held: Option<&Value>, told: &[Value]) -> Result<Value, MappingCodeError> {
    let mut gathered = String::new();
    for text in held.into_iter().chain(told) {
        let text = text
            .as_str()
            .ok_or_else(|| refused(GATHERED_TEXTS, "an entry of the list is no text"))?;
        if gathered.is_empty() {
            text.clone_into(&mut gathered);
        } else if !format!("\n{gathered}\n").contains(&format!("\n{text}\n")) {
            gathered.push('\n');
            gathered.push_str(text);
        }
    }
    Ok(Value::Array(if gathered.is_empty() {
        Vec::new()
    } else {
        vec![Value::String(gathered)]
    }))
}

/// Reads the text back as one entry for each line.
///
/// [`gather`] makes the same text of them again. A text with an empty line or with one line twice is one entry,
/// since its lines would not come back as they are.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn apart(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let Some(text) = words(GATHERED_TEXTS, ports)? else {
        return Ok(None);
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let once: BTreeSet<&str> = lines.iter().copied().collect();
    let comes_back = once.len() == lines.len() && lines.iter().all(|line| !line.trim().is_empty());
    let entries = if comes_back {
        lines
    } else {
        vec![text.as_str()]
    };
    Ok(Some(Value::Array(
        entries
            .into_iter()
            .map(|entry| Value::String(entry.to_owned()))
            .collect(),
    )))
}
