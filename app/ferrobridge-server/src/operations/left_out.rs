// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `$toopenehr` answers when the record has no place for an entry of the
//! document.
//!
//! The IPS guide asks for a coded entry that says "No known allergies" in the
//! summary of a patient without any (2.0.1, Empty Sections and Missing Data),
//! and an archetype of a risk that is there cannot hold it. The rest of the
//! document is mapped, the outcome names the entry, and a canonical composition
//! names it as well beside the original document, since the direct form answers
//! no outcome. A flat composition has no place for either, so the direct form
//! refuses it. No specification governs this: our own design.

use axum::response::Response;
use fhir_types::codec::EncodeError;
use fhir_types::codec::Json;
use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhirconnect::operations::contract::Format;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::contract::ToOpenehrResponse;
use fhirconnect::operations::issues;
use http::StatusCode;

/// What one run answered, with the entries it left out.
#[derive(Debug)]
pub(super) struct Mapped {
    /// The composition, with the outcome beside it.
    pub(super) response: ToOpenehrResponse,
    /// The FHIRPath of each entry left out.
    pub(super) left_out: Vec<String>,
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
    #[error("the composition cannot name the entries it leaves out")]
    Composition(#[source] eehrxf::receive::openehr::ReceiveMappingError),
}

impl Mapped {
    /// Returns the answer, whose composition names each entry left out of the
    /// document of `request` and keeps that document, as received by `system`.
    ///
    /// # Errors
    ///
    /// Returns the `500` of a composition that cannot name them.
    pub(super) fn declared(
        self,
        request: &ToOpenehrRequest,
        system: &str,
    ) -> Result<ToOpenehrResponse, Box<Response>> {
        if self.left_out.is_empty() || request.format() != Format::Canonical {
            return Ok(self.response);
        }
        let text = self.composition(request, system).map_err(|error| {
            let reported = OperationOutcome {
                issue: vec![issues::issue(
                    issues::ERROR,
                    "exception",
                    &ferrohealth_server::run::chain(&error),
                )],
                ..OperationOutcome::default()
            };
            Box::new(super::outcome(StatusCode::INTERNAL_SERVER_ERROR, &reported))
        })?;
        let answer = ToOpenehrResponse::new(text);
        Ok(match self.response.outcome() {
            Some(outcome) => answer.with_outcome(outcome.clone()),
            None => answer,
        })
    }

    /// Returns the composition of [`Mapped::declared`] alone, the answer of the
    /// direct form.
    ///
    /// # Errors
    ///
    /// Returns the `422` of a flat composition that leaves an entry out, and the
    /// `500` of [`Mapped::declared`].
    pub(super) fn alone(
        self,
        request: &ToOpenehrRequest,
        system: &str,
    ) -> Result<String, Box<Response>> {
        if !self.left_out.is_empty()
            && request.format() != Format::Canonical
            && let Some(outcome) = self.response.outcome()
        {
            return Err(Box::new(super::outcome(
                StatusCode::UNPROCESSABLE_ENTITY,
                outcome,
            )));
        }
        self.declared(request, system)
            .map(|answer| String::from(answer.composition()))
    }

    /// Returns the canonical composition with the declaration.
    fn composition(&self, request: &ToOpenehrRequest, system: &str) -> Result<String, Undeclared> {
        let document = Json::to_json(request.bundle()).map_err(Undeclared::Original)?;
        let original = serde_json::to_string(&Value::Object(document)).map_err(Undeclared::Text)?;
        eehrxf::receive::openehr::declared(
            self.response.composition(),
            &original,
            &self.left_out,
            system,
        )
        .map_err(Undeclared::Composition)
    }
}
