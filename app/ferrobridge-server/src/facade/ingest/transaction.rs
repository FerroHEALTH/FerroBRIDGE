// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Bundle path: every mapped entry committed as one CONTRIBUTION.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::subject::SubjectIdentifier;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::common::UpdateVersion;
use openehr_its::rest::generated::ehr::NewContribution;
use openehr_its::rest::generated::ehr::Versionable;
use openehr_its::rest::generated::ehr::client::ContributionCreateOutcome;
use openehr_rm::v1_2::common::change_control::contribution::Contribution;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::Prefer;
use crate::cdr::Returned;
use crate::cdr::error::CdrError;
use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;
use crate::facade::commit;
use crate::facade::ingest::arrived::Arrived;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::status;
use crate::identity::ehr;
use crate::identity::message::MessageKey;
use crate::identity::record::CommittedSource;
use crate::identity::record::ConsumedSource;
use crate::identity::record::SourceVersion;

use super::Cause;
use super::Commit;
use super::Committed;
use super::EntryOutcome;
use super::Ingest;
use super::Ingested;
use super::Mapped;
use super::Partition;
use super::Pending;
use super::Placed;
use super::Provenance;
use super::Recorded;
use super::Refused;
use super::Scope;
use super::UnmappedEntries;
use super::Update;
use super::authored::{authored, by_who_says_it};
use super::binding::as_the_record_stands;
use super::binding::canonical_of;
use super::binding::resource_source;
use super::binding::strict_read;
use super::claim::claim_keys;
use super::claim::contended_entries;
use super::claim::taken_over;
use super::entries::Minted;
use super::files;
use super::finish::{Leftover, is_refused_for_good};
use super::nodes;
use super::order::identified;
use super::providers::{explicit, implied};
use super::reconcile::one_contribution;
use super::reconcile::unbound_of;
use super::refusal::cdr_refusal;
use super::refusal::ehr_refusal;
use super::refusal::of_contribution;
use super::refusal::refuse_all;
use super::refusal::store_refusal;
use super::refusal::stored_identifier;
use super::replace::Sent;
use super::revision::Revision;
use super::single::writing_under;
use super::whose::in_another_ehr;
use super::withdrawal::aggregate;

/// The resource an allergy is.
const ALLERGY: &str = "AllergyIntolerance";

/// Returns the change the version of `entry` that follows `preceding` makes: a
/// creation when it follows nothing, an amendment when it corrects a final
/// result, a modification otherwise.
const fn change_of(entry: &Mapped, preceding: Option<&ObjectVersionId>) -> commit::Change {
    match preceding {
        None => commit::Change::Creation,
        Some(_) if entry.corrects => commit::Change::Amendment,
        Some(_) => commit::Change::Modification,
    }
}

/// Returns the consumed-source key of each mapped entry, in order.
///
/// An entry mapped from a resource is keyed by its `resourceType`, `id` and
/// `meta.versionId`, unless it is a `POST`, which ignores both
/// (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11.2) and has no
/// key ([`Inbound::created`]); an entry of a message is keyed by the message
/// and its position ([`MessageKey::entry`]). An entry with no key cannot
/// be recognised when its Bundle is sent again.
///
/// [`Inbound::created`]: crate::facade::request::Inbound::created
fn sources_of(mapped: &[Mapped], provenance: &Provenance) -> Vec<Option<SourceVersion>> {
    mapped
        .iter()
        .map(|entry| match provenance {
            Provenance::EachResource => resource_source(&entry.inbound),
            Provenance::Message { key, .. } => Some(key.entry(entry.position)),
        })
        .collect()
}

/// Refuses a Bundle in which two entries carry one resource.
///
/// "A resource can only appear in a transaction once (by identity)"
/// (<https://hl7.org/fhir/R4/http.html#transaction>), and the identity is the
/// resource type and the `id`, whatever `meta.versionId` each entry states.
/// One `id` at two versions is `400 invalid` naming both entries, since
/// neither is the version the other follows and an unknown `id` would commit
/// two compositions. An entry that repeats another's version as well keeps
/// the `422 duplicate` that names the repeat (no specification governs the
/// split: our own design).
fn distinct(mapped: &[Mapped], sources: &[Option<SourceVersion>]) -> Result<(), Refused> {
    let mut seen: BTreeMap<String, (&str, String)> = BTreeMap::new();
    let mut repeated = Vec::new();
    let mut versioned = Vec::new();
    for (entry, source) in mapped.iter().zip(sources) {
        let Some(source) = source.as_ref() else {
            continue;
        };
        let known = seen.get(&source.once_key()).cloned();
        let Some((first_url, first_key)) = known else {
            seen.insert(
                source.once_key(),
                (entry.full_url.as_str(), source.storage_key()),
            );
            continue;
        };
        if first_key == source.storage_key() {
            repeated.push(
                Issue::error(IssueType::Duplicate)
                    .diagnosing(format!(
                        "{}/{} appears in this transaction more than once",
                        source.resource_type(),
                        source.id()
                    ))
                    .at(entry.full_url.clone()),
            );
        } else {
            versioned.push(
                Issue::error(IssueType::Invalid)
                    .diagnosing(format!(
                        "{}/{} appears in this transaction at two versions, in {first_url} and {}; a transaction carries one resource once",
                        source.resource_type(),
                        source.id(),
                        entry.full_url
                    ))
                    .at(String::from(first_url))
                    .at(entry.full_url.clone()),
            );
        }
    }
    if !versioned.is_empty() {
        versioned.extend(repeated);
        return Err(Refused::of(StatusCode::BAD_REQUEST, versioned));
    }
    if repeated.is_empty() {
        Ok(())
    } else {
        Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, repeated))
    }
}

/// Returns the subject of the mapped `entries` and the source key of each, once
/// a commit may follow.
///
/// The `results` are the entries of the Bundle and the places of those settled
/// already. Every check of what mapped stands here, so a trial refuses what a
/// delivery refuses, in the same words.
///
/// # Errors
///
/// Returns the refusals of `Partition::one_subject`, of a result that would
/// be lost ([`super::results::kept`]), of an entry stored under another meaning
/// ([`super::meaning::all_kept`]) and of [`distinct`].
pub(super) fn committable<P>(
    partition: &mut Partition<P>,
    provenance: &Provenance,
    results: (&[Value], &BTreeSet<usize>),
) -> Result<(P, Vec<Option<SourceVersion>>), Refused> {
    let subject = partition.one_subject()?;
    super::results::kept(provenance, results, &partition.mapped)?;
    super::meaning::all_kept(&partition.mapped)?;
    let sources = sources_of(&partition.mapped, provenance);
    distinct(&partition.mapped, &sources)?;
    Ok((subject, sources))
}

/// Makes `entry`, which creates a composition, the first version of it: an order gets its `uid`
/// ([`identified`]), and an entry of results says who provides it ([`explicit`]).
///
/// # Errors
///
/// Returns the refusal of a composition that does not read back.
fn first_version(entry: &mut Mapped) -> Result<(), Refused> {
    let named = identified(&entry.program, &entry.built, None)?;
    let next = explicit(named.as_ref().unwrap_or(&entry.built));
    if *next != entry.built {
        let next = next.into_owned();
        *entry.composition = strict_read(&next)?;
        entry.built = next;
    }
    Ok(())
}

/// What a Bundle changes in an EHR, in the order of its mapped entries.
pub(super) struct Changes {
    /// The resource each entry updates, when it updates one.
    targets: Vec<Option<Update>>,
    /// The version each updating entry follows.
    preceding: Vec<Option<ObjectVersionId>>,
    /// The latest version of each composition that is withdrawn.
    withdrawn: Vec<ObjectVersionId>,
}

/// Returns the refusal of a Bundle only some of whose entries were consumed.
///
/// A transaction is all or nothing (<https://hl7.org/fhir/R4/http.html#transaction>),
/// so the Bundle neither commits its fresh entries nor answers the consumed
/// ones; the refusal names every entry an earlier delivery consumed or
/// committed, as `seen` marks them.
fn partly_consumed(mapped: &[Mapped], seen: &[bool]) -> Refused {
    let mut issues = vec![Issue::error(IssueType::Duplicate).diagnosing(
        "an earlier delivery consumed some entries of this Bundle and not the others, so nothing is committed",
    )];
    for (entry, was_seen) in mapped.iter().zip(seen) {
        if *was_seen {
            issues.push(
                Issue::error(IssueType::Duplicate)
                    .diagnosing("an earlier delivery already consumed this entry")
                    .at(entry.full_url.clone()),
            );
        }
    }
    Refused::of(StatusCode::CONFLICT, issues).with_cause(Cause::ConsumedInPart)
}

/// Returns one outcome per entry, in Bundle order, each mapped entry at the
/// place `placed` gives it.
pub(super) fn outcomes(partition: Partition, placed: Vec<Placed>) -> Vec<EntryOutcome> {
    let mut committed: Vec<Option<Committed>> = partition
        .mapped
        .iter()
        .zip(placed)
        .map(|(entry, place)| {
            let losses = if place.change.is_some() {
                entry.losses.clone()
            } else {
                Vec::new()
            };
            Some(Committed {
                full_url: entry.full_url.clone(),
                resource_type: String::from(entry.inbound.resource_type()),
                template_id: entry.template_id.clone(),
                id: place.id,
                version: place.version,
                change: place.change,
                losses,
                nodes: entry.nodes.clone(),
                several: place.several,
            })
        })
        .collect();
    // NOTE: no specification governs this: our own design; `map_entries` hands
    // each mapped index out once and every caller places each mapped entry, so
    // a slot that finds nothing cannot occur.
    partition
        .pending
        .into_iter()
        .filter_map(|slot| match slot {
            Pending::Skipped(skipped) => Some(EntryOutcome::Skipped(skipped)),
            Pending::Consumed(consumed) => Some(EntryOutcome::Consumed(consumed)),
            Pending::Mapped(index) => committed
                .get_mut(index)
                .and_then(Option::take)
                .map(EntryOutcome::Committed),
        })
        .collect()
}

impl Ingest<'_> {
    /// Maps every entry of `bundle` and commits the mapped ones as one
    /// CONTRIBUTION.
    ///
    /// Every entry is mapped before anything reaches the CDR, so a Bundle
    /// that cannot be mapped in full under `unmapped` commits nothing, and the
    /// refusal names every failing entry by its `fullUrl`. One Bundle writes
    /// into one EHR, so the mapped entries must name one subject: the EHR in
    /// which what it changes stands (`Ingest::changed_in`), and that of the
    /// subject's current pseudonym when it changes nothing. The Bundle's `type`
    /// is the caller's to check.
    ///
    /// Each committed entry records its identity binding and, when it has a
    /// key ([`SourceVersion`]), its consumed source, as a single create does.
    /// A Bundle whose every mapped entry has a key the identity map already
    /// recorded commits nothing and answers [`Commit::AlreadyConsumed`], with
    /// each entry at the composition its first delivery produced; a Bundle
    /// only some of whose entries were consumed is refused, because a
    /// transaction is all or nothing (<https://hl7.org/fhir/R4/http.html#transaction>).
    ///
    /// An entry mapped from a FHIR resource carries no key: a `POST` entry's
    /// id "is ignored" and a `PUT` entry names the facade's own id
    /// (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11.2). An
    /// entry [`Ingest::with_updates`] names updates the resource it names: it
    /// goes into the CONTRIBUTION as a modification following that
    /// composition's latest version, the standing composition with the
    /// entry's item replaced (as [`Ingest::revise_resource`] splices it),
    /// beside the creations of the other entries, and keeps its resource id.
    ///
    /// The commit is two steps. The contribution uid the CDR answers is
    /// recorded against every keyed entry ([`CommittedSource`]) before any
    /// entry is bound; the versions then come from the answer's CONTRIBUTION
    /// or, when it carries none, from the CONTRIBUTION read back by that uid.
    /// A Bundle whose every entry one recorded contribution committed is bound
    /// from that contribution read back, commits nothing and answers
    /// [`Commit::AlreadyConsumed`], so a retry after a failed binding is safe. A
    /// face that finishes a message (`finishing`) gets that contribution with
    /// a refusal, since another message may have stored a part of it meanwhile.
    ///
    /// Every keyed entry is claimed ([`Claims`]) before the identity map is
    /// read and released when the Bundle settles, so of two deliveries of one
    /// Bundle that overlap, the second commits nothing and is refused with a
    /// `409`; sent again after the first settled, it answers as any re-sent
    /// Bundle. No specification governs the redelivery rule: our own design.
    ///
    /// # Errors
    ///
    /// Returns a `422` [`Refused`] naming every entry that does not map (and,
    /// under [`UnmappedEntries::Refuse`], every entry no program maps), a
    /// second subject, two entries with one source key, a Bundle with nothing
    /// to commit, and an EHR that cannot be resolved; a `409` naming every
    /// entry another in-flight delivery holds; a `409` naming every
    /// entry already consumed or committed when not all were; a `409` for an
    /// update of a composition in another EHR, a `422` for two entries that
    /// update one composition, and a `404` for an update whose composition no
    /// longer holds its entry; the CDR's refusal of an updated composition's
    /// read; the CDR's
    /// refusal of the contribution through the status table, naming every
    /// mapped entry; a `500` naming the contribution when it cannot be read
    /// back or its versions cannot bind the entries; and a `500` when the
    /// identity store cannot be read or written.
    ///
    /// [`CommittedSource`]: crate::identity::record::CommittedSource
    /// [`Claims`]: crate::identity::claims::Claims
    pub async fn ingest_bundle(
        &self,
        bundle: &Value,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
    ) -> Result<Ingested, Refused> {
        let entries = bundle
            .get("entry")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let mut partition = self
            .map_entries(entries, unmapped, provenance, &Minted)
            .await;
        let (subject, sources) = committable(&mut partition, provenance, (entries, &self.matched))?;
        nodes::mark_each(
            self.store,
            provenance,
            (entries, &self.attributions),
            &mut partition.mapped,
        )?;
        let subject = &subject;
        let _claim = self
            .claims
            .claim(claim_keys(&sources))
            .map_err(|contended| contended_entries(&partition.mapped, &sources, &contended))?;
        let (known, committed) = self.recorded_of(&sources).await?;
        let consumed = known.iter().flatten().count();
        if consumed > 0 && consumed == known.len() {
            return self.replay(partition, (entries, &known)).await;
        }
        if self.finishes
            && let Some(first) = unbound_of(&known, &committed)
        {
            return Err(self.committed_in(first).await?.unfinished());
        }
        if let Some(first) = one_contribution(&committed) {
            return self.reconcile((partition, entries), &sources, first).await;
        }
        self.unseen(provenance, &partition.mapped, &known, &committed)
            .await?;
        let standing = self.changed_in(subject, &partition.mapped).await?;
        let ehr_id = if let Some(standing) = standing {
            standing
        } else {
            let policy = self.settings.ehr_policy;
            ehr::resolve(&self.client, self.store, subject, policy)
                .await
                .map_err(|error| ehr_refusal(&error))?
                .id
        };
        let Changes {
            targets,
            preceding,
            withdrawn,
        } = self
            .changes(&ehr_id, &mut partition.mapped, provenance)
            .await?;
        let offered: Vec<SubjectIdentifier> = partition
            .mapped
            .iter()
            .flat_map(|mapped| mapped.offered.iter().cloned())
            .collect();
        Box::pin(self.write_subject(&ehr_id, &offered)).await?;
        if let Some(hold) = self.hold
            && !hold
                .begin(&ehr_id)
                .await
                .map_err(|error| store_refusal(&error))?
        {
            return Err(taken_over());
        }
        let (contribution, returned) = self
            .commit_all(
                &ehr_id,
                (&partition.mapped, &preceding, &withdrawn),
                provenance,
            )
            .await?;
        self.record_commitment(&sources, &ehr_id, &contribution)
            .await?;
        let versions = self
            .committed_versions(
                &ehr_id,
                &contribution,
                returned,
                &partition.mapped,
                Scope::Whole,
            )
            .await?;
        let mut placed = self
            .place(&partition.mapped, (&sources, &targets), &ehr_id, versions)
            .await?;
        self.forget_withdrawn(&withdrawn).await?;
        for ((place, prior), entry) in placed.iter_mut().zip(&preceding).zip(&partition.mapped) {
            place.change = Some(change_of(entry, prior.as_ref()));
        }
        let arrived = Arrived::of(&partition.mapped, entries, &self.matched);
        Ok(Ingested {
            ehr_id,
            commit: Commit::Contribution(contribution),
            entries: outcomes(partition, placed),
            arrived,
            leftover: Leftover::default(),
        })
    }

    /// Reads what the Bundle changes and withdraws in the EHR `ehr_id`, and
    /// splices each updating entry of `mapped` into the composition it changes.
    /// It writes nothing.
    ///
    /// # Errors
    ///
    /// Returns the refusals of an update that belongs to another EHR, of two
    /// changes to one composition, and the CDR's refusal of a read.
    pub(super) async fn changes(
        &self,
        ehr_id: &EhrId,
        mapped: &mut [Mapped],
        provenance: &Provenance,
    ) -> Result<Changes, Refused> {
        let targets = self.targets(mapped);
        let preceding = self.preceding(ehr_id, mapped, &targets, provenance).await?;
        let withdrawn = self.standing_versions(ehr_id, &self.withdrawals).await?;
        Ok(Changes {
            targets,
            preceding,
            withdrawn,
        })
    }

    /// Returns what each entry of `mapped` updates, when it updates something.
    pub(super) fn targets(&self, mapped: &[Mapped]) -> Vec<Option<Update>> {
        mapped
            .iter()
            .map(|entry| self.updates.get(&entry.position).cloned())
            .collect()
    }

    /// Refuses the first entry of `mapped` that updates a resource, for a
    /// subject who has no pseudonym and so no EHR: the resource is in another
    /// one.
    pub(super) fn no_update(&self, mapped: &[Mapped]) -> Result<(), Refused> {
        mapped
            .iter()
            .find(|entry| self.updates.contains_key(&entry.position))
            .map_or(Ok(()), |entry| Err(in_another_ehr(entry)))
    }

    /// Returns what the identity map records of each of `sources`, in order:
    /// what consumed it, and the contribution that committed it.
    pub(super) async fn recorded_of(
        &self,
        sources: &[Option<SourceVersion>],
    ) -> Result<(Vec<Option<ConsumedSource>>, Vec<Option<CommittedSource>>), Refused> {
        let mut known = Vec::with_capacity(sources.len());
        let mut committed = Vec::with_capacity(sources.len());
        for source in sources {
            let recorded = match source {
                Some(source) => self.recorded(source).await?,
                None => Recorded::default(),
            };
            known.push(recorded.consumed);
            committed.push(recorded.committed);
        }
        Ok((known, committed))
    }

    /// Refuses a Bundle an earlier delivery consumed or committed a part of,
    /// a message whose number its sender used before for another one, and one whose patient is not
    /// surely the one who has the number ([`Self::storing_nothing_for`]).
    pub(super) async fn unseen(
        &self,
        provenance: &Provenance,
        mapped: &[Mapped],
        known: &[Option<ConsumedSource>],
        committed: &[Option<CommittedSource>],
    ) -> Result<(), Refused> {
        let seen: Vec<bool> = known
            .iter()
            .zip(committed)
            .map(|(recorded, contribution)| recorded.is_some() || contribution.is_some())
            .collect();
        if seen.contains(&true) {
            return Err(partly_consumed(mapped, &seen));
        }
        if let Provenance::Message { key, .. } = provenance
            && !key.is_of_the_rest()
        {
            // The number of a rest is its own, since a part of it is stored under it.
            self.unused_number(key).await?;
        }
        self.refuse_the_unsure()
    }

    /// Refuses the message `key` names when its sender used the number for a
    /// message the map consumed. The caller read none of this message's own
    /// entries there, so the one that stands is another.
    ///
    /// # Errors
    ///
    /// Returns that refusal, a `409` with [`Cause::NumberReused`], and the one
    /// of a map that cannot be read.
    pub async fn unused_number(&self, key: &MessageKey) -> Result<(), Refused> {
        let held = self
            .store
            .consumed_versions(&key.entry(0))
            .await
            .map_err(|error| store_refusal(&error))?;
        if held.is_empty() {
            return Ok(());
        }
        Err(Refused::new(
            StatusCode::CONFLICT,
            Issue::error(IssueType::Duplicate).diagnosing(
                "this sender's earlier message with the same MSH-10 was committed and its content differs, so nothing of this one is committed",
            ),
        )
        .with_cause(Cause::NumberReused))
    }

    /// Returns the version each mapped entry's commit follows: the latest
    /// version of the composition `targets` names for it, or nothing for an
    /// entry that creates one, and splices each updating entry into the
    /// composition that version holds. An order an entry creates gets its `uid`
    /// here ([`identified`]).
    ///
    /// An updated composition must live in `ehr_id`, and one
    /// composition takes one new version per contribution, since each
    /// `UpdateVersion` names the one version it follows
    /// (`ehr-codegen.openapi.yaml`, `UpdateVersion.preceding_version_uid`).
    pub(super) async fn preceding(
        &self,
        ehr_id: &EhrId,
        mapped: &mut [Mapped],
        targets: &[Option<Update>],
        provenance: &Provenance,
    ) -> Result<Vec<Option<ObjectVersionId>>, Refused> {
        let mut containers: BTreeSet<String> = self
            .withdrawals
            .iter()
            .map(|container| container.value().to_owned())
            .collect();
        let mut preceding = Vec::with_capacity(targets.len());
        for (entry, target) in mapped.iter_mut().zip(targets) {
            let Some(update) = target else {
                first_version(entry)?;
                preceding.push(None);
                continue;
            };
            let binding = &update.binding;
            let container = binding
                .container(&update.id)
                .map_err(|error| stored_identifier(&error))?;
            self.changeable(&container).await?;
            if binding.ehr_id != ehr_id.as_str() {
                return Err(in_another_ehr(entry));
            }
            if !containers.insert(binding.versioned_object_uid.clone()) {
                return Err(Refused::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Issue::error(IssueType::Duplicate)
                        .diagnosing(
                            "another part of this transaction changes the same composition, and a contribution carries one version of it",
                        )
                        .at(entry.full_url.clone()),
                ));
            }
            let (latest, standing) = self.followed((ehr_id, &container), update).await?;
            let correction = self.corrections.get(&entry.position);
            let revision = Revision {
                ehr_id,
                container: &container,
                preceding: &latest,
                standing: &standing,
                entry_path: &binding.entry_path,
                withheld: update.withheld,
            };
            self.written_as_it_stands(entry, &revision, provenance)
                .await?;
            entry.corrects = correction.is_some_and(|correction| correction.corrects);
            let before = correction.map(|_| canonical_of(&standing, &entry.built));
            let before = before.transpose()?;
            let before = before.as_ref().map(implied);
            let part = correction.and_then(|correction| correction.part.as_ref());
            let spliced = if let Some((part, before)) = part.zip(before.as_ref()) {
                as_the_record_stands(nodes::corrected(before, entry, part)?, before)
            } else {
                let sent = Sent {
                    document: entry.inbound.document(),
                    built: &entry.built,
                    arrived: &entry.arrived,
                    place_filled: self
                        .attributions
                        .get(&entry.full_url)
                        .is_some_and(|named| named.place_filled),
                    quoted: entry.inbound.quoted(),
                };
                let replaced = Box::pin(self.replaced(&entry.program, &revision, sent))
                    .await
                    .map_err(|refused| refused.at(&entry.full_url))?;
                entry.losses = replaced.beside(&entry.losses);
                replaced.composition
            };
            let spliced = match before {
                Some(before) => {
                    let spliced = if entry.inbound.resource_type() == ALLERGY {
                        by_who_says_it(spliced, &entry.built)
                    } else {
                        authored(&before, spliced, &entry.built)?
                    };
                    files::settled(&before, spliced, entry)?
                }
                None => spliced,
            };
            let spliced = explicit(&spliced).into_owned();
            *entry.composition = strict_read(&spliced)?;
            entry.built = spliced;
            preceding.push(Some(latest));
        }
        Ok(preceding)
    }

    /// Maps `entry` again where the record that `revision` updates asks for it: under the root its
    /// entry sits at, without what quotes that entry, and without what the template of the record
    /// has no place for ([`super::fitted`]).
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`writing_under`], of the CDR and of the mapping, and
    /// that of an entry which the record would give back in another meaning
    /// ([`super::meaning::all_kept`]).
    async fn written_as_it_stands(
        &self,
        entry: &mut Mapped,
        revision: &Revision<'_>,
        provenance: &Provenance,
    ) -> Result<(), Refused> {
        let (rooted, _) = writing_under(&entry.program, revision)?;
        let unquoted = super::replace::quoted::without(&entry.inbound, &rooted, revision)?;
        let is_quoting = unquoted.is_some();
        if let Some(unquoted) = unquoted {
            entry.inbound = unquoted;
        }
        let fitted = self
            .fitted(
                &entry.inbound,
                &rooted,
                revision,
                (&entry.built, &entry.arrived),
            )
            .await
            .map_err(|refused| refused.at(&entry.full_url))?;
        let is_fitted = fitted.is_some();
        let told = fitted.map_or_default(|(inbound, told)| {
            entry.inbound = inbound;
            told
        });
        if is_quoting
            || is_fitted
            || rooted.program().inbound_place() != entry.program.program().inbound_place()
        {
            let order = self.order_under(&rooted, revision).await?;
            self.rebuild(entry, rooted, provenance, &order).await?;
            super::meaning::all_kept(std::slice::from_ref(entry))?;
        }
        entry.losses.extend(told);
        Ok(())
    }

    /// Commits every mapped entry, and the deletion that follows each version
    /// of `withdrawn`, as one CONTRIBUTION, and returns its uid with what the
    /// answer carried.
    ///
    /// Each entry goes in as one `UpdateVersion` (`ehr-codegen.openapi.yaml`,
    /// `NewContribution.versions`): a creation when `preceding` names nothing
    /// for it, and otherwise a modification whose `preceding_version_uid` is
    /// the version `preceding` names, so the CDR refuses a stale one.
    ///
    /// A `201` whose body is neither schema the operation admits still named
    /// the committed contribution, so it answers as one that returned nothing
    /// and the versions are read back.
    ///
    /// A message names its contribution itself ([`MessageKey::contribution`]).
    /// When the answer is lost, or the CDR says it holds that uid or a later version, the
    /// contribution is looked for, and one that is there was committed. A face that
    /// finishes a message from it ([`Self::finishing`]) gets it with the refusal, since
    /// other messages may have been stored between the two.
    pub(super) async fn commit_all(
        &self,
        ehr_id: &EhrId,
        (mapped, preceding, withdrawn): (&[Mapped], &[Option<ObjectVersionId>], &[ObjectVersionId]),
        provenance: &Provenance,
    ) -> Result<(ContributionUid, Returned<Contribution>), Refused> {
        self.refuse_the_unsure()?;
        let named = match provenance {
            Provenance::Message { key, .. } => Some(key.contribution(self.store)),
            Provenance::EachResource => None,
        };
        let contribution = self.change_set((mapped, preceding, withdrawn), named.as_deref())?;
        let answered = match self
            .client
            .create_contribution(ehr_id, &contribution, Prefer::Representation)
            .await
        {
            Ok(answered) => answered,
            Err(CdrError::CommittedBody {
                contribution_uid, ..
            }) => return Ok((contribution_uid, Returned::Minimal)),
            Err(error) if error.upstream_status() == Some(StatusCode::PRECONDITION_FAILED) => {
                // NOTE: ITS-REST 1.1.0, contribution_create, lists no 412; the reference CDR answers
                // it for a version that is no longer the latest, as composition_update does.
                if let Some(held) = self.held_already(ehr_id, provenance).await? {
                    return Ok((held, Returned::Minimal));
                }
                let cause = if preceding.iter().any(Option::is_some) {
                    Cause::ChangedSince
                } else {
                    Cause::WrittenSince
                };
                return Err(cdr_refusal(&error).with_cause(cause));
            }
            Err(error) => {
                let refused = error
                    .upstream_status()
                    .is_some_and(|status| status.is_client_error());
                if refused {
                    return Err(of_contribution(&error, mapped));
                }
                return match self.held_already(ehr_id, provenance).await {
                    Ok(Some(held)) => Ok((held, Returned::Minimal)),
                    Err(finished) if finished.earlier().is_some() => Err(finished),
                    Ok(None) | Err(_) => Err(cdr_refusal(&error)),
                };
            }
        };
        match answered.outcome {
            ContributionCreateOutcome::Created { body, headers } => {
                let contribution_uid = crate::cdr::contribution_uid_from_etag(
                    "contribution_create",
                    StatusCode::CREATED,
                    headers.etag.as_deref(),
                )
                .map_err(|error| cdr_refusal(&error))?;
                let returned = crate::cdr::returned(body, Prefer::Representation);
                Ok((contribution_uid, returned))
            }
            ContributionCreateOutcome::NoContent { headers } => {
                let contribution_uid = crate::cdr::contribution_uid_from_etag(
                    "contribution_create",
                    StatusCode::NO_CONTENT,
                    headers.etag.as_deref(),
                )
                .map_err(|error| cdr_refusal(&error))?;
                Ok((contribution_uid, Returned::Minimal))
            }
            ContributionCreateOutcome::BadRequest { body } => Err(refuse_all(
                mapped,
                &status::BAD_REQUEST,
                StatusCode::BAD_REQUEST,
                &body,
            )),
            ContributionCreateOutcome::NotFound { body } => Err(refuse_all(
                mapped,
                &status::NOT_FOUND,
                StatusCode::NOT_FOUND,
                &body,
            )),
            ContributionCreateOutcome::Conflict { body } => {
                if let Some(held) = self.held_already(ehr_id, provenance).await? {
                    return Ok((held, Returned::Minimal));
                }
                Err(refuse_all(
                    mapped,
                    &status::PRECONDITION_FAILED,
                    StatusCode::CONFLICT,
                    &body,
                ))
            }
        }
    }

    /// Returns the contribution that commits `mapped`, each after its version in
    /// `preceding`, and deletes `withdrawn`, under the uid `named` when there is
    /// one.
    fn change_set(
        &self,
        (mapped, preceding, withdrawn): (&[Mapped], &[Option<ObjectVersionId>], &[ObjectVersionId]),
        named: Option<&str>,
    ) -> Result<NewContribution, Refused> {
        let system_id = &self.settings.system_id;
        let versions: Vec<UpdateVersion<Versionable>> = mapped
            .iter()
            .zip(preceding)
            .map(|(entry, prior)| UpdateVersion {
                preceding_version_uid: prior.clone(),
                signature: None,
                lifecycle_state: commit::lifecycle_state(VersionLifecycleState::Complete),
                attestations: None,
                data: Some(Versionable::Composition(entry.composition.as_ref().clone())),
                commit_audit: commit::audit(
                    change_of(entry, prior.as_ref()),
                    system_id,
                    &self.committer,
                ),
                additional_properties: BTreeMap::new(),
            })
            .chain(withdrawn.iter().map(|version| self.deletion(version)))
            .collect();
        let changes: Vec<commit::Change> = mapped
            .iter()
            .zip(preceding)
            .map(|(entry, prior)| change_of(entry, prior.as_ref()))
            .chain(withdrawn.iter().map(|_| commit::Change::Deleted))
            .collect();
        let change = aggregate(&changes);
        let uid = named.map(HierObjectId::new).transpose();
        Ok(NewContribution {
            uid: uid.map_err(|error| stored_identifier(&error))?,
            versions,
            audit: commit::audit(change, system_id, &self.committer),
            additional_properties: BTreeMap::new(),
        })
    }

    /// Returns the uid of the contribution of an earlier commit of the message
    /// `provenance` names, when the CDR holds it in the EHR `ehr_id`.
    ///
    /// # Errors
    ///
    /// Returns that commit with the refusal for a face that finishes the message from
    /// it, and to that face the refusal of a CDR that has no answer now.
    async fn held_already(
        &self,
        ehr_id: &EhrId,
        provenance: &Provenance,
    ) -> Result<Option<ContributionUid>, Refused> {
        let Provenance::Message { key, .. } = provenance else {
            return Ok(None);
        };
        match self.earlier(key, [ehr_id]).await {
            Ok(Some(earlier)) if self.finishes => Err(earlier.unfinished()),
            Ok(found) => Ok(found.map(|earlier| earlier.uid)),
            Err(refused) if self.finishes && !is_refused_for_good(&refused) => Err(refused),
            // NOTE: no specification governs this: our own design; where the CDR does not say, the
            // refusal of the commit stands.
            Err(_refused) => Ok(None),
        }
    }
}
