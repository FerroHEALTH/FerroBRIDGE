// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A reference range in words, on its way into the comments of a result and out
//! of them.
//!
//! R4 `Observation.referenceRange.text` is the "text based reference range in an
//! observation which may be used when a quantitative range is not appropriate",
//! such as "Negative". openEHR RM `DV_ORDERED.normal_range` is an interval and
//! has no place for words, and neither has an element of
//! `CLUSTER.laboratory_test_analyte.v1`: its at0004 says whether the result is
//! within the range. The words are then a comment of the result (at0003), which
//! says what it is, so nobody takes the "Negative" of a range for the result.
//! No specification defines the functions: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::library::datum;
use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;
use crate::engine::traverse::functions::SELF_PORT;

/// The function of a range that is in words.
pub const RANGE_IN_WORDS: &str = "rangeInWords";

/// The guard of a row for a comment that is no range in words.
pub const NO_RANGE_IN_WORDS: &str = "noRangeInWords";

/// The one port, a comment of the result.
pub const PORTS: &[&str] = &[SELF_PORT];

/// The member of `Observation.referenceRange` the function reads.
pub const READS: &[&str] = &["text"];

/// What a comment that holds a range opens with.
pub const LEAD: &str = "Reference range: ";

/// The code system of what a range is (R4 `valueset-referencerange-meaning.html`).
const MEANINGS: &str = "http://terminology.hl7.org/CodeSystem/referencerange-meaning";

/// The class of a comment.
const DV_TEXT: &str = "DV_TEXT";

/// Stores the words of a range as a comment that says so. The row says which range has
/// words alone, since limits have a place of their own. One that is another than the
/// normal range, or is for a group, says so in the comment too.
///
/// # Errors
///
/// It refuses nothing: a range without words is written nowhere, and the run
/// names it as left out.
pub fn to_openehr(range: &Value) -> Result<Ports, MappingCodeError> {
    let words = range.get("text").and_then(Value::as_str);
    let Some(words) = words.filter(|words| !words.trim().is_empty()) else {
        return Ok(Ports::new());
    };
    let comment = DvText::DvText(DvTextData {
        value: match said_of(range) {
            said if said.is_empty() => format!("{LEAD}{words}"),
            said => format!("{LEAD}{}: {words}", said.join(", ")),
        },
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    });
    Ok(Ports::new().with(SELF_PORT, datum(DV_TEXT, &comment)))
}

/// Returns what a range says it is and for whom, in its own words, but for the
/// normal range, which a range without a type is (R4 `referenceRange.type`).
fn said_of(range: &Value) -> Vec<&str> {
    let kind = range.get("type").filter(|kind| !is_normal(kind));
    let groups = range.get("appliesTo").and_then(Value::as_array);
    kind.into_iter()
        .chain(groups.into_iter().flatten())
        .filter_map(words_for)
        .collect()
}

/// Whether the type of a range is the normal range of R4 `referencerange-meaning`.
fn is_normal(kind: &Value) -> bool {
    codings(kind).any(|coding| {
        let member = |name: &str| coding.get(name).and_then(Value::as_str);
        member("system") == Some(MEANINGS) && member("code") == Some("normal")
    })
}

/// Returns the words of a concept: its text, else the first display or code it has.
fn words_for(concept: &Value) -> Option<&str> {
    let text = concept.get("text").and_then(Value::as_str);
    text.or_else(|| codings(concept).find_map(|coding| coding.get("display")?.as_str()))
        .or_else(|| codings(concept).find_map(|coding| coding.get("code")?.as_str()))
}

/// Returns the codings of a concept.
fn codings(concept: &Value) -> impl Iterator<Item = &Value> {
    let codings = concept.get("coding").and_then(Value::as_array);
    codings.into_iter().flatten()
}

/// Returns a comment that holds a range as that range, and `None` for any other.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let words = words_of(RANGE_IN_WORDS, ports)?;
    Ok(words.map(|words| {
        let mut range = Object::new();
        range.insert(String::from("text"), Value::String(words));
        Value::Object(range)
    }))
}

/// Whether the comment is no range in words, so it is a remark on the result.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn is_a_remark(ports: &Ports) -> Result<bool, MappingCodeError> {
    Ok(words_of(NO_RANGE_IN_WORDS, ports)?.is_none())
}

/// Returns the words of the range the comment holds, `None` for another comment.
fn words_of(code: &str, ports: &Ports) -> Result<Option<String>, MappingCodeError> {
    let held: Option<DvText> = port_value(code, ports, SELF_PORT)?;
    Ok(held.and_then(|text| {
        let comment = match text {
            DvText::DvText(text) => text.value,
            DvText::DvCodedText(coded) => coded.value,
        };
        let words = comment.strip_prefix(LEAD)?;
        (!words.trim().is_empty()).then(|| words.to_owned())
    }))
}
