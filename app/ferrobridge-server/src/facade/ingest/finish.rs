// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose earlier delivery the CDR holds and whose answer was lost.
//!
//! Another message can have stored a part of it meanwhile, so the entries that are
//! left are no longer the versions of its CONTRIBUTION one by one. Each entry is bound
//! to its own version, by its content or by the composition it changes, and nothing is
//! committed. What is left on either side is named and never paired by guessing. No
//! specification governs this: our own design.

use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use openehr_rm::v1_2::common::change_control::contribution::Contribution;
use openehr_rm::v1_2::composition::composition::Composition;

use super::arrived::Arrived;
use super::claim::{claim_keys, contended_entries};
use super::entries::Minted;
use super::pairing::{Paired, Sought, pair_each};
use super::plan::{Partition, Pending, Scope};
use super::reconcile::listed_versions;
use super::refusal::{cdr_refusal, stored_identifier, unbound};
use super::transaction::{committable, outcomes};
use super::{
    Cause, Commit, Ingest, Ingested, Provenance, Refused, SkipReason, Skipped, UnmappedEntries,
    Update, nodes,
};
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::commit;
use crate::identity::message::MessageKey;
use crate::identity::record::SourceVersion;

/// A version with the composition the CDR holds for it.
type Stored = (ObjectVersionId, Composition);

/// A commit of an earlier delivery of a message, which the CDR holds.
#[derive(Debug)]
pub(crate) struct Earlier {
    /// The EHR it is in.
    ehr_id: EhrId,
    /// Its uid.
    uid: ContributionUid,
    /// What it committed.
    contribution: Contribution,
}

/// A version of an earlier commit of the message that is none of its entries now.
#[derive(Debug, Clone)]
pub(crate) struct Apart {
    /// The version.
    pub(crate) version: ObjectVersionId,
    /// The template of its composition, empty when that names none.
    pub(crate) template_id: String,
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
///
/// # Errors
///
/// Returns the refusal of an entry that creates a composition and has no version while
/// one of `apart` is on its template: nothing says whether that one is this entry.
fn bound(
    uid: &ContributionUid,
    partition: &mut Partition,
    (sources, targets): (Vec<Option<SourceVersion>>, Vec<Option<Update>>),
    (placed, apart): (Vec<Option<Stored>>, &[Apart]),
) -> Result<Bound, Refused> {
    let mut bound = Bound::default();
    let mut slots = Vec::with_capacity(placed.len());
    let of_entries = sources.into_iter().zip(targets).zip(placed);
    let mapped = std::mem::take(&mut partition.mapped);
    for (entry, ((source, target), version)) in mapped.into_iter().zip(of_entries) {
        let Some(version) = version else {
            let mut created = apart.iter().filter(|one| one.is_first);
            let is_apart = created.any(|one| one.template_id == entry.template_id);
            if is_apart && target.is_none() {
                let why = format!("none of its versions matches {}", entry.full_url);
                return Err(unbound(uid, &why));
            }
            slots.push(Some(Pending::Skipped(Skipped {
                resource_type: String::from(entry.inbound.resource_type()),
                full_url: entry.full_url,
                reason: if is_apart {
                    SkipReason::StoredApart
                } else {
                    SkipReason::LeftOutBefore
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
    Ok(bound)
}

impl Ingest<'_> {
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

    /// Binds what `earlier` committed of the message `bundle` stands for, and commits
    /// nothing.
    ///
    /// The answer has every version of that commit no entry is bound to
    /// ([`Ingested::apart`]). An entry without a version is skipped, for
    /// [`SkipReason::StoredApart`] or [`SkipReason::LeftOutBefore`]. One that updates a
    /// composition written again since names no change.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ingest_bundle`] for what cannot be mapped, and a
    /// `500` for an entry that cannot be told from a version, for a deletion the commit
    /// does not hold, and when a version or the identity map cannot be read.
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
        nodes::mark_each(self.store, provenance, entries, &mut partition.mapped)?;
        let _claim = self
            .claims
            .claim(claim_keys(&sources))
            .map_err(|contended| contended_entries(&partition.mapped, &sources, &contended))?;
        let (stored, deleted) = self.versions_of(ehr_id, uid, contribution).await?;
        let is_deleted = |container: &HierObjectId| {
            (deleted.iter()).any(|version| version.versioned_object_id() == *container)
        };
        if !self.withdrawals.iter().all(is_deleted) {
            let why = "it does not delete what this message deletes";
            return Err(unbound(uid, why));
        }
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
        let mut apart = Vec::with_capacity(left.len());
        for (version, composition) in left {
            apart.push(self.set_apart(ehr_id, version, &composition).await?);
        }
        let Bound {
            sources,
            targets,
            versions,
        } = bound(uid, &mut partition, (sources, targets), (placed, &apart))?;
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
                is_latest.then_some(commit::Change::Modification)
            };
        }
        Ok(Ingested {
            ehr_id: ehr_id.clone(),
            commit: Commit::Contribution(uid.clone()),
            entries: outcomes(partition, placed),
            arrived,
            apart,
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
        let is_first = version.version_tree_id().is_first();
        let is_gone = is_first
            && match self.finished(ehr_id, &version.versioned_object_id()).await {
                Ok(standing) => standing.is_none(),
                // Its author is still writing it, so it stands.
                Err(refused) if refused.status() == StatusCode::CONFLICT => false,
                Err(refused) => return Err(refused),
            };
        Ok(Apart {
            version,
            template_id,
            is_first,
            is_gone,
        })
    }
}
