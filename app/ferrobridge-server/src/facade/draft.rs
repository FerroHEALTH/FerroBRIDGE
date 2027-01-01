// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a draft leaves the facade when no finished version stands below it, and that an inactive
//! version does not.
//!
//! [`crate::cdr::drafts`] says which version is given. An `incomplete` draft
//! with nothing finished below it goes out only as a type whose R4 `status` has
//! a code for it, and with that code. A statement has `preliminary`: "the
//! content may be incomplete or unverified"
//! (<https://hl7.org/fhir/R4/valueset-composition-status.html>,
//! <https://hl7.org/fhir/R4/valueset-diagnostic-report-status.html>,
//! <https://hl7.org/fhir/R4/valueset-observation-status.html>). A request has
//! `draft`: "created but is not yet complete or ready for action"
//! (<https://hl7.org/fhir/R4/valueset-request-status.html>,
//! <https://hl7.org/fhir/R4/valueset-medicationrequest-status.html>). Any other
//! type has no word for it, so the resource is held back and named, and so is
//! every resource of an `abandoned` draft.
//!
//! An `inactive` version goes out as no type. Its content is "informationally
//! valid" and "no longer valid for use" (openEHR RM development Common,
//! 6.3.1.2). No R4 status of a type given out as clinical content says so, while
//! R5 has `deprecated` for a `Composition`: `entered-in-error` calls it
//! "originally created/issued in error"
//! (<https://hl7.org/fhir/R4/valueset-composition-status.html>). `retired` of a
//! `List` comes near it (<https://hl7.org/fhir/R4/valueset-list-status.html>),
//! and `superseded` names a `DocumentReference` "superseded by another
//! reference" (<https://hl7.org/fhir/R4/valueset-document-reference-status.html>).
//! That it is left out is our own design: no specification maps the openEHR
//! lifecycle state.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::drafts::DraftError;
use crate::cdr::drafts::is_draft;
use crate::facade::handlers::search::keyset_refusal;
use crate::facade::handlers::write;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply::Refusal;
use crate::facade::status;

/// The code of a statement whose content is not finished.
const PRELIMINARY: &str = "preliminary";

/// The code of a request that is not ready for action.
const DRAFT: &str = "draft";

/// The codes that call a statement finished.
const FINISHED: &[&str] = &["final", "amended", "corrected", "appended"];

/// The codes that say of a request that somebody stands behind it, and the one
/// that says that nobody knows.
const ORDERED: &[&str] = &["active", "on-hold", "completed", "unknown"];

/// Each type with a code for a draft, the code, and the codes a draft does not
/// go out with.
const TYPES: [(&str, &str, &[&str]); 6] = [
    ("CarePlan", DRAFT, ORDERED),
    ("Composition", PRELIMINARY, FINISHED),
    ("DiagnosticReport", PRELIMINARY, FINISHED),
    ("MedicationRequest", DRAFT, ORDERED),
    ("Observation", PRELIMINARY, FINISHED),
    ("ServiceRequest", DRAFT, ORDERED),
];

/// Whether a draft can go out as a `resource_type`.
pub(crate) fn has_code(resource_type: &str) -> bool {
    TYPES.iter().any(|(named, _, _)| *named == resource_type)
}

/// Whether a version in `state` goes out as a `resource_type`: a finished one
/// does, and a draft its author is still writing when the type
/// [`has_code`]. An `abandoned` one was given up, so nobody will finish it and
/// such a code would promise that somebody does. The content of an `inactive` one is no longer
/// valid for use.
pub(crate) fn goes_out(resource_type: &str, state: VersionLifecycleState) -> bool {
    match state {
        VersionLifecycleState::Abandoned | VersionLifecycleState::Inactive => false,
        VersionLifecycleState::Incomplete => has_code(resource_type),
        _ => true,
    }
}

/// Writes the code of a draft over a `status` of `body` that calls it
/// finished or ordered.
///
/// A status that says less, such as `registered` or `cancelled`, stays, and so
/// does every type [`has_code`] does not name.
pub(crate) fn mark(body: &mut Object, resource_type: &str) {
    let Some((_, code, replaced)) = TYPES.iter().find(|(named, _, _)| *named == resource_type)
    else {
        return;
    };
    let says_more = body
        .get("status")
        .and_then(Value::as_str)
        .is_none_or(|status| replaced.contains(&status));
    if says_more {
        body.insert(String::from("status"), Value::String(String::from(*code)));
    }
}

/// Returns the refusal of the resource `named`, which only a draft or an inactive version holds,
/// in `state`.
pub(crate) fn unfinished(named: &str, state: VersionLifecycleState) -> Refused {
    let why = if state == VersionLifecycleState::Inactive {
        "is marked as no longer valid for use (openEHR VERSION.lifecycle_state inactive)"
    } else {
        "is a draft its author has not finished (openEHR VERSION.lifecycle_state incomplete or abandoned), and no finished version stands below it"
    };
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::Suppressed)
            .diagnosing(format!("{named} is not given: its composition {why}")),
    )
}

/// What a change of a composition with a draft on top is refused with.
pub(crate) const BEING_WRITTEN: &str = "a draft of this composition is open: its author has not finished the latest version, and this change would complete it. Finish the draft, or store the last finished version again as complete; deleting it takes the whole composition away";

/// What a change of a composition that is marked as no longer valid for use is refused with.
pub(crate) const MARKED_INACTIVE: &str = "this composition is marked as no longer valid for use (openEHR VERSION.lifecycle_state inactive), and this change would store a new complete version, which makes it current again. Store its content as complete first when it holds after all";

/// Lets a deletion of a whole composition through whose latest version is in `state`.
///
/// # Errors
///
/// Returns the refusal of one over a draft, whose author is still writing.
// NOTE: openEHR RM development Common, 6.3.1.2: an inactive item "may be deleted at any time, if it
// is determined to be of no potential future use".
pub(crate) fn withdrawable(state: VersionLifecycleState) -> Result<(), Refused> {
    if is_draft(state) {
        return Err(conflict(BEING_WRITTEN, Cause::BeingWritten));
    }
    Ok(())
}

/// Lets a change through over a composition whose latest version is in `state`.
///
/// # Errors
///
/// Returns the refusal of a change over a draft, which would commit as finished what its author has
/// not finished, and over an inactive version, which would become current without anybody having
/// decided that.
// NOTE: openEHR RM development Common, §Abandoned and Inactive States: an inactive version may be
// reactivated to `complete`; that a change does not do it is our own design.
pub(crate) fn changeable(state: VersionLifecycleState) -> Result<(), Refused> {
    withdrawable(state)?;
    if state == VersionLifecycleState::Inactive {
        return Err(conflict(MARKED_INACTIVE, Cause::MarkedInactive));
    }
    Ok(())
}

/// Returns the refusal of a change for `why`.
fn conflict(why: &'static str, cause: Cause) -> Refused {
    let issue = Issue::error(IssueType::Conflict).diagnosing(why);
    Refused::new(StatusCode::CONFLICT, issue).with_cause(cause)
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
    fn a_request_in_a_draft_is_no_order_yet() {
        for resource_type in ["CarePlan", "MedicationRequest", "ServiceRequest"] {
            assert!(goes_out(resource_type, VersionLifecycleState::Incomplete));
            assert!(!goes_out(resource_type, VersionLifecycleState::Abandoned));
            for status in ["active", "on-hold", "completed", "unknown"] {
                assert_eq!(
                    Some("draft"),
                    marked(resource_type, Some(status)).as_deref(),
                    "{resource_type} {status}"
                );
            }
            assert_eq!(
                Some("entered-in-error"),
                marked(resource_type, Some("entered-in-error")).as_deref()
            );
        }
    }

    #[test]
    fn a_status_that_says_less_than_finished_stays() {
        for status in ["registered", "cancelled", "entered-in-error", "unknown"] {
            assert_eq!(Some(status), marked("Observation", Some(status)).as_deref());
        }
    }

    #[test]
    fn a_draft_that_was_given_up_and_an_inactive_version_go_out_as_nothing() {
        // openEHR RM Common, the version lifecycle: `abandoned` is a draft that
        // "may lose relevance before it is ever completed".
        for resource_type in ["Composition", "DiagnosticReport", "Observation"] {
            assert!(goes_out(resource_type, VersionLifecycleState::Incomplete));
            assert!(!goes_out(resource_type, VersionLifecycleState::Abandoned));
            assert!(!goes_out(resource_type, VersionLifecycleState::Inactive));
        }
        assert!(!goes_out("Condition", VersionLifecycleState::Incomplete));
        assert!(!goes_out("Condition", VersionLifecycleState::Inactive));
        assert!(goes_out("Condition", VersionLifecycleState::Complete));
    }

    #[test]
    fn a_type_with_no_such_code_is_not_touched() {
        for resource_type in ["Condition", "MedicationStatement", "Procedure"] {
            assert!(!has_code(resource_type));
            assert_eq!(
                Some("final"),
                marked(resource_type, Some("final")).as_deref()
            );
        }
    }
}
