// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The functions that quote a status of the record in a note.

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;
use fhirconnect::engine::traverse::functions::Ports;

use super::element;
use super::holding;

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_status_in_words_is_quoted_with_the_name_of_what_it_says() -> Result<(), Box<dyn Error>> {
    for (code, quote) in [
        (
            "quotedClinicalStatus",
            "clinicalStatus in the record: Refuted",
        ),
        (
            "quotedVerificationStatus",
            "verificationStatus in the record: Refuted",
        ),
        (
            "quotedDiagnosticCertainty",
            "diagnostic certainty in the record: Refuted",
        ),
        (
            "quotedDiagnosticStatus",
            "diagnostic status in the record: Refuted",
        ),
        (
            "quotedCurrentOrPast",
            "current or past in the record: Refuted",
        ),
        (
            "quotedActiveOrInactive",
            "active or inactive in the record: Refuted",
        ),
        (
            "quotedResolutionPhase",
            "resolution phase in the record: Refuted",
        ),
        (
            "quotedRemissionStatus",
            "remission status in the record: Refuted",
        ),
        ("quotedEpisodicity", "episodicity in the record: Refuted"),
        ("quotedOccurrence", "occurrence in the record: Refuted"),
    ] {
        let words = serde_json::json!({ "_type": "DV_TEXT", "value": "Refuted" });
        let told = Library.to_fhir(code, &holding("", "DV_TEXT", words))?;
        assert_eq!(told, Some(element(serde_json::json!([quote]))), "{code}");
        assert_eq!(None, Library.to_fhir(code, &Ports::new())?, "{code}");
        assert!(
            Library
                .to_openehr(code, &element(serde_json::json!([quote])))?
                .is_empty(),
            "{code}"
        );
    }
    Ok(())
}
