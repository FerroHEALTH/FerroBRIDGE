// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The claims a delivery takes on its source keys before it reads the
//! identity map.

use std::fmt;

use http::StatusCode;

use crate::cdr::ids::EhrId;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::request::Inbound;
use crate::identity::claims::Claim;
use crate::identity::claims::Contended;
use crate::identity::record::SourceVersion;
use crate::identity::store::StoreError;

use super::Cause;
use super::Ingest;
use super::Mapped;
use super::Refused;
use super::binding::resource_source;

/// What a face holds for a Bundle in every replica while it is committed.
///
/// No specification governs it: our own design.
#[async_trait::async_trait]
pub(crate) trait Hold: fmt::Debug + Send + Sync {
    /// Notes that the commit in the EHR `ehr_id` begins, before the CDR is called.
    ///
    /// Answers `false` when another delivery has taken what was held, so nothing
    /// may be committed.
    async fn begin(&self, ehr_id: &EhrId) -> Result<bool, StoreError>;
}

/// Returns the keys one Bundle delivery claims.
///
/// Every keyed entry claims its source key ([`SourceVersion::storage_key`]) and
/// its id whatever the version ([`SourceVersion::resource_key`]), as a single
/// create does: a new version of a resource revises the composition any other
/// version produced, and another message under the same number is refused.
pub(super) fn claim_keys(sources: &[Option<SourceVersion>]) -> Vec<String> {
    sources
        .iter()
        .flatten()
        .flat_map(|source| [source.storage_key(), source.resource_key()])
        .collect()
}

/// Returns the refusal of a Bundle whose entries `contended` names another
/// in-flight delivery as holding.
pub(super) fn contended_entries(
    mapped: &[Mapped],
    sources: &[Option<SourceVersion>],
    contended: &Contended,
) -> Refused {
    in_flight(
        mapped
            .iter()
            .zip(sources)
            .filter(|(_, source)| {
                source.as_ref().is_some_and(|source| {
                    contended.holds(&source.storage_key())
                        || contended.holds(&source.resource_key())
                })
            })
            .map(|(entry, _)| entry.full_url.clone()),
    )
}

/// Returns the refusal of a delivery whose source another in-flight delivery
/// holds, naming each place in `at`.
///
/// Nothing is committed; the caller retries once the first delivery settles
/// (no specification governs the redelivery rule: our own design).
fn in_flight(at: impl IntoIterator<Item = String>) -> Refused {
    let mut issues = vec![Issue::error(IssueType::Duplicate).diagnosing(
        "another delivery of the same source is in flight, so nothing is committed; retry once it settles",
    )];
    issues.extend(at.into_iter().map(|place| {
        Issue::error(IssueType::Duplicate)
            .diagnosing("another in-flight delivery holds this entry")
            .at(place)
    }));
    Refused::of(StatusCode::CONFLICT, issues).with_cause(Cause::InFlight)
}

/// Returns the refusal of a delivery whose hold another replica has taken over: a
/// `503`, since the same delivery can be sent again as it is.
pub(super) fn taken_over() -> Refused {
    Refused::new(
        StatusCode::SERVICE_UNAVAILABLE,
        Issue::error(IssueType::Transient).diagnosing(
            "another delivery about the same thing is in flight, so nothing is committed; retry once it settles",
        ),
    )
    .with_cause(Cause::TakenOver)
}

/// Returns the refusal of a delivery that commits a source its claim does
/// not hold.
pub(super) fn unclaimed() -> Refused {
    Refused::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception)
            .diagnosing("the delivery holds no claim on the source it commits"),
    )
}

impl<'a> Ingest<'a> {
    /// Returns this ingest telling `hold` of each EHR it commits a Bundle in, before
    /// it does.
    #[must_use]
    pub(crate) const fn with_hold(mut self, hold: &'a dyn Hold) -> Self {
        self.hold = Some(hold);
        self
    }

    /// Claims the source keys of `inbound` for one delivery.
    ///
    /// The caller takes the claim before it reads the identity map and holds
    /// it until the delivery settles. The claim holds the source's
    /// `resourceType`, `id` and `meta.versionId` ([`SourceVersion::storage_key`])
    /// and its `resourceType` and `id` alone ([`SourceVersion::resource_key`]),
    /// so a second single delivery of the same `id` that arrives meanwhile,
    /// whatever its `meta.versionId`, commits nothing. A resource with no `id`
    /// has no key, and its claim holds nothing. No specification governs the
    /// redelivery rule: our own design.
    ///
    /// # Errors
    ///
    /// Returns a `409` [`Refused`] with a `duplicate` issue when another
    /// in-flight delivery holds a key; the caller retries once that delivery
    /// settles.
    pub fn claim_resource(&self, inbound: &Inbound) -> Result<Claim<'a>, Refused> {
        let source = resource_source(inbound);
        self.claims
            .claim(
                source
                    .iter()
                    .flat_map(|source| [source.storage_key(), source.resource_key()]),
            )
            .map_err(|_contended| {
                let at = source.map_or_else(
                    || String::from(inbound.resource_type()),
                    |source| format!("{}/{}", source.resource_type(), source.id()),
                );
                in_flight(std::iter::once(at))
            })
    }
}
