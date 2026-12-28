// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the laboratory report template holds.
//!
//! One composition is one report of a laboratory: the test, its results, the
//! specimens and the devices. Nothing a bedside device leaves out is required,
//! and no unit and no code is closed, so the results of any sender fit. No
//! specification governs which archetypes a laboratory report uses: our own
//! design, on the published archetypes of the CKM.

use openehr_its::opt14_writer::{ArchetypeUse, Narrowing, SlotFill, TemplateDefinition};

use crate::parts::{
    About, MEDIA_FILE, TEXTS, between, coded_or_text, copied, named, placed, using, valued,
};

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

/// One result: its value of any class above, its method and its device.
///
/// A result has one value, or several that each say so: no condition of a
/// mapping counts, so a reader tells the two apart by the name. A reference
/// range in words has no element of its own in the archetype, so it is a comment
/// with that name and never one of the laboratory's.
fn analyte() -> ArchetypeUse {
    let mut analyte = using(ANALYTE);
    analyte.narrowings = vec![
        copied(
            "/items[at0001]",
            "Analyte result (one of several)",
            None,
            vec![valued("/", &VALUES)],
        ),
        copied(
            "/items[at0003]",
            "Reference range",
            Some(between(0, 1)),
            Vec::new(),
        ),
        Narrowing::Occurrences {
            path: "/items[at0001]".to_owned(),
            occurrences: between(0, 1),
        },
        named("/items[at0003]", "Comment"),
        valued("/items[at0001]", &VALUES),
        named("/items[at0001]", "Analyte result"),
        valued("/items[at0028]", &TEXTS),
        coded_or_text("/items[at0024]"),
        coded_or_text("/items[at0004]"),
    ];
    let mut device = using(DEVICE);
    device.narrowings = vec![coded_or_text("/items[at0003]")];
    // OBX-18 names the device of one result, so it stands with that result.
    // A result can be a file, such as the report as a PDF, and no class of a value holds one.
    analyte.fills = vec![
        placed("/items[at0014]", device),
        placed("/items[at0014]", using(MEDIA_FILE)),
    ];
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

/// Returns the template's definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut root = using(REPORT);
    root.fills = vec![SlotFill {
        path: "/content".to_owned(),
        occurrences: Some(between(1, 1)),
        filler: result(),
    }];
    About {
        id: "ferrobridge_laboratory_report.v1.1.0",
        purpose: "One report of a laboratory or of a device beside the patient, as an HL7 v2 message \
                  carries it: the test, its results, the specimens and the devices.",
        keywords: ["laboratory", "result"],
        use_: "Results of any sender and any test. Units and codes are stored as the sender wrote \
               them.",
        misuse: "Not for a national laboratory report that has a template.",
    }
    .definition(root)
}
