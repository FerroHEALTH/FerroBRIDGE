// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The integration tests of `eehrxf`, one binary with a module per subject.
//!
//! The modules carry `#[cfg(test)]`, which an integration test always has, so
//! the test-scoped relaxations of `clippy.toml` reach their helpers too.

#[cfg(test)]
mod boundary;
#[cfg(test)]
mod category;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod claimed;
#[cfg(test)]
#[cfg(any(
    all(feature = "openehr", feature = "discharge"),
    all(
        feature = "openehr",
        feature = "prescription",
        feature = "dispensation"
    )
))]
mod conforms;
#[cfg(test)]
#[cfg(feature = "patient-summary")]
mod crosswalk;
#[cfg(test)]
mod dataset;
#[cfg(test)]
#[cfg(feature = "discharge")]
mod discharge;
#[cfg(test)]
#[cfg(all(feature = "discharge", feature = "fhir-r4"))]
mod discharge_document;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "discharge"))]
mod discharge_mapped;
#[cfg(test)]
#[cfg(all(
    feature = "fhir-r4",
    feature = "patient-summary",
    feature = "laboratory",
    feature = "discharge",
    feature = "imaging"
))]
mod displays;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod document;
#[cfg(test)]
#[cfg(all(feature = "fhir-r4", feature = "patient-summary"))]
mod document_category;
#[cfg(test)]
mod draft;
#[cfg(test)]
#[cfg(all(
    feature = "fhir-r4",
    feature = "patient-summary",
    feature = "prescription",
    feature = "dispensation",
    feature = "imaging",
    feature = "laboratory",
    feature = "discharge"
))]
mod draft_corpus;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod empty_reason;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_devices;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_dose_steps;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_mapped;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_medicine;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_orders;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_procedures;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_sections;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod eps_several;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    feature = "patient-summary",
    feature = "vaccination"
))]
mod euvac;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod gathered;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "laboratory"))]
mod hl7v2;
#[cfg(test)]
#[cfg(feature = "imaging")]
mod imaging;
#[cfg(test)]
#[cfg(all(feature = "imaging", feature = "fhir-r4"))]
mod imaging_document;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "imaging"))]
mod imaging_mapped;
#[cfg(test)]
#[cfg(all(feature = "imaging", feature = "fhir-r4"))]
mod imaging_received;
#[cfg(test)]
#[cfg(all(feature = "laboratory", feature = "fhir-r4"))]
mod lab_document;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "laboratory"))]
mod lab_mapped;
#[cfg(test)]
#[cfg(feature = "laboratory")]
mod laboratory;
#[cfg(test)]
#[cfg(all(feature = "imaging", feature = "fhir-r4"))]
mod manifest;
#[cfg(test)]
#[cfg(feature = "openehr")]
mod mapping;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    any(
        feature = "prescription",
        feature = "dispensation",
        feature = "laboratory",
        feature = "patient-summary",
        feature = "discharge"
    )
))]
mod mappings;
#[cfg(test)]
#[cfg(any(feature = "prescription", feature = "dispensation"))]
mod medication;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    any(feature = "laboratory", feature = "imaging", feature = "discharge")
))]
mod metadata;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "discharge"))]
mod myhealtheu_discharge;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    feature = "fhir-r4",
    feature = "patient-summary",
    feature = "discharge",
    feature = "laboratory",
    feature = "imaging"
))]
mod official;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod own;
#[cfg(test)]
#[cfg(feature = "fhir-r4")]
mod own_definitions;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    any(feature = "patient-summary", feature = "discharge")
))]
mod problem_status;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    any(feature = "patient-summary", feature = "discharge")
))]
mod procedure_steps;
#[cfg(test)]
mod profile;
#[cfg(test)]
mod property;
#[cfg(test)]
#[cfg(feature = "fhir-r4")]
mod receive;
#[cfg(test)]
mod refusals;
#[cfg(test)]
#[cfg(all(
    feature = "fhir-r4",
    any(
        feature = "patient-summary",
        feature = "laboratory",
        feature = "imaging",
        feature = "discharge"
    )
))]
mod representation;
#[cfg(test)]
mod support;
#[cfg(test)]
#[cfg(feature = "fhir-r4")]
mod terminology;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "laboratory"))]
mod test_report;
#[cfg(test)]
#[cfg(all(feature = "openehr", feature = "patient-summary"))]
mod transformation;
#[cfg(test)]
#[cfg(all(
    feature = "openehr",
    any(feature = "discharge", feature = "patient-summary")
))]
mod triple_order;
