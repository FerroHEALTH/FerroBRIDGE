// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A bounded, content-free excerpt of an R4 `OperationOutcome`, carried as
//! the cause of a refusal so a log line or a parked event says why without
//! quoting what was refused.
//!
//! An excerpt keeps at most [`ISSUES`] issues, each with its `severity`, its
//! `code` and its first `expression` (its first `location` when it has no
//! expression), the three elements that say what failed and where
//! (<https://hl7.org/fhir/R4/operationoutcome.html>). It never keeps
//! `details` or `diagnostics`, which are free text that may quote a clinical
//! value, and it withholds an expression that holds a quoted literal, which a
//! FHIRPath `where()` can carry, or that runs past [`EXPRESSION_LIMIT`]. No
//! specification governs the excerpt: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use core::fmt;

use fhir_types::codec::{Json, Path, Value};
use fhir_types::r4::operation_outcome::{OperationOutcome, OperationOutcomeIssue};

/// The most issues one excerpt keeps.
pub const ISSUES: usize = 8;

/// The longest expression an excerpt keeps, in bytes.
pub const EXPRESSION_LIMIT: usize = 256;

/// The longest answer body an excerpt is read from, in bytes.
pub const BODY_LIMIT: usize = 64 * 1024;

/// The issues of an `OperationOutcome`, reduced to what names a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeExcerpt {
    /// The kept issues, in the order the outcome lists them.
    issues: Vec<Excerpted>,
    /// How many issues past [`ISSUES`] the outcome listed.
    more: usize,
}

/// One kept issue.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Excerpted {
    /// `issue.severity`.
    severity: String,
    /// `issue.code`.
    code: String,
    /// Where the issue points, when it names a place.
    place: Place,
}

/// Where an issue points.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// It names none.
    None,
    /// The expression, kept.
    Expression(String),
    /// An expression that holds a quoted literal or runs too long.
    Withheld,
}

impl OutcomeExcerpt {
    /// Returns the excerpt of `body`, the bytes of an answer, or `None` when
    /// they are no R4 `OperationOutcome` with an issue.
    #[must_use]
    pub fn of_body(body: &[u8]) -> Option<Self> {
        // NOTE: no specification governs this: our own design; an answer that is no
        // OperationOutcome is a refusal without one, which the status already reports.
        let document: serde_json::Value = serde_json::from_slice(body).ok()?;
        let Value::Object(object) = Value::from_serde_json(document) else {
            return None;
        };
        if object.get("resourceType").and_then(Value::as_str) != Some("OperationOutcome") {
            return None;
        }
        let outcome =
            OperationOutcome::from_json(&object, &mut Path::lenient("OperationOutcome")).ok()?;
        Self::of(&outcome)
    }

    /// Returns the excerpt of `outcome`, or `None` when it lists no issue.
    #[must_use]
    pub fn of(outcome: &OperationOutcome) -> Option<Self> {
        if outcome.issue.is_empty() {
            return None;
        }
        Some(Self {
            issues: outcome.issue.iter().take(ISSUES).map(excerpted).collect(),
            more: outcome.issue.len().saturating_sub(ISSUES),
        })
    }

    /// Returns the excerpt of the body a refusal's `response` carries, read
    /// up to [`BODY_LIMIT`], or `None` when it carries no `OperationOutcome`.
    pub async fn of_response(response: axum::response::Response) -> Option<Self> {
        // NOTE: no specification governs this: our own design; a body past the limit or
        // one that does not read is a refusal whose excerpt is absent.
        let body = axum::body::to_bytes(response.into_body(), BODY_LIMIT)
            .await
            .ok()?;
        Self::of_body(&body)
    }

    /// Returns the excerpt of the body of `answer`, read up to
    /// [`BODY_LIMIT`], or `None` when it carries no `OperationOutcome`.
    pub async fn of_answer(mut answer: reqwest::Response) -> Option<Self> {
        let mut body = Vec::new();
        // NOTE: no specification governs this: our own design; a body that breaks off or
        // runs past the limit is a refusal whose excerpt is absent.
        while let Some(chunk) = answer.chunk().await.ok()? {
            if body.len().saturating_add(chunk.len()) > BODY_LIMIT {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Self::of_body(&body)
    }
}

/// Returns the kept part of `issue`.
fn excerpted(issue: &OperationOutcomeIssue) -> Excerpted {
    let place = issue
        .expression
        .first()
        .or_else(|| issue.location.first())
        .and_then(|text| text.value.as_deref())
        .map_or(Place::None, |text| {
            let quoted = text.contains(['\'', '"', '`']);
            if quoted || text.len() > EXPRESSION_LIMIT {
                Place::Withheld
            } else {
                Place::Expression(text.to_owned())
            }
        });
    Excerpted {
        severity: issue.severity.value.clone().unwrap_or_default(),
        code: issue.code.value.clone().unwrap_or_default(),
        place,
    }
}

impl fmt::Display for OutcomeExcerpt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the OperationOutcome lists ")?;
        for (position, issue) in self.issues.iter().enumerate() {
            if position > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{} {}", issue.severity, issue.code)?;
            match &issue.place {
                Place::None => {}
                Place::Expression(expression) => write!(f, " at {expression}")?,
                Place::Withheld => f.write_str(" at an expression withheld")?,
            }
        }
        if self.more > 0 {
            write!(f, "; and {} more", self.more)?;
        }
        Ok(())
    }
}

impl std::error::Error for OutcomeExcerpt {}

#[cfg(test)]
mod tests {
    use super::{ISSUES, OutcomeExcerpt};
    use serde_json::json;

    /// Returns the excerpt of `outcome` as JSON.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn excerpt(outcome: &serde_json::Value) -> Option<OutcomeExcerpt> {
        OutcomeExcerpt::of_body(outcome.to_string().as_bytes())
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_issue_keeps_its_severity_code_and_expression_and_drops_its_text() {
        let excerpt = excerpt(&json!({
            "resourceType": "OperationOutcome",
            "issue": [{
                "severity": "error",
                "code": "invalid",
                "details": {"text": "synthetic-detail-text"},
                "diagnostics": "synthetic-diagnostic-text",
                "expression": ["Bundle.entry[0].resource.subject"]
            }]
        }))
        .expect("an excerpt");
        let text = excerpt.to_string();
        assert_eq!(
            "the OperationOutcome lists error invalid at Bundle.entry[0].resource.subject",
            text
        );
        assert!(!text.contains("synthetic-"), "{text}");
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_expression_with_a_quoted_literal_is_withheld() {
        let excerpt = excerpt(&json!({
            "resourceType": "OperationOutcome",
            "issue": [{
                "severity": "error",
                "code": "value",
                "expression": ["Patient.identifier.where(value = 'synthetic-123')"]
            }]
        }))
        .expect("an excerpt");
        assert_eq!(
            "the OperationOutcome lists error value at an expression withheld",
            excerpt.to_string()
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_location_stands_in_for_a_missing_expression() {
        let excerpt = excerpt(&json!({
            "resourceType": "OperationOutcome",
            "issue": [{"severity": "warning", "code": "required", "location": ["Observation.code"]}]
        }))
        .expect("an excerpt");
        assert_eq!(
            "the OperationOutcome lists warning required at Observation.code",
            excerpt.to_string()
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn issues_past_the_bound_are_counted() {
        let issues: Vec<serde_json::Value> = (0..ISSUES + 3)
            .map(|_| json!({"severity": "error", "code": "structure"}))
            .collect();
        let excerpt = excerpt(&json!({"resourceType": "OperationOutcome", "issue": issues}))
            .expect("an excerpt");
        let text = excerpt.to_string();
        assert_eq!(ISSUES, text.matches("error structure").count(), "{text}");
        assert!(text.ends_with("; and 3 more"), "{text}");
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_body_that_is_no_operation_outcome_has_no_excerpt() {
        assert_eq!(None, excerpt(&json!({"resourceType": "Patient"})));
        assert_eq!(None, OutcomeExcerpt::of_body(b"<html>bad gateway</html>"));
        assert_eq!(
            None,
            excerpt(&json!({"resourceType": "OperationOutcome", "issue": []}))
        );
    }
}
