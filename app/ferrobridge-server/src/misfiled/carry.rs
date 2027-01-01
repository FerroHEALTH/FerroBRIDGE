// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Bringing one composition to the record of the person it belongs to.
//!
//! openEHR has no operation for it: a composition is committed in the right
//! EHR and deleted in the wrong one, where logical deletion is meant for "the
//! situation where information about a different patient has been incorrectly
//! committed to a record, and has to be removed" (RM Common IM, Logical
//! Deletion). The copy comes first, so a move that stops halfway leaves the
//! composition in both records and never in none, and asking for it again
//! goes on where it stopped. No specification governs the order: our own
//! design.

use std::collections::BTreeMap;

use ferrobridge_operator_api::failures::{Lane, Moved, State};
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::common::UpdateVersion;
use openehr_its::rest::generated::ehr::NewContribution;
use openehr_its::rest::generated::ehr::Versionable;
use openehr_its::rest::generated::ehr::client::{
    ContributionCreateOutcome, ContributionGetOutcome, VersionedCompositionRevisionHistoryOutcome,
};
use openehr_rm::v1_2::common::generic::revision_history_item::RevisionHistoryItem;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::VersionLifecycleState;

use super::judge::Verdict;
use super::{CheckError, Misfiled, found_at};
use crate::cdr::drafts::is_draft;
use crate::cdr::drafts::is_withheld;
use crate::cdr::error::CdrError;
use crate::cdr::held::Held;
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::cdr::{CdrClient, Prefer};
use crate::facade::commit::{self, Change, Committer};
use crate::identity::PersonId;
use crate::identity::ehr::{self, EhrError};
use crate::identity::person::Person;
use crate::identity::state::misfiled::Underway;
use crate::identity::store::{NumbersOf, Store as _, StoreError};

/// Why a composition was not moved, or not to the end.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CarryError {
    /// The entry names no composition that can be moved.
    #[error("this entry names no composition the bridge can move")]
    NotMovable,
    /// The identity source no longer says that it belongs to another person.
    #[error("the patient index no longer says that this composition belongs to another person")]
    NoLonger,
    /// Somebody else asked for the same move at the same time.
    #[error("this composition is being moved already")]
    Underway,
    /// The CDR holds no such composition any more.
    #[error("the CDR holds this composition no longer: it was deleted there")]
    Gone,
    /// The copy was changed in the CDR before the move was finished.
    #[error(
        "the composition and its copy were both changed in the CDR before the move was finished: compare them, delete the one in the wrong record in the CDR, then press Move again"
    )]
    Diverged,
    /// The move stopped half way, and nobody knows whose the composition is.
    #[error(
        "this composition stands in two records, and the bridge does not know whose it is: look whose it is, delete the wrong one in the CDR, then press Move again"
    )]
    InBoth {
        /// The two compositions, each named as the failures queue names one.
        places: String,
    },
    /// The move stopped half way, and the composition is not the other person's now, or a person
    /// deleted the copy.
    #[error(
        "the patient index does not say any more that this composition belongs to the other person: its copy was deleted in their record, and it stays where it was"
    )]
    TakenBack,
    /// Somebody has a draft of the composition open.
    #[error(
        "a draft of this composition is open: it can be moved when the draft is finished, or the last finished version is stored again as complete"
    )]
    Draft,
    /// Somebody marked the composition as no longer valid for use.
    #[error(
        "this composition is marked as no longer valid for use (inactive), and its copy would be current: it can be moved when its content is stored again as complete"
    )]
    Inactive,
    /// The identity source, the map or the queue did not answer.
    #[error("the composition could not be checked again")]
    Check(#[from] CheckError),
    /// The right record could not be found or made.
    #[error("the record of the person it belongs to could not be found or made")]
    Record(#[source] Box<EhrError>),
    /// The CDR did not answer.
    #[error("the CDR did not {doing}")]
    Cdr {
        /// What it was asked to do.
        doing: &'static str,
        /// What the client reported.
        #[source]
        source: Box<CdrError>,
    },
    /// The CDR refused.
    #[error("the CDR refused to {doing}: {detail}")]
    Refused {
        /// What it was asked to do.
        doing: &'static str,
        /// What it answered.
        detail: String,
    },
    /// The identity map holds an identifier this version cannot read, or
    /// could not be written.
    #[error("the identity map could not be read or written")]
    Map(#[from] StoreError),
}

impl From<sqlx::Error> for CarryError {
    fn from(source: sqlx::Error) -> Self {
        Self::Check(CheckError::Queue(source))
    }
}

/// What committing one CONTRIBUTION did.
pub(super) enum Sent {
    /// The CDR holds it under this uid.
    Held(ContributionUid),
    /// The CDR refused it and holds nothing of it.
    Refused(String),
}

/// How the audit of a copy begins, before the version it was made of. `FerroEHR`
/// writes the same words when it moves a composition itself.
const MOVED_FROM: &str = "Moved after an undone merge from ";

/// How the audit of the deletion begins, before the version of the copy.
pub(super) const MOVED_TO: &str = "Moved after an undone merge to ";

/// The step that commits the copy.
const COPY: &str = "store the composition in the record of the person it belongs to";

/// The step that deletes the original.
pub(super) const DELETE: &str = "delete the composition in the record it does not belong to";

/// The step that reads.
const READ: &str = "give the composition";

/// Returns the refusal of the step `doing` the CDR gave no usable answer to.
fn unanswered(doing: &'static str) -> impl FnOnce(CdrError) -> CarryError {
    move |source| CarryError::Cdr {
        doing,
        source: Box::new(source),
    }
}

/// Returns the EHR the copy of `underway` stands in, and its version.
pub(super) fn copy_of(underway: &Underway) -> Result<(EhrId, ObjectVersionId), StoreError> {
    let to = read("ehr_id", &underway.to, EhrId::new)?;
    let version = underway.moved.as_deref().unwrap_or_default();
    let copy = read("version", version, |text| ObjectVersionId::new(text))?;
    Ok((to, copy))
}

/// Returns `value` as the map holds it, read as an identifier of `kind`.
fn read<T, E>(
    kind: &'static str,
    value: &str,
    read: impl FnOnce(&str) -> Result<T, E>,
) -> Result<T, StoreError>
where
    E: std::error::Error + Send + Sync + 'static,
{
    read(value).map_err(|source| StoreError::Identifier {
        key: String::from("composition_move"),
        kind,
        value: value.to_owned(),
        source: Box::new(source),
    })
}

impl Misfiled {
    /// Moves the composition the open entry `record_key` of the failures queue
    /// names to the record of the person it belongs to, as `by` decided it for
    /// `reason`, or goes on with a move that stopped halfway.
    ///
    /// The identity source is asked again first. The latest version goes as it
    /// stands; the earlier ones stay readable in the history of the original.
    /// Both audits name the reason and the other version.
    ///
    /// # Errors
    ///
    /// Returns [`CarryError`] naming the step that failed, which the entry
    /// keeps in its history. A refusal of a composition that is not to be moved
    /// tried nothing, so the entry keeps the words that say what to do. The composition
    /// stands in at least one record after each of them.
    pub async fn carry(
        &self,
        record_key: &str,
        (by, reason): (&str, &str),
    ) -> Result<Moved, CarryError> {
        let (ehr, container) = found_at(record_key).ok_or(CarryError::NotMovable)?;
        match self.carried(ehr, container, reason).await {
            Ok(moved) => {
                let done = format!("moved to {}: {reason}", moved.to);
                self.map.moved(container, (by, &done)).await?;
                Ok(moved)
            }
            Err(CarryError::Gone) => {
                self.map
                    .forget_numbers(NumbersOf::Composition(container))
                    .await?;
                self.map
                    .moved(container, (by, "the CDR holds the composition no longer"))
                    .await?;
                Err(CarryError::Gone)
            }
            Err(CarryError::NotMovable) => Err(CarryError::NotMovable),
            Err(CarryError::TakenBack) => {
                let mut connection = self.queue.pool().acquire().await?;
                let told = CarryError::TakenBack.to_string();
                let entry = (Lane::PatientRecord, record_key);
                crate::failures::noted(&mut connection, entry, &told).await?;
                Err(CarryError::TakenBack)
            }
            Err(error) => {
                let told = ferrohealth_server::run::chain(&error);
                let mut connection = self.queue.pool().acquire().await?;
                crate::failures::again(
                    &mut connection,
                    (Lane::PatientRecord, record_key),
                    &told,
                    State::NeedsDecision,
                )
                .await?;
                if let CarryError::InBoth { places } = &error {
                    let entry = (Lane::PatientRecord, record_key);
                    crate::failures::noted(&mut connection, entry, places).await?;
                }
                Err(error)
            }
        }
    }

    /// Runs the steps of a move that are still to be done.
    async fn carried(&self, ehr: &str, container: &str, reason: &str) -> Result<Moved, CarryError> {
        let from = read("ehr_id", ehr, EhrId::new)?;
        let origin = read("versioned_object_uid", container, |text| {
            HierObjectId::new(text)
        })?;
        let underway = match self.map.underway(container).await? {
            Some(underway) if underway.moved.is_some() => {
                self.judged_anew((&from, &origin), underway, reason).await?
            }
            Some(planned) => {
                if let Some(underway) = self.sent_before(&planned).await? {
                    self.judged_anew((&from, &origin), underway, reason).await?
                } else {
                    self.map.unplan_move(container).await?;
                    self.copy(&from, &origin, reason).await?
                }
            }
            None => self.copy(&from, &origin, reason).await?,
        };
        self.remove(&from, &origin, underway, reason).await
    }

    /// Returns `planned` with the version its copy has, when the CDR holds the
    /// CONTRIBUTION it was sent in: its answer was lost.
    async fn sent_before(&self, planned: &Underway) -> Result<Option<Underway>, CarryError> {
        let to = read("ehr_id", &planned.to, EhrId::new)?;
        let contribution = read(
            "contribution_uid",
            &planned.contribution,
            ContributionUid::new,
        )?;
        match self.version_in(&to, &contribution).await? {
            Some(version) => self.bound(planned.clone(), &version).await.map(Some),
            None => Ok(None),
        }
    }

    /// Commits the latest version of `origin` in the record of the person the
    /// identity source says it belongs to, and binds the map to the copy.
    async fn copy(
        &self,
        from: &EhrId,
        origin: &HierObjectId,
        reason: &str,
    ) -> Result<Underway, CarryError> {
        let person = self.belongs_to(from, origin).await?;
        let settings = self.facade.settings();
        let to = ehr::resolve(
            self.facade.client(),
            &self.map,
            &Person::from(person),
            settings.ehr_policy,
        )
        .await
        .map_err(|error| CarryError::Record(Box::new(error)))?
        .id;
        if to == *from {
            return Err(CarryError::NoLonger);
        }
        let Some((version, composition)) = self.latest(from, origin).await? else {
            return self.followed(from, origin, &to).await;
        };
        let contribution = fresh_uid();
        let planned = Underway {
            container: origin.value().to_owned(),
            from: from.as_str().to_owned(),
            to: to.as_str().to_owned(),
            contribution: contribution.clone(),
            copied: version.value().to_owned(),
            moved: None,
        };
        if !self.map.plan_move(&planned).await? {
            return Err(CarryError::Underway);
        }
        let description = format!("{MOVED_FROM}{}. {reason}", version.value());
        let sent = self
            .send(
                &to,
                Some(contribution),
                (COPY, Change::Creation, &description),
                (None, Some(composition)),
            )
            .await?;
        let held = match sent {
            Sent::Held(held) => held,
            Sent::Refused(detail) => {
                self.map.unplan_move(origin.value()).await?;
                return Err(CarryError::Refused {
                    doing: COPY,
                    detail,
                });
            }
        };
        let version = self
            .version_in(&to, &held)
            .await?
            .ok_or_else(|| CarryError::Refused {
                doing: COPY,
                detail: String::from("it names no version of the copy it took"),
            })?;
        self.bound(planned, &version).await
    }

    /// Follows `origin`, which the CDR reports deleted, to the version an
    /// administrator of the CDR moved it to, and binds the map to that one.
    ///
    /// `FerroEHR` begins the audit of such a deletion with [`MOVED_TO`] and the
    /// new version, as the bridge does. The version counts only when it stands in
    /// `to`, the record of the person the composition belongs to.
    async fn followed(
        &self,
        from: &EhrId,
        origin: &HierObjectId,
        to: &EhrId,
    ) -> Result<Underway, CarryError> {
        let answered = self
            .facade
            .client()
            .revision_history(from, origin)
            .await
            .map_err(unanswered(READ))?;
        let VersionedCompositionRevisionHistoryOutcome::Ok { body, .. } = answered.outcome else {
            return Err(CarryError::Gone);
        };
        // NOTE: a deletion that names no version is legitimately no move, so the composition is gone.
        let Some((deleted, version)) = body
            .items
            .iter()
            .rev()
            .find_map(|item| Some((item.version_id.clone(), named_after(MOVED_TO, item)?)))
        else {
            return Err(CarryError::Gone);
        };
        if self
            .latest(to, &version.versioned_object_id())
            .await?
            .is_none()
        {
            return Err(CarryError::Gone);
        }
        let followed = Underway {
            container: origin.value().to_owned(),
            from: from.as_str().to_owned(),
            to: to.as_str().to_owned(),
            contribution: fresh_uid(),
            copied: deleted.value().to_owned(),
            moved: None,
        };
        if !self.map.plan_move(&followed).await? {
            return Err(CarryError::Underway);
        }
        self.bound(followed, &version).await
    }

    /// Makes the identity map name `version` for what named the composition of
    /// `underway`.
    async fn bound(
        &self,
        underway: Underway,
        version: &ObjectVersionId,
    ) -> Result<Underway, CarryError> {
        self.map
            .rebind(&underway, (&version.versioned_object_id(), version.value()))
            .await?;
        Ok(Underway {
            moved: Some(version.value().to_owned()),
            ..underway
        })
    }

    /// Deletes `origin` in the record it does not belong to, after bringing the
    /// copy to the version that stands there now.
    async fn remove(
        &self,
        from: &EhrId,
        origin: &HierObjectId,
        underway: Underway,
        reason: &str,
    ) -> Result<Moved, CarryError> {
        let Some((latest, composition)) = self.latest(from, origin).await? else {
            return Ok(Moved {
                to: underway.moved.unwrap_or_default(),
                from: underway.copied,
            });
        };
        let moved = if latest.value() == underway.copied {
            underway.moved.unwrap_or_default()
        } else {
            self.renewed(&underway, (&latest, composition), reason)
                .await?
        };
        let description = format!("{MOVED_TO}{moved}. {reason}");
        let sent = self
            .send(
                from,
                None,
                (DELETE, Change::Deleted, &description),
                (Some(latest.clone()), None),
            )
            .await?;
        match sent {
            Sent::Held(_) => Ok(Moved {
                from: latest.value().to_owned(),
                to: moved,
            }),
            Sent::Refused(detail) => Err(CarryError::Refused {
                doing: DELETE,
                detail,
            }),
        }
    }

    /// Commits `composition`, the version `latest` that was written after the
    /// copy was made, as the next version of the copy, and returns that
    /// version.
    async fn renewed(
        &self,
        underway: &Underway,
        (latest, composition): (&ObjectVersionId, Composition),
        reason: &str,
    ) -> Result<String, CarryError> {
        let (to, copy) = copy_of(underway)?;
        let stands = self.latest(&to, &copy.versioned_object_id()).await?;
        if stands.is_none_or(|(version, _)| version.value() != copy.value()) {
            return Err(CarryError::Diverged);
        }
        let description = format!("{MOVED_FROM}{}. {reason}", latest.value());
        let sent = self
            .send(
                &to,
                None,
                (COPY, Change::Modification, &description),
                (Some(copy), Some(composition)),
            )
            .await?;
        let held = match sent {
            Sent::Held(held) => held,
            Sent::Refused(detail) => {
                return Err(CarryError::Refused {
                    doing: COPY,
                    detail,
                });
            }
        };
        let version = self
            .version_in(&to, &held)
            .await?
            .ok_or(CarryError::Diverged)?;
        self.map
            .copied_again(&underway.container, (latest.value(), version.value()))
            .await?;
        Ok(version.value().to_owned())
    }

    /// Returns what each composition of `ehr` in `held` is, by who the identity source says each
    /// number is now.
    pub(super) async fn asked_of(
        &self,
        ehr: &EhrId,
        held: &[crate::identity::state::misfiled::Held],
    ) -> Result<BTreeMap<String, Verdict>, CheckError> {
        let mut persons = BTreeMap::new();
        self.ask(held.iter().map(|one| &one.number), &mut persons)
            .await?;
        self.verdicts(ehr.as_str(), held, &persons).await
    }

    /// Returns the person the identity source says `origin` belongs to now.
    async fn belongs_to(
        &self,
        from: &EhrId,
        origin: &HierObjectId,
    ) -> Result<PersonId, CarryError> {
        let held = self.map.held_in(&[from.as_str().to_owned()]).await?;
        let mut verdicts = self.asked_of(from, &held).await?;
        match verdicts.remove(origin.value()) {
            Some(Verdict::Misfiled(person)) => Ok(person),
            Some(Verdict::Mixed | Verdict::PassedOn(_)) => Err(CarryError::NotMovable),
            Some(Verdict::Right | Verdict::Undecided) | None => Err(CarryError::NoLonger),
        }
    }

    /// Returns the latest version of `container` in `ehr` with what it holds,
    /// `None` for a deleted composition and for one the CDR does not know.
    ///
    /// # Errors
    ///
    /// Returns [`CarryError::Draft`] for a draft: a copy would be committed as
    /// finished, and the finished version below it would stay behind. Returns
    /// [`CarryError::Inactive`] for one that is no longer valid for use.
    pub(super) async fn latest(
        &self,
        ehr: &EhrId,
        container: &HierObjectId,
    ) -> Result<Option<(ObjectVersionId, Composition)>, CarryError> {
        match self
            .facade
            .client()
            .composition_version(ehr, container, None)
            .await
            .map_err(unanswered(READ))?
        {
            Held::Extant(stored) if is_draft(stored.state) => Err(CarryError::Draft),
            Held::Extant(stored) if is_withheld(stored.state) => Err(CarryError::Inactive),
            Held::Extant(stored) => {
                let mut composition = stored.composition;
                // NOTE: the uid names the version it was read at; the CDR gives the copy its own.
                composition.uid = None;
                Ok(Some((stored.uid, composition)))
            }
            Held::Deleted | Held::Unknown(_) => Ok(None),
        }
    }

    /// Returns the one version the CONTRIBUTION `contribution` of `ehr` holds,
    /// `None` when the CDR holds no such contribution.
    async fn version_in(
        &self,
        ehr: &EhrId,
        contribution: &ContributionUid,
    ) -> Result<Option<ObjectVersionId>, CarryError> {
        let answered = self
            .facade
            .client()
            .contribution(ehr, contribution)
            .await
            .map_err(unanswered(READ))?;
        let ContributionGetOutcome::Ok { body, .. } = answered.outcome else {
            return Ok(None);
        };
        let versions: &[ObjectRef] = body.versions.as_ref();
        let named = versions.iter().find_map(|reference| match reference {
            ObjectRef::ObjectRef(data) => match &data.id {
                ObjectId::ObjectVersionId(version) => Some(version.clone()),
                _ => None,
            },
            _ => None,
        });
        named.map(Some).ok_or_else(|| CarryError::Refused {
            doing: READ,
            detail: String::from("its contribution names no version"),
        })
    }

    /// Commits one version in `ehr` as a CONTRIBUTION, under the uid
    /// `contribution` when one is given: `change` for the reason
    /// `description`, following `preceding` and holding `data`.
    ///
    /// # Errors
    ///
    /// Returns [`CarryError::Cdr`] when nobody can say whether the CDR holds
    /// it.
    pub(super) async fn send(
        &self,
        ehr: &EhrId,
        contribution: Option<String>,
        (doing, change, description): (&'static str, Change, &str),
        (preceding, data): (Option<ObjectVersionId>, Option<Composition>),
    ) -> Result<Sent, CarryError> {
        let client = self.facade.client();
        let system_id = &self.facade.settings().system_id;
        let committer = Committer::of(client);
        let uid = contribution
            .map(|uid| read("contribution_uid", &uid, |text| HierObjectId::new(text)))
            .transpose()?;
        let state = match change {
            Change::Deleted => VersionLifecycleState::Deleted,
            Change::Creation | Change::Modification | Change::Amendment => {
                VersionLifecycleState::Complete
            }
        };
        let sent = NewContribution {
            uid,
            versions: vec![UpdateVersion {
                preceding_version_uid: preceding,
                signature: None,
                lifecycle_state: commit::lifecycle_state(state),
                attestations: None,
                data: data.map(Versionable::Composition),
                commit_audit: commit::audit_for(change, system_id, &committer, description),
                additional_properties: BTreeMap::new(),
            }],
            audit: commit::audit_for(change, system_id, &committer, description),
            additional_properties: BTreeMap::new(),
        };
        let answered = match client
            .create_contribution(ehr, &sent, Prefer::Minimal)
            .await
        {
            Ok(answered) => answered,
            Err(CdrError::CommittedBody {
                contribution_uid, ..
            }) => return Ok(Sent::Held(contribution_uid)),
            // NOTE: a client error the operation does not document is still a refusal, so nothing
            // of it is held; any other failure leaves open whether the CDR took it.
            Err(error)
                if error
                    .upstream_status()
                    .is_some_and(|status| status.is_client_error()) =>
            {
                return Ok(Sent::Refused(ferrohealth_server::run::chain(&error)));
            }
            Err(error) => return Err(unanswered(doing)(error)),
        };
        let refused = |status, body| Sent::Refused(crate::cdr::error::diagnostics(status, body));
        match answered.outcome {
            ContributionCreateOutcome::Created { headers, .. } => {
                crate::cdr::contribution_uid_from_etag(
                    "contribution_create",
                    StatusCode::CREATED,
                    headers.etag.as_deref(),
                )
                .map(Sent::Held)
                .map_err(unanswered(doing))
            }
            ContributionCreateOutcome::NoContent { headers } => {
                crate::cdr::contribution_uid_from_etag(
                    "contribution_create",
                    StatusCode::NO_CONTENT,
                    headers.etag.as_deref(),
                )
                .map(Sent::Held)
                .map_err(unanswered(doing))
            }
            ContributionCreateOutcome::BadRequest { ref body } => {
                Ok(refused(StatusCode::BAD_REQUEST, body))
            }
            ContributionCreateOutcome::NotFound { ref body } => {
                Ok(refused(StatusCode::NOT_FOUND, body))
            }
            ContributionCreateOutcome::Conflict { ref body } => {
                Ok(refused(StatusCode::CONFLICT, body))
            }
        }
    }
}

/// Returns the version the last version `latest` of a composition in `ehr` is a copy
/// of, `None` when its audit does not say that it was moved.
///
/// # Errors
///
/// Returns [`CdrError`] when the CDR gave no usable answer.
pub(crate) async fn moved_from(
    client: &CdrClient,
    ehr: &EhrId,
    latest: &ObjectVersionId,
) -> Result<Option<ObjectVersionId>, CdrError> {
    let container = latest.versioned_object_id();
    let answered = client.revision_history(ehr, &container).await?;
    // NOTE: a composition without a history legitimately says nothing of a move.
    let VersionedCompositionRevisionHistoryOutcome::Ok { body, .. } = answered.outcome else {
        return Ok(None);
    };
    let mut items = body.items.iter();
    let item = items.find(|item| item.version_id.value() == latest.value());
    Ok(item.and_then(|item| named_after(MOVED_FROM, item)))
}

/// Returns the version the audit of `item` names after `words`, [`MOVED_FROM`] or
/// [`MOVED_TO`].
fn named_after(words: &str, item: &RevisionHistoryItem) -> Option<ObjectVersionId> {
    item.audits.iter().find_map(|audit| {
        let version = commit::described(audit)?
            .strip_prefix(words)?
            .split_whitespace()
            .next()?;
        // NOTE: text that names no version legitimately says nothing of a move.
        ObjectVersionId::new(version.trim_end_matches('.')).ok()
    })
}

/// Returns a uid for a CONTRIBUTION the bridge names itself.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
fn fresh_uid() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}
