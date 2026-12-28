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

use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The function that takes the first identifier in use.
pub const CURRENT_IDENTIFIER: &str = "currentIdentifier";

/// The function that takes the Study Instance UID of an imaging study.
pub const STUDY_INSTANCE_UID: &str = "studyInstanceUid";

/// The function that takes a list that says one value, and nothing of one that
/// says several.
pub const SINGLE_VALUE: &str = "singleValue";

/// The function that takes the one name of a device that identifies it best.
pub const DEVICE_NAME: &str = "deviceName";

/// The function that takes the one person among the authors of a document.
pub const PERSON_AUTHOR: &str = "personAuthor";

/// The function that takes no entry, so each is told: the row of an element the
/// record has no place for.
pub const LEFT_OUT: &str = "leftOut";

/// The function that refuses the results a listed result lists itself, without
/// which an organism would look like one with no antibiotic result.
pub const NO_NESTED_RESULTS: &str = "noNestedResults";

/// Returns the places in the list of the entries a function takes.
pub type Choice = fn(&[Value]) -> Vec<usize>;

/// Every function that chooses, by name.
pub const CHOICES: &[(&str, Choice)] = &[
    (CURRENT_IDENTIFIER, current),
    (STUDY_INSTANCE_UID, study_instance_uid),
    (SINGLE_VALUE, single_value),
    (DEVICE_NAME, device_name),
    (PERSON_AUTHOR, person_author),
    (LEFT_OUT, |_entries| Vec::new()),
];

/// The types of a device's name, in the order R4 lists them
/// (`valueset-device-nametype.html`), the name on its label first.
const DEVICE_NAMES: [&str; 6] = [
    "udi-label-name",
    "user-friendly-name",
    "patient-reported-name",
    "manufacturer-name",
    "model-name",
    "other",
];

/// The types an author that is a person has (R4 `Composition.author`).
const PERSONS: [&str; 4] = [
    "Practitioner",
    "PractitionerRole",
    "Patient",
    "RelatedPerson",
];

/// The types an author that is no person has (R4 `Composition.author`).
const NO_PERSONS: [&str; 2] = ["Organization", "Device"];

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

/// Refuses the element, whatever it says.
///
/// # Errors
///
/// Returns [`MappingCodeError::NotAdmitted`], always.
pub fn no_nested_results(_element: &Value) -> Result<Ports, MappingCodeError> {
    Err(MappingCodeError::NotAdmitted {
        reason: "a result listed under another one may not list results of its own, because the \
                 record has no place for them, so nothing of the report is stored. What is stored \
                 is each organism or panel in DiagnosticReport.result, with its results directly \
                 in its Observation.hasMember",
    })
}

/// Returns every place when the entries say one value, and none when they differ:
/// where the record holds one, such as the category of an allergy, one of several
/// alone would be wrong.
fn single_value(entries: &[Value]) -> Vec<usize> {
    let one = entries
        .iter()
        .zip(entries.iter().skip(1))
        .all(|(first, next)| first == next);
    if one {
        (0..entries.len()).collect()
    } else {
        Vec::new()
    }
}

/// Returns the place of the first name whose type stands first in
/// [`DEVICE_NAMES`]: the archetype holds one name and no type, so a second one
/// in the same text would read back as part of the first.
fn device_name(entries: &[Value]) -> Vec<usize> {
    let rank = |entry: &Value| {
        DEVICE_NAMES
            .iter()
            .position(|kind| text(entry, "type") == Some(kind))
            .unwrap_or(DEVICE_NAMES.len())
    };
    entries
        .iter()
        .enumerate()
        .min_by_key(|(_, entry)| rank(entry))
        .map_or_default(|(place, _)| vec![place])
}

/// Returns the place of the one person when every other author is an
/// organisation or a device, and every place otherwise: `COMPOSITION.composer` is "the
/// person primarily responsible for the content" (openEHR RM 1.1.0 ehr), and of
/// two persons nothing says which one that is.
///
/// Each entry is a `Reference` whose `type` the engine states
/// ([`crate::engine::traverse::functions::MappingFunctions::chosen`]).
fn person_author(entries: &[Value]) -> Vec<usize> {
    let of = |kinds: &[&str]| -> Vec<usize> {
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| text(entry, "type").is_some_and(|kind| kinds.contains(&kind)))
            .map(|(place, _)| place)
            .collect()
    };
    let persons = of(&PERSONS);
    let others = of(&NO_PERSONS).len();
    if persons.len() == 1 && others.saturating_add(1) == entries.len() {
        persons
    } else {
        (0..entries.len()).collect()
    }
}
