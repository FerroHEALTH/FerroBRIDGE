// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the laboratory report template holds.
//!
//! One composition is one report of a laboratory: the test, its results, the
//! specimens and the devices. Nothing a bedside device leaves out is required,
//! and no unit and no code is closed, so the results of any sender fit. No
//! specification governs which archetypes a laboratory report uses: our own
//! design, on the published archetypes of the CKM.

use indexmap::IndexMap;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_base::v1_3::base_types::terminology::code_phrase::CodePhrase;
use openehr_its::opt14::types::{
    CAttribute, CComplexObject, CObject, CSingleAttribute, Intervalofinteger, ResourceDescription,
    ResourceDescriptionItem,
};
use openehr_its::opt14_writer::{ArchetypeUse, Narrowing, SlotFill, TemplateDefinition};

/// The template's id, which every composition of it names.
const TEMPLATE_ID: &str = "ferrobridge_laboratory_report.v1.0.0";

/// The report: its id and its status.
const REPORT: &str = "openEHR-EHR-COMPOSITION.report-result.v1";

/// The test, with its results, specimens and order numbers.
const RESULT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";

/// One result of the test.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// A specimen the test read.
const SPECIMEN: &str = "openEHR-EHR-CLUSTER.specimen.v1";

/// The device that gave a result.
const DEVICE: &str = "openEHR-EHR-CLUSTER.device.v1";

/// The report as a document or an image.
const MEDIA_FILE: &str = "openEHR-EHR-CLUSTER.media_file.v1";

/// The archetypes the template names.
pub(crate) const ARCHETYPES: [&str; 6] = [REPORT, RESULT, ANALYTE, SPECIMEN, DEVICE, MEDIA_FILE];

/// The classes a result's value may have.
///
/// The archetype leaves the value open and asks a template to name its types.
/// These are the classes a FHIR R4 `Observation.value[x]` is written as, a
/// quantity before a proportion, since both take a FHIR `Quantity`.
const VALUES: [&str; 11] = [
    "DV_QUANTITY",
    "DV_CODED_TEXT",
    "DV_TEXT",
    "DV_COUNT",
    "DV_PROPORTION",
    "DV_BOOLEAN",
    "DV_INTERVAL<DV_QUANTITY>",
    "DV_INTERVAL<DV_DATE_TIME>",
    "DV_DATE_TIME",
    "DV_TIME",
    "DV_DURATION",
];

/// The classes of a text that may be coded.
const TEXTS: [&str; 2] = ["DV_CODED_TEXT", "DV_TEXT"];

/// English, the language of the template.
fn english() -> CodePhrase {
    CodePhrase {
        terminology_id: TerminologyId {
            value: "ISO_639-1".to_owned(),
        },
        code_string: "en".to_owned(),
        preferred_term: None,
    }
}

/// The interval `lower..upper`.
fn between(lower: i32, upper: i32) -> Intervalofinteger {
    Intervalofinteger {
        lower_included: Some(true),
        upper_included: Some(true),
        lower_unbounded: false,
        upper_unbounded: false,
        lower: Some(lower),
        upper: Some(upper),
    }
}

/// `filler` placed at `path` as often as the slot admits.
fn placed(path: &str, filler: ArchetypeUse) -> SlotFill {
    SlotFill {
        path: path.to_owned(),
        occurrences: None,
        filler,
    }
}

/// A use of the archetype `id`.
fn using(id: &str) -> ArchetypeUse {
    ArchetypeUse::new(ArchetypeId {
        value: id.to_owned(),
    })
}

/// One unconstrained object of each of `classes`.
fn objects(classes: &[&str]) -> Vec<CObject> {
    classes
        .iter()
        .map(|class| {
            CObject::CComplexObject(CComplexObject {
                rm_type_name: (*class).to_owned(),
                occurrences: between(1, 1),
                node_id: String::new(),
                attributes: Vec::new(),
            })
        })
        .collect()
}

/// The `value` of the element at `path` held to `classes`.
///
/// An `ELEMENT` with a null flavour has no value, so the value stays optional.
fn valued(path: &str, classes: &[&str]) -> Narrowing {
    Narrowing::Constrain {
        path: path.to_owned(),
        attribute: CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: "value".to_owned(),
            existence: between(0, 1),
            children: objects(classes),
        }),
    }
}

/// The `value` of the element at `path`, a text in the archetype, coded or not.
///
/// A sender may name a code, which an application then finds as the `defining_code`
/// of a `DV_CODED_TEXT`, a subtype of the archetype's `DV_TEXT`.
fn coded_or_text(path: &str) -> Narrowing {
    Narrowing::Redefine {
        path: format!("{path}/value"),
        objects: objects(&TEXTS),
    }
}

/// One result: its value of any class above, its method and its device.
fn analyte() -> ArchetypeUse {
    let mut analyte = using(ANALYTE);
    analyte.narrowings = vec![
        valued("/items[at0001]", &VALUES),
        valued("/items[at0028]", &TEXTS),
        coded_or_text("/items[at0024]"),
        coded_or_text("/items[at0004]"),
    ];
    let mut device = using(DEVICE);
    device.narrowings = vec![coded_or_text("/items[at0003]")];
    // OBX-18 names the device of one result, so it stands with that result.
    analyte.fills = vec![placed("/items[at0014]", device)];
    analyte
}

/// A specimen: its type, its collection method and its site may be coded.
fn specimen() -> ArchetypeUse {
    let mut specimen = using(SPECIMEN);
    specimen.narrowings = ["at0029", "at0007", "at0087"]
        .iter()
        .map(|code| coded_or_text(&format!("/items[{code}]")))
        .collect();
    specimen
}

/// The test: its specimens, results and documents.
fn result() -> ArchetypeUse {
    let mut result = using(RESULT);
    let items = |slot: &str| format!("/data[at0001]/events[at0002]/data[at0003]/items[{slot}]");
    result.fills = vec![
        placed(&items("at0065"), specimen()),
        placed(&items("at0097"), analyte()),
        placed(&items("at0118"), using(MEDIA_FILE)),
    ];
    result.narrowings = vec![coded_or_text(&items("at0005"))];
    result
}

/// Who wrote the template, what it is for and its licence.
fn description() -> ResourceDescription {
    ResourceDescription {
        original_author: IndexMap::from([("organisation".to_owned(), "Cadasto B.V.".to_owned())]),
        other_contributors: Vec::new(),
        lifecycle_state: "unmanaged".to_owned(),
        resource_package_uri: None,
        other_details: Some(IndexMap::from([(
            "licence".to_owned(),
            "Creative Commons Attribution-ShareAlike 4.0 International, as the archetypes of the \
             openEHR Foundation it is adapted from. \
             https://creativecommons.org/licenses/by-sa/4.0/"
                .to_owned(),
        )])),
        details: vec![ResourceDescriptionItem {
            language: english(),
            purpose: "One report of a laboratory or of a device beside the patient, as an HL7 v2 \
                      message carries it: the test, its results, the specimens and the devices."
                .to_owned(),
            keywords: vec!["laboratory".to_owned(), "result".to_owned()],
            use_: Some(
                "Results of any sender and any test. Units and codes are stored as the sender \
                 wrote them."
                    .to_owned(),
            ),
            misuse: Some("Not for a national laboratory report that has a template.".to_owned()),
            copyright: Some(
                "Cadasto B.V.; the archetypes are copyright of the openEHR Foundation.".to_owned(),
            ),
            original_resource_uri: None,
            other_details: None,
        }],
        parent_resource: None,
    }
}

/// Returns the template's definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut root = using(REPORT);
    root.fills = vec![SlotFill {
        path: "/content".to_owned(),
        occurrences: Some(between(1, 1)),
        filler: result(),
    }];
    TemplateDefinition {
        template_id: TemplateId {
            value: TEMPLATE_ID.to_owned(),
        },
        concept: TEMPLATE_ID.to_owned(),
        language: english(),
        description: Some(description()),
        uid: None,
        root,
    }
}
