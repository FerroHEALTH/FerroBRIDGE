// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person whose record holds a date of death and says that they have not died,
//! and what each answer says of it.
//!
//! Neither is given, since nothing says which one holds. The person is not given
//! without `deceased[x]` either: R4 has it a modifier, and says that most systems
//! read its absence as alive
//! (<https://hl7.org/fhir/R4/patient-definitions.html#Patient.deceased_x_>). A
//! read answers that, a search and a history name the one person or version and
//! give the others. The words give no date. No specification says what such an
//! answer holds: our own design.

use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use http::StatusCode;

use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// Whether `error` ended the run because the death contradicts itself.
pub(super) fn is_unclear(error: &EngineError) -> bool {
    matches!(
        *error,
        EngineError::MappingCode { ref source, .. }
            if matches!(**source, MappingCodeError::DeathUnclear { .. })
    )
}

/// Returns the refusal of the resource `address` names: a `422`, since the
/// server works and the record holds the person, so a `500` and a `404` would
/// both say something else.
pub(super) fn refusal(address: &str) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        said(Issue::error(IssueType::Processing), address, "is not given"),
    )
    .with_cause(Cause::DeathUnclear)
}

/// Returns the issue a search names the person `address` by.
pub(crate) fn left_out(address: &str) -> Issue {
    said(
        Issue::warning(IssueType::Processing),
        address,
        "matches and is not given",
    )
}

/// Returns `issue` saying that the person at `address` is `left` and why.
fn said(issue: Issue, address: &str, left: &str) -> Issue {
    issue
        .diagnosing(format!(
            "{address} {left}: the record holds a date of death and says that the person has not died. Read and correct the record in the CDR"
        ))
        .at(address)
}
