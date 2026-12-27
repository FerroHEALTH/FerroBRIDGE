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
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;

use crate::engine::library::port_value;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// A function that quotes: its name, and what its quote calls the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quoting {
    /// The name a `mappingCode` writes.
    pub code: &'static str,
    /// What the note calls the value, before the words of the record.
    pub about: &'static str,
}

/// Quotes `AllergyIntolerance.clinicalStatus`.
pub const CLINICAL_STATUS: Quoting = Quoting {
    code: "quotedClinicalStatus",
    about: "clinicalStatus",
};

/// Quotes `AllergyIntolerance.verificationStatus`.
pub const VERIFICATION_STATUS: Quoting = Quoting {
    code: "quotedVerificationStatus",
    about: "verificationStatus",
};

/// Quotes the diagnostic certainty of a problem.
pub const DIAGNOSTIC_CERTAINTY: Quoting = Quoting {
    code: "quotedDiagnosticCertainty",
    about: "diagnostic certainty",
};

/// Quotes the diagnostic status of a problem.
pub const DIAGNOSTIC_STATUS: Quoting = Quoting {
    code: "quotedDiagnosticStatus",
    about: "diagnostic status",
};

/// Quotes the resolution phase of a problem.
pub const RESOLUTION_PHASE: Quoting = Quoting {
    code: "quotedResolutionPhase",
    about: "resolution phase",
};

/// Quotes the remission status of a problem.
pub const REMISSION_STATUS: Quoting = Quoting {
    code: "quotedRemissionStatus",
    about: "remission status",
};

/// Quotes the episodicity of a problem.
pub const EPISODICITY: Quoting = Quoting {
    code: "quotedEpisodicity",
    about: "episodicity",
};

/// Quotes the occurrence of a problem.
pub const OCCURRENCE: Quoting = Quoting {
    code: "quotedOccurrence",
    about: "occurrence",
};

/// Quotes whether a problem is current or past.
pub const CURRENT_OR_PAST: Quoting = Quoting {
    code: "quotedCurrentOrPast",
    about: "current or past",
};

/// Quotes whether a problem is active or inactive.
pub const ACTIVE_OR_INACTIVE: Quoting = Quoting {
    code: "quotedActiveOrInactive",
    about: "active or inactive",
};

/// Quotes the date a problem was resolved, or in remission.
pub const RESOLUTION_DATE: Quoting = Quoting {
    code: "quotedResolutionDate",
    about: "date of resolution",
};

/// Every function that quotes.
pub const ALL: [Quoting; 11] = [
    CLINICAL_STATUS,
    VERIFICATION_STATUS,
    DIAGNOSTIC_CERTAINTY,
    DIAGNOSTIC_STATUS,
    RESOLUTION_PHASE,
    REMISSION_STATUS,
    EPISODICITY,
    OCCURRENCE,
    CURRENT_OR_PAST,
    ACTIVE_OR_INACTIVE,
    RESOLUTION_DATE,
];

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
pub fn to_fhir(quoting: Quoting, ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held: Option<DvText> = port_value(quoting.code, ports, SELF_PORT)?;
    Ok(held.map(|text| match text {
        DvText::DvText(text) => quote(quoting.about, &text.value),
        DvText::DvCodedText(coded) => quote(quoting.about, &coded.value),
    }))
}

/// Returns the one entry of the list that quotes the date the node holds, as the
/// record writes it.
///
/// # Errors
///
/// Returns [`MappingCodeError::RmDecode`] when the node holds a value that is no
/// date.
pub fn resolution_date(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let held: Option<DvDateTime> = port_value(RESOLUTION_DATE.code, ports, SELF_PORT)?;
    Ok(held.map(|date| quote(RESOLUTION_DATE.about, &date.value)))
}

/// The list of one entry that says what the record holds of `about`.
fn quote(about: &str, words: &str) -> Value {
    Value::Array(vec![Value::String(format!(
        "{about} in the record: {words}"
    ))])
}
