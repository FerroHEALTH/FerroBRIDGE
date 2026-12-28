// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry of the record of which no resource is given, and what a search and a
//! read say of it.
//!
//! The engine refuses an entry that holds several values where the resource takes
//! one, since no value may win unseen ([`EngineError::SeveralForResource`]), and one
//! with a value the resource has no form for and would say something else without
//! ([`EngineError::NoForm`]). One such entry must not take the
//! others of a search with it, so a search gives the others and names this one
//! in "an `OperationOutcome` that provides additional information about the
//! processing of a search" (R4 valueset-search-entry-mode, `outcome`). A read of
//! it answers the same words. They name the composition and the path, and no
//! value. No specification says what such an answer holds: our own design.

use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::groups::Unnamed;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;

use crate::facade::engine::entry::Entry;
use crate::facade::handlers::laboratory_group::unread;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::identity::FhirResourceId;

/// Returns `refused`, the refusal of the run that `error` ended, as one a
/// search passes over when `error` says what the entry holds that no resource gives.
///
/// It then stands at the path of the values, which is the template's own.
pub(crate) fn marked(refused: Refused, error: &EngineError) -> Refused {
    match error {
        EngineError::SeveralForResource { node, .. } => {
            refused.with_cause(Cause::SeveralValues).at(node)
        }
        EngineError::NoForm { node, .. }
        | EngineError::Cell {
            node: Some(node), ..
        } => refused.with_cause(Cause::NoForm).at(node),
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
    /// Whether it is one value that no resource has a form for.
    is_without_form: bool,
    /// What the record says of the groups of results of a laboratory report that it
    /// does not tell apart.
    unnamed: Option<Unnamed>,
}

impl NotGiven {
    /// Returns the entry `entry` of the composition `version` that was refused
    /// as the resources of `resource_type` with the ids `named`, or `refused`
    /// itself when it was refused for anything but what the entry holds.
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
        let is_without_form = match refused.cause() {
            Some(Cause::SeveralValues) => false,
            Some(Cause::NoForm) => true,
            _ => return Err(refused),
        };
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
            is_without_form,
            unnamed: entry.unnamed_events(),
        })
    }

    /// Returns what is said of it, `issue` naming how much it weighs and `more` what
    /// is said after it.
    fn said(&self, issue: Issue, more: &str) -> Issue {
        let of = |before: &str, held: Option<&String>| {
            held.map_or_default(|held| format!(" {before} {held}"))
        };
        if let Some(unnamed) = self.unnamed {
            let place = format!(
                "the entry {} of the composition {}{}",
                self.entry,
                self.composition,
                of("of", self.day.as_ref()),
            );
            return issue.diagnosing(format!(
                "{} is not given: {}{more}",
                self.named.join(", "),
                unread(unnamed, "the DiagnosticReport id it has", &place),
            ));
        }
        if self.is_without_form {
            return issue.diagnosing(format!(
                "{} is not given: the entry {} of the composition {}{} holds a value{} that FHIR has no form for there, and without it the {} would say something else than the record. Read the whole entry in the CDR{more}",
                self.named.join(", "),
                self.entry,
                self.composition,
                of("of", self.day.as_ref()),
                of("at", self.values.as_ref()),
                self.resource_type,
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
    use fhirconnect::engine::lens::LensError;
    use fhirconnect::engine::traverse::error::EngineError;
    use http::StatusCode;

    use super::{NotGiven, marked};
    use crate::facade::ingest::{Cause, Refused};
    use crate::facade::outcome::{Issue, IssueType};

    #[test]
    fn an_entry_with_a_value_fhir_has_no_form_for_is_named_by_its_place() {
        let entry = NotGiven {
            resource_type: String::from("Condition"),
            named: vec![String::from("Condition/synthetic")],
            composition: String::from("synthetic::cdr::1"),
            day: None,
            entry: String::from("/content[1]"),
            values: Some(String::from("/content[1]/data[at0001]/items[at0030]")),
            is_without_form: true,
            unnamed: None,
        };
        let said = "Condition/synthetic is not given: the entry /content[1] of the composition synthetic::cdr::1 holds a value at /content[1]/data[at0001]/items[at0030] that FHIR has no form for there, and without it the Condition would say something else than the record. Read the whole entry in the CDR";
        let read = entry.refusal();
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, read.status());
        assert_eq!(Some(said), read.issues()[0].diagnostics());
        let hinted = entry.issue();
        assert_eq!(
            Some(format!("{said}. The total of the search counts the entry as one").as_str()),
            hinted.diagnostics()
        );
    }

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
        let form = EngineError::NoForm {
            mapping: String::from("abatement"),
            element: String::from("Condition.abatement[x]"),
            node: String::from("/content[at0001]"),
        };
        let one = marked(refused(), &form);
        assert_eq!(Some(Cause::NoForm), one.cause());
        assert_eq!(["/content[at0001]"], one.issues()[0].locations());
        let cell = |node: Option<&str>| EngineError::Cell {
            mapping: String::from("range.low"),
            element: String::from("low"),
            source: Box::new(LensError::UnrepresentableProportion { kind: 0 }),
            node: node.map(String::from),
        };
        let one = marked(refused(), &cell(Some("/content[at0001]")));
        assert_eq!(Some(Cause::NoForm), one.cause());
        assert_eq!(["/content[at0001]"], one.issues()[0].locations());
        assert_eq!(None, marked(refused(), &cell(None)).cause());
        let other = EngineError::NotApplicable {
            context: String::from("synthetic.context"),
        };
        assert_eq!(None, marked(refused(), &other).cause());
    }
}
