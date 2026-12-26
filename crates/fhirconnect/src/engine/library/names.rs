// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that keep every part of a `HumanName`.
//!
//! `HumanName.given` occurs 0..* and its order counts: "Given Names appear in
//! the correct order for presenting the name" (FHIR R4 `datatypes.html`,
//! `HumanName`). The `PERSON` definitions hold one given name element, so the
//! names stand in it together, a space between them, and come out one by one.
//! A given name that has a space of its own therefore comes out as two. A
//! prefix and a suffix have no element, so a name sent without its `text` gets
//! the whole of it as the full name. No specification defines the functions:
//! our own design.

use fhir_types::codec::Value;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::library::datum;
use crate::engine::library::port_value;
use crate::engine::library::refused;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function that keeps the given names in order.
pub const GIVEN_NAMES: &str = "givenNames";

/// The name of the function that writes a name in full.
pub const WHOLE_NAME: &str = "wholeName";

/// The node the mapping itself names.
const SELF_PORT: &str = "";

/// The ports of both functions.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The members of a `HumanName` that have no element of their own, which
/// [`WHOLE_NAME`] keeps.
pub const READS: &[&str] = &[PREFIX, SUFFIX];

/// The parts before a name, such as a title.
const PREFIX: &str = "prefix";

/// The parts after a name.
const SUFFIX: &str = "suffix";

/// The class both functions write.
const DV_TEXT: &str = "DV_TEXT";

/// Writes the given names `element` lists as one `DV_TEXT`, in their order.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when an entry is no text.
pub fn given_to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let mut names = Vec::new();
    texts(GIVEN_NAMES, element, &mut names)?;
    Ok(written(&names))
}

/// Reads the given names back, one entry for each.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn given_to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held: Option<DvText> = port_value(GIVEN_NAMES, ports, SELF_PORT)?;
    Ok(held.map(|text| {
        let text = match text {
            DvText::DvText(text) => text.value,
            DvText::DvCodedText(coded) => coded.value,
        };
        Value::Array(
            text.split_whitespace()
                .map(|name| Value::String(String::from(name)))
                .collect(),
        )
    }))
}

/// Writes the name `element` lists in full, when a part of it has no element
/// of its own.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] when a part is no text.
pub fn whole_to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let name = match *element {
        Value::Array(ref entries) => entries.first(),
        ref single => Some(single),
    };
    let Some(name) = name.filter(|name| READS.iter().any(|part| name.get(part).is_some())) else {
        return Ok(Ports::new());
    };
    let mut parts = Vec::new();
    for member in [PREFIX, "given", "family", SUFFIX] {
        if let Some(part) = name.get(member) {
            texts(WHOLE_NAME, part, &mut parts)?;
        }
    }
    Ok(written(&parts))
}

/// Adds each text of `element`, a text or a list of them, to `found`.
///
/// A `null` stands for an entry that has an extension and no value (FHIR R4
/// `json.html`, §Primitive Types), so it is no name.
fn texts<'name>(
    code: &str,
    element: &'name Value,
    found: &mut Vec<&'name str>,
) -> Result<(), MappingCodeError> {
    match *element {
        Value::Null => Ok(()),
        Value::String(ref text) => {
            found.push(text.trim());
            Ok(())
        }
        Value::Array(ref entries) => entries
            .iter()
            .try_for_each(|entry| texts(code, entry, found)),
        _ => Err(refused(code, "a part of the name is no text")),
    }
}

/// Returns `parts` as one `DV_TEXT`, a space between them.
fn written(parts: &[&str]) -> Ports {
    if parts.is_empty() {
        return Ports::new();
    }
    let text = DvText::DvText(DvTextData {
        value: parts.join(" "),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    });
    Ports::new().with(SELF_PORT, datum(DV_TEXT, &text))
}
