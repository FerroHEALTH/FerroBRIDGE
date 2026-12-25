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
use crate::facade::ingest::{Ingest, Ingested, Refused};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::exchange::local;
use crate::hl7v2::visit::stored;
use crate::hl7v2::{Face, Routed, origin, sending_facility};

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
        visit: Option<stored::Due>,
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
    ) -> Settled {
        let stored = Stored::of(&ingested);
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        if let Some(visit) = visit
            && let Err(fault) = visit.remember(&self.facade, Some(&ingested)).await
        {
            return Settled::Visit(fault);
        }
        Settled::Ingested(Box::new(ingested))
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
