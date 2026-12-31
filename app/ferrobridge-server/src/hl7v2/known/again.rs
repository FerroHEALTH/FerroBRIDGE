// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that comes again after the answer to its first delivery was lost, while
//! later messages stored a part of what it says.
//!
//! The CDR is asked for the CONTRIBUTION of the message where it refuses to take that
//! uid again, and where the record leaves nothing of the message to store. When it is
//! there, what it holds is bound and nothing is stored. A composition of it that later
//! messages did not know of is told and listed, since the record may hold it twice, and
//! so is what the first delivery was stored without. No specification governs this: our
//! own design.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::allergy_words::Word;
use super::answer::{DIFFERS_BEFORE, LEFT_OUT_BEFORE, NOT_WITHDRAWN};
use super::beside::Beside;
use super::open::Open;
use super::underway::Held;
use super::{Note, Settling, Unsettled, ehrs_of, is_unknown};
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::Facade;
use crate::facade::ingest::finish::{Earlier, is_refused_for_good};
use crate::facade::ingest::{Cause, Ingest, Ingested, Provenance, Refused, SkipReason};
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::{Ready, Run};
use crate::identity::PersonId;
use crate::identity::allergy::Allergies;
use crate::identity::placed::{Digest, Key};
use crate::identity::store::StoreError;

/// The R4 type a visit is.
const VISIT: &str = "Encounter";

/// Returns what a person calls what is stored as the R4 type `resource_type`.
fn kind_of(resource_type: &str) -> &'static str {
    match resource_type {
        "AllergyIntolerance" => "allergy",
        "Immunization" => "vaccination",
        "DocumentReference" => "letter",
        _ => "part of the message",
    }
}

/// Returns how a message settles for which the state store answered with `error`.
fn unread(error: &StoreError) -> Settled {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "what an earlier delivery of a message left could not be read");
    Settled::Unstored
}

/// What earlier deliveries of a message stored of it.
#[derive(Debug, Default)]
pub(super) struct Before {
    /// How many entries the message has.
    pub(super) count: usize,
    /// The places of the entries that were stored.
    pub(super) stored: BTreeSet<usize>,
    /// The EHRs they were stored in.
    pub(super) ehrs: Vec<EhrId>,
}

impl Before {
    /// Reads what of the message whose maps wrote `bundle`, and which `provenance` names, was
    /// stored before. That is nothing where a commit of it is not bound yet: it is finished
    /// first, as one message.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the identity map cannot be read.
    pub(super) async fn of(
        facade: &Facade,
        bundle: &Value,
        provenance: &Provenance,
    ) -> Result<Self, StoreError> {
        let mut before = Self::default();
        let Provenance::Message { key, .. } = provenance else {
            return Ok(before);
        };
        let entries = bundle.get("entry").and_then(Value::as_array);
        before.count = entries.map_or(0, <[Value]>::len);
        let keys: Vec<_> = (0..before.count).map(|place| key.entry(place)).collect();
        let delivered = facade.store().delivered(&keys).await?;
        if !delivered.is_bound || delivered.is_unfinished {
            return Ok(before);
        }
        for (place, key) in keys.iter().enumerate() {
            if let Some(consumed) = facade.store().consumed(key).await? {
                let ehr = consumed.ehr()?;
                before.stored.insert(place);
                if !before.ehrs.contains(&ehr) {
                    before.ehrs.push(ehr);
                }
            }
        }
        Ok(before)
    }

    /// Whether the patient whose EHRs are `ehrs` has not each EHR a part was stored in.
    pub(super) fn is_elsewhere(&self, ehrs: &[EhrId]) -> bool {
        !self.ehrs.iter().all(|one| ehrs.contains(one))
    }
}

/// Returns each pseudonym of the patient `bundle` names, the current one first, and their EHRs as
/// [`ehrs_of`] does: neither for a patient the identity source does not know.
async fn whose_ehrs(
    ingest: &Ingest<'_>,
    bundle: &Value,
) -> Result<(Vec<PersonId>, Vec<EhrId>), Unsettled> {
    let patients = of_kind(bundle, "Patient");
    let Some((_, _, patient)) = patients.first() else {
        return Ok((Vec::new(), Vec::new()));
    };
    match ingest.pseudonyms_and_ehrs(patient).await {
        Ok(whose) => Ok(whose),
        Err(refused) if is_unknown(&refused) => Ok((Vec::new(), Vec::new())),
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

impl Settling<'_> {
    /// Returns the EHRs of the patient of `bundle` that its allergies are held against. The ones
    /// the number names now, or, where an earlier delivery of the message that `provenance` names
    /// was stored in the record of somebody else, those of that delivery.
    ///
    /// # Errors
    ///
    /// Returns [`Unsettled`] for a map or an identity source that did not answer.
    pub(super) async fn ehrs_of_allergies(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        (bundle, provenance): (&Value, &Provenance),
        run: Run,
    ) -> Result<Vec<EhrId>, Unsettled> {
        if run == Run::Trial {
            return ehrs_of(ingest, bundle, run).await;
        }
        let (persons, now) = whose_ehrs(ingest, bundle).await?;
        let before = Before::of(facade, bundle, provenance).await?;
        // NOTE: no specification governs this: our own design; what another person has says
        // nothing of the patient the message was about, so it is held against their record.
        self.allergies.is_elsewhere = before.is_elsewhere(&now);
        // Who has no record yet is known by the pseudonym alone.
        let (persons, ehrs) = if self.allergies.is_elsewhere {
            (Vec::new(), before.ehrs.clone())
        } else {
            (persons, now)
        };
        let store = facade.store();
        let records = ehrs.iter().map(|ehr| Key::of_ehr::<Allergies>(store, ehr));
        let persons = persons.iter().map(|one| {
            let name = format!("{}|{}", one.namespace(), one.id());
            Key::of_name::<Allergies>(store, &name)
        });
        let keys = records.chain(persons);
        self.allergies.records = keys.map(|key| Digest::of(key.digest())).collect();
        self.allergies.before = before;
        Ok(ehrs)
    }
}

impl Face {
    /// Returns the `fullUrl` of each entry of the message that is `ready` which is bound to
    /// what a delivery of it committed.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the identity map cannot be read.
    pub(in crate::hl7v2) async fn bound_entries(
        &self,
        ready: &Ready,
    ) -> Result<BTreeSet<String>, Settled> {
        let mut bound = BTreeSet::new();
        let Provenance::Message { key, .. } = &ready.provenance else {
            return Ok(bound);
        };
        let entries = ready.bundle.get("entry").and_then(Value::as_array);
        for (position, entry) in entries.unwrap_or_default().iter().enumerate() {
            let delivered = self.facade.store().delivered(&[key.entry(position)]).await;
            let url = entry.get("fullUrl").and_then(Value::as_str);
            if let Some(url) = url.filter(|_| delivered.as_ref().is_ok_and(|one| one.is_bound)) {
                bound.insert(url.to_owned());
            }
            delivered.map_err(|error| unread(&error))?;
        }
        Ok(bound)
    }

    /// Returns the commit of an earlier delivery of the message that is `ready`, which
    /// was `refused` now, `None` when there is none.
    ///
    /// The refusal names it where the CDR holds the uid of the message. Where nothing is
    /// left to store, the CDR is asked with `ingest`: a letter, a vaccination, an allergy
    /// or a visit can stand by this message and by another one. A CDR that refuses that
    /// question for good holds up no message. The inner refusal is the one of a CDR or an
    /// identity source that has no answer now.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the identity map cannot be read.
    pub(in crate::hl7v2) async fn earlier_of(
        &self,
        refused: &Refused,
        ingest: &Ingest<'_>,
        (known, ready, visited): (&Settling<'_>, &Ready, bool),
    ) -> Result<Result<Option<Arc<Earlier>>, Refused>, Settled> {
        if let Some(earlier) = refused.earlier() {
            return Ok(Ok(Some(Arc::clone(earlier))));
        }
        let Provenance::Message { key, .. } = &ready.provenance else {
            return Ok(Ok(None));
        };
        if refused.cause() != Some(Cause::NothingMapped) || !(visited || known.meets()) {
            return Ok(Ok(None));
        }
        let delivered = self.delivered(&ready.bundle, key).await?;
        if delivered.is_bound && !delivered.is_unfinished {
            return Ok(Ok(None));
        }
        let ehrs = match ehrs_of(ingest, &ready.bundle, Run::Delivery).await {
            Ok(ehrs) => ehrs,
            // Nothing is stored for a patient the identity source does not take.
            Err(Unsettled::Upstream(refused)) if refused.status().is_client_error() => Vec::new(),
            Err(Unsettled::Upstream(refused)) => return Ok(Err(refused)),
            Err(Unsettled::State(error)) => return Err(unread(&error)),
            Err(Unsettled::Refused(refusal)) => return Err(Settled::Known(refusal)),
        };
        Ok(match ingest.earlier(key, &ehrs).await {
            Ok(earlier) => Ok(earlier.map(Arc::new)),
            Err(refused) if is_refused_for_good(&refused) => {
                tracing::warn!(status = ?refused.upstream(), "the CDR does not let the bridge read a contribution, so whether an earlier delivery of a message stands beside a later one is not told");
                Ok(None)
            }
            Err(refused) => Err(refused),
        })
    }
}

/// Where something of a message that is not stored is shown.
struct Shown {
    /// The field.
    at: Location,
    /// What a person finds it at its sender by.
    who: String,
    /// What the queue knows it by.
    key: String,
    /// What its sender is told of an allergy the first delivery was stored without.
    missing: Option<Note>,
}

impl Settling<'_> {
    /// Has `underway` hold all that an earlier delivery of the message claimed for its
    /// allergies, so that it is let go of with the rest.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the state store does not answer.
    pub(in crate::hl7v2) async fn take_back(&self, underway: &Held) -> Result<(), Settled> {
        let taken = underway.take_back(&self.names).await;
        taken.map_err(|error| unread(&error))
    }

    /// Tells what `ingested`, finished from an earlier delivery of the message, found
    /// that the sender or a person has to know.
    ///
    /// Nothing is told of what an earlier commit of the message holds, the entries `held`.
    pub(in crate::hl7v2) fn tell(&mut self, ingested: &Ingested, held: &BTreeSet<String>) {
        self.forget_changed();
        let leftover = ingested.leftover();
        let removed: BTreeSet<String> = (self.allergies.removals.iter())
            .map(|(_, one)| one.container().value().to_owned())
            .collect();
        for visit in leftover.undeleted.difference(&removed) {
            let (code, reason) = NOT_WITHDRAWN;
            let at = Location::segment("PV1", 1).with_field(19);
            self.notes.push((at, Note::NotWithdrawn));
            self.open.push(Open {
                key: format!("{code}/{visit}"),
                code,
                reason: Cow::Borrowed(reason),
                composition: Some(visit.clone()),
            });
        }
        self.turn_away_changes(Word::NotChanged, |_, container| {
            leftover.unmade.contains(container)
        });
        self.tell_unstored(ingested, held);
        let written_since = (ingested.committed()).filter(|one| {
            // The visit has rows of its own, which say who wrote it last.
            one.resource_type != VISIT && ingested.is_written_since(one)
        });
        let apart = leftover.apart.iter().filter(|one| one.stands_alone());
        let versions = (apart.map(|one| (one.resource_type.as_str(), &one.version)))
            .chain(written_since.map(|one| (one.resource_type.as_str(), &one.version)))
            .collect::<Vec<_>>();
        if versions.is_empty() {
            return;
        }
        let at = Location::segment("MSH", 1).with_field(10);
        self.notes.push((at.clone(), Note::Unacknowledged));
        self.open
            .extend(versions.into_iter().map(|(kind, version)| {
                let beside = if kind == VISIT {
                    Beside::Visit(None)
                } else {
                    Beside::Unacknowledged(kind_of(kind))
                };
                beside.told(at.clone(), "", version).open
            }));
    }

    /// Tells what of the message `ingested` did not find in the earlier delivery.
    fn tell_unstored(&mut self, ingested: &Ingested, held: &BTreeSet<String>) {
        let uid = ingested
            .contribution()
            .map_or_default(ContributionUid::as_str);
        for one in (ingested.skipped()).filter(|one| !held.contains(&one.full_url)) {
            let (note, (code, reason)) = match one.reason {
                SkipReason::LeftOutBefore => (Note::LeftOutBefore, LEFT_OUT_BEFORE),
                SkipReason::DiffersBefore => (Note::DiffersBefore, DIFFERS_BEFORE),
                _ => continue,
            };
            let shown = self.shown(&one.full_url, uid);
            // A change of an allergy that was not made is told in its own words.
            if shown.is_none() && one.resource_type == "AllergyIntolerance" {
                continue;
            }
            let Shown {
                at,
                who,
                key,
                missing,
            } = shown.unwrap_or_else(|| {
                let at = match one.resource_type.as_str() {
                    VISIT => Location::segment("PV1", 1).with_field(19),
                    _ => Location::segment("MSH", 1).with_field(10),
                };
                Shown {
                    at,
                    who: String::new(),
                    key: format!("{uid}/{}", one.resource_type),
                    missing: None,
                }
            });
            let (note, reason) = match missing {
                Some(
                    missing @ Note::Missing {
                        word, is_change, ..
                    },
                ) if note == Note::LeftOutBefore => (missing, word.said(is_change)),
                _ => (note, Cow::Borrowed(reason)),
            };
            self.open.push(Open {
                key: format!("{key}/{code}"),
                code,
                reason: Cow::Owned(format!("{who}{reason}")),
                composition: None,
            });
            let segment = (at.segment.to_string(), at.sequence);
            self.allergies.handled.push(segment);
            self.notes.push((at, note));
        }
    }

    /// Returns where the entry `url` of the message stored in `uid` is shown, for one
    /// that was to be stored.
    fn shown(&self, url: &str, uid: &str) -> Option<Shown> {
        let mut allergies = self.allergies.pending.iter();
        if let Some((at, fields, key, missing)) = allergies.find_map(|step| step.shown_for(url)) {
            return Some(Shown {
                at,
                who: format!("{fields}: "),
                key: key.to_owned(),
                missing: Some(missing),
            });
        }
        let doses = self.doses.iter().map(|one| (&one.url, &one.at));
        let document = self.document.iter();
        let document = document.map(|(_, one)| (&one.url, &one.at));
        let mut others = doses.chain(document);
        let (_, at) = others.find(|(of, _)| *of == url)?;
        Some(Shown {
            at: at.clone(),
            who: String::new(),
            key: format!("{uid}/{}-{}", at.segment, at.sequence),
            missing: None,
        })
    }
}
