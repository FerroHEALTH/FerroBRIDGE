// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that choose which entries of a list a mapping takes.
//!
//! FHIRconnect maps the last entry of a list that ends in one value
//! (`recurrence/TransformingList.adoc`). Which of two identifiers is last says
//! nothing about them, so a row names what it takes, and the rest is left out
//! by name. The row itself then converts what was chosen, as one with no
//! `mappingCode` does. No specification defines the functions: our own design.

use fhir_types::codec::Value;

/// The function that takes the first identifier in use.
pub const CURRENT_IDENTIFIER: &str = "currentIdentifier";

/// The function that takes the Study Instance UID of an imaging study.
pub const STUDY_INSTANCE_UID: &str = "studyInstanceUid";

/// Returns the places in the list of the entries a function takes.
pub type Choice = fn(&[Value]) -> Vec<usize>;

/// Every function that chooses, by name.
pub const CHOICES: &[(&str, Choice)] = &[
    (CURRENT_IDENTIFIER, current),
    (STUDY_INSTANCE_UID, study_instance_uid),
];

/// The uses of an identifier that is not the current one (R4 `Identifier.use`).
const NOT_CURRENT: [&str; 2] = ["old", "temp"];

/// The system of a DICOM UID (R4 `ImagingStudy.identifier`).
const DICOM_UID: &str = "urn:dicom:uid";

/// The codes that type an identifier as the Study Instance UID, each with its
/// system: DICOM PS3.16, and the tag of PS3.6 in the code system of the HL7
/// Europe Imaging Report.
const STUDY_UID_TYPES: [(&str, &str); 2] = [
    ("http://dicom.nema.org/resources/ontology/DCM", "110180"),
    (
        "http://hl7.eu/fhir/imaging/CodeSystem/codesystem-missing-dicom-terminology",
        "0020000D",
    ),
];

/// Returns the string `element` holds under `name`.
fn text<'a>(element: &'a Value, name: &str) -> Option<&'a str> {
    element.get(name).and_then(Value::as_str)
}

/// Returns the place of the first identifier that is neither old nor
/// temporary, or every place when all are.
fn current(entries: &[Value]) -> Vec<usize> {
    entries
        .iter()
        .position(|entry| text(entry, "use").is_none_or(|used| !NOT_CURRENT.contains(&used)))
        .map_or_else(|| (0..entries.len()).collect(), |place| vec![place])
}

/// Returns the place of each identifier that is a Study Instance UID, by its
/// system or by its type. An accession number is none.
fn study_instance_uid(entries: &[Value]) -> Vec<usize> {
    let typed = |entry: &Value| {
        entry
            .get("type")
            .and_then(|concept| concept.get("coding"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|coding| {
                STUDY_UID_TYPES.iter().any(|&(system, code)| {
                    text(coding, "system") == Some(system) && text(coding, "code") == Some(code)
                })
            })
    };
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| text(entry, "system") == Some(DICOM_UID) || typed(entry))
        .map(|(place, _)| place)
        .collect()
}
