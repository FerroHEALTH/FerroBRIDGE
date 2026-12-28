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
use openehr_mapping_core::composition::CanonicalComposition;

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

/// An entry of which no resource is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotGiven {
    /// The type of the resources.
    resource_type: String,
    /// The resources a client asked for or can ask for, as the wire names them.
    named: Vec<String>,
    /// The composition version.
    composition: String,
    /// The day the composition is of, where it says one.
    day: Option<String>,
    /// The path of the entry in the composition.
    entry: String,
    /// The path of the values, where they are below the entry.
    values: Option<String>,
    /// Whether it is a laboratory report whose panels the record does not tell from
    /// the report.
    unnamed_panels: bool,
}

impl NotGiven {
    /// Returns the entry `entry` of the composition `version` that was refused
    /// as the resources of `resource_type` with the ids `named`, or `refused`
    /// itself when it was refused for anything but several values.
    ///
    /// The refusal ends the whole run over the entry, so an entry of several
    /// resources gives none of them, and the words say so.
    ///
    /// # Errors
    ///
    /// Returns `refused` when it says nothing of the entry, as one of a server
    /// that did not answer.
    pub(crate) fn of(
        refused: Refused,
        (resource_type, named): (&str, &[FhirResourceId]),
        (version, composition): (&ObjectVersionId, &CanonicalComposition),
        entry: &Entry,
    ) -> Result<Self, Refused> {
        if refused.cause() != Some(Cause::SeveralValues) {
            return Err(refused);
        }
        let values = refused.issues().iter().flat_map(Issue::locations).next();
        Ok(Self {
            resource_type: resource_type.to_owned(),
            named: named
                .iter()
                .map(|id| format!("{resource_type}/{}", id.as_str()))
                .collect(),
            composition: version.value().to_owned(),
            day: day_of(composition),
            entry: entry.path().to_owned(),
            values: values.cloned(),
            unnamed_panels: entry.has_unnamed_panels(),
        })
    }

    /// Returns what is said of it, `issue` naming how much it weighs and `more` what
    /// is said after it.
    fn said(&self, issue: Issue, more: &str) -> Issue {
        let of = |before: &str, held: Option<&String>| {
            held.map_or_default(|held| format!(" {before} {held}"))
        };
        if self.unnamed_panels {
            return issue.diagnosing(format!(
                "{} is not given: it is of a laboratory report with panels, and the record does not say which of its results belong to which panel. A report is like this when it was stored before release 0.0.47. To make it readable, send the whole report again with PUT to the DiagnosticReport id it has: a POST would store a second report beside this one. Until then, read the entry {} of the composition {}{} in the CDR{more}",
                self.named.join(", "),
                self.entry,
                self.composition,
                of("of", self.day.as_ref()),
            ));
        }
        issue.diagnosing(format!(
            "{} is not given, and no other {} of the same entry is: the entry {} of the composition {}{} holds several values where a resource takes one{}, and nothing says which one holds. Read the whole entry in the CDR{more}",
            self.named.join(", "),
            self.resource_type,
            self.entry,
            self.composition,
            of("of", self.day.as_ref()),
            of("at", self.values.as_ref()),
        ))
    }

    /// Returns the issue a searchset names it by.
    // NOTE: R4 search.html §3.1.1.3: the outcome of a search holds "additional hints and warnings
    // about the search process", so this is a warning though a read answers an error.
    pub(crate) fn issue(&self) -> Issue {
        let counted = ". The total of the search counts the entry as one";
        self.said(Issue::warning(IssueType::Processing), counted)
    }

    /// Returns the answer to a read of it: a `422`, since the server works and
    /// the record holds the entry, so a `500` and a `404` would both say
    /// something else.
    pub(crate) fn refusal(&self) -> Refused {
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            self.said(Issue::error(IssueType::Processing), ""),
        )
    }
}

/// Returns the day `composition` is of: the date of its `context/start_time`,
/// the "start time of the clinical session or other kind of event" (openEHR RM
/// EHR IM, `EVENT_CONTEXT`), which a persistent composition has none of.
fn day_of(composition: &CanonicalComposition) -> Option<String> {
    let start = composition
        .value()
        .pointer("/context/start_time/value")?
        .as_str()?;
    start.split('T').next().map(str::to_owned)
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
