// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `$toopenehr` answers when the composition does not hold everything it was sent.
//!
//! A document is a whole letter, so its sender is told of each thing the composition does not
//! carry, and the reader of the record finds the same in the comment of the composition, both
//! through [`eehrxf::receive::telling::Telling`]. Of any other Bundle the answer names the losses
//! of the run and each entry the record has no place for, such as a coded "No known allergies"
//! (IPS 2.0.1, Empty Sections and Missing Data), and a canonical composition names that entry
//! too. The direct form answers no outcome: a canonical composition names what it lacks, and a
//! flat one has no place for it, so the direct form refuses that one. No specification governs
//! this: our own design.

use std::sync::Arc;

use axum::response::Response;
use eehrxf::receive::openehr::ReceiveMappingError;
use eehrxf::receive::telling::Original;
use eehrxf::receive::telling::Telling;
use fhir_types::codec::EncodeError;
use fhir_types::codec::Json;
use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhirconnect::operations::contract::CompositionPayload;
use fhirconnect::operations::contract::Format;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::contract::ToOpenehrResponse;
use fhirconnect::operations::issues;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::operations::run::Transformed;
use http::StatusCode;

/// The `Bundle.type` of a document.
const DOCUMENT: &str = "document";

/// What one run answered, with the programs it ran over.
#[derive(Debug)]
pub(super) struct Mapped {
    /// The answer of the engine, with what it read and lost.
    pub(super) transformed: Transformed<ToOpenehrResponse>,
    /// The programs and the templates of the run.
    pub(super) programs: Arc<ProgramSet>,
}

/// Why a composition could not name what it leaves out.
#[derive(Debug, thiserror::Error)]
enum Undeclared {
    /// The document does not render as JSON.
    #[error("the document does not render as JSON")]
    Original(#[source] EncodeError),
    /// The JSON of the document cannot be written.
    #[error("the document cannot be written as JSON")]
    Text(#[source] serde_json::Error),
    /// The composition cannot take the declaration.
    #[error("the composition cannot name what it leaves out")]
    Composition(#[source] ReceiveMappingError),
}

impl From<Undeclared> for Box<Response> {
    fn from(error: Undeclared) -> Self {
        let reported = OperationOutcome {
            issue: vec![issues::issue(
                issues::ERROR,
                "exception",
                &ferrohealth_server::run::chain(&error),
            )],
            ..OperationOutcome::default()
        };
        Self::new(super::outcome(StatusCode::INTERNAL_SERVER_ERROR, &reported))
    }
}

impl Mapped {
    /// Returns the answer, whose composition names what it lacks of the Bundle of `request` and
    /// keeps that Bundle, as received by `system`.
    ///
    /// # Errors
    ///
    /// Returns the `500` of a composition that cannot name it.
    pub(super) fn declared(
        self,
        request: &ToOpenehrRequest,
        system: &str,
    ) -> Result<ToOpenehrResponse, Box<Response>> {
        let is_canonical = request.format() == Format::Canonical;
        if is_document(request) {
            let received = received(request)?;
            let telling = self.telling(received.clone(), request.format());
            let composition = self.transformed.response().composition();
            let outcome = telling.outcome().cloned();
            let text = if is_canonical {
                let original = serde_json::to_string(&received).map_err(Undeclared::Text)?;
                let written = telling
                    .written(composition, &original, system)
                    .map_err(Undeclared::Composition)?;
                String::from(written.composition())
            } else {
                String::from(composition)
            };
            return Ok(answered(text, outcome));
        }
        let left_out = self.left_out();
        let response = self.transformed.into_response();
        if left_out.is_empty() || !is_canonical {
            return Ok(response);
        }
        let original = serde_json::to_string(&received(request)?).map_err(Undeclared::Text)?;
        let text = eehrxf::receive::openehr::declared(
            response.composition(),
            &original,
            &left_out,
            system,
        )
        .map_err(Undeclared::Composition)?;
        Ok(answered(text, response.outcome().cloned()))
    }

    /// Returns the composition of `Mapped::declared` alone, the answer of the direct form.
    ///
    /// # Errors
    ///
    /// Returns the `422` of a flat composition that lacks something, which says how to ask for it
    /// instead, and the `500` of `Mapped::declared`.
    pub(super) fn alone(
        self,
        request: &ToOpenehrRequest,
        system: &str,
    ) -> Result<String, Box<Response>> {
        if request.format() != Format::Canonical {
            let lacking = if is_document(request) {
                let telling = self.telling(received(request)?, request.format());
                (!telling.is_whole()).then(|| telling.outcome().cloned())
            } else {
                (!self.left_out().is_empty())
                    .then(|| self.transformed.response().outcome().cloned())
            };
            if let Some(mut outcome) = lacking.flatten() {
                outcome.issue.insert(
                    0,
                    issues::issue(
                        issues::ERROR,
                        "not-supported",
                        "a flat composition has no place to name what it does not carry, and the \
                         direct form answers nothing beside it: ask for format=canonical, or send \
                         the Bundle to $toopenehr, which answers an outcome",
                    ),
                );
                return Err(Box::new(super::outcome(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    &outcome,
                )));
            }
        }
        self.declared(request, system)
            .map(|answer| String::from(answer.composition()))
    }

    /// Returns what the run did not take of the document `received`.
    fn telling(&self, received: Value, format: Format) -> Telling {
        let original = match format {
            Format::Canonical => Original::Kept,
            Format::Flat => Original::Nowhere,
        };
        let template = CompositionPayload::parse(self.transformed.response().composition())
            .ok()
            .and_then(|payload| payload.template_id());
        let index = template.and_then(|template| self.programs.template(&template));
        Telling::of(&self.transformed, received, index, original)
    }

    /// Returns the FHIRPath of each entry the record has no place for.
    fn left_out(&self) -> Vec<String> {
        eehrxf::receive::openehr::left_out(self.transformed.warnings())
    }
}

/// Returns the answer of the composition `text`, with `outcome` beside it.
fn answered(text: String, outcome: Option<OperationOutcome>) -> ToOpenehrResponse {
    let answer = ToOpenehrResponse::new(text);
    match outcome {
        Some(outcome) => answer.with_outcome(outcome),
        None => answer,
    }
}

/// Whether the Bundle of `request` is a document.
fn is_document(request: &ToOpenehrRequest) -> bool {
    request.bundle().r#type.value.as_deref() == Some(DOCUMENT)
}

/// Returns the Bundle of `request` as JSON.
fn received(request: &ToOpenehrRequest) -> Result<Value, Undeclared> {
    Json::to_json(request.bundle())
        .map(Value::Object)
        .map_err(Undeclared::Original)
}
