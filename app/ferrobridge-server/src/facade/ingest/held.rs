// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a face reads of the record before it changes a composition an earlier
//! message was stored as.

use std::sync::Arc;

use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::v1_2::composition::composition::Composition;

use super::Ingest;
use super::Refused;
use super::Update;
use super::refusal::cdr_refusal;
use super::refusal::upstream_refusal;
use crate::cdr::drafts::DraftError;
use crate::cdr::drafts::Given;
use crate::cdr::held::Held;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::draft;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::record::CompositionBinding;
use crate::identity::subject::Subject;

impl Update {
    /// Returns the update of the resource `id`, bound at `binding`, that was judged on `standing`.
    #[must_use]
    pub const fn new(
        id: FhirResourceId,
        binding: CompositionBinding,
        standing: Option<Arc<Stored>>,
    ) -> Self {
        Self {
            id,
            binding,
            standing,
            withheld: false,
        }
    }
}

impl Ingest<'_> {
    /// Returns the subject `patient`, a FHIR `Patient`, names.
    ///
    /// # Errors
    ///
    /// Returns a `422` for a patient without an accepted identifier.
    pub(super) fn subject_of(&self, patient: &Value) -> Result<Subject, Refused> {
        self.settings.subject.patient(patient).map_err(|error| {
            Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::Required)
                    .diagnosing(ferrohealth_server::run::chain(&error)),
            )
        })
    }

    /// Returns the latest version of the composition `container` names in the
    /// EHR `ehr_id`, which a change follows.
    ///
    /// Every change of a stored composition reads what it follows here, so
    /// none commits as finished what an author has not finished
    /// ([`crate::cdr::drafts`]).
    ///
    /// # Errors
    ///
    /// Returns a `409` for a draft or an inactive one, a `410` for a deleted composition, a `404`
    /// for one the EHR does not hold, and the CDR's refusal of the read.
    pub async fn latest(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<(ObjectVersionId, Composition), Refused> {
        let stored = self
            .finished(ehr_id, container)
            .await?
            .ok_or_else(deleted)?;
        Ok((stored.uid, stored.composition))
    }

    /// Returns the version of the composition `container` in the EHR `ehr_id` that `update`
    /// follows: the one it was judged on, which is not read again, or the latest.
    ///
    /// # Errors
    ///
    /// Returns a `409` for a draft or an inactive one, and the refusals of [`Self::latest`].
    pub(super) async fn followed(
        &self,
        (ehr_id, container): (&EhrId, &HierObjectId),
        update: &Update,
    ) -> Result<(ObjectVersionId, Composition), Refused> {
        match &update.standing {
            Some(stored) => {
                draft::changeable(stored.state)?;
                Ok((stored.uid.clone(), stored.composition.clone()))
            }
            None => self.latest(ehr_id, container).await,
        }
    }

    /// Returns the composition `container` of the EHR `ehr_id` at `version`, or its latest version,
    /// a draft too; `None` when the CDR does not hold it or it is deleted.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the read by the CDR.
    pub async fn held_at(
        &self,
        ehr_id: &EhrId,
        (container, version): (&HierObjectId, Option<&ObjectVersionId>),
    ) -> Result<Option<Stored>, Refused> {
        let held = self.client.composition_version(ehr_id, container, version);
        match held.await.map_err(|error| cdr_refusal(&error))? {
            Held::Extant(stored) => Ok(Some(*stored)),
            Held::Deleted | Held::Unknown(_) => Ok(None),
        }
    }

    /// Returns the latest version of the composition `container`, `None` for a
    /// deleted one.
    ///
    /// # Errors
    ///
    /// Returns a `409` for a draft or an inactive one, a `404` for a composition the EHR does not
    /// hold, and the CDR's refusal of the read.
    pub async fn finished(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Option<Stored>, Refused> {
        let latest = self.withdrawable(ehr_id, container).await?;
        if let Some(stored) = &latest {
            draft::changeable(stored.state)?;
        }
        Ok(latest)
    }

    /// Returns the latest version of the composition `container`, which the deletion of the whole
    /// composition follows, `None` for a deleted one.
    ///
    /// # Errors
    ///
    /// Returns a `409` for a draft, a `404` for a composition the EHR does not hold, and the CDR's
    /// refusal of the read.
    pub async fn withdrawable(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Option<Stored>, Refused> {
        match self
            .client
            .composition_version(ehr_id, container, None)
            .await
            .map_err(|error| cdr_refusal(&error))?
        {
            Held::Extant(stored) => {
                draft::withdrawable(stored.state)?;
                Ok(Some(*stored))
            }
            Held::Deleted => Ok(None),
            Held::Unknown(body) => Err(upstream_refusal(
                status::NOT_FOUND,
                StatusCode::NOT_FOUND,
                &body,
            )),
        }
    }

    /// Returns the version of the composition `container` a reader gets: its
    /// latest, or the finished one below a draft.
    ///
    /// # Errors
    ///
    /// Returns a `410` for a deleted composition, a `404` for one the EHR does
    /// not hold, and the CDR's refusal of the read.
    pub(super) async fn given(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Stored, Refused> {
        match self
            .client
            .given_version(ehr_id, container)
            .await
            .map_err(|error| match error {
                DraftError::Cdr(ref error) => cdr_refusal(error),
                unreadable => Refused::of_answer(&status::Answer::new(
                    status::UPSTREAM,
                    ferrohealth_server::run::chain(&unreadable),
                )),
            })? {
            Given::Version { stored, .. } => Ok(*stored),
            Given::Deleted => Err(deleted()),
            Given::Unknown(body) => Err(upstream_refusal(
                status::NOT_FOUND,
                StatusCode::NOT_FOUND,
                &body,
            )),
        }
    }
}

/// Returns the `410` of a composition the CDR reports deleted.
pub(super) fn deleted() -> Refused {
    Refused::of_answer(&status::Answer::new(
        status::GONE,
        String::from("the CDR reports this composition deleted"),
    ))
}
