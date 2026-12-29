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

use crate::engine::kept::worded::is_named;
use crate::engine::outcome::Loss;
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

/// The function that takes the person among the authors of a document who becomes its composer.
pub const LEAD_AUTHOR: &str = "leadAuthor";

/// The function that takes the persons among the authors of a document that
/// [`LEAD_AUTHOR`] does not.
pub const FURTHER_AUTHORS: &str = "furtherAuthors";

/// The function that takes no entry, so each is told: the row of an element the
/// record has no place for.
pub const LEFT_OUT: &str = "leftOut";

/// The function that takes the one number the laboratory gave an order.
pub const FILLER_NUMBER: &str = "fillerNumber";

/// The function that takes the one reference to an order by a number, unless the one who
/// asked gave that number.
pub const ONE_ORDER_NUMBER: &str = "oneOrderNumber";

/// The function that takes the one ward of a stay the patient was on.
pub const STAYED_WARD: &str = "stayedWard";

/// The function that takes a reference by its words, where the resource it names has no name of
/// its own or is not there to ask.
pub const NAMED_IN_WORDS: &str = "namedInWords";

/// The function that takes the name of a medicine from its code, or from what else names it where
/// the code has no words ([`crate::engine::medicine`]).
pub const MEDICINE_NAME: &str = "medicineName";

/// The functions that take the doctors with one part in a stay: who attended the patient,
/// admitted, discharged or referred them.
const PARTS: [&str; 4] = ["attenders", "admitters", "dischargers", "referrers"];

/// The function that refuses the results a listed result lists itself, without
/// which an organism would look like one with no antibiotic result.
pub const NO_NESTED_RESULTS: &str = "noNestedResults";

/// Returns the places in the list of the entries a function takes, the list being of the
/// resource beside it.
pub type Choice = fn(&[Value], &Value) -> Vec<usize>;

/// Every function that chooses, by name.
pub const CHOICES: &[(&str, Choice)] = &[
    (CURRENT_IDENTIFIER, current),
    (STUDY_INSTANCE_UID, study_instance_uid),
    (SINGLE_VALUE, single_value),
    (DEVICE_NAME, device_name),
    (LEAD_AUTHOR, lead_author),
    (FURTHER_AUTHORS, further_authors),
    (FILLER_NUMBER, |entries, _resource| {
        only(entries, |entry| is_typed(entry, "FILL"))
    }),
    (ONE_ORDER_NUMBER, |entries, _resource| {
        only(entries, |entry| {
            (entry.get("identifier")).is_none_or(|number| !is_typed(number, "PLAC"))
        })
    }),
    (STAYED_WARD, |entries, _resource| {
        only(entries, |entry| {
            text(entry, "status").is_none_or(|status| !NOT_STAYED.contains(&status))
        })
    }),
    // NOTE: R4 Reference.display is "Plain text narrative that identifies the resource in addition to
    // the resource reference", so the name the resource states itself stands above it.
    (NAMED_IN_WORDS, |entries, _resource| {
        places(entries, |entry| {
            text(entry, "display").is_some_and(|words| !words.trim().is_empty())
        })
    }),
    (MEDICINE_NAME, |entries, _resource| {
        places(entries, is_named)
    }),
    ("attenders", |entries, _resource| with_part(entries, "ATND")),
    ("admitters", |entries, _resource| with_part(entries, "ADM")),
    ("dischargers", |entries, _resource| {
        with_part(entries, "DIS")
    }),
    ("referrers", |entries, _resource| with_part(entries, "REF")),
    (LEFT_OUT, |_entries, _resource| Vec::new()),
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

/// The types an author that is a professional has (R4 `Composition.author`).
const PROFESSIONALS: [&str; 2] = ["Practitioner", "PractitionerRole"];

/// The types an author that is another person has (R4 `Composition.author`).
const OTHER_PERSONS: [&str; 2] = ["Patient", "RelatedPerson"];

/// The types an author that is no person has (R4 `Composition.author`).
const NO_PERSONS: [&str; 2] = ["Organization", "Device"];

/// The modes of an attester that weigh most, the first above the second (R4
/// composition-attestation-mode): `legal` is one who signs "and accepted legal
/// responsibility for its content", `professional` one who signs "in their
/// professional capacity".
const SIGNING: [&str; 2] = ["legal", "professional"];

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

/// The code system of the types of an identifier (HL7 v2 table 0203).
const IDENTIFIER_TYPES: &str = "http://terminology.hl7.org/CodeSystem/v2-0203";

/// The code system of the parts a person has in an act.
const PARTICIPATION_TYPES: &str = "http://terminology.hl7.org/CodeSystem/v3-ParticipationType";

/// The statuses of a ward the patient has not been on (R4 encounter-location-status):
/// `planned`, "is planned to be moved to this location", and `reserved`, "held empty".
const NOT_STAYED: [&str; 2] = ["planned", "reserved"];

/// Returns the string `element` holds under `name`.
fn text<'a>(element: &'a Value, name: &str) -> Option<&'a str> {
    element.get(name).and_then(Value::as_str)
}

/// Returns the places of the entries `takes` holds for.
fn places(entries: &[Value], takes: impl Fn(&Value) -> bool) -> Vec<usize> {
    (0..)
        .zip(entries)
        .filter(|(_, entry)| takes(entry))
        .map(|(place, _)| place)
        .collect()
}

/// Returns the place of the one entry `takes` holds for, and none of several: which of
/// them the record means, nobody said.
fn only(entries: &[Value], takes: impl Fn(&Value) -> bool) -> Vec<usize> {
    let found = places(entries, takes);
    if found.len() == 1 { found } else { Vec::new() }
}

/// Whether the concept `held` has the code `code` of `system`.
fn has_code(held: &Value, (system, code): (&str, &str)) -> bool {
    let codings = held.get("coding").and_then(Value::as_array);
    codings
        .into_iter()
        .flatten()
        .any(|coding| text(coding, "system") == Some(system) && text(coding, "code") == Some(code))
}

/// Whether the identifier `entry` has the type `code`.
///
/// R4 `ServiceRequest.identifier`: "The identifier.type element is used to distinguish between
/// the identifiers assigned by the orderer (known as the 'Placer' in HL7 v2) and the producer".
fn is_typed(entry: &Value, code: &str) -> bool {
    (entry.get("type")).is_some_and(|held| has_code(held, (IDENTIFIER_TYPES, code)))
}

/// Returns the places of the participants whose part in the stay is `code`.
fn with_part(entries: &[Value], code: &str) -> Vec<usize> {
    places(entries, |entry| {
        let types = entry.get("type").and_then(Value::as_array);
        (types.into_iter().flatten()).any(|held| has_code(held, (PARTICIPATION_TYPES, code)))
    })
}

/// Returns the place of the first identifier that is neither old nor
/// temporary, or every place when all are.
fn current(entries: &[Value], _resource: &Value) -> Vec<usize> {
    entries
        .iter()
        .position(|entry| text(entry, "use").is_none_or(|used| !NOT_CURRENT.contains(&used)))
        .map_or_else(|| (0..entries.len()).collect(), |place| vec![place])
}

/// Returns the place of each identifier that is a Study Instance UID, by its
/// system or by its type. An accession number is none.
fn study_instance_uid(entries: &[Value], _resource: &Value) -> Vec<usize> {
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
fn single_value(entries: &[Value], _resource: &Value) -> Vec<usize> {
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
fn device_name(entries: &[Value], _resource: &Value) -> Vec<usize> {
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

/// Returns the places of the persons among the authors, none when the type of an
/// author is not known: it may be a person too.
///
/// Of several persons only those count whom the record gives back as what they are
/// ([`is_given_back`]), and the others are named as not stored.
///
/// Each entry is a `Reference` whose `type` the engine states
/// ([`crate::engine::traverse::functions::MappingFunctions::chosen`]).
fn persons(entries: &[Value]) -> Vec<usize> {
    let is_known = |entry: &Value| {
        is_person(entry) || text(entry, "type").is_some_and(|kind| NO_PERSONS.contains(&kind))
    };
    if !entries.iter().all(is_known) {
        return Vec::new();
    }
    let persons = || {
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| is_person(entry))
    };
    let several = persons().count() > 1;
    persons()
        .filter(|(_, entry)| !several || is_given_back(entry))
        .map(|(place, _)| place)
        .collect()
}

/// Whether the author `entry` is a professional, by the `type` it states.
fn is_professional(entry: &Value) -> bool {
    text(entry, "type").is_some_and(|kind| PROFESSIONALS.contains(&kind))
}

/// Whether the author `entry` is a person, by the `type` it states.
fn is_person(entry: &Value) -> bool {
    is_professional(entry) || text(entry, "type").is_some_and(|kind| OTHER_PERSONS.contains(&kind))
}

/// Whether the record gives the author `entry` back as the person it is.
///
/// A party of a name alone goes out as a professional, so a patient or a related
/// person has to have the address the record keeps, the `reference` of `entry`.
fn is_given_back(entry: &Value) -> bool {
    is_professional(entry) || is_person(entry) && text(entry, "reference").is_some()
}

/// Returns the place of the person among the authors of `document` who becomes its
/// composer: the one who also attests it, or else the first.
///
/// `COMPOSITION.composer` is "the person primarily responsible for the content of the
/// Composition", one party, and `EVENT_CONTEXT.participations` the "Parties
/// involved in the healthcare event" (openEHR RM 1.1.0 ehr), so the record has a place
/// for each person. R4 gives the order of `Composition.author` no meaning, so the
/// answer names each one that is not the composer ([`aside`]). An attester who is no
/// author becomes none. No specification says which author it is: our own design.
fn lead(entries: &[Value], document: &Value) -> Option<usize> {
    persons(entries).into_iter().min_by_key(|&place| {
        let weight = entries
            .get(place)
            .map_or(usize::MAX, |entry| attests(entry, document));
        (weight, place)
    })
}

/// Returns how much the attestation of `author` in `document` weighs, the least for the
/// one that weighs most, and the greatest number for an author who attests nothing.
fn attests(author: &Value, document: &Value) -> usize {
    document
        .get("attester")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|attester| {
            attester
                .get("party")
                .is_some_and(|party| is_same(author, party))
        })
        .map(|attester| {
            let mode = text(attester, "mode").unwrap_or_default();
            SIGNING
                .iter()
                .position(|signing| *signing == mode)
                .unwrap_or(SIGNING.len())
        })
        .min()
        .unwrap_or(usize::MAX)
}

/// Whether two `Reference`s name one resource, by the reference or by the identifier.
fn is_same(one: &Value, other: &Value) -> bool {
    let identified = |held: &Value| {
        let identifier = held.get("identifier")?;
        let value = text(identifier, "value")?.to_owned();
        Some((text(identifier, "system").map(str::to_owned), value))
    };
    let literal = text(one, "reference");
    literal.is_some() && literal == text(other, "reference")
        || identified(one).is_some_and(|held| identified(other) == Some(held))
}

/// Returns the place of the [`lead`], and every place when there is none.
fn lead_author(entries: &[Value], document: &Value) -> Vec<usize> {
    lead(entries, document).map_or_else(|| (0..entries.len()).collect(), |lead| vec![lead])
}

/// Returns the places of the persons who are not the [`lead`].
fn further_authors(entries: &[Value], document: &Value) -> Vec<usize> {
    let lead = lead(entries, document);
    persons(entries)
        .into_iter()
        .filter(|place| Some(*place) != lead)
        .collect()
}

/// Returns what is told of `entry`, which the function `code` does not take: `None`
/// where the row of another function takes it or tells of it.
pub(super) fn aside(code: &str, entry: &Value) -> Option<Loss> {
    match code {
        // The row that follows a reference takes the name of its resource, or tells of it.
        FURTHER_AUTHORS | NAMED_IN_WORDS => None,
        // The row of another part takes a doctor this one does not.
        _ if PARTS.contains(&code) => None,
        LEAD_AUTHOR if is_given_back(entry) => Some(Loss::FurtherAuthor),
        _ => Some(Loss::NotStored),
    }
}
