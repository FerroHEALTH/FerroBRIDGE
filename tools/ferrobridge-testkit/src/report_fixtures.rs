// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The imaging and medical test report templates, with the archetypes each
//! adds to the library ones of [`crate::fixtures`].
//!
//! The templates are FerroBRIDGE's own and the archetypes are published ones,
//! vendored verbatim with their provenance beside them: both carry
//! constraints, never patient content.

/// One vendored CKM imaging archetype as `(file name, source)`.
macro_rules! ckm_imaging {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/imaging/",
                $file
            )),
        )
    };
}

/// One vendored CKM archetype of the medical test report template as
/// `(file name, source)`.
macro_rules! ckm_test_report {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/test-report/",
                $file
            )),
        )
    };
}

/// FerroBRIDGE's ADL 2 imaging report template.
///
/// A report result `COMPOSITION` holding one
/// `OBSERVATION.imaging_exam_result.v1`, whose imaging service slot holds a
/// `CLUSTER.organisation.v1`, at-coded with the ADL 1.4 codes of
/// `CKM_LIBRARY_ARCHETYPES` and [`CKM_IMAGING_ARCHETYPES`]. A suite builds
/// the ADL 2 operational template from them at test time. The template
/// identifier is [`FERROBRIDGE_IMAGING_TEMPLATE_ID`].
pub const FERROBRIDGE_IMAGING_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_imaging_report.adlt");

/// The template identifier [`FERROBRIDGE_IMAGING_TEMPLATE`] declares.
pub const FERROBRIDGE_IMAGING_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_imaging_report.v1.0.0";

/// The published CKM archetype of [`FERROBRIDGE_IMAGING_TEMPLATE`] beside the
/// report result composition of `CKM_LIBRARY_ARCHETYPES`, as
/// `(file name, ADL 1.4 source)`.
///
/// `scripts/vendor/ckm-imaging.sh` fetches it at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const CKM_IMAGING_ARCHETYPES: [(&str, &str); 1] = [ckm_imaging!(
    "openEHR-EHR-OBSERVATION.imaging_exam_result.v1.adl"
)];

/// FerroBRIDGE's ADL 2 medical test report template.
///
/// A report result `COMPOSITION` holding an `OBSERVATION.spirometry_result.v2`
/// or an `OBSERVATION.ecg_result.v1`, at-coded with the ADL 1.4 codes of
/// `CKM_LIBRARY_ARCHETYPES` and [`CKM_TEST_REPORT_ARCHETYPES`]. A suite
/// builds the ADL 2 operational template from them at test time. The template
/// identifier is [`FERROBRIDGE_TEST_REPORT_TEMPLATE_ID`].
pub const FERROBRIDGE_TEST_REPORT_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_test_report.adlt");

/// The template identifier [`FERROBRIDGE_TEST_REPORT_TEMPLATE`] declares.
pub const FERROBRIDGE_TEST_REPORT_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_test_report.v1.0.0";

/// The published CKM archetypes of [`FERROBRIDGE_TEST_REPORT_TEMPLATE`] beside
/// the report result composition of `CKM_LIBRARY_ARCHETYPES`, as
/// `(file name, ADL 1.4 source)`.
///
/// `scripts/vendor/ckm-test-report.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence.
pub const CKM_TEST_REPORT_ARCHETYPES: [(&str, &str); 2] = [
    ckm_test_report!("openEHR-EHR-OBSERVATION.ecg_result.v1.adl"),
    ckm_test_report!("openEHR-EHR-OBSERVATION.spirometry_result.v2.adl"),
];
