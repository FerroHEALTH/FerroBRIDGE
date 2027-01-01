// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose earlier delivery the CDR holds and whose answer was lost.
//!
//! Another message can have stored a part of it meanwhile, so the entries that are
//! left are no longer the versions of its CONTRIBUTION one by one. Each entry is bound
//! to its own version, by its content or by the composition it changes, and nothing is
//! committed. What is left on either side is named and never paired by guessing. No
//! specification governs this: our own design.

use std::collections::BTreeSet;
use std::sync::Arc;

use fhir_types::codec::Value;
use fhirconnect::resolve::versions::reads;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use openehr_rm::v1_2::common::change_control::contribution::Contribution;
use openehr_rm::v1_2::composition::composition::Composition;

use super::arrived::Arrived;
use super::claim::{claim_keys, contended_entries};
use super::entries::Minted;
use super::pairing::{Paired, Sought, pair_each};
use super::plan::{Partition, Pending, Scope};
use super::reconcile::{committed_ids, listed_versions};
use super::refusal::{cdr_refusal, stored_identifier};
use super::transaction::{committable, outcomes};
use super::{
    Cause, Commit, Ingest, Ingested, Provenance, Refused, SkipReason, Skipped, UnmappedEntries,
    Update, nodes,
};
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::commit;
use crate::facade::outcome::{Issue, IssueType};
use crate::identity::message::MessageKey;
use crate::identity::record::{CommittedSource, SourceVersion};

/// A version with the composition the CDR holds for it.
type Stored = (ObjectVersionId, Composition);

/// A commit of an earlier delivery of a message, which the CDR holds.
#[derive(Debug)]
pub(crate) struct Earlier {
    /// The EHR it is in.
    ehr_id: EhrId,
    /// Its uid.
    pub(super) uid: ContributionUid,
    /// What it committed.
    contribution: Contribution,
}

impl Earlier {
    /// Returns the version it made of the composition `container`, and the EHR that is in.
    pub(crate) fn version_of(&self, container: &str) -> Option<(&EhrId, &ObjectVersionId)> {
        let references: &[ObjectRef] = self.contribution.versions.as_ref();
        let mut made = references.iter().filter_map(|reference| {
            let ObjectRef::ObjectRef(data) = reference else {
                return None;
            };
            let ObjectId::ObjectVersionId(ref version) = data.id else {
                return None;
            };
            Some(version)
        });
        let version = made.find(|version| version.versioned_object_id().value() == container)?;
        Some((&self.ehr_id, version))
    }

    /// Returns the refusal of a new commit of the message, with this one to finish it from.
    pub(super) fn unfinished(self) -> Refused {
        let mut refused = Refused::new(
            StatusCode::SERVICE_UNAVAILABLE,
            Issue::error(IssueType::Transient).diagnosing(
                "an earlier delivery of this message is in the CDR and is not finished; send it again",
            ),
        );
        refused.earlier = Some(Arc::new(self));
        refused
    }
}

impl Refused {
    /// Returns the commit of an earlier delivery of the message, when the refusal is
    /// that the CDR holds one.
    pub(crate) const fn earlier(&self) -> Option<&Arc<Earlier>> {
        self.earlier.as_ref()
    }
}

/// Whether `refused` is the CDR refusing a question whenever it is asked, such as for
/// want of a right to it. A `5xx`, a renewed credential or a pause can answer later.
pub(crate) fn is_refused_for_good(refused: &Refused) -> bool {
    const PASSING: [StatusCode; 4] = [
        StatusCode::UNAUTHORIZED,
        StatusCode::PROXY_AUTHENTICATION_REQUIRED,
        StatusCode::REQUEST_TIMEOUT,
        StatusCode::TOO_MANY_REQUESTS,
    ];
    let status = refused.upstream().unwrap_or(refused.status());
    status.is_client_error() && !PASSING.contains(&status)
}

/// A version of an earlier commit of the message that is none of its entries now.
#[derive(Debug, Clone)]
pub(crate) struct Apart {
    /// The version.
    pub(crate) version: ObjectVersionId,
    /// The template of its composition, empty when that names none.
    pub(crate) template_id: String,
    /// The R4 type a mapping stores on that template, empty when none does.
    pub(crate) resource_type: String,
    /// Whether it is the first of its composition, so that no other message made it.
    is_first: bool,
    /// Whether its composition was deleted since.
    is_gone: bool,
}

impl Apart {
    /// Whether it is a composition of its own that still stands.
    pub(crate) const fn stands_alone(&self) -> bool {
        self.is_first && !self.is_gone
    }
}

/// What does not fit between a message and the commit of its earlier delivery.
#[derive(Debug, Clone, Default)]
pub(crate) struct Leftover {
    /// The versions of the commit that are none of the entries.
    pub(crate) apart: Vec<Apart>,
    /// The container of each composition that stands and that the message would delete
    /// now, while the commit did not.
    pub(crate) undeleted: BTreeSet<String>,
    /// The container of each composition the message would change or delete now, while
    /// its latest version is not the one the commit wrote.
    pub(crate) unmade: BTreeSet<String>,
}

/// The entries that are bound to a version, each with its source, what it updates and
/// that version.
#[derive(Default)]
struct Bound {
    /// The source of each.
    sources: Vec<Option<SourceVersion>>,
    /// The resource each updates, when it updates one.
    targets: Vec<Option<Update>>,
    /// The version of each.
    versions: Vec<Stored>,
}

/// Leaves the entries of `partition` that `placed` gives a version, and passes over the
/// others: what they say stands in one of `apart`, or the commit was made without it.
/// Nothing says whether one of `apart` on the template of an entry that creates a
/// composition is that entry, so the two are told and never bound.
fn bound(
    partition: &mut Partition,
    (sources, targets): (Vec<Option<SourceVersion>>, Vec<Option<Update>>),
    (placed, apart): (Vec<Option<Stored>>, &[Apart]),
) -> Bound {
    let mut bound = Bound::default();
    let mut slots = Vec::with_capacity(placed.len());
    let of_entries = sources.into_iter().zip(targets).zip(placed);
    let mapped = std::mem::take(&mut partition.mapped);
    for (entry, ((source, target), version)) in mapped.into_iter().zip(of_entries) {
        let Some(version) = version else {
            let mut created = apart.iter().filter(|one| one.is_first);
            let is_apart = created.any(|one| reads(&entry.template_id, &one.template_id));
            slots.push(Some(Pending::Skipped(Skipped {
                resource_type: String::from(entry.inbound.resource_type()),
                full_url: entry.full_url,
                reason: match (is_apart, target) {
                    (false, _) => SkipReason::LeftOutBefore,
                    (true, None) => SkipReason::DiffersBefore,
                    (true, Some(_)) => SkipReason::StoredApart,
                },
            })));
            continue;
        };
        slots.push(Some(Pending::Mapped(partition.mapped.len())));
        partition.mapped.push(entry);
        bound.sources.push(source);
        bound.targets.push(target);
        bound.versions.push(version);
    }
    for slot in &mut partition.pending {
        if let Pending::Mapped(index) = *slot
            && let Some(place) = slots.get_mut(index).and_then(Option::take)
        {
            *slot = place;
        }
    }
    bound
}

impl Ingest<'_> {
    /// Returns this ingest handing the commit of an earlier delivery of a message to its
    /// caller, who finishes the message from it, when `finishes`.
    #[must_use]
    pub(crate) const fn finishing(mut self, finishes: bool) -> Self {
        self.finishes = finishes;
        self
    }

    /// Returns the commit of an earlier delivery of the message `key` names, when one of
    /// `ehrs` holds it.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that does not say.
    pub(crate) async fn earlier<'e>(
        &self,
        key: &MessageKey,
        ehrs: impl IntoIterator<Item = &'e EhrId> + Send,
    ) -> Result<Option<Earlier>, Refused> {
        let uid = ContributionUid::new(&key.contribution(self.store))
            .map_err(|error| stored_identifier(&error))?;
        let ehrs: Vec<&EhrId> = ehrs.into_iter().collect();
        for ehr_id in ehrs {
            match self.client.contribution(ehr_id, &uid).await {
                Ok(answered) => {
                    if let ContributionGetOutcome::Ok { body, .. } = answered.outcome {
                        return Ok(Some(Earlier {
                            ehr_id: ehr_id.clone(),
                            uid,
                            contribution: body,
                        }));
                    }
                }
                Err(error) if error.upstream_status() == Some(StatusCode::NOT_FOUND) => {}
                Err(error) => return Err(cdr_refusal(&error)),
            }
        }
        Ok(None)
    }

    /// Returns the commit the identity map recorded as `committed`, read back.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that does not say, or does not hold it.
    pub(super) async fn committed_in(
        &self,
        committed: &CommittedSource,
    ) -> Result<Earlier, Refused> {
        let (ehr_id, uid) = committed_ids(committed)?;
        let contribution = self.read_contribution(&ehr_id, &uid).await?;
        Ok(Earlier {
            ehr_id,
            uid,
            contribution,
        })
    }

    /// Binds what `earlier` committed of the message `bundle` stands for, and commits
    /// nothing.
    ///
    /// The answer has what does not fit ([`Ingested::leftover`]). An entry without a
    /// version is skipped, for [`SkipReason::StoredApart`], [`SkipReason::LeftOutBefore`]
    /// or [`SkipReason::DiffersBefore`]. One that updates a composition written again
    /// since names no change.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ingest_bundle`] for what cannot be mapped, and a
    /// refusal when a version or the identity map cannot be read.
    pub(crate) async fn finish_bundle(
        &self,
        bundle: &Value,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
        earlier: &Earlier,
    ) -> Result<Ingested, Refused> {
        let Earlier {
            ehr_id,
            uid,
            contribution,
        } = earlier;
        let entries = bundle.get("entry").and_then(Value::as_array);
        let entries = entries.unwrap_or_default();
        let mut partition = self
            .map_entries(entries, unmapped, provenance, &Minted)
            .await;
        let sources = match committable(&mut partition, provenance, (entries, &self.matched)) {
            Ok((_subject, sources)) => sources,
            // The record holds all of it, and what the commit holds is still to be told.
            Err(refused) if refused.cause() == Some(Cause::NothingMapped) => Vec::new(),
            Err(refused) => return Err(refused),
        };
        nodes::mark_each(
            self.store,
            provenance,
            (entries, &self.attributions),
            &mut partition.mapped,
        )?;
        let _claim = self
            .claims
            .claim(claim_keys(&sources))
            .map_err(|contended| contended_entries(&partition.mapped, &sources, &contended))?;
        let (stored, deleted) = self.versions_of(ehr_id, uid, contribution).await?;
        let is_deleted = |container: &HierObjectId| {
            (deleted.iter()).any(|version| version.versioned_object_id() == *container)
        };
        let mut leftover = Leftover::default();
        for container in self.withdrawals.iter().filter(|one| !is_deleted(one)) {
            if !self.is_gone(ehr_id, container).await? {
                leftover.undeleted.insert(container.value().to_owned());
            }
        }
        leftover.unmade.clone_from(&leftover.undeleted);
        let targets = self.targets(&partition.mapped);
        let sought: Vec<Sought<'_>> = (partition.mapped.iter().zip(&targets))
            .map(|(entry, target)| Sought {
                composition: &entry.composition,
                instant: &entry.instant,
                container: (target.as_ref()).map(|one| one.binding.versioned_object_uid.as_str()),
            })
            .collect();
        let Paired { placed, left } = pair_each(&sought, stored);
        let arrived = Arrived::of(&partition.mapped, entries, &self.matched);
        for (version, composition) in left {
            let apart = self.set_apart(ehr_id, version, &composition).await?;
            leftover.apart.push(apart);
        }
        let changed = (targets.iter().flatten()).map(|one| &one.binding.versioned_object_uid);
        leftover.unmade.extend(changed.cloned());
        let Bound {
            sources,
            targets,
            versions,
        } = bound(
            &mut partition,
            (sources, targets),
            (placed, &leftover.apart),
        );
        self.record_commitment(&sources, ehr_id, uid).await?;
        let mut placed = self
            .place(&partition.mapped, (&sources, &targets), ehr_id, versions)
            .await?;
        self.forget_withdrawn(&deleted).await?;
        for (place, target) in placed.iter_mut().zip(&targets) {
            place.change = if target.is_none() {
                Some(commit::Change::Creation)
            } else {
                let container = place.version.versioned_object_id();
                let latest = self.finished(ehr_id, &container).await?;
                let is_latest = latest.is_some_and(|one| one.uid == place.version);
                if is_latest {
                    leftover.unmade.remove(container.value());
                }
                is_latest.then_some(commit::Change::Modification)
            };
        }
        Ok(Ingested {
            ehr_id: ehr_id.clone(),
            commit: Commit::Contribution(uid.clone()),
            entries: outcomes(partition, placed),
            arrived,
            leftover,
        })
    }

    /// Returns the versions `contribution` holds, each with its composition, and those
    /// that delete one.
    async fn versions_of(
        &self,
        ehr_id: &EhrId,
        uid: &ContributionUid,
        contribution: &Contribution,
    ) -> Result<(Vec<Stored>, Vec<ObjectVersionId>), Refused> {
        let (mut stored, mut deleted) = (Vec::new(), Vec::new());
        for version in listed_versions(uid, contribution, (0, &[]), Scope::Part)? {
            match self.version_of(ehr_id, &version).await {
                Ok(composition) => stored.push((version, composition)),
                Err(refused) if refused.status() == StatusCode::GONE => deleted.push(version),
                Err(refused) => return Err(refused),
            }
        }
        Ok((stored, deleted))
    }

    /// Returns `version` of `composition`, which is no entry of the message now.
    async fn set_apart(
        &self,
        ehr_id: &EhrId,
        version: ObjectVersionId,
        composition: &Composition,
    ) -> Result<Apart, Refused> {
        let details = composition.archetype_details.as_ref();
        let template = details.and_then(|details| details.template_id.as_ref());
        let template_id = template.map_or_default(|template| template.value.clone());
        let resource_type = self.programs.resource_on(&template_id);
        let resource_type = resource_type.map_or_default(str::to_owned);
        let is_first = version.version_tree_id().is_first();
        let is_gone = is_first && self.is_gone(ehr_id, &version.versioned_object_id()).await?;
        Ok(Apart {
            version,
            template_id,
            resource_type,
            is_first,
            is_gone,
        })
    }

    /// Whether the composition `container` was deleted.
    async fn is_gone(&self, ehr_id: &EhrId, container: &HierObjectId) -> Result<bool, Refused> {
        match self.finished(ehr_id, container).await {
            Ok(standing) => Ok(standing.is_none()),
            // Its author is still writing it, so it stands.
            Err(refused) if refused.status() == StatusCode::CONFLICT => Ok(false),
            Err(refused) => Err(refused),
        }
    }
}
