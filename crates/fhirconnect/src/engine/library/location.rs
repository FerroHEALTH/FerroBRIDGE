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
use crate::engine::library::decode;
use crate::engine::library::encode;
use crate::engine::library::refused;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function between a structured body site and `bodySite`.
pub const BODY_SITE: &str = "anatomicalLocationToBodySite";

/// The name of the function that refuses a `BodyStructure` of several
/// included structures.
pub const ONE_STRUCTURE: &str = "oneIncludedStructure";

/// The extension that holds one included structure of a `BodyStructure`.
const INCLUDED: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-BodyStructure.includedStructure";

/// What stands between two sites told in one text.
const BETWEEN_SITES: &str = "; ";

/// What stands between two parts of one site.
const BETWEEN_PARTS: &str = ", ";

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
    concept.text = Some(primitives::String::from(words.join(BETWEEN_PARTS)));
    encode(BODY_SITE, &concept).map(Some)
}

/// Tells the structured sites `told`, and the simple site `held`, in one
/// concept, for an element that takes one.
///
/// The text names each site, "Hip, Left; Hip, Right". The simple site is left
/// out where its own words open those of a structured one, "Hip" beside "Hip,
/// Left", and its codes then stand with that one. Several sites have no
/// `coding`: a concept is one thing in several codes, and never several
/// things. No specification governs this: our own design.
///
/// # Errors
///
/// Returns [`MappingCodeError`] for an element that is no `CodeableConcept`.
pub fn join(held: Option<&Value>, told: &[Value]) -> Result<Value, MappingCodeError> {
    let concept = |value| decode::<CodeableConcept>(BODY_SITE, "CodeableConcept", value);
    let held = held.map(concept).transpose()?;
    let mut told = told.iter().map(concept).collect::<Result<Vec<_>, _>>()?;
    let structured: Vec<String> = told.iter().filter_map(text_of).collect();
    let simple = held.as_ref().and_then(text_of).unwrap_or_default();
    let mut sites: Vec<&str> = if simple == structured.join(BETWEEN_SITES) {
        Vec::new()
    } else {
        simple
            .split(BETWEEN_SITES)
            .filter(|site| !site.trim().is_empty())
            .filter(|site| !structured.iter().any(|whole| opens(site, whole)))
            .collect()
    };
    if sites.is_empty()
        && told.len() == 1
        && let Some(mut only) = told.pop()
    {
        for coding in held.into_iter().flat_map(|held| held.coding) {
            let known = only
                .coding
                .iter()
                .any(|own| own.system == coding.system && own.code == coding.code);
            if !known {
                only.coding.push(coding);
            }
        }
        return encode(BODY_SITE, &only);
    }
    sites.extend(structured.iter().map(String::as_str));
    let concept = CodeableConcept {
        text: Some(primitives::String::from(sites.join(BETWEEN_SITES))),
        ..CodeableConcept::default()
    };
    encode(BODY_SITE, &concept)
}

/// Whether the words of `site` are `whole`, or its first parts.
fn opens(site: &str, whole: &str) -> bool {
    whole
        .strip_prefix(site)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(BETWEEN_PARTS))
}

/// Returns the words of `concept`: its text, or the first display it has.
fn text_of(concept: &CodeableConcept) -> Option<String> {
    let text = concept.text.as_ref().and_then(|text| text.value.clone());
    text.or_else(|| {
        concept
            .coding
            .iter()
            .find_map(|coding| coding.display.as_ref()?.value.clone())
    })
    .filter(|words| !words.trim().is_empty())
}

/// Refuses a `BodyStructure` that holds more than one included structure, and
/// writes nothing for any other.
///
/// `CLUSTER.anatomical_location.v1` holds one name (`at0001`) and one side
/// (`at0002`), and the record template one such cluster, so the side of one
/// structure would stand beside the name of another. No specification governs
/// the refusal: our own design.
///
/// # Errors
///
/// Returns [`MappingCodeError::Refused`] for several included structures.
pub fn one_structure(resource: &Value) -> Result<Ports, MappingCodeError> {
    let included = resource
        .get("extension")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter(|extension| extension.get("url").and_then(Value::as_str) == Some(INCLUDED))
        .count();
    if included > 1 {
        return Err(refused(
            ONE_STRUCTURE,
            format!(
                "the BodyStructure holds {included} included structures, and the record holds one \
                 site with one side in its place; send each as a BodyStructure of its own"
            ),
        ));
    }
    Ok(Ports::new())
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
