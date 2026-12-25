// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a draft leaves the facade when no finished version stands below it.
//!
//! [`crate::cdr::drafts`] says which version is given. An `incomplete` draft
//! with nothing finished below it goes out only as a type whose R4 `status` has the code
//! `preliminary`, and with that code: "the content may be incomplete or
//! unverified" (<https://hl7.org/fhir/R4/valueset-composition-status.html>,
//! <https://hl7.org/fhir/R4/valueset-diagnostic-report-status.html>,
//! <https://hl7.org/fhir/R4/valueset-observation-status.html>). Any other type
//! has no word for it, so the resource is held back and named, and so is
//! every resource of an `abandoned` draft. No
//! specification maps the openEHR lifecycle state: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::drafts::DraftError;
use crate::facade::handlers::search::keyset_refusal;
use crate::facade::handlers::write;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply::Refusal;
use crate::facade::status;

/// The types whose `status` has the code [`PRELIMINARY`].
const TYPES: [&str; 3] = ["Composition", "DiagnosticReport", "Observation"];

/// The code of a resource whose content is not finished.
const PRELIMINARY: &str = "preliminary";

/// The codes that call a resource finished, in the three value sets.
const FINISHED: [&str; 4] = ["final", "amended", "corrected", "appended"];

/// Whether a draft can go out as a `resource_type`.
pub(crate) fn has_code(resource_type: &str) -> bool {
    TYPES.contains(&resource_type)
}

/// Whether a version in `state` goes out as a `resource_type`: a finished one
/// does, and a draft its author is still writing when the type
/// [`has_code`]. An `abandoned` one was given up, so nobody will finish it and
/// `preliminary` would promise that somebody does.
pub(crate) fn goes_out(resource_type: &str, state: VersionLifecycleState) -> bool {
    match state {
        VersionLifecycleState::Abandoned => false,
        VersionLifecycleState::Incomplete => has_code(resource_type),
        _ => true,
    }
}

/// Writes `preliminary` over a `status` of `body` that calls it finished.
///
/// A status that says less, such as `registered` or `cancelled`, stays, and so
/// does every type [`has_code`] does not name.
pub(crate) fn mark(body: &mut Object, resource_type: &str) {
    if !has_code(resource_type) {
        return;
    }
    let finished = body
        .get("status")
        .and_then(Value::as_str)
        .is_none_or(|code| FINISHED.contains(&code));
    if finished {
        body.insert(
            String::from("status"),
            Value::String(String::from(PRELIMINARY)),
        );
    }
}

/// Returns the refusal of the resource `named`, which only a draft holds.
pub(crate) fn unfinished(named: &str) -> Refused {
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::Suppressed).diagnosing(format!(
            "{named} is not given: its composition is a draft its author has not finished (openEHR VERSION.lifecycle_state incomplete or abandoned), and no finished version stands below it"
        )),
    )
}

/// What a change of a composition with a draft on top is refused with.
pub(crate) const BEING_WRITTEN: &str = "a draft of this composition is open: its author has not finished the latest version, and this change would complete it. Finish the draft, or store the last finished version again as complete; deleting it takes the whole composition away";

/// Returns the refusal of a change over a draft: it would commit as finished
/// what its author has not finished.
pub(crate) fn being_written() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(BEING_WRITTEN),
    )
    .with_cause(Cause::BeingWritten)
}

/// Returns the refusal a version that could not be read renders as.
pub(crate) fn refusal(error: DraftError) -> Refusal {
    match error {
        DraftError::Cdr(ref error) => write::refuse(&status::of_client_error(error)),
        DraftError::Query(error) => keyset_refusal(*error),
        unreadable => write::refuse(&status::Answer::new(
            status::UPSTREAM,
            ferrohealth_server::run::chain(&unreadable),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{goes_out, has_code, mark};
    use fhir_types::codec::{Object, Value};
    use openehr_term::codes::VersionLifecycleState;

    fn marked(resource_type: &str, status: Option<&str>) -> Option<String> {
        let mut body: Object = status
            .map(|code| (String::from("status"), Value::String(code.to_owned())))
            .into_iter()
            .collect();
        mark(&mut body, resource_type);
        body.get("status")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    #[test]
    fn a_finished_status_of_a_draft_becomes_preliminary() {
        for (resource_type, status) in [
            ("Composition", "final"),
            ("Composition", "amended"),
            ("DiagnosticReport", "final"),
            ("DiagnosticReport", "corrected"),
            ("DiagnosticReport", "appended"),
            ("Observation", "final"),
        ] {
            assert_eq!(
                Some("preliminary"),
                marked(resource_type, Some(status)).as_deref(),
                "{resource_type} {status}"
            );
        }
        assert_eq!(Some("preliminary"), marked("Observation", None).as_deref());
    }

    #[test]
    fn a_status_that_says_less_than_finished_stays() {
        for status in ["registered", "cancelled", "entered-in-error", "unknown"] {
            assert_eq!(Some(status), marked("Observation", Some(status)).as_deref());
        }
    }

    #[test]
    fn a_draft_that_was_given_up_goes_out_as_nothing() {
        // openEHR RM Common, the version lifecycle: `abandoned` is a draft that
        // "may lose relevance before it is ever completed".
        for resource_type in ["Composition", "DiagnosticReport", "Observation"] {
            assert!(goes_out(resource_type, VersionLifecycleState::Incomplete));
            assert!(!goes_out(resource_type, VersionLifecycleState::Abandoned));
            assert!(goes_out(resource_type, VersionLifecycleState::Inactive));
        }
        assert!(!goes_out("Condition", VersionLifecycleState::Incomplete));
        assert!(goes_out("Condition", VersionLifecycleState::Complete));
    }

    #[test]
    fn a_type_with_no_such_code_is_not_touched() {
        for resource_type in ["Condition", "MedicationRequest", "Procedure"] {
            assert!(!has_code(resource_type));
            assert_eq!(
                Some("final"),
                marked(resource_type, Some("final")).as_deref()
            );
        }
    }
}
