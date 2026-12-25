// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The display of a `DV_TEXT` whose rubric fell back to a coding's code,
//! resolved through the terminology seam going into openEHR.
//!
//! The `DV_TEXT` cell reads its silence on the rubric by `DV_CODED_TEXT.adoc`
//! §`CodeableConcept`, whose code fallback comes with the advice "We recommend
//! to resolve the code display using a terminology server when mapping to
//! openEHR, since the value is mandatory in openEHR", so the text takes the
//! same outcomes as a coded text.

use core::error::Error;
use std::sync::Mutex;

use fhir_types::codec::Value;
use fhir_types::r4::operations::code_system_lookup::CodeSystemLookupRequest;
use fhir_types::r4::operations::code_system_lookup::CodeSystemLookupResponse;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateRequest;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateResponse;
use fhir_types::r4::primitives;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::terminology::Terminology;
use fhirconnect::engine::terminology::TerminologyError;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::to_openehr;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::paths::AqlPath;

use crate::engine::defaults;
use crate::support::compiled;
use crate::support::template;

/// The problem name in the synthetic template, a `DV_TEXT`.
const PROBLEM: &str =
    "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0002]/value";

/// The system of the synthetic code, example.org being reserved for
/// examples (RFC 6761 section 6.5).
const SYSTEM: &str = "http://example.org/fhir/CodeSystem/ferrobridge-problems";

/// One question the stub was asked: the system, the code and the version.
type Asked = (Option<String>, Option<String>, Option<String>);

/// What the stub answers a `$lookup` with.
#[derive(Debug)]
enum Answer {
    /// The server knows the code and names this display.
    Found(&'static str),
    /// The server does not know the code.
    Unknown,
    /// The server failed.
    Failed,
}

/// A terminology server stub that answers every `$lookup` alike and records
/// what it was asked.
#[derive(Debug)]
struct Stub {
    answer: Answer,
    fallback: bool,
    asked: Mutex<Vec<Asked>>,
}

impl Stub {
    /// Creates a stub answering `answer`, with the code fallback chosen or
    /// not.
    fn new(answer: Answer, fallback: bool) -> Self {
        Self {
            answer,
            fallback,
            asked: Mutex::new(Vec::new()),
        }
    }

    /// Returns every system, code and version the stub was asked for.
    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().map_or_default(|asked| asked.clone())
    }
}

/// The failure the stub reports for [`Answer::Failed`].
#[derive(Debug, thiserror::Error)]
#[error("the synthetic terminology server answered 503")]
struct Unavailable;

impl Terminology for Stub {
    fn translate(
        &self,
        _request: &ConceptMapTranslateRequest,
    ) -> Result<ConceptMapTranslateResponse, TerminologyError> {
        Err(TerminologyError::NotConfigured)
    }

    fn lookup(
        &self,
        request: &CodeSystemLookupRequest,
    ) -> Result<Option<CodeSystemLookupResponse>, TerminologyError> {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push((
                request.system.as_ref().and_then(|uri| uri.value.clone()),
                request.code.as_ref().and_then(|code| code.value.clone()),
                request.version.as_ref().and_then(|text| text.value.clone()),
            ));
        }
        match self.answer {
            Answer::Found(display) => Ok(Some(CodeSystemLookupResponse {
                name: primitives::String::from("ferrobridge problems"),
                display: primitives::String::from(display),
                ..CodeSystemLookupResponse::default()
            })),
            Answer::Unknown => Ok(None),
            Answer::Failed => Err(TerminologyError::Upstream {
                source: Box::new(Unavailable),
            }),
        }
    }

    fn display_fallback(&self) -> bool {
        self.fallback
    }
}

/// Returns a `Condition` whose code carries `coding` and no text.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition(coding: &serde_json::Value) -> Value {
    Value::from_serde_json(serde_json::json!({
        "resourceType": "Condition",
        "code": {"coding": [coding]}
    }))
}

/// Returns the undisplayed coding of the synthetic code, at `version` when
/// one is given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn undisplayed(version: Option<&str>) -> serde_json::Value {
    let mut coding = serde_json::json!({"system": SYSTEM, "code": "P-17"});
    if let (Some(version), Some(object)) = (version, coding.as_object_mut()) {
        object.insert(String::from("version"), serde_json::json!(version));
    }
    coding
}

/// Maps `document` into openEHR through the display text fixture over `seams`.
fn mapped(
    document: &Value,
    seams: &Seams<'_>,
) -> Result<Outcome<CanonicalComposition>, EngineError> {
    through("ferrobridge_display_text", document, seams)
}

/// Maps an `Encounter` of the class `coding` over `seams`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn classed(
    coding: &serde_json::Value,
    seams: &Seams<'_>,
) -> Result<Outcome<CanonicalComposition>, EngineError> {
    let encounter = Value::from_serde_json(serde_json::json!({
        "resourceType": "Encounter",
        "class": coding
    }));
    through("ferrobridge_display_coding", &encounter, seams)
}

/// Maps `document` into openEHR through the fixture `context` over `seams`.
fn through(
    context: &str,
    document: &Value,
    seams: &Seams<'_>,
) -> Result<Outcome<CanonicalComposition>, EngineError> {
    let program = compiled(context).map_err(|error| EngineError::NotApplicable {
        context: error.to_string(),
    })?;
    let index = template().map_err(|error| EngineError::NotApplicable {
        context: error.to_string(),
    })?;
    to_openehr(
        &program,
        &SCHEMAS,
        &index,
        document,
        seams,
        &defaults(),
        &CallContext::new(),
    )
}

/// Returns the `DV_TEXT.value` of the problem name a composition holds.
fn problem_value(composition: &CanonicalComposition) -> Result<String, Box<dyn Error>> {
    let index = template()?;
    let node = index.node(&AqlPath::new(PROBLEM))?;
    Ok(index
        .read(composition, node, &[])?
        .and_then(|value| {
            value
                .get("value")
                .and_then(|text| text.as_str().map(String::from))
        })
        .ok_or("the run wrote the problem name")?)
}

/// Returns whether the outcome declares the text's code fallback.
fn fell_back(outcome: &Outcome<CanonicalComposition>) -> bool {
    outcome.warnings().iter().any(|warning| {
        matches!(warning.loss(), Loss::OneWayFallback { field, .. } if field == "DV_TEXT.value")
    })
}

#[test]
fn a_display_the_server_knows_becomes_the_text() -> Result<(), Box<dyn Error>> {
    let stub = Stub::new(Answer::Found("Synthetic problem seventeen"), false);
    let outcome = mapped(
        &condition(&undisplayed(Some("2026"))),
        &Seams::default().with_terminology(&stub),
    )?;
    assert_eq!(
        problem_value(outcome.value())?,
        "Synthetic problem seventeen"
    );
    assert_eq!(
        stub.asked(),
        vec![(
            Some(String::from(SYSTEM)),
            Some(String::from("P-17")),
            Some(String::from("2026"))
        )]
    );
    assert!(!fell_back(&outcome), "a found display is no fallback");
    Ok(())
}

#[test]
fn a_code_the_server_does_not_know_refuses_the_unit_by_default() {
    let stub = Stub::new(Answer::Unknown, false);
    let refused = mapped(
        &condition(&undisplayed(None)),
        &Seams::default().with_terminology(&stub),
    );
    assert!(
        matches!(refused, Err(EngineError::UnknownDisplay { ref code, .. }) if code == "P-17"),
        "{refused:?}"
    );
}

#[test]
fn a_code_the_server_does_not_know_takes_the_code_when_the_fallback_is_chosen()
-> Result<(), Box<dyn Error>> {
    // DV_CODED_TEXT.adoc: "Alternatively the coding.code can be used".
    let stub = Stub::new(Answer::Unknown, true);
    let outcome = mapped(
        &condition(&undisplayed(None)),
        &Seams::default().with_terminology(&stub),
    )?;
    assert_eq!(problem_value(outcome.value())?, "P-17");
    assert!(fell_back(&outcome));
    Ok(())
}

#[test]
fn a_server_that_fails_refuses_the_unit_carrying_its_failure() {
    let stub = Stub::new(Answer::Failed, false);
    let refused = mapped(
        &condition(&undisplayed(None)),
        &Seams::default().with_terminology(&stub),
    );
    assert!(
        matches!(refused, Err(EngineError::DisplayLookup { .. })),
        "{refused:?}"
    );
}

#[test]
fn with_no_server_the_code_stands_as_the_text() -> Result<(), Box<dyn Error>> {
    // DV_CODED_TEXT.adoc: the code "can be used if a term server is not an
    // option".
    let outcome = mapped(&condition(&undisplayed(None)), &Seams::default())?;
    assert_eq!(problem_value(outcome.value())?, "P-17");
    assert!(fell_back(&outcome));
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_concept_that_carries_a_display_or_a_text_asks_the_server_nothing() -> Result<(), Box<dyn Error>>
{
    let stub = Stub::new(Answer::Failed, false);
    let seams = Seams::default().with_terminology(&stub);
    let displayed = mapped(
        &condition(&serde_json::json!({"system": SYSTEM, "code": "P-17", "display": "Shown"})),
        &seams,
    )?;
    assert_eq!(problem_value(displayed.value())?, "Shown");
    let texted = mapped(
        &Value::from_serde_json(serde_json::json!({
            "resourceType": "Condition",
            "code": {"coding": [undisplayed(None)], "text": "Written"}
        })),
        &seams,
    )?;
    assert_eq!(problem_value(texted.value())?, "Written");
    assert_eq!(stub.asked(), Vec::<Asked>::new());
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_coding_takes_its_own_display_and_else_the_servers() -> Result<(), Box<dyn Error>> {
    let stub = Stub::new(Answer::Found("Synthetic class"), false);
    let seams = Seams::default().with_terminology(&stub);
    let displayed = serde_json::json!({"system": SYSTEM, "code": "P-17", "display": "Shown"});
    assert_eq!(
        problem_value(classed(&displayed, &seams)?.value())?,
        "Shown"
    );
    assert_eq!(stub.asked(), Vec::<Asked>::new());
    let outcome = classed(&undisplayed(None), &seams)?;
    assert_eq!(problem_value(outcome.value())?, "Synthetic class");
    assert!(!fell_back(&outcome), "a found display is no fallback");
    assert_eq!(
        stub.asked(),
        vec![(Some(String::from(SYSTEM)), Some(String::from("P-17")), None)]
    );
    Ok(())
}

#[test]
fn a_coding_whose_name_nobody_has_is_refused_by_its_code_and_system() {
    let stub = Stub::new(Answer::Unknown, false);
    let refused = classed(
        &undisplayed(None),
        &Seams::default().with_terminology(&stub),
    );
    assert!(
        matches!(
            refused,
            Err(EngineError::UnknownDisplay { ref code, ref system, .. })
                if code == "P-17" && system == SYSTEM
        ),
        "{refused:?}"
    );
}
