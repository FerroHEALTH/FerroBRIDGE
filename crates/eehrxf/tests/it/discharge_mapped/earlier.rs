// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A discharge report under another version of its template: one with the same major version is
//! mapped as the present one is, one with another is refused by its name (openEHR AM
//! Identification §4.4.2, §4.4.3).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use ferrobridge_testkit::fixtures::FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID;
use fhirconnect::engine::context::CallContext;

use super::{full_report, mapping, of_type, reference, settings};

/// The template without its version.
const TEMPLATE: &str = "openEHR-EHR-COMPOSITION.ferrobridge_discharge_report";

#[test]
fn a_report_of_an_earlier_release_is_mapped_as_the_present_one() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    let present = full_report();
    let under = |version: &str| {
        let id = format!("{TEMPLATE}.{version}");
        let text = present.replace(FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID, &id);
        assert_ne!(present, text, "the report names its template");
        text
    };
    let run = |text: &str| {
        let context = CallContext::new().with_patient(reference("Patient/synthetic-patient"));
        mapping.to_fhir_with(text, &settings(), context)
    };
    let now = run(&present)?;
    let earlier = run(&under("v1.1.0"))?;
    for kind in ["Composition", "Condition", "Procedure", "MedicationRequest"] {
        let expected = of_type(now.bundle(), kind)?;
        assert!(!expected.is_empty(), "{kind}");
        assert_eq!(expected, of_type(earlier.bundle(), kind)?, "{kind}");
    }
    let refused = run(&under("v2.0.0"));
    let refused = refused.err().ok_or("another major version is refused")?;
    let mut said = refused.to_string();
    let mut cause = refused.source();
    while let Some(one) = cause {
        said.push_str(&one.to_string());
        cause = one.source();
    }
    assert!(said.contains(&format!("{TEMPLATE}.v2.0.0")), "{said}");
    Ok(())
}
