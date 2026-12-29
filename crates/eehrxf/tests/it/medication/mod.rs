// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The electronic prescription and dispensation: their crosswalks to the
//! HL7 Europe MPD profiles, and the datasets read from and written as MPD
//! resources, over synthetic content in the `urn:oid:2.999` example arc.

mod crosswalk;
#[cfg(all(feature = "fhir-r4", feature = "dispensation"))]
mod dispensation;
#[cfg(all(feature = "fhir-r4", feature = "prescription"))]
mod extension;
#[cfg(feature = "fhir-r4")]
mod fixtures;
#[cfg(all(
    feature = "openehr",
    feature = "prescription",
    feature = "dispensation"
))]
mod grouped;
#[cfg(all(
    feature = "openehr",
    feature = "prescription",
    feature = "dispensation"
))]
mod mapped;
// It reads the published examples as the list of the documents does, which holds every category.
#[cfg(all(
    feature = "openehr",
    feature = "fhir-r4",
    feature = "patient-summary",
    feature = "discharge",
    feature = "laboratory",
    feature = "imaging",
    feature = "prescription",
    feature = "dispensation"
))]
mod official;
#[cfg(all(feature = "fhir-r4", feature = "prescription"))]
mod prescription;
#[cfg(all(
    feature = "openehr",
    feature = "prescription",
    feature = "dispensation"
))]
mod several;
#[cfg(all(
    feature = "openehr",
    feature = "prescription",
    feature = "dispensation"
))]
mod substitution;
