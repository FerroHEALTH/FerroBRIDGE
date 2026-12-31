// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals the service answers with for what the CDR, the EHR
//! resolution and the identity map refuse.

use std::collections::BTreeSet;

use fhirconnect::engine::traverse::error::EngineError;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;

use crate::cdr::error::CdrError;
use crate::cdr::ids::ContributionUid;
use crate::cdr::query::QueryPageError;
use crate::facade::engine;
use crate::facade::handlers::laboratory_group::Place;
use crate::facade::handlers::laboratory_group::read_in;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::status;
use crate::identity::ehr;
use crate::identity::store::StoreError;
use ferrohealth_server::run::chain;

use super::Cause;
use super::Mapped;
use super::Refused;
use super::binding::stated_template;

/// What a refused contribution means for the Bundle it carries.
const NOTHING_STORED: &str =
    "the CDR refused the contribution, so no entry of this Bundle is stored";

/// Returns the refusal a CDR call that reached no usable documented answer
/// renders as, through the status table.
pub(crate) fn cdr_refusal(error: &CdrError) -> Refused {
    Refused::of_answer(&status::of_client_error(error)).with_upstream(error.upstream_status())
}

/// Returns the refusal a CDR query that brought no rows renders as, through the
/// status table.
pub(super) fn query_refusal(error: &QueryPageError) -> Refused {
    match error {
        QueryPageError::Refused(upstream) => {
            Refused::of_answer(&status::of_query_refusal(upstream))
                .with_upstream(Some(upstream.status()))
        }
        QueryPageError::Call(error) => cdr_refusal(error),
    }
}

/// Returns the refusal a documented CDR `answered` refusal with `body` decides
/// through `row`.
pub(super) fn upstream_refusal(
    row: status::Row,
    answered: StatusCode,
    body: &openehr_its::rest::client::ErrorBody,
) -> Refused {
    Refused::of_answer(&status::Answer::new(
        row,
        crate::cdr::error::diagnostics(answered, body),
    ))
    .with_upstream(Some(answered))
}

/// Returns the refusal a CDR `412` on `operation` with `body` renders as,
/// carrying the version the CDR's `etag` names as the latest.
pub(super) fn precondition_refusal(
    operation: &'static str,
    etag: Option<&str>,
    body: &openehr_its::rest::client::ErrorBody,
) -> Refused {
    let latest = match crate::cdr::optional_version_from_etag(operation, etag) {
        Ok(latest) => latest,
        Err(error) => return cdr_refusal(&error),
    };
    let mut answer = status::Answer::new(
        status::PRECONDITION_FAILED,
        crate::cdr::error::diagnostics(StatusCode::PRECONDITION_FAILED, body),
    );
    if let Some(latest) = latest {
        answer = answer.with_entity_tag(String::from(latest.version_tree_id().value()));
    }
    Refused::of_answer(&answer)
}

/// Returns the refusal a contribution the CDR rejected with `answered` and
/// `body` renders as.
///
/// Nothing was committed, so the answer names every entry the Bundle mapped:
/// a caller cannot tell from a partial list which entries still stand.
pub(super) fn refuse_all(
    mapped: &[Mapped],
    row: &status::Row,
    answered: StatusCode,
    body: &openehr_its::rest::client::ErrorBody,
) -> Refused {
    let detail = crate::cdr::error::diagnostics(answered, body);
    let mut issues = vec![
        Issue::error(row.issue())
            .diagnosing(detail.clone())
            .detailing(NOTHING_STORED),
    ];
    for entry in mapped {
        issues.push(
            Issue::error(row.issue())
                .diagnosing(detail.clone())
                .at(entry.full_url.clone()),
        );
    }
    let refused = Refused::of(row.status(), issues).with_upstream(Some(answered));
    naming_the_earlier(refused, mapped)
}

/// Returns the refusal an EHR resolution of a single write renders as.
pub(crate) fn ehr_refusal(error: &ehr::EhrError) -> Refused {
    match *error {
        ehr::EhrError::Absent => Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotFound).diagnosing(chain(error)),
        ),
        ehr::EhrError::Merged => Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotFound).diagnosing(chain(error)),
        )
        .with_cause(Cause::MergedWithoutRecord),
        ehr::EhrError::Refused { .. } | ehr::EhrError::Subject { .. } => Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::Processing).diagnosing(chain(error)),
        ),
        ehr::EhrError::Client { ref source } => {
            Refused::of_answer(&status::of_client_error(source))
        }
        _ => Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(chain(error)),
        ),
    }
}

/// Returns the refusal a malformed stored openEHR identifier renders as.
pub(crate) fn stored_identifier(error: &impl std::fmt::Display) -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(format!(
            "the identity map holds an openEHR identifier this version cannot read: {error}"
        )),
    )
}

/// The refusal a composition whose entries cannot be named renders as: a
/// `500`, since the template the program was compiled against cannot answer
/// for its own start archetype (no specification governs this: our own
/// design).
impl From<engine::entry::EntryError> for Refused {
    fn from(error: engine::entry::EntryError) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(chain(&error)),
        )
    }
}

/// Returns the refusal of a record under the template `held` that the mapping over `mapped` does
/// not read, so nothing of it is given and nothing is written over it.
///
/// It is a `422`: the address is right and the record stands, and an operator answers it by
/// loading a mapping over `held` (no specification governs this: our own design).
pub(super) fn of_another_template(held: &str, mapped: &str) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the record stands under the template {held}, and the mapping of this server reads the template {mapped}, which is no version of it that reads its records; load a mapping over {held} as well, or read the record from the CDR"
        )),
    )
}

/// Returns the refusal of an update to `next` that the CDR answered with a `422` and `body`.
///
/// Beside it stands why, when the record stays under an earlier version of the template
/// ([`super::binding::as_the_record_stands`]): the CDR judged it by that one.
pub(super) fn unprocessable(
    body: &openehr_its::rest::client::ErrorBody,
    next: &CanonicalComposition,
) -> Refused {
    let refused = upstream_refusal(
        status::UNPROCESSABLE,
        StatusCode::UNPROCESSABLE_ENTITY,
        body,
    );
    match under_an_earlier(next) {
        Some(why) => refused.with_issue(why),
        None => refused,
    }
}

/// Returns why the CDR can refuse `next`, an update of a record that stays under an earlier
/// version of its template, `None` for one under the present version.
fn under_an_earlier(next: &CanonicalComposition) -> Option<Issue> {
    let (held, mapped) = (stated_template(next), next.template_id());
    (held != mapped).then(|| {
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the record stands under the template {held}, and its next version has to stay under it, so it can hold nothing that only {mapped} has a place for; nothing is changed; leave out what the CDR names above, or store it as a new record, which stands under {mapped}"
        ))
    })
}

/// Returns the refusal of a contribution of `mapped` that the CDR answered with `error`, a client
/// error its operation does not document.
///
/// A `422` is about the content, as it is for one composition, so it answers as one, and says that
/// no entry is stored.
pub(super) fn of_contribution(error: &CdrError, mapped: &[Mapped]) -> Refused {
    let answer = status::of_client_error(error);
    let refused = match (error.upstream_status(), answer.issue().diagnostics()) {
        // NOTE: ITS-REST 1.1.0, contribution_create, lists no 422; the reference CDR answers it for
        // a version whose content is invalid, as composition_update does.
        (Some(StatusCode::UNPROCESSABLE_ENTITY), Some(words)) => Refused::new(
            status::UNPROCESSABLE.status(),
            Issue::error(status::UNPROCESSABLE.issue())
                .diagnosing(words)
                .detailing(NOTHING_STORED),
        ),
        _ => Refused::of_answer(&answer),
    };
    let words = answer.issue().diagnostics().unwrap_or_default();
    let refused = refused.with_upstream(error.upstream_status());
    naming_the_earlier(refused.naming(words, mapped), mapped)
}

impl Refused {
    /// Returns the `fullUrl` of each entry the CDR names in its refusal, none where it names
    /// no version of the CONTRIBUTION.
    #[must_use]
    pub(crate) fn named(&self) -> &[String] {
        &self.named
    }

    /// Returns this refusal of a CONTRIBUTION of `mapped` as one of the entries whose
    /// versions `words`, those of the CDR, name.
    // NOTE: ITS-REST 1.1.0, contribution_create, does not say how a refusal names a version;
    // the reference CDR writes its place in the request, as `versions[1]`.
    fn naming(mut self, words: &str, mapped: &[Mapped]) -> Self {
        let places = words.split("versions[").skip(1);
        let places = places.filter_map(|rest| rest.split_once(']')?.0.parse::<usize>().ok());
        let named: BTreeSet<usize> = places.collect();
        let named = named.into_iter().filter_map(|place| mapped.get(place));
        self.named = named.map(|entry| entry.full_url.clone()).collect();
        for (path, constraint) in broken(words) {
            tracing::warn!(status = ?self.upstream(), path, constraint, "the CDR refuses a version of a contribution");
        }
        self
    }
}

/// The words of a refusal that name the constraint a version breaks.
const CONSTRAINTS: [&str; 6] = [
    "occurrences",
    "cardinality",
    "existence",
    "mandatory",
    "invariant",
    "no matching archetype constraint",
];

/// Returns the path of each version that `words`, those of the CDR, name, with the constraint
/// it breaks where that is one of [`CONSTRAINTS`]. Neither shows a value.
fn broken(words: &str) -> impl Iterator<Item = (&str, Option<&'static str>)> {
    let places = words.match_indices("versions[").map(|(at, _)| at);
    let ends = places.clone().skip(1).chain([words.len()]);
    places.zip(ends).filter_map(|(start, end)| {
        let said = words.get(start..end)?;
        let is_of_path = |one: char| one.is_ascii_alphanumeric() || "[]/._-".contains(one);
        let path = said.split(|one| !is_of_path(one)).next()?;
        let constraint = CONSTRAINTS.into_iter().find(|one| said.contains(one));
        Some((path, constraint))
    })
}

/// Returns `refused`, what the CDR answered to a contribution of `mapped`, with why beside it for
/// each entry whose record stays under an earlier version of its template, at its `fullUrl`.
fn naming_the_earlier(refused: Refused, mapped: &[Mapped]) -> Refused {
    let earlier = mapped.iter().filter_map(|entry| {
        let why = under_an_earlier(&entry.built)?;
        Some(why.at(entry.full_url.clone()))
    });
    earlier.fold(refused, Refused::with_issue)
}

/// Returns the refusal of an update whose record stands under a template the CDR does not give.
pub(super) fn held_template_refusal(error: &crate::mappings::Error) -> Refused {
    match error {
        crate::mappings::Error::TemplateFetch { source, .. } => cdr_refusal(source),
        other => unreadable_template(other),
    }
}

/// Returns the refusal of an update whose record stands under a template that cannot be read.
pub(super) fn unreadable_template(error: &(dyn std::error::Error + 'static)) -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(chain(error)),
    )
}

/// Returns the refusal of an update of a record under `held`, a later version of the template
/// `mapped` that this server writes.
///
/// It is a `422`: the same request succeeds at a release that ships `held` (no specification
/// governs this: our own design).
pub(super) fn of_a_later_version(held: &str, mapped: &str) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the record stands under the template {held}, which is later than {mapped}, the one this server writes, so an update from here could lose what the later one added; nothing is changed; send the update to a server of the newer release"
        )),
    )
}

/// Returns the refusal of an update whose `element` the record under `held` has no place for, while
/// what it says elsewhere reads as another value of it. `mapped` is the present template.
///
/// Neither value is in it. It is a `422` (no specification governs this: our own design).
pub(super) fn of_another_value(element: &str, held: &str, mapped: &str) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the record stands under the template {held}, which has no place for {element}, and what it says of it in another place would still read as another value than the one sent; nothing is changed; correct it in the openEHR record, or store it as a new record, which stands under {mapped}"
        )),
    )
}

/// Returns the refusal of a resource whose entry is about somebody else than
/// the patient: `named` is no resource of the patient, so it is a `404` that
/// says why (no specification governs this: our own design).
pub(crate) fn about_another(named: &str) -> Refused {
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::Suppressed).diagnosing(format!(
            "{named} is not given: the entry of the record it comes from is about somebody else than the patient (openEHR ENTRY.subject)"
        )),
    )
}

/// Returns the refusal of a resource whose entry the condition of its context
/// does not admit: the record states of `named` what that context maps to no
/// resource, so it is a `404` that says why (no specification governs this:
/// our own design).
pub(crate) fn not_admitted(named: &str) -> Refused {
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::Suppressed).diagnosing(format!(
            "{named} is not given: what the record states in the entry it comes from is no such resource, by the condition of its mapping (FHIRconnect Conditions, in the preprocessor)"
        )),
    )
}

/// Returns the refusal of the laboratory result `named`, which belongs to another
/// one, such as an antibiotic to the organism it was tested on, and does not say
/// to which by itself. `place` gives the two together.
///
/// It is a `404`, since the record holds no such resource by itself (no
/// specification governs this: our own design).
pub(crate) fn of_another_result(named: &str, place: &Place) -> Refused {
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::Suppressed).diagnosing(format!(
            "{named} is not given by itself: it belongs to another laboratory result, such as an antibiotic to the organism it was tested on, and alone it does not say to which. {}. To change it, send the report it is in",
            read_in(&BTreeSet::from([place.clone()]))
        )),
    )
}

/// Returns the refusal of a committed contribution whose answer cannot bind
/// its entries, naming the contribution so it can be reconciled.
pub(super) fn unbound(contribution: &ContributionUid, why: &str) -> Refused {
    Refused::of_answer(&status::Answer::new(
        status::UNDOCUMENTED,
        format!(
            "the CDR committed contribution {contribution} and {why}, so its entries cannot be bound to their compositions"
        ),
    ))
}

/// Returns the refusal one engine error renders as.
///
/// An element the program cannot map refuses the unit (no specification
/// governs this: our own design), so the answer is a `422` whose diagnostics
/// name the mapping and the element the engine refused at.
///
/// A run refused because a referenced resource could not be fetched
/// ([`crate::facade::references::Unfetched`]) failed upstream, so it answers
/// the [`crate::facade::status::UPSTREAM`] row, a `502` with `transient`, and
/// so does a run refused because the terminology server failed
/// ([`crate::terminology::failed_upstream`]); the diagnostics carry the
/// upstream status the failure names.
#[must_use]
pub(crate) fn engine_refusal(error: &EngineError) -> Refused {
    let cause = EngineCause::of(error);
    let (status, issue) = match cause {
        EngineCause::Unfetched | EngineCause::Terminology => {
            (status::UPSTREAM.status(), status::UPSTREAM.issue())
        }
        EngineCause::Mapping => (StatusCode::UNPROCESSABLE_ENTITY, IssueType::Processing),
    };
    Refused::new(
        status,
        Issue::error(issue)
            .diagnosing(chain(error))
            .detailing(cause.detail()),
    )
}

/// Keeps the write of `inbound` that `program` refused with `error` in the
/// failures `queue`, named by the resource's type and id, or by its type,
/// mapping and cause when it carries no id.
pub(crate) async fn queued(
    queue: &crate::failures::queue::Queue,
    program: &crate::facade::programs::Loaded,
    inbound: &crate::facade::request::Inbound,
    error: &EngineError,
) {
    let cause = EngineCause::of(error);
    let mapping = program
        .program()
        .operational()
        .first()
        .map(|name| name.as_str().to_owned());
    let resource_type = inbound.resource_type();
    let (record_key, record) = match inbound.id() {
        Some(id) => {
            let named = format!("{resource_type}/{id}");
            (named.clone(), named)
        }
        None => (
            format!(
                "{resource_type}#{}#{}",
                mapping.as_deref().unwrap_or("-"),
                cause.code()
            ),
            format!("{resource_type} without an id"),
        ),
    };
    let failed = crate::failures::Failed {
        lane: ferrobridge_operator_api::failures::Lane::FhirFacade,
        record_key: &record_key,
        record: &record,
        reason_code: cause.code(),
        reason: cause.detail(),
        mapping: mapping.as_deref(),
        place: [None; 3],
        composition: None,
        run: None,
        link: crate::failures::Link::None,
        state: match cause {
            EngineCause::Mapping => ferrobridge_operator_api::failures::State::NeedsMappingChange,
            EngineCause::Unfetched | EngineCause::Terminology => {
                ferrobridge_operator_api::failures::State::WaitingToRetry
            }
        },
    };
    if let Err(error) = queue.record(&failed).await {
        // NOTE: no specification governs this: our own design; the sender holds the
        // refusal it was answered, so a queue that cannot keep it is logged.
        tracing::warn!(reason = %crate::indicators::reason(&error), "a refused facade write could not be kept in the failures queue");
    }
}

/// Why the engine refused a run, as far as the facade tells the causes apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EngineCause {
    /// A resource the mapping reads could not be fetched.
    Unfetched,
    /// The terminology server failed while the mapping ran.
    Terminology,
    /// The mapping refused the resource.
    Mapping,
}

impl EngineCause {
    /// Returns the cause of `error`.
    #[must_use]
    pub(crate) fn of(error: &EngineError) -> Self {
        if crate::facade::references::unfetched(error).is_some() {
            Self::Unfetched
        } else if crate::terminology::failed_upstream(error) {
            Self::Terminology
        } else {
            Self::Mapping
        }
    }

    /// Returns the fixed detail of the cause, which names no value.
    #[must_use]
    pub(crate) const fn detail(self) -> &'static str {
        match self {
            Self::Unfetched => "a resource the mapping reads could not be fetched",
            Self::Terminology => "the terminology server failed while the mapping ran",
            Self::Mapping => "the mapping refused this resource",
        }
    }

    /// Returns the reason code the failures queue keeps for the cause.
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Unfetched => "reference-unfetched",
            Self::Terminology => "terminology-failed",
            Self::Mapping => crate::failures::MAPPING_REFUSED,
        }
    }
}

/// Returns the refusal an identity-store failure renders as.
#[must_use]
pub(crate) fn store_refusal(error: &StoreError) -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(chain(&error)),
    )
}

#[cfg(test)]
mod tests {
    use http::StatusCode;
    use openehr_its::rest::client::ErrorBody;
    use openehr_mapping_core::composition::CanonicalComposition;
    use openehr_mapping_core::template::Generation;

    use super::{broken, unprocessable};

    /// What is said when the CDR refuses an update of a record under `held`, over `v1.1.0`.
    fn said(held: &str) -> Vec<String> {
        let text = format!(r#"{{"archetype_details": {{"template_id": {{"value": "{held}"}}}}}}"#);
        let value = serde_json::from_str(&text).expect("the composition should be JSON");
        let next = CanonicalComposition::new(value, "synthetic.v1.1.0", Generation::Adl2);
        let body = ErrorBody::from_bytes(br#"{"message": "no place for a node"}"#.to_vec());
        let refused = unprocessable(&body, &next);
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
        let issues = refused.issues().iter();
        issues
            .map(|issue| issue.diagnostics().unwrap_or_default().to_owned())
            .collect()
    }

    #[test]
    fn a_refused_update_of_an_earlier_record_says_which_template_judged_it() {
        let earlier = said("synthetic.v1.0.0");
        assert_eq!(2, earlier.len(), "{earlier:?}");
        assert!(earlier[0].contains("no place for a node"), "{earlier:?}");
        for version in ["synthetic.v1.0.0", "synthetic.v1.1.0"] {
            assert!(earlier[1].contains(version), "{version}: {earlier:?}");
        }
        assert_eq!(1, said("synthetic.v1.1.0").len(), "the CDR's words alone");
    }

    #[test]
    fn the_log_names_the_place_and_the_constraint_and_no_value() {
        let words = "versions[1]/content[id2]/data[id3]/items: 'Hives' breaks the cardinality; versions[2]/composer 'Jansen' is wrong";
        let found: Vec<_> = broken(words).collect();
        let expected = [
            (
                "versions[1]/content[id2]/data[id3]/items",
                Some("cardinality"),
            ),
            ("versions[2]/composer", None),
        ];
        assert_eq!(expected.as_slice(), found);
        assert_eq!(0, broken("the composition is wrong").count());
    }
}
