// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message leaves in the record: who and what its compositions name,
//! the visit it changes, and the import record of what was committed.

use std::net::SocketAddr;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;
use fhirconnect::engine::origin::ItemId;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::{Cause, Ingest, Ingested, Provenance, Refused};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction;
use crate::hl7v2::exchange::{Ready, Run, local, references_of};
use crate::hl7v2::visit::stored;
use crate::hl7v2::{Face, Routed, origin, sending_facility};
use crate::identity::message::MessageKey;

/// The place of one import record in the audit outbox, when it has one.
pub(super) type Place = Option<Box<dyn ihe_atna::balp::Reserved>>;

/// What one message committed, as its import record names it.
pub(super) struct Stored<'a> {
    /// The EHR.
    ehr_id: &'a EhrId,
    /// The versions.
    versions: Vec<crate::audit::hl7v2::Imported<'a>>,
}

impl<'a> Stored<'a> {
    /// Returns what `ingested` committed, `None` when it committed nothing.
    fn of(ingested: &'a Ingested) -> Option<Self> {
        ingested.contribution()?;
        Some(Self {
            ehr_id: ingested.ehr_id(),
            versions: ingested
                .committed()
                .map(|committed| crate::audit::hl7v2::Imported {
                    version: committed.version.value(),
                    template_id: &committed.template_id,
                })
                .collect(),
        })
    }

    /// Returns the visit `alone` withdrew, `None` when it was withdrawn
    /// already.
    fn withdrawn(alone: &'a stored::Alone) -> Option<Self> {
        alone.withdrawn.contribution.as_ref()?;
        Some(Self {
            ehr_id: &alone.ehr_id,
            versions: alone
                .withdrawn
                .versions
                .iter()
                .map(|version| crate::audit::hl7v2::Imported {
                    version: version.value(),
                    template_id: &alone.template_id,
                })
                .collect(),
        })
    }
}

/// One try to commit a message.
pub(super) struct Attempt<'f, 'i> {
    /// What its results do to the ones stored before.
    pub(super) results: correction::stored::Settling<'f>,
    /// An ingest that changes what it changed, for the visit of the message.
    pub(super) ingest: Ingest<'i>,
    /// What came of it.
    pub(super) outcome: Result<Ingested, Refused>,
}

/// Whether `tried` was refused because the identity source does not know the
/// patient.
pub(super) fn waits(tried: &Result<Attempt<'_, '_>, Settled>) -> bool {
    let refused = match tried {
        Ok(attempt) => attempt.outcome.as_ref().err(),
        Err(Settled::Refused(refused)) => Some(refused),
        Err(_) => None,
    };
    refused.and_then(Refused::cause) == Some(Cause::PatientUnknown)
}

/// Returns MSH-3 and MSH-4 of the sender, as its route names them.
pub(super) fn sender_of(routed: &Routed) -> (&str, &str) {
    let route = &routed.route;
    (&route.sending_application, &route.sending_facility)
}

/// Returns `ingest` naming what `message` says of its compositions: the system
/// it came from, the numbers it gave them, who is responsible for them, and the
/// visit they change. `control` is the item of the message itself.
pub(super) fn attributed<'a>(
    ingest: Ingest<'a>,
    message: &Message,
    responsible: origin::Responsible,
    (control, visit): (ItemId, Option<&stored::Due>),
) -> Ingest<'a> {
    let origin::Responsible {
        facility,
        composer,
        device_id,
    } = responsible;
    let sending = origin::sending_system(message);
    let mut items = (origin::order_numbers(message), vec![control]);
    if let Some(visit) = visit {
        visit.name(&mut items, sending.as_deref());
    }
    let mut ingest = ingest
        .with_originating_system(device_id.or(sending))
        .with_item_ids(items.0, items.1)
        .with_parties(
            facility.map(|facility| facility.party),
            origin::performing_organisation(message),
        );
    if let Some(composer) = composer {
        ingest = ingest.with_composer(composer);
    }
    match visit {
        Some(visit) => visit.applied(ingest),
        None => ingest,
    }
}

impl Face {
    /// Settles what the results of `message`, which is `ready`, do to the ones
    /// stored before, through an ingest `made` for each question. A trial asks
    /// the same and holds nothing up.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when its results are refused, or when
    /// its sender used its number before for another message.
    pub(super) async fn results<'i>(
        &self,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        (message, ready): (&Message, &Ready),
        (routed, run): (&Routed, Run),
    ) -> Result<correction::stored::Settling<'_>, Settled> {
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let ingest = made();
        let settled = correction::stored::settle(
            &self.facade,
            &ingest,
            (message, &ready.bundle, &zones),
            (sender_of(routed), run),
        )
        .await;
        let meets = match &settled {
            Ok(settling) => settling.meets(),
            Err(unsettled) => matches!(unsettled, correction::refusal::Unsettled::Refused(_)),
        };
        if meets && let Provenance::Message { key, .. } = &ready.provenance {
            // NOTE: no specification governs this: our own design; a message stored before is
            // answered as the first time, also when a later one changed its results since.
            if self.stored_before(&ready.bundle, key).await? {
                return Ok(correction::stored::Settling::default());
            }
            // A number its sender used before is the first fault, whatever the results say.
            let judged = ingest.unused_number(key).await;
            judged.map_err(Settled::Refused)?;
        }
        let mut settling = settled.map_err(|unsettled| match unsettled {
            correction::refusal::Unsettled::Refused(refusal) => Settled::Results(refusal),
            correction::refusal::Unsettled::Upstream(refused) => Settled::Refused(refused),
            correction::refusal::Unsettled::State(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "where the results of an order stand could not be read");
                Settled::Unstored
            }
        })?;
        if settling.meets() {
            let references = references_of(&settling.stated(&ready.bundle));
            let applied = settling
                .apply_to(made().uncounted())
                .with_references(&references);
            let unmapped = routed.mllp().unmapped_entries.into();
            settling
                .compare(&applied, (&ready.bundle, unmapped, &ready.provenance))
                .await
                .map_err(Settled::Refused)?;
        }
        Ok(settling)
    }

    /// Settles what the results of a message do and commits it, through an
    /// ingest `made` for each question.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when its results are refused.
    pub(super) async fn attempt<'i>(
        &self,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        (message, ready): (&Message, &Ready),
        routed: &Routed,
    ) -> Result<Attempt<'_, 'i>, Settled> {
        let results = self
            .results(made, (message, ready), (routed, Run::Delivery))
            .await?;
        let ingest = results.apply_to(made());
        let unmapped = routed.mllp().unmapped_entries.into();
        let stated = results.stated(&ready.bundle);
        // A report reads its results through its references, so these say what is stated too.
        let references = references_of(&stated);
        let outcome = results
            .apply_to(made())
            .with_references(&references)
            .ingest_bundle(&stated, unmapped, &ready.provenance)
            .await;
        Ok(Attempt {
            results,
            ingest,
            outcome,
        })
    }

    /// Whether an earlier delivery of the message `key` names, whose maps wrote
    /// `bundle`, was stored.
    async fn stored_before(&self, bundle: &Value, key: &MessageKey) -> Result<bool, Settled> {
        let entries = bundle.get("entry").and_then(Value::as_array);
        for position in 0..entries.map_or(0, <[Value]>::len) {
            let found = self.facade.store().consumed(&key.entry(position)).await;
            match found {
                Ok(None) => {}
                Ok(Some(_)) => return Ok(true),
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether a message was stored before could not be read");
                    return Err(Settled::Unstored);
                }
            }
        }
        Ok(false)
    }

    /// Reads what `message` does to its visit, and puts what is stored of it in
    /// `bundle`.
    pub(super) async fn visit(
        &self,
        client: &CdrClient,
        message: &Message,
        routed: &Routed,
        bundle: &mut Value,
    ) -> Result<Option<stored::Due>, stored::Fault> {
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        stored::due(
            (&self.facade, client),
            (message, &zones),
            sender_of(routed),
            bundle,
        )
        .await
    }

    /// Takes the place of the import record of one message, `None` without an
    /// access log.
    pub(super) async fn place(&self) -> Result<Place, Settled> {
        let Some((log, _)) = self.access_log.as_ref() else {
            return Ok(None);
        };
        log.recorder().reserve().await.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message was refused: its import record has no place");
            Settled::Unrecorded
        })
    }

    /// Records what `ingested` committed, and what it did to the visit.
    pub(super) async fn kept(
        &self,
        ingested: Ingested,
        (visit, results): (Option<stored::Due>, correction::stored::Settling<'_>),
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
    ) -> Settled {
        let stored = Stored::of(&ingested);
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        match results.record(&self.facade, Some(&ingested)).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(
                    "a committed message is not acknowledged: another replica stored a result of its order meanwhile"
                );
                return Settled::Unrecorded;
            }
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: where its results stand could not be stored");
                return Settled::Unrecorded;
            }
        }
        if let Some(visit) = visit
            && let Err(fault) = visit.remember(&self.facade, Some(&ingested)).await
        {
            return Settled::Visit(fault);
        }
        Settled::Ingested(Box::new(ingested))
    }

    /// Settles a message that only takes results back, whose compositions hold
    /// nothing else: they are deleted, and that is recorded.
    pub(super) async fn taken_back(
        &self,
        results: correction::stored::Settling<'_>,
        ingest: &Ingest<'_>,
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
    ) -> Settled {
        let emptied = results.emptied().to_vec();
        let Some(first) = emptied.first() else {
            return Settled::Repeated;
        };
        let containers: Vec<_> = emptied.iter().map(|one| one.container.clone()).collect();
        let withdrawn = match ingest.withdraw(&first.ehr_id, &containers).await {
            Ok(withdrawn) => withdrawn,
            // Somebody else wrote a version since the last one was checked.
            Err(refused) if refused.status() == http::StatusCode::PRECONDITION_FAILED => {
                return Settled::Results(correction::refusal::Refusal {
                    why: correction::refusal::Why::Shared,
                    at: ("OBX", first.sequence, 11),
                });
            }
            Err(refused) => return Settled::Refused(refused),
        };
        let versions = withdrawn.versions.iter().filter_map(|version| {
            let container = version.versioned_object_id();
            let one = emptied.iter().find(|one| one.container == container)?;
            Some(crate::audit::hl7v2::Imported {
                version: version.value(),
                template_id: &one.template_id,
            })
        });
        let stored = withdrawn.contribution.is_some().then(|| Stored {
            ehr_id: &first.ehr_id,
            versions: versions.collect(),
        });
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn result is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        match results.record(&self.facade, None).await {
            Ok(true) => Settled::Registered { untaken: 0 },
            Ok(false) => Settled::Unrecorded,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn result is not acknowledged: that it is taken back could not be stored");
                Settled::Unrecorded
            }
        }
    }

    /// Settles a message nothing of which is stored but what it does to its
    /// visit: the withdrawal of the visit, or nothing.
    pub(super) async fn visited(
        &self,
        visit: stored::Due,
        (ingest, bundle): (&Ingest<'_>, &Value),
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
        refused: &Refused,
    ) -> Settled {
        let alone = match visit.alone(ingest, bundle).await {
            Ok(alone) => alone,
            Err(fault) => return Settled::Visit(fault),
        };
        let stored = alone.as_ref().and_then(Stored::withdrawn);
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn visit is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        match visit.remember(&self.facade, None).await {
            Ok(()) => Settled::Registered {
                untaken: refused.issues().len().saturating_sub(1),
            },
            Err(fault) => Settled::Visit(fault),
        }
    }

    /// Records the import of `message` from `peer`, which committed
    /// `stored`, in `place` or, with no place, through the recorder.
    ///
    /// A message whose every source an earlier delivery committed commits
    /// nothing, so it imports nothing and leaves no record.
    pub(super) async fn record(
        &self,
        place: Place,
        message: &Message,
        peer: Option<SocketAddr>,
        stored: Option<Stored<'_>>,
    ) -> Result<(), ihe_atna::balp::AuditError> {
        let Some((log, listen)) = self.access_log.as_ref() else {
            return Ok(());
        };
        let Some(stored) = stored else {
            return Ok(());
        };
        let person = match self.facade.store().person_of(stored.ehr_id).await {
            Ok(person) => person,
            Err(error) => return Err(ihe_atna::balp::AuditError(Box::new(error))),
        };
        let exchange = crate::audit::hl7v2::import(
            crate::audit::hl7v2::Message {
                sender: sending_facility(message),
                peer,
                listen: *listen,
            },
            stored.versions,
            person.as_ref().map(|person| crate::audit::hl7v2::Person {
                id: person.id(),
                namespace: person.namespace(),
            }),
        );
        match place {
            Some(place) => place.record(exchange).await,
            None => log.recorder().record(exchange).await,
        }
    }
}
