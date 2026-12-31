// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The RFC 9457 problem details every error body outside the FHIR routes
//! answers with (<https://www.rfc-editor.org/rfc/rfc9457>).
//!
//! FerroBRIDGE's problem types are defined once, in [`types`], under
//! [`BASE`], the book page that documents each one (RFC 9457 §4): the
//! `type` of [`Kind::NotFound`] is `{BASE}not-found`. A refusal whose
//! status says all there is to say is `about:blank` ([`blank`]). A detail
//! is a `&'static str`, so no problem can quote the request, a path, a
//! mapping body or an upstream answer (§5). The FHIR facade and the
//! operations keep the `OperationOutcome` FHIR R4 prescribes (`http.html`
//! §3.1.0.4).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use axum::response::{IntoResponse as _, Response};
use ferrohealth_server::problem::{Problem, ProblemType, ProblemTypes};
use http::{HeaderValue, StatusCode, header};

/// The base URI of every FerroBRIDGE problem type: the book page that
/// documents them, one heading per slug, as the console reads it.
pub const BASE: &str = ferrobridge_operator_api::problem::BASE;

/// A FerroBRIDGE problem type, each defined once in [`types`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// `400`: the `Authorization` header carries no single credential.
    InvalidRequest,
    /// `400`: a save names no reason, or one that is not one short line.
    ReasonRequired,
    /// `400`: the path names no mapping file the console can write.
    BadPath,
    /// `400`: an import's body is no mapping-set archive the bridge reads.
    BadArchive,
    /// `400`: a register document is not the register's shape, or its rules
    /// do not hold.
    BadRegister,
    /// `401`: the request carries no valid credential.
    Unauthenticated,
    /// `403`: the access token does not carry the operator scope.
    NotPermitted,
    /// `404`: what the request names does not exist.
    NotFound,
    /// `409`: a provisioned file holds the path.
    Provisioned,
    /// `409`: no `[state]` is configured, so nothing is saved.
    NotConfigured,
    /// `412`: what the request replaces changed since the `ETag` it names.
    PreconditionFailed,
    /// `428`: a save or an apply sends no `If-Match` or `If-None-Match`.
    PreconditionRequired,
    /// `422`: the template has no example composition.
    NoExample,
    /// `422`: a source's document breaks a rule of its kind or names a
    /// secret the `[secrets]` directory does not hold.
    InvalidSource,
    /// `409`: another source carries the name or routes the MLLP sender.
    SourceConflict,
    /// `500`: a mapping directory could not be read.
    Unreadable,
    /// `500`: the mapping directory could not be written.
    Unwritable,
    /// `500`: the dead-letter store of the change feed refused a read or a
    /// write.
    DeadLettersUnavailable,
    /// `503`: the mapping set could not be reloaded.
    ReloadUnavailable,
    /// `503`: the run history of the bridge schema could not be read.
    RunHistoryUnavailable,
    /// `422`: the run a retry names refused no composition.
    NothingToRetry,
    /// `409`: an ETL run goes on, on this replica or another.
    RunInProgress,
    /// `503`: the lease of an ETL run could not be taken.
    RunLeaseUnavailable,
    /// `400`: a failures request names a state or a lane the queue does not
    /// know, selects no failure, or carries an empty or overlong note.
    BadFailuresRequest,
    /// `409`: the composition of a failure cannot be moved, or not any more.
    NotMovable,
    /// `409`: an allergy is said to be none, and it still stands in the record.
    StillInRecord,
    /// `502`: a move stopped, because the CDR or the identity source refused or
    /// did not answer; the same request goes on with it.
    MoveStopped,
    /// `503`: the failures queue could not be read or written.
    FailuresUnavailable,
    /// `503`: a settings register could not be read or written.
    RegistersUnavailable,
    /// `503`: the inbound sources could not be read or written.
    SourcesUnavailable,
    /// `503`: the operator action record could not be read.
    AuditUnavailable,
    /// `401`: an inbound request does not prove it comes from its source.
    Unverified,
    /// `400`: an inbound body is no event the source's map reads.
    UnreadableEvent,
    /// `404`: no enabled webhook source has the name.
    UnknownSource,
    /// `404`: no parked item has the entity.
    NotParked,
    /// `409`: a merge is compared with nobody, and the retry does not say that its two numbers were.
    MergeNotConfirmed,
    /// `503`: the intake holds as much pending work as the source allows.
    InboundBusy,
    /// `503`: the inbox could not be read or written.
    InboundUnavailable,
    /// `409`: another replica runs the source's recovery.
    RecoveryLeased,
    /// `502`: the source refused or failed a recovery call.
    RecoveryFailed,
    /// `503`: the access token could not be checked.
    AuthorizationUnavailable,
    /// `502`: a destination of the notifier did not take its message.
    NotificationFailed,
    /// `400`: a sample is no JSON object, a validation names no profile, or
    /// an HL7 v2 message names no readable MSH segment.
    BadSample,
    /// `503`: the OMOP vocabulary a dry run reads could not be reached.
    DryRunUnavailable,
    /// `500`: the profile a validation names could not be read.
    ProfileUnreadable,
    /// `400`: a test case names no name or target, or an overlong one.
    BadTestCase,
    /// `503`: the test cases could not be read or written.
    TestCasesUnavailable,
    /// `502`: a service a test run needs did not answer.
    TestRunFailed,
    /// `500`: the Bundle of an HL7 v2 dry run could not be written as JSON.
    BundleUnwritable,
}

impl Kind {
    /// Every kind, in the order the book lists them.
    pub const ALL: [Self; 49] = [
        Self::InvalidRequest,
        Self::ReasonRequired,
        Self::BadPath,
        Self::BadArchive,
        Self::BadRegister,
        Self::Unauthenticated,
        Self::NotPermitted,
        Self::NotFound,
        Self::Provisioned,
        Self::NotConfigured,
        Self::PreconditionFailed,
        Self::PreconditionRequired,
        Self::NoExample,
        Self::InvalidSource,
        Self::SourceConflict,
        Self::Unreadable,
        Self::Unwritable,
        Self::DeadLettersUnavailable,
        Self::ReloadUnavailable,
        Self::RunHistoryUnavailable,
        Self::NothingToRetry,
        Self::RunInProgress,
        Self::RunLeaseUnavailable,
        Self::BadFailuresRequest,
        Self::NotMovable,
        Self::StillInRecord,
        Self::MoveStopped,
        Self::FailuresUnavailable,
        Self::RegistersUnavailable,
        Self::SourcesUnavailable,
        Self::AuditUnavailable,
        Self::Unverified,
        Self::UnreadableEvent,
        Self::UnknownSource,
        Self::NotParked,
        Self::MergeNotConfirmed,
        Self::InboundBusy,
        Self::InboundUnavailable,
        Self::RecoveryLeased,
        Self::RecoveryFailed,
        Self::AuthorizationUnavailable,
        Self::NotificationFailed,
        Self::BadSample,
        Self::DryRunUnavailable,
        Self::ProfileUnreadable,
        Self::BadTestCase,
        Self::TestCasesUnavailable,
        Self::TestRunFailed,
        Self::BundleUnwritable,
    ];

    /// The slug, the fragment of the type under [`BASE`], its title and
    /// its status.
    #[must_use]
    #[expect(clippy::too_many_lines, reason = "one arm per problem kind")]
    pub const fn definition(self) -> (&'static str, &'static str, StatusCode) {
        match self {
            Self::InvalidRequest => (
                "invalid-request",
                "The Authorization header carries no single credential",
                StatusCode::BAD_REQUEST,
            ),
            Self::ReasonRequired => (
                "reason-required",
                "The save names no reason",
                StatusCode::BAD_REQUEST,
            ),
            Self::BadPath => (
                "bad-path",
                "The path names no mapping file the console can write",
                StatusCode::BAD_REQUEST,
            ),
            Self::BadArchive => (
                "bad-archive",
                "The body is no mapping-set archive the bridge reads",
                StatusCode::BAD_REQUEST,
            ),
            Self::BadRegister => (
                "bad-register",
                "The document does not hold for the register",
                StatusCode::BAD_REQUEST,
            ),
            Self::Unauthenticated => (
                "unauthenticated",
                "The request carries no valid access token",
                StatusCode::UNAUTHORIZED,
            ),
            Self::NotPermitted => (
                "not-permitted",
                "The access token does not carry the operator scope",
                StatusCode::FORBIDDEN,
            ),
            Self::NotFound => (
                "not-found",
                "What the request names does not exist",
                StatusCode::NOT_FOUND,
            ),
            Self::Provisioned => (
                "provisioned",
                "A provisioned file holds this path",
                StatusCode::CONFLICT,
            ),
            Self::NotConfigured => (
                "not-configured",
                "What the request needs is not configured",
                StatusCode::CONFLICT,
            ),
            Self::PreconditionFailed => (
                "precondition-failed",
                "What the request replaces changed since the ETag it names",
                StatusCode::PRECONDITION_FAILED,
            ),
            Self::PreconditionRequired => (
                "precondition-required",
                "The write sends no precondition",
                StatusCode::PRECONDITION_REQUIRED,
            ),
            Self::NoExample => (
                "no-example",
                "The template has no example composition",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            Self::InvalidSource => (
                "invalid-source",
                "The source's document is refused",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            Self::SourceConflict => (
                "source-conflict",
                "Another source holds the name or the MLLP route",
                StatusCode::CONFLICT,
            ),
            Self::Unreadable => (
                "unreadable",
                "A mapping directory could not be read",
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            Self::Unwritable => (
                "unwritable",
                "The mapping directory could not be written",
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            Self::DeadLettersUnavailable => (
                "dead-letters-unavailable",
                "The dead-letter store could not be read or written",
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            Self::ReloadUnavailable => (
                "reload-unavailable",
                "The mapping set could not be reloaded",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::RunHistoryUnavailable => (
                "run-history-unavailable",
                "The run history could not be read",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::BadFailuresRequest => (
                "bad-failures-request",
                "The failures request does not read",
                StatusCode::BAD_REQUEST,
            ),
            Self::NotMovable => (
                "not-movable",
                "The composition cannot be moved",
                StatusCode::CONFLICT,
            ),
            Self::StillInRecord => (
                "still-in-record",
                "The allergy still stands in the record",
                StatusCode::CONFLICT,
            ),
            Self::MoveStopped => (
                "move-stopped",
                "The move is not finished",
                StatusCode::BAD_GATEWAY,
            ),
            Self::FailuresUnavailable => (
                "failures-unavailable",
                "The failures queue could not be read or written",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::NothingToRetry => (
                "nothing-to-retry",
                "The run refused no composition",
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            Self::RunInProgress => (
                "run-in-progress",
                "An ETL run goes on",
                StatusCode::CONFLICT,
            ),
            Self::RunLeaseUnavailable => (
                "run-lease-unavailable",
                "The lease of the ETL run could not be taken",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::RegistersUnavailable => (
                "registers-unavailable",
                "The settings register could not be read or written",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::SourcesUnavailable => (
                "sources-unavailable",
                "The inbound sources could not be read or written",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::AuditUnavailable => (
                "audit-unavailable",
                "The operator action record could not be read",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::Unverified => (
                "unverified",
                "The request does not prove it comes from the source",
                StatusCode::UNAUTHORIZED,
            ),
            Self::UnreadableEvent => (
                "unreadable-event",
                "The body is no event the source reads",
                StatusCode::BAD_REQUEST,
            ),
            Self::UnknownSource => (
                "unknown-source",
                "No enabled webhook source has this name",
                StatusCode::NOT_FOUND,
            ),
            Self::NotParked => (
                "not-parked",
                "No parked item has this entity",
                StatusCode::NOT_FOUND,
            ),
            Self::MergeNotConfirmed => (
                "merge-not-confirmed",
                "The two numbers of the merge are not confirmed as they are now",
                StatusCode::CONFLICT,
            ),
            Self::InboundBusy => (
                "inbound-busy",
                "The source has as much pending work as it may",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::InboundUnavailable => (
                "inbound-unavailable",
                "The inbox could not be read or written",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::RecoveryLeased => (
                "recovery-leased",
                "Another replica runs the source's recovery",
                StatusCode::CONFLICT,
            ),
            Self::RecoveryFailed => (
                "recovery-failed",
                "The source refused or failed the recovery call",
                StatusCode::BAD_GATEWAY,
            ),
            Self::AuthorizationUnavailable => (
                "authorization-unavailable",
                "The access token could not be checked",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::NotificationFailed => (
                "notification-failed",
                "A destination of the notifier did not take the message",
                StatusCode::BAD_GATEWAY,
            ),
            Self::BadSample => (
                "bad-sample",
                "The sample does not read",
                StatusCode::BAD_REQUEST,
            ),
            Self::DryRunUnavailable => (
                "dry-run-unavailable",
                "The OMOP vocabulary could not be reached",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::ProfileUnreadable => (
                "profile-unreadable",
                "The profile could not be read",
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            Self::BadTestCase => (
                "bad-test-case",
                "The test case does not read",
                StatusCode::BAD_REQUEST,
            ),
            Self::TestCasesUnavailable => (
                "test-cases-unavailable",
                "The test cases could not be read or written",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            Self::TestRunFailed => (
                "test-run-failed",
                "A service the test run needs did not answer",
                StatusCode::BAD_GATEWAY,
            ),
            Self::BundleUnwritable => (
                "bundle-unwritable",
                "The Bundle of the dry run could not be written",
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        }
    }

    /// The problem type of this kind, as [`types`] defines it.
    ///
    /// # Panics
    ///
    /// Never: the registry defines every kind, which a unit test holds.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "registry() defines every Kind::ALL entry, which every_kind_is_defined_once checks"
    )]
    pub fn problem_type(self) -> &'static ProblemType {
        let (types, by_kind) = &*REGISTRY;
        by_kind
            .get(&self)
            .and_then(|slug| types.get(slug))
            .expect("every kind should be defined in the registry")
    }

    /// A problem of this kind with `detail`, a fixed sentence that quotes
    /// nothing from the request.
    #[must_use]
    pub fn problem(self, detail: &'static str) -> Problem {
        Problem::of(self.problem_type()).with_detail(detail)
    }
}

/// The registry and the slug of each kind.
static REGISTRY: LazyLock<(ProblemTypes, BTreeMap<Kind, &str>)> = LazyLock::new(registry);

/// Builds the registry of every [`Kind`].
#[expect(
    clippy::expect_used,
    reason = "BASE and every definition are constants that every_kind_is_defined_once builds"
)]
fn registry() -> (ProblemTypes, BTreeMap<Kind, &'static str>) {
    let mut types = ProblemTypes::new(BASE).expect("the problem base should be a legal base");
    let mut by_kind = BTreeMap::new();
    for kind in Kind::ALL {
        let (slug, title, status) = kind.definition();
        types
            .define(slug, title, status)
            .expect("every problem type should be defined once with a legal slug");
        by_kind.insert(kind, slug);
    }
    (types, by_kind)
}

/// FerroBRIDGE's problem types, in slug order.
///
/// # Panics
///
/// Never: [`BASE`] and every definition are constants a unit test builds.
#[must_use]
pub fn types() -> &'static ProblemTypes {
    &REGISTRY.0
}

/// Returns `problem` as its response, never kept by a cache, with the
/// `WWW-Authenticate` `challenge` when one is given.
#[must_use]
pub fn respond(problem: Problem, challenge: Option<&str>) -> Response {
    let mut response = problem.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(value) = challenge.and_then(|challenge| HeaderValue::from_str(challenge).ok()) {
        headers.insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// Returns the response of a problem of `kind` with `detail`, a sentence
/// built from what the bridge refused, never from a secret.
#[must_use]
pub fn refuse_with(kind: Kind, detail: String) -> Response {
    respond(Problem::of(kind.problem_type()).with_detail(detail), None)
}

/// Returns the response of a problem of `kind` with `detail`.
#[must_use]
pub fn refuse(kind: Kind, detail: &'static str) -> Response {
    respond(kind.problem(detail), None)
}

/// Returns the response of an `about:blank` problem of `status`, whose
/// status says what there is to say, with `detail` (RFC 9457 §4.2.1).
#[must_use]
pub fn blank(status: StatusCode, detail: &'static str) -> Response {
    respond(Problem::new(status).with_detail(detail), None)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use http::StatusCode;

    use super::{BASE, Kind, types};

    #[test]
    fn every_kind_is_defined_once_under_the_book_page() {
        let mut slugs = BTreeSet::new();
        for kind in Kind::ALL {
            let defined = kind.problem_type();
            let (slug, title, status) = kind.definition();
            assert_eq!(format!("{BASE}{slug}"), defined.uri());
            assert_eq!(Some(title), defined.title());
            assert_eq!(status, defined.status());
            assert!(slugs.insert(slug), "{slug} is defined twice");
        }
        assert_eq!(Kind::ALL.len(), types().iter().count());
    }

    #[test]
    fn every_kind_has_a_section_on_the_book_page() {
        let page = include_str!("../../../website/book/src/operate/problems.md");
        for kind in Kind::ALL {
            let (slug, _, status) = kind.definition();
            let heading = format!("## {slug}\n");
            assert!(page.contains(&heading), "the book documents {slug}");
            assert!(
                page.contains(&format!("`{}`", status.as_u16())),
                "the book names the status of {slug}"
            );
        }
    }

    #[test]
    fn a_problem_answers_its_status_as_problem_json_no_cache_keeps() {
        let response = super::refuse(Kind::Provisioned, "the console never writes one");
        assert_eq!(StatusCode::CONFLICT, response.status());
        let header = |name| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        assert_eq!(
            Some("application/problem+json".to_owned()),
            header(http::header::CONTENT_TYPE)
        );
        assert_eq!(
            Some("no-store".to_owned()),
            header(http::header::CACHE_CONTROL)
        );
    }
}
