// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry of the record that holds several values where the resource takes
//! one, and what a search and a read say of it.
//!
//! The engine refuses such an entry, since no value may win unseen
//! ([`EngineError::SeveralForResource`]). One such entry must not take the
//! others of a search with it, so a search gives the others and names this one
//! in "an `OperationOutcome` that provides additional information about the
//! processing of a search" (R4 valueset-search-entry-mode, `outcome`). A read of
//! it answers the same words. They name the composition and the path, and no
//! value. No specification says what such an answer holds: our own design.

use fhirconnect::engine::traverse::error::EngineError;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use crate::facade::engine::entry::Entry;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::identity::FhirResourceId;

/// Returns `refused`, the refusal of the run that `error` ended, as one a
/// search passes over when `error` says that the entry holds several values.
///
/// It then stands at the path of the values, which is the template's own.
pub(crate) fn marked(refused: Refused, error: &EngineError) -> Refused {
    match error {
        EngineError::SeveralForResource { node, .. } => {
            refused.with_cause(Cause::SeveralValues).at(node)
        }
        _ => refused,
    }
}

/// An entry that is not given as the resource it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotGiven {
    /// The resource, as the wire names it.
    resource: String,
    /// The composition version.
    composition: String,
    /// The path of the entry in the composition.
    entry: String,
    /// The path of the values, where they are below the entry.
    values: Option<String>,
}

impl NotGiven {
    /// Returns the entry `entry` of the composition `version` that was refused
    /// as `resource_type/id`, or `refused` itself when it was refused for
    /// anything but several values.
    ///
    /// # Errors
    ///
    /// Returns `refused` when it says nothing of the entry, as one of a server
    /// that did not answer.
    pub(crate) fn of(
        refused: Refused,
        (resource_type, id): (&str, &FhirResourceId),
        version: &ObjectVersionId,
        entry: &Entry,
    ) -> Result<Self, Refused> {
        if refused.cause() != Some(Cause::SeveralValues) {
            return Err(refused);
        }
        let values = refused.issues().iter().flat_map(Issue::locations).next();
        Ok(Self {
            resource: format!("{resource_type}/{}", id.as_str()),
            composition: version.value().to_owned(),
            entry: entry.path().to_owned(),
            values: values.cloned(),
        })
    }

    /// Returns what is said of it, `issue` naming how much it weighs.
    fn said(&self, issue: Issue) -> Issue {
        let values = self
            .values
            .as_ref()
            .map_or_default(|path| format!(" at {path}"));
        issue.diagnosing(format!(
            "{} is not given: the entry {} of the composition {} holds several values where this resource takes one{values}, and nothing says which one holds. Read the entry in the CDR",
            self.resource, self.entry, self.composition
        ))
    }

    /// Returns the issue a searchset names it by.
    // NOTE: R4 search.html §3.1.1.3: the outcome of a search holds "additional hints and warnings
    // about the search process", so this is a warning though a read answers an error.
    pub(crate) fn issue(&self) -> Issue {
        self.said(Issue::warning(IssueType::Processing))
    }

    /// Returns the answer to a read of it: a `422`, since the server works and
    /// the record holds the entry, so a `500` and a `404` would both say
    /// something else.
    pub(crate) fn refusal(&self) -> Refused {
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            self.said(Issue::error(IssueType::Processing)),
        )
    }
}

#[cfg(test)]
mod tests {
    use fhirconnect::engine::traverse::error::EngineError;
    use http::StatusCode;

    use super::marked;
    use crate::facade::ingest::{Cause, Refused};
    use crate::facade::outcome::{Issue, IssueType};

    #[test]
    fn a_refusal_for_several_values_is_marked_and_any_other_is_not() {
        let refused = || {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Processing),
            )
        };
        let several = EngineError::SeveralForResource {
            mapping: String::from("event"),
            node: String::from("/content[at0001]"),
            count: 2,
        };
        let one = marked(refused(), &several);
        assert_eq!(Some(Cause::SeveralValues), one.cause());
        assert_eq!(["/content[at0001]"], one.issues()[0].locations());
        assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, one.status());
        let other = EngineError::NotApplicable {
            context: String::from("synthetic.context"),
        };
        assert_eq!(None, marked(refused(), &other).cause());
    }
}
