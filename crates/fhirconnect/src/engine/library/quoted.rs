// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that quote a status of the record in a note.
//!
//! An archetype may take a status in words, or in a code of any terminology,
//! where FHIR R4 binds the element to its own codes as required: "To be
//! conformant, the concept in this element SHALL be from the specified value
//! set" (<https://hl7.org/fhir/R4/terminologies.html#required>), so a concept
//! with a text alone breaks the binding. What the record says then stands in
//! an entry of the resource's `note`, with the name of what it is about, and
//! the element is left out. No specification defines the functions: our own
//! design.

use fhir_types::codec::Value;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;

use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// Quotes `AllergyIntolerance.clinicalStatus`.
pub const CLINICAL_STATUS: &str = "quotedClinicalStatus";

/// Quotes `AllergyIntolerance.verificationStatus`.
pub const VERIFICATION_STATUS: &str = "quotedVerificationStatus";

/// Quotes the diagnostic certainty of a problem.
pub const DIAGNOSTIC_CERTAINTY: &str = "quotedDiagnosticCertainty";

/// Quotes the diagnostic status of a problem.
pub const DIAGNOSTIC_STATUS: &str = "quotedDiagnosticStatus";

/// Quotes whether a problem is a current or a past one.
pub const CURRENT_OR_PAST: &str = "quotedCurrentOrPast";

/// Quotes whether a problem is active.
pub const ACTIVE_OR_INACTIVE: &str = "quotedActiveOrInactive";

/// Quotes the resolution phase of a problem.
pub const RESOLUTION_PHASE: &str = "quotedResolutionPhase";

/// Quotes the remission status of a problem.
pub const REMISSION_STATUS: &str = "quotedRemissionStatus";

/// Quotes the episodicity of a problem.
pub const EPISODICITY: &str = "quotedEpisodicity";

/// Quotes the occurrence of a problem.
pub const OCCURRENCE: &str = "quotedOccurrence";

/// The node the mapping itself names.
const SELF_PORT: &str = "";

/// The ports of each function.
pub const PORTS: &[&str] = &[SELF_PORT];

/// Returns the one entry of the list that quotes the text the node holds, with
/// `about`, the name of what it says; nothing for a node that holds none.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// text.
pub fn to_fhir(code: &str, about: &str, ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held: Option<DvText> = port_value(code, ports, SELF_PORT)?;
    Ok(held.map(|text| {
        let words = match text {
            DvText::DvText(text) => text.value,
            DvText::DvCodedText(coded) => coded.value,
        };
        Value::Array(vec![Value::String(format!(
            "{about} in the record: {words}"
        ))])
    }))
}
