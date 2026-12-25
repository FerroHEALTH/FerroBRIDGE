// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a face reads of the record before it changes a composition an earlier
//! message was stored as.

use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_rm::v1_2::composition::composition::Composition;

use super::Ingest;
use super::Refused;
use super::refusal::store_refusal;
use crate::cdr::ids::EhrId;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::identity::subject::Subject;

impl Ingest<'_> {
    /// Returns the EHR `patient`, a FHIR `Patient`, has, `None` when the
    /// identity map knows none.
    ///
    /// # Errors
    ///
    /// Returns a `422` for a patient without an accepted identifier, the
    /// identity source's refusal of it, and a `500` when the identity map
    /// cannot be read.
    pub async fn ehr_of_patient(&self, patient: &Value) -> Result<Option<EhrId>, Refused> {
        let named = self.person_of(self.subject_of(patient)?).await?;
        self.store
            .ehr_of(named.person.current())
            .await
            .map_err(|error| store_refusal(&error))
    }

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
    /// EHR `ehr_id`.
    ///
    /// # Errors
    ///
    /// Returns a `410` for a deleted composition, a `404` for one the EHR does
    /// not hold, and the CDR's refusal of the read.
    pub async fn latest(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<(ObjectVersionId, Composition), Refused> {
        let uid = UidBasedId::HierObjectId(container.clone());
        let (version, composition) = self.read(ehr_id, &uid).await?;
        let version = version.ok_or_else(|| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception)
                    .diagnosing("the CDR answered a composition with no ETag"),
            )
        })?;
        Ok((version, composition))
    }
}
