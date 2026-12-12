// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received document mapped into openEHR by the synthetic FHIRconnect
//! context, with the original document kept in the composition's
//! `FEEDER_AUDIT.original_content`.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;
use std::path::PathBuf;

use eehrxf::mapping::Mapping;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::FHIR_JSON;
use eehrxf::receive::openehr::ReceiveMappingError;
use eehrxf::receive::openehr::Representative;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::run::Settings;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::v1_2::common::generic::party_identified::{PartyIdentified, PartyIdentifiedData};
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::common::generic::party_self::PartySelf;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::composition::content::content_item::ContentItem;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::encapsulated::dv_encapsulated::DvEncapsulated;

use super::DOCUMENT;
use super::PATIENT_IDENTIFIER;
use super::document_with;
use super::document_with_entry;
use super::eps_example;

/// The fixtures beside this suite.
fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The synthetic mapping of the allergy template.
fn mapping() -> Result<Mapping, Box<dyn Error>> {
    let opt = std::fs::read_to_string(fixture("opt/allergy.opt"))?;
    Ok(Mapping::compile(
        &opt,
        &[
            fixture("mapping/ferrofed_allergy.yml"),
            fixture("mapping/ferrofed_allergy.context.yml"),
        ],
        &["ferrofed_allergy.context"],
    )?)
}

/// The run settings: a synthetic engine device, a fixed instant, and the
/// composition language and territory the caller defaults.
fn settings() -> Settings {
    let now = "2026-10-06T10:00:00Z";
    Settings::new("Device/ferrofed-eehrxf-test", now)
        .with_defaults(Defaults::at(now).with_language("en").with_territory("NL"))
}

#[test]
fn a_document_maps_to_one_composition_that_keeps_the_original() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    assert_eq!(received.template_id(), "ferrofed.eehrxf.allergy.v1");
    let composition: Composition = serde_json::from_str(received.composition())?;
    let audit = composition
        .feeder_audit
        .as_ref()
        .ok_or("the composition carries a feeder audit")?;
    assert_eq!(
        audit.originating_system_audit.system_id, "Device/ferrofed-eehrxf-test",
        "the engine's own audit is kept beside the original"
    );
    let original = audit
        .original_content
        .as_deref()
        .ok_or("the composition keeps the original content")?;
    let DvEncapsulated::DvParsable(parsable) = original else {
        return Err(format!("the original is no DV_PARSABLE: {original:?}").into());
    };
    assert_eq!(parsable.formalism, FHIR_JSON);
    assert_eq!(
        parsable.value, DOCUMENT,
        "the original is kept byte for byte"
    );
    assert!(
        received.composition().contains("Synthetic substance one"),
        "the allergy's substance is mapped into the composition"
    );
    Ok(())
}

#[test]
fn the_same_document_maps_to_the_same_composition() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let mapping = mapping()?;
    let first = mapping.to_openehr(&document, &settings())?;
    let second = mapping.to_openehr(&document, &settings())?;
    assert_eq!(first, second);
    Ok(())
}

#[test]
fn a_document_no_context_maps_is_refused() -> Result<(), Box<dyn Error>> {
    let text = document_with(
        r#""meta": { "profile": ["http://example.org/fhir/StructureDefinition/ferrofed-allergy"] },"#,
        "",
    )?;
    let document = ReceivedDocument::read(&text)?;
    let refused = mapping()?.to_openehr(&document, &settings());
    let Err(ReceiveMappingError::Run { source }) = refused else {
        return Err(format!("{refused:?}").into());
    };
    assert!(
        matches!(*source, OperationError::Select { .. }),
        "{source:?}"
    );
    Ok(())
}

#[test]
fn a_document_with_two_resources_of_the_mapped_type_is_refused() -> Result<(), Box<dyn Error>> {
    let second = r#",
    {
      "fullUrl": "http://example.org/fhir/AllergyIntolerance/synthetic-allergy-two",
      "resource": {
        "resourceType": "AllergyIntolerance",
        "id": "synthetic-allergy-two",
        "meta": { "profile": ["http://example.org/fhir/StructureDefinition/ferrofed-allergy"] },
        "code": { "text": "Synthetic substance two" },
        "patient": { "reference": "Patient/synthetic-patient" }
      }
    }
  ]
}"#;
    let end = DOCUMENT.rfind("\n  ]\n}").ok_or("the end of the entries")?;
    let text = format!("{}{second}", DOCUMENT.get(..end).ok_or("the entries")?);
    let document = ReceivedDocument::read(&text)?;
    let refused = mapping()?.to_openehr(&document, &settings());
    let Err(ReceiveMappingError::Run { source }) = refused else {
        return Err(format!("{refused:?}").into());
    };
    assert!(
        matches!(
            *source,
            OperationError::SeveralSubjectResources { count: 2, .. }
        ),
        "{source:?}"
    );
    Ok(())
}

// R4 resolves a reference inside a Bundle against the entries' fullUrls
// (<https://hl7.org/fhir/R4/bundle.html#references>), so a Patient entry whose
// fullUrl is the urn:uuid every reference names is one subject, not two.
#[test]
fn a_published_document_with_urn_full_urls_is_not_refused_as_several_subjects()
-> Result<(), Box<dyn Error>> {
    let text = eps_example("Bundle-EPSExampleBundle01NoProblemsMedicationAllergies.json")?;
    let document = ReceivedDocument::read(&text)?;
    let mapped = mapping()?.to_openehr(&document, &settings());
    if let Err(ReceiveMappingError::Run { ref source }) = mapped {
        assert!(
            !matches!(**source, OperationError::SeveralSubjects { .. }),
            "{source:?}"
        );
    }
    Ok(())
}

// FHIR R4 profiling, slicing rules: an entry no slice of an open slicing names is admitted,
// and an admitted entry no context maps becomes no openEHR content of its own.
#[test]
fn a_provenance_entry_is_kept_only_in_the_original() -> Result<(), Box<dyn Error>> {
    let text = document_with_entry(
        r#"{ "fullUrl": "http://example.org/fhir/Provenance/synthetic-provenance", "resource": { "resourceType": "Provenance", "id": "synthetic-provenance", "target": [{ "reference": "AllergyIntolerance/synthetic-allergy" }], "recorded": "2026-10-06T10:00:00Z", "agent": [{ "who": { "display": "Synthetic member" } }], "entity": [{ "role": "source", "what": { "identifier": { "system": "urn:oid:2.999.1.668", "value": "synthetic-source-composition" } } }] } }"#,
    )?;
    let document = ReceivedDocument::read(&text)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    let mut composition: Composition = serde_json::from_str(received.composition())?;
    let audit = composition
        .feeder_audit
        .as_mut()
        .ok_or("the composition carries a feeder audit")?;
    let original = audit
        .original_content
        .take()
        .ok_or("the composition keeps the original content")?;
    let DvEncapsulated::DvParsable(parsable) = original.as_ref() else {
        return Err(format!("the original is no DV_PARSABLE: {original:?}").into());
    };
    assert_eq!(parsable.value, text, "the original is kept byte for byte");
    let mapped = serde_json::to_string(&composition)?;
    assert!(
        !mapped.contains("Provenance") && !mapped.contains("synthetic-source-composition"),
        "no Provenance entry becomes openEHR content: {mapped}"
    );
    Ok(())
}

#[test]
fn the_composition_model_is_the_canonical_json() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    assert_eq!(
        serde_json::to_string(received.model())?,
        received.composition(),
        "the typed body the client sends is the composition written out"
    );
    Ok(())
}

/// The provider of every entry of `items` and of their sections, in order.
fn providers(items: &[ContentItem]) -> Vec<Option<PartyProxy>> {
    items
        .iter()
        .flat_map(|item| match item {
            ContentItem::Section(section) => {
                section.items.as_deref().map(providers).unwrap_or_default()
            }
            ContentItem::Action(entry) => vec![entry.provider.as_deref().cloned()],
            ContentItem::AdminEntry(entry) => vec![entry.provider.as_deref().cloned()],
            ContentItem::Evaluation(entry) => vec![entry.provider.as_deref().cloned()],
            ContentItem::Instruction(entry) => vec![entry.provider.as_deref().cloned()],
            ContentItem::Observation(entry) => vec![entry.provider.as_deref().cloned()],
            ContentItem::GenericEntry(_) => vec![None],
        })
        .collect()
}

// RM Release 1.1.0, EHR IM, ENTRY.provider, and Regulation (EU) 2025/327 Art 5: what a person
// inserts is marked as provided by the record's subject, a PARTY_SELF naming no identifier.
#[test]
fn a_composition_the_subject_inserted_names_the_subject_as_every_entrys_provider()
-> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    let before = received.composition().matches(PATIENT_IDENTIFIER).count();
    let marked = received.inserted_by_subject()?;
    let composition: Composition = serde_json::from_str(marked.composition())?;
    assert_eq!(
        &composition,
        marked.model(),
        "the text is the model written"
    );
    let providers = providers(composition.content.as_deref().unwrap_or_default());
    assert!(!providers.is_empty(), "the composition holds an entry");
    for provider in &providers {
        assert_eq!(
            provider,
            &Some(PartyProxy::PartySelf(PartySelf { external_ref: None })),
            "the subject, with no identifier"
        );
    }
    assert_eq!(
        before,
        marked.composition().matches(PATIENT_IDENTIFIER).count(),
        "the mark adds no identifier of the patient"
    );
    let audit = composition
        .feeder_audit
        .as_ref()
        .ok_or("the composition carries a feeder audit")?;
    assert!(
        audit.original_content.is_some(),
        "the original is still kept"
    );
    Ok(())
}

#[test]
fn a_composition_mapped_for_a_professional_names_no_provider() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    let providers = providers(received.model().content.as_deref().unwrap_or_default());
    assert!(!providers.is_empty(), "the composition holds an entry");
    assert!(
        providers.iter().all(Option::is_none),
        "no mark unless asked: {providers:?}"
    );
    Ok(())
}

// RM Release 1.1.0, Common IM, §Referring to Demographic Entities, and Regulation (EU)
// 2025/327 Art 4(2), Art 5: what a representative inserts names them, never the subject.
#[test]
fn a_composition_a_representative_inserted_names_them_as_every_entrys_provider()
-> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(DOCUMENT)?;
    let received = mapping()?.to_openehr(&document, &settings())?;
    let before = received.composition().matches(PATIENT_IDENTIFIER).count();
    let identifier = DvIdentifier {
        issuer: Some(String::from("https://issuer.example.org")),
        assigner: None,
        id: String::from("representative-7"),
        r#type: None,
    };
    let representative = Representative::new(
        Some(String::from("A. Representative")),
        Some(identifier.clone()),
    )
    .ok_or("a named representative")?;
    let marked = received.inserted_by_representative(&representative)?;
    let composition: Composition = serde_json::from_str(marked.composition())?;
    assert_eq!(
        &composition,
        marked.model(),
        "the text is the model written"
    );
    let providers = providers(composition.content.as_deref().unwrap_or_default());
    assert!(!providers.is_empty(), "the composition holds an entry");
    let expected =
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(PartyIdentifiedData {
            external_ref: None,
            name: Some(String::from("A. Representative")),
            identifiers: Some(NonEmptyVec::of(identifier)),
        }));
    for provider in &providers {
        assert_eq!(
            provider,
            &Some(expected.clone()),
            "the representative, never PARTY_SELF"
        );
    }
    assert_eq!(
        before,
        marked.composition().matches(PATIENT_IDENTIFIER).count(),
        "the mark adds no identifier of the patient"
    );
    Ok(())
}

#[test]
fn a_representative_named_by_nothing_is_no_representative() {
    assert!(Representative::new(None, None).is_none(), "nothing given");
    assert!(
        Representative::new(Some(String::new()), None).is_none(),
        "an empty name is no name"
    );
    let empty = DvIdentifier {
        issuer: Some(String::from("https://issuer.example.org")),
        assigner: None,
        id: String::new(),
        r#type: None,
    };
    assert!(
        Representative::new(None, Some(empty)).is_none(),
        "an empty id is no identifier"
    );
    assert!(
        Representative::new(Some(String::from("A. Representative")), None).is_some(),
        "a name alone names them"
    );
}
