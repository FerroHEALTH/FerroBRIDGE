// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Withdrawing a composition: its logical deletion inside a CONTRIBUTION.
//!
//! "Information can only ever be logically deleted" (RM Common IM, Logical
//! Deletion): a version with no data, in the `deleted` lifecycle state,
//! follows the latest one, and every earlier version stays readable. A
//! source that takes back what it sent withdraws the composition that holds
//! it, alone or beside the compositions the same message creates and
//! changes, so one message stays one change set.

use std::collections::BTreeMap;

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::common::UpdateVersion;
use openehr_its::rest::generated::ehr::Versionable;
use openehr_term::codes::VersionLifecycleState;

use http::StatusCode;

use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;
use crate::facade::commit;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::identity::store::NumbersOf;
use crate::misfiled::carry;

use super::Cause;
use super::Ingest;
use super::Provenance;
use super::Refused;
use super::refusal::{cdr_refusal, store_refusal};

/// What withdrawing compositions committed.
#[derive(Debug, Clone, PartialEq)]
pub struct Withdrawn {
    /// The CONTRIBUTION that carries the deletions, `None` when every
    /// composition was deleted already and nothing was committed.
    pub contribution: Option<ContributionUid>,
    /// The version each deletion followed, the last one that holds data.
    pub versions: Vec<ObjectVersionId>,
}

/// Returns the change type of a CONTRIBUTION whose versions make `changes`.
// NOTE: RM Common IM, Contributions: `251|modification|` "accommodates cases where there is a
// mixture of creation, deletion, modification", and one change type all versions share may stand.
pub(super) fn aggregate(changes: &[commit::Change]) -> commit::Change {
    match changes {
        [first, rest @ ..] if rest.iter().all(|change| change == first) => *first,
        _ => commit::Change::Modification,
    }
}

/// The refusal of a change to a composition another writer changed since it was
/// checked.
pub(super) fn written_since() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "another writer stored a version of the composition, so it is not withdrawn",
        ),
    )
    .with_cause(Cause::WrittenSince)
}

impl Ingest<'_> {
    /// Returns this ingest withdrawing the compositions `containers` name, which
    /// stand in `ehr_id`, beside those it withdraws already, in the CONTRIBUTION
    /// [`Ingest::ingest_bundle`] commits.
    ///
    /// One that is deleted already is passed over, and an entry that updates
    /// one of them refuses the Bundle.
    #[must_use]
    pub fn with_withdrawals(mut self, ehr_id: EhrId, containers: Vec<HierObjectId>) -> Self {
        self.withdrawals.extend(containers);
        self.withdrawn_from.get_or_insert(ehr_id);
        self
    }

    /// Returns this ingest withdrawing the composition each of `versions` is of only
    /// while that is its latest version, so nothing another writer stored since goes with it.
    #[must_use]
    pub fn withdrawn_at(mut self, versions: impl IntoIterator<Item = String>) -> Self {
        self.withdrawn_at.extend(versions);
        self
    }

    /// Returns this ingest deleting the withdrawn compositions for `reason`, which names no value
    /// (RM Common IM, `AUDIT_DETAILS.description`).
    #[must_use]
    pub const fn withdrawn_for(mut self, reason: &'static str) -> Self {
        self.withdrawn_for = Some(reason);
        self
    }

    /// Withdraws the compositions `containers` name in the EHR `ehr_id`, as
    /// one CONTRIBUTION of deletions alone.
    ///
    /// Withdrawing them again commits nothing, so a repeated message is safe.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal of a composition's read, a `404` for one
    /// this EHR does not hold among them, and its refusal of the commit, a
    /// `412` when another writer changed a composition in between. Nothing is
    /// withdrawn then. A `500` for an identity store that cannot be written
    /// comes after the compositions are withdrawn.
    pub async fn withdraw(
        &self,
        ehr_id: &EhrId,
        containers: &[HierObjectId],
    ) -> Result<Withdrawn, Refused> {
        let versions = self.standing_versions(ehr_id, containers).await?;
        if versions.is_empty() {
            return Ok(Withdrawn {
                contribution: None,
                versions,
            });
        }
        let (contribution, _returned) = self
            .commit_all(ehr_id, (&[], &[], &versions), &Provenance::EachResource)
            .await?;
        self.forget_withdrawn(&versions).await?;
        Ok(Withdrawn {
            contribution: Some(contribution),
            versions,
        })
    }

    /// Refuses to change the composition `container` while a person has to decide
    /// in whose record it belongs: after an undone merge a correction would go
    /// into the record of another person.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` of [`Ingest::awaits_a_person`], and the one
    /// of a map that cannot be read.
    pub async fn decided(&self, container: &HierObjectId) -> Result<(), Refused> {
        let awaits = self
            .store
            .awaits_decision(container.value())
            .await
            .map_err(|error| store_refusal(&error))?;
        if !awaits {
            return Ok(());
        }
        let numbers = self.numbers_under(container.value()).await?;
        Err(self.awaits_a_person(container, &numbers).await)
    }

    /// Refuses to change the composition `container`, which stands in the record of the
    /// person who changes it, as [`Ingest::decided`] does.
    ///
    /// A composition with versions of two persons does not wait where this ingest makes
    /// its changes under the number of the record's own person
    /// ([`Ingest::changing_its_own`]): the change belongs there whatever is decided.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::decided`].
    pub async fn changeable(&self, container: &HierObjectId) -> Result<(), Refused> {
        if self.changes_its_own {
            let is_of_two = self.store.is_of_two_persons(container.value()).await;
            if is_of_two.map_err(|error| store_refusal(&error))? {
                return Ok(());
            }
        }
        self.decided(container).await
    }

    /// Returns the latest version of the composition `container` in `ehr_id`, `None`
    /// for a deleted one.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a draft, whose author is still writing, and the CDR's
    /// of the read.
    pub async fn finished_version(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Option<ObjectVersionId>, Refused> {
        let latest = self.finished(ehr_id, container).await?;
        Ok(latest.map(|latest| latest.uid))
    }

    /// Returns the version the last version `latest` of a composition in `ehr_id` is a
    /// copy of, when it was moved from the record of another person.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal of the read.
    pub async fn moved_from(
        &self,
        ehr_id: &EhrId,
        latest: &ObjectVersionId,
    ) -> Result<Option<ObjectVersionId>, Refused> {
        let moved = carry::moved_from(&self.client, ehr_id, latest).await;
        moved.map_err(|error| cdr_refusal(&error))
    }

    /// Forgets under which patient number each withdrawn composition came in:
    /// nobody has to find it again.
    pub(super) async fn forget_withdrawn(
        &self,
        versions: &[ObjectVersionId],
    ) -> Result<(), Refused> {
        for version in versions {
            let container = version.versioned_object_id();
            self.store
                .forget_numbers(NumbersOf::Composition(container.value()))
                .await
                .map_err(|error| store_refusal(&error))?;
        }
        Ok(())
    }

    /// Returns the latest version of each composition `containers` name, each
    /// once, leaving out one the CDR reports deleted. A draft refuses the
    /// withdrawal: its author is still writing. An inactive one does not, since its deletion
    /// makes nothing current again.
    pub(super) async fn standing_versions(
        &self,
        ehr_id: &EhrId,
        containers: &[HierObjectId],
    ) -> Result<Vec<ObjectVersionId>, Refused> {
        let mut versions: Vec<ObjectVersionId> = Vec::with_capacity(containers.len());
        for container in containers {
            if versions
                .iter()
                .any(|version| version.versioned_object_id() == *container)
            {
                continue;
            }
            // What came in under the number of another person would go with it.
            self.decided(container).await?;
            let Some(standing) = self.withdrawable(ehr_id, container).await? else {
                continue;
            };
            let version = standing.uid;
            let checked = self.withdrawn_at.iter().find(|at| {
                let object = at.split_once("::").map(|(object, _)| object);
                object == Some(container.value())
            });
            if checked.is_some_and(|at| at != version.value()) {
                return Err(written_since());
            }
            versions.push(version);
        }
        Ok(versions)
    }

    /// Returns the version that deletes the composition `preceding` is the
    /// latest version of.
    // NOTE: RM Common IM, Logical Deletion: the version has no `data` and the lifecycle state
    // `deleted`; ITS-REST 1.1.0 lists `UpdateVersion.data` as required, which cannot hold here.
    pub(super) fn deletion(&self, preceding: &ObjectVersionId) -> UpdateVersion<Versionable> {
        let (change, system) = (commit::Change::Deleted, self.settings.system_id.as_str());
        UpdateVersion {
            preceding_version_uid: Some(preceding.clone()),
            signature: None,
            lifecycle_state: commit::lifecycle_state(VersionLifecycleState::Deleted),
            attestations: None,
            data: None,
            commit_audit: match self.withdrawn_for {
                Some(reason) => commit::audit_for(change, system, &self.committer, reason),
                None => commit::audit(change, system, &self.committer),
            },
            additional_properties: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::aggregate;
    use crate::facade::commit::Change;

    #[test]
    fn a_contribution_of_one_change_type_states_it() {
        for change in [Change::Creation, Change::Modification, Change::Deleted] {
            assert_eq!(change, aggregate(&[change]));
            assert_eq!(change, aggregate(&[change, change]));
        }
    }

    #[test]
    fn a_mixed_contribution_states_a_modification() {
        for mixture in [
            [Change::Creation, Change::Deleted],
            [Change::Modification, Change::Deleted],
            [Change::Creation, Change::Modification],
        ] {
            assert_eq!(Change::Modification, aggregate(&mixture), "{mixture:?}");
        }
    }
}
