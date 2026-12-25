// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function that tells a structured body site as one FHIR
//! `CodeableConcept`.
//!
//! `CLUSTER.anatomical_location.v1` records a site in parts: its name, the
//! side of the body, the aspect. FHIR R4 `bodySite` is one concept, and
//! `bodyStructure-eu-core` references are not allowed beside it
//! (`condition-eu-core` 2.0.1, `eu-bodysite-1`), so the parts are told in its
//! `text`, in the words of the record.

use fhir_types::codec::Value;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::primitives;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::lens::Lens;
use crate::engine::lens::coded_text::CodedTextLens;
use crate::engine::lens::text::TextLens;
use crate::engine::library::cell;
use crate::engine::library::datum_value;
use crate::engine::library::encode;
use crate::engine::library::refused;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function between a structured body site and `bodySite`.
pub const BODY_SITE: &str = "anatomicalLocationToBodySite";

/// The name of the site (`at0001`, "Body site name").
const NAME: &str = "items[at0001]";

/// The parts beside the name, in the order they are told: the side (`at0002`,
/// "Laterality") first, since a reader who stops early must have it; then the
/// specific site, the aspect, the anatomical line and the description.
const PARTS: [&str; 5] = [
    "items[at0002]",
    "items[at0065]",
    "items[at0064]",
    "items[at0055]",
    "items[at0023]",
];

/// The ports, relative to the cluster.
pub const PORTS: &[&str] = &[
    NAME,
    "items[at0002]",
    "items[at0065]",
    "items[at0064]",
    "items[at0055]",
    "items[at0023]",
];

/// The parts an archetype lets repeat.
pub const REPEATING_PORTS: &[&str] = &["items[at0065]", "items[at0064]"];

/// The class of a coded value.
const CODED: &str = "DV_CODED_TEXT";

/// Reads a structured body site as a `CodeableConcept`.
///
/// `coding` is the code of the site's name, when it has one, and `text` holds
/// every part in the record's own words, "Wrist, Left", so the code says less
/// than the text. No specification governs the order of the parts: our own
/// design.
///
/// # Errors
///
/// Returns [`MappingCodeError`] for a value that does not decode, or that the
/// engine's cell of its class refuses.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let mut concept = CodeableConcept::default();
    let mut words = Vec::new();
    if let Some(name) = ports.get(NAME) {
        concept = concept_of(name)?;
        words.extend(words_of(NAME, name)?);
    }
    for port in PARTS {
        for datum in ports.all(port) {
            words.extend(words_of(port, datum)?);
        }
    }
    if words.is_empty() {
        return Ok(None);
    }
    concept.text = Some(primitives::String::from(words.join(", ")));
    encode(BODY_SITE, &concept).map(Some)
}

/// Refuses the way in: a `CodeableConcept` does not say which of its words is
/// the side, so a site a client sends is stored as the simple one.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`], always.
pub fn to_openehr(_element: &Value) -> Result<Ports, MappingCodeError> {
    Err(refused(
        BODY_SITE,
        "a body site has no parts to write a structured one from",
    ))
}

/// Returns the concept of the site's name.
fn concept_of(name: &Datum) -> Result<CodeableConcept, MappingCodeError> {
    if name.class() == CODED {
        let coded: DvCodedText = datum_value(BODY_SITE, NAME, name)?;
        Lens::<DvCodedText, CodeableConcept>::get(&CodedTextLens::default(), &coded)
    } else {
        let text: DvTextData = datum_value(BODY_SITE, NAME, name)?;
        Lens::<DvTextData, CodeableConcept>::get(&TextLens, &text)
    }
    .map_err(|source| cell(BODY_SITE, source))
}

/// Returns the words of the text or coded text at `port`, `None` for an empty
/// one.
fn words_of(port: &str, datum: &Datum) -> Result<Option<String>, MappingCodeError> {
    let words = if datum.class() == CODED {
        datum_value::<DvCodedText>(BODY_SITE, port, datum)?.value
    } else {
        datum_value::<DvTextData>(BODY_SITE, port, datum)?.value
    };
    Ok(Some(words).filter(|words| !words.trim().is_empty()))
}
