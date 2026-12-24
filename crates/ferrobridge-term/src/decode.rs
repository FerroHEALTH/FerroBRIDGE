// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Turning one answer into one outcome, for a single call and for a batch
//! entry alike.
//!
//! A successful operation answers "a `Parameters` resource"; a failed one
//! answers "an `OperationOutcome` resource with error details" under a `4xx`
//! or `5xx` (<https://hl7.org/fhir/R4/operations.html>). Which refusal means
//! "this code is not known" is the one decision no FHIR clause fixes, and
//! [`is_not_found`] states it.

use crate::config::WireVersion;
use crate::error::{Error, UpstreamError};
use crate::outcome::{
    BatchOutcome, ExpandOutcome, LookupOutcome, SubsumesOutcome, TranslateOutcome, ValidateOutcome,
};
use crate::request::Request;
use http::StatusCode;
use url::Url;

/// The `tx-issue-type` codes that say the server does not know the concept.
///
/// No specification governs this mapping: our own design. The FHIR operations
/// framework fixes neither the status nor the issue code a terminology server
/// uses for a code it cannot find, so the client reads the machine-readable
/// classification the terminology ecosystem defines
/// (<https://build.fhir.org/ig/FHIR/fhir-tools-ig/CodeSystem-tx-issue-type.html>)
/// and falls back to a bare `404`.
/// What the server answered, read whole.
pub(crate) struct Answer {
    /// The URL that was called.
    pub(crate) url: Url,
    /// The status the server answered with.
    pub(crate) status: StatusCode,
    /// The response body, as received.
    pub(crate) body: String,
    /// How long the server says the answer stays fresh.
    #[cfg_attr(
        not(feature = "client"),
        expect(dead_code, reason = "only the client reads an answer's freshness")
    )]
    pub(crate) freshness: crate::freshness::Freshness,
}

impl Answer {
    /// Returns the answer a caller read itself, `status` and `body` from
    /// `url`, which carries no freshness.
    pub(crate) fn unfresh(url: &Url, status: StatusCode, body: &str) -> Self {
        Self {
            url: url.clone(),
            status,
            body: body.to_owned(),
            freshness: crate::freshness::Freshness::not_storable(),
        }
    }
}

const NOT_FOUND_TX_ISSUES: [&str; 2] = ["not-found", "invalid-code"];

/// Returns the `CodeSystem/$lookup` outcome `answer` carries.
pub(crate) fn lookup(version: WireVersion, answer: &Answer) -> Result<LookupOutcome, Error> {
    if answer.status.is_success() {
        return crate::wire::lookup_found(version, &answer.body)
            .map_err(|source| body(crate::LOOKUP, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    if is_not_found(&upstream) {
        return Ok(LookupOutcome::NotFound {
            outcome: Box::new(upstream),
        });
    }
    Err(refusal(crate::LOOKUP, answer, upstream))
}

/// Returns the `ConceptMap/$translate` outcome `answer` carries.
///
/// A refusal is an error rather than a missing translation: passing a source
/// code through under a target system, or writing nothing where the server
/// could not answer, would both assert something the concept map never said.
pub(crate) fn translate(version: WireVersion, answer: &Answer) -> Result<TranslateOutcome, Error> {
    if answer.status.is_success() {
        return crate::wire::translate(version, &answer.body)
            .map_err(|source| body(crate::TRANSLATE, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(crate::TRANSLATE, answer, upstream))
}

/// Returns the `ValueSet/$validate-code` outcome `answer` carries.
pub(crate) fn validate_code(
    version: WireVersion,
    answer: &Answer,
) -> Result<ValidateOutcome, Error> {
    if answer.status.is_success() {
        return crate::wire::validate_code(version, &answer.body)
            .map_err(|source| body(crate::VALIDATE_CODE, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(crate::VALIDATE_CODE, answer, upstream))
}

/// Returns the `CodeSystem/$validate-code` outcome `answer` carries.
pub(crate) fn code_system_validate_code(
    version: WireVersion,
    answer: &Answer,
) -> Result<ValidateOutcome, Error> {
    let operation = crate::CODE_SYSTEM_VALIDATE_CODE;
    if answer.status.is_success() {
        return crate::wire::code_system_validate_code(version, &answer.body)
            .ok_or(Error::UnsupportedOperation {
                operation,
                wire_version: version,
            })?
            .map_err(|source| body(operation, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(operation, answer, upstream))
}

/// Returns the `ValueSet/$expand` outcome `answer` carries.
///
/// A value set the server does not know is [`ExpandOutcome::NotFound`]; an
/// expansion the server could not make, `too-costly` among them, is a
/// refusal, never an empty expansion.
pub(crate) fn expand(version: WireVersion, answer: &Answer) -> Result<ExpandOutcome, Error> {
    if answer.status.is_success() {
        return crate::wire::expanded(version, &answer.body)
            .map_err(|source| body(crate::EXPAND, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    if is_unknown_value_set(&upstream) {
        return Ok(ExpandOutcome::NotFound {
            outcome: Box::new(upstream),
        });
    }
    Err(refusal(crate::EXPAND, answer, upstream))
}

/// Returns the `CodeSystem/$subsumes` outcome `answer` carries.
///
/// "If the server is unable to determine the relationship between the
/// codes/Codings, then it returns an error response with an
/// `OperationOutcome`" (`OperationDefinition-CodeSystem-subsumes`, R4), so
/// every refusal is an error.
pub(crate) fn subsumes(version: WireVersion, answer: &Answer) -> Result<SubsumesOutcome, Error> {
    if answer.status.is_success() {
        return crate::wire::subsumes(version, &answer.body)
            .map_err(|source| body(crate::SUBSUMES, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(crate::SUBSUMES, answer, upstream))
}

/// Returns the `Bundle.total` of the `CodeSystem` count search `answer`
/// carries.
#[cfg(feature = "client")]
pub(crate) fn search_total(version: WireVersion, answer: &Answer) -> Result<u32, Error> {
    if answer.status == StatusCode::OK {
        return crate::wire::search_total(version, &answer.body)
            .map_err(|source| body(crate::CODE_SYSTEM_SEARCH, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(crate::CODE_SYSTEM_SEARCH, answer, upstream))
}

/// Returns the systems of the `NamingSystem` search `answer` carries, asked as
/// `operation` for `kind` and the unique id `value`.
#[cfg(feature = "client")]
pub(crate) fn systems(
    version: WireVersion,
    answer: &Answer,
    (operation, kind): (&'static str, &str),
    value: &str,
) -> Result<Vec<String>, Error> {
    if answer.status == StatusCode::OK {
        return crate::wire::systems(version, &answer.body, kind, value)
            .map_err(|source| body(operation, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(operation, answer, upstream))
}

/// Returns the page of value sets the `ValueSet` search `answer` carries.
#[cfg(feature = "client")]
pub(crate) fn value_set_page(
    version: WireVersion,
    answer: &Answer,
) -> Result<crate::outcome::ValueSetPage, Error> {
    if answer.status == StatusCode::OK {
        return crate::wire::value_set_page(version, &answer.body, &answer.url)
            .map_err(|source| body(crate::VALUE_SET_SEARCH, answer, source));
    }
    let upstream = UpstreamError::new(version, answer.status, answer.body.clone());
    Err(refusal(crate::VALUE_SET_SEARCH, answer, upstream))
}

/// Returns the outcome one batch entry carries, in the shape of its request.
pub(crate) fn batch_entry(
    version: WireVersion,
    request: &Request,
    answer: &Answer,
) -> Result<BatchOutcome, Error> {
    match request {
        Request::Lookup { .. } => lookup(version, answer).map(BatchOutcome::Lookup),
        Request::Translate(_) => translate(version, answer).map(BatchOutcome::Translate),
        Request::ValidateCode(_) => validate_code(version, answer).map(BatchOutcome::ValidateCode),
        Request::CodeSystemValidateCode(_) => {
            code_system_validate_code(version, answer).map(BatchOutcome::CodeSystemValidateCode)
        }
        Request::Expand(_) => expand(version, answer).map(BatchOutcome::Expand),
        Request::Subsumes(_) => subsumes(version, answer).map(BatchOutcome::Subsumes),
    }
}

/// Returns whether `upstream` says the concept is not known.
fn is_not_found(upstream: &UpstreamError) -> bool {
    if NOT_FOUND_TX_ISSUES
        .iter()
        .any(|code| upstream.has_tx_issue(code))
    {
        return true;
    }
    upstream.status() == StatusCode::NOT_FOUND && upstream.outcome().is_none()
}

/// Returns whether `upstream` says the value set is not known.
///
/// No specification governs this mapping: our own design, as for
/// [`is_not_found`], read from the `tx-issue-type` code `not-found` alone,
/// since `invalid-code` names a code and not a value set, and from a bare
/// `404`.
fn is_unknown_value_set(upstream: &UpstreamError) -> bool {
    upstream.has_tx_issue("not-found")
        || (upstream.status() == StatusCode::NOT_FOUND && upstream.outcome().is_none())
}

/// Returns the error for a refusal the operation cannot read as an outcome.
fn refusal(operation: &'static str, answer: &Answer, upstream: UpstreamError) -> Error {
    let url = answer.url.clone();
    let upstream = Box::new(upstream);
    if answer.status == StatusCode::UNAUTHORIZED {
        return Error::Unauthorized {
            url,
            challenge: None,
            upstream,
        };
    }
    if answer.status.is_server_error() {
        return Error::ServerFailure { url, upstream };
    }
    Error::Refused {
        operation,
        url,
        upstream,
    }
}

/// Returns the error for a body the operation cannot decode.
fn body(operation: &'static str, answer: &Answer, source: crate::error::BodyError) -> Error {
    Error::Body {
        operation,
        url: answer.url.clone(),
        source: Box::new(source),
    }
}
