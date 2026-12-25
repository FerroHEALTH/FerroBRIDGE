// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message through the face: routed to its source, mapped, committed
//! through the ingest service, recorded and acknowledged.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrobridge_hl7v2::ack::{self, Code, Header};
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::zone::{LocalZone, Reading, Zones};
use ferrobridge_hl7v2::mllp::Malformed;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::{ItemId, MessageControlId, MessageType, Party, SourceItem};
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use tracing::Instrument;

use crate::config::hl7v2::Sender;
use crate::facade::engine::Composer;
use crate::facade::ingest::{Cause, Ingest, Ingested, Provenance, Refused};
use crate::facade::references::entries_of;
use crate::hl7v2::answer::{Settled, Tally, lost, unsettled};
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::times::{self, SenderZone};
use crate::hl7v2::wait::Arrival;
use crate::hl7v2::{
    Face, Routed, answer, control, edit, failed, intake, message_type_of, number, origin, repeat,
    route_of, sending_facility, wait,
};
use crate::identity::message::MessageKey;
use crate::mappings::shipped::messages;
use crate::sources::document::{Document, Mllp, Origin};

/// The processing id (HL7 table 0103) of a production message.
const PRODUCTION: &str = "P";

/// Returns the span of the message `header` opens, which names its MSH-10, its
/// type and how long it waited for its patient, and nothing else of it.
fn span_of(header: Option<&Header>) -> tracing::Span {
    tracing::info_span!(
        "hl7v2_message",
        control_id = header.and_then(Header::control_id),
        message_type = header.and_then(Header::type_code),
        waited_ms = tracing::field::Empty,
    )
}

/// What became of the patient event of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Registration {
    /// The message is no patient trigger.
    None,
    /// The message is a patient trigger, and the face has no intake.
    NoIntake,
    /// The intake stored the event, or would store it in a trial.
    Stored,
}

/// Whether the face takes a message in, or only tries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    /// The message is delivered, and what it brings is stored.
    Delivery,
    /// The message is tried, and nothing of it is stored.
    Trial,
}

/// A mapped message ready for the ingest service, under the settings of its
/// source.
pub(super) struct Ready {
    /// The message Bundle, edited as its source says.
    pub(super) bundle: Value,
    /// What every composition names as its origin.
    pub(super) provenance: Provenance,
    /// What became of the message's patient event.
    pub(super) event: Registration,
    /// The facade's settings under those of the source.
    settings: crate::facade::Settings,
    /// The system the content originated in.
    originating: Option<String>,
    /// The identifiers of the item in that system.
    orders: Vec<ItemId>,
    /// The identifier of the message in the bridge.
    control: ItemId,
    /// The health care facility of the message.
    facility: Option<Party>,
    /// Who performed what the message reports.
    performer: Option<Party>,
    /// The composer of its compositions.
    composer: Option<Composer>,
}

impl Ready {
    /// Returns whether the intake stores a patient event of the message.
    pub(super) fn stores_patient(&self) -> bool {
        self.event == Registration::Stored
    }

    /// Returns the resources the message's own references name. Whatever a
    /// message refers to is in the message, so nothing lies beyond its entries.
    pub(super) fn references(&self) -> BundleReferences<'static> {
        BundleReferences::new(entries_of(&self.bundle), &NoReferenceSource)
    }

    /// Returns the ingest service of `facade` for this message, calling the
    /// CDR through `client` and resolving through its `references`.
    pub(super) fn ingest<'a>(
        &'a self,
        facade: &'a crate::facade::Facade,
        client: crate::cdr::CdrClient,
        references: &'a BundleReferences<'a>,
    ) -> Ingest<'a> {
        let ingest = facade
            .ingest_under(client, &self.settings)
            .with_references(references)
            .with_originating_system(self.originating.clone())
            .with_item_ids(self.orders.clone(), vec![self.control.clone()])
            .with_parties(self.facility.clone(), self.performer.clone());
        match &self.composer {
            Some(composer) => ingest.with_composer(composer.clone()),
            None => ingest,
        }
    }
}

/// What the face answers one message.
struct Answered {
    /// The acknowledgment code.
    code: Code,
    /// The acknowledgment's bytes.
    reply: Vec<u8>,
    /// The reason code and the reason a refusal enters the failures queue
    /// with, when it has its own.
    reason: Option<(&'static str, &'static str)>,
}

impl Face {
    /// no header can be read to address one.
    ///
    /// A frame that opens with FHS or BHS is a batch file
    /// ([`ferrobridge_hl7v2::batch`]): each message is answered as a message
    /// alone, and the answers travel back in one response batch. A message
    /// from a sending facility the face does not accept is counted as
    /// refused on `connection` and is never mapped.
    pub async fn answer(&self, message: &[u8], connection: &Connection) -> Option<Vec<u8>> {
        if ferrobridge_hl7v2::batch::is_batch(message) {
            return crate::connections::calls::LANE
                .scope("hl7v2", self.answer_batch(message, connection))
                .await;
        }
        crate::connections::calls::LANE
            .scope("hl7v2", self.answer_message(message, connection))
            .await
    }

    /// Answers one message's bytes: the acknowledgment's bytes, or `None`
    /// when no header can be read to address one.
    pub(super) async fn answer_message(
        &self,
        message: &[u8],
        connection: &Connection,
    ) -> Option<Vec<u8>> {
        let header = Header::from_bytes(message);
        let span = span_of(header.as_ref());
        let started = Instant::now();
        let answered = async {
            let stamped = Stamped::now();
            let stamp = stamped.stamp();
            let routed = self.route(message).await;
            match inbound::receive(message, charset_of(&routed), structure_for, stamp) {
                Received::Unanswerable => {
                    tracing::warn!("the message names no readable header and is not answered");
                    None
                }
                Received::Answered { code, reply, .. } => {
                    tracing::info!(ack = code.as_str(), "answered before mapping");
                    Some(Answered {
                        code,
                        reply,
                        reason: None,
                    })
                }
                Received::Parsed(inbound) => {
                    if let Some(switches) = self.switches.as_ref()
                        && !switches.is_on(crate::settings::general::Lane::Hl7v2).await
                    {
                        return Self::acknowledge(
                            &inbound,
                            &Settled::SwitchedOff,
                            &Tally::default(),
                            &stamped,
                            false,
                        );
                    }
                    let routed = match routed {
                        Ok(Some(routed)) => routed,
                        Ok(None) => {
                            connection.refuse();
                            return Self::acknowledge(
                                &inbound,
                                &Settled::Sender,
                                &Tally::default(),
                                &stamped,
                                false,
                            );
                        }
                        Err(()) => {
                            return Self::acknowledge(
                                &inbound,
                                &Settled::Routes,
                                &Tally::default(),
                                &stamped,
                                false,
                            );
                        }
                    };
                    if let Some(settled) = self.unbound(&routed.route, connection) {
                        connection.refuse();
                        return Self::acknowledge(
                            &inbound,
                            &settled,
                            &Tally::default(),
                            &stamped,
                            false,
                        );
                    }
                    self.settle(&inbound, &stamped, connection.peer(), &routed)
                        .await
                }
            }
        }
        .instrument(span)
        .await;
        let code = answered.as_ref().map(|answered| answered.code);
        crate::usage_report::record_message(&self.usage, started.elapsed(), code);
        if let Some(code) = code {
            self.count(code);
            self.messages.record(
                header.as_ref().and_then(Header::type_code),
                code == Code::Accept,
                &jiff::Timestamp::now(),
            );
        }
        if let (Some(answered), Some(queue)) = (answered.as_ref(), self.failures.as_deref())
            && answered.code != Code::Accept
        {
            failed::queued(
                queue,
                message,
                header.as_ref(),
                answered.code,
                answered.reason,
            )
            .await;
        }
        answered.map(|answered| answered.reply)
    }

    /// Returns the enabled MLLP source the sender of the message `bytes` is
    /// routed to, with its route; `None` when no enabled route takes it, and
    /// `Err` when the routes cannot be read.
    pub(super) async fn route(&self, bytes: &[u8]) -> Result<Option<Routed>, ()> {
        let Some((application, facility)) = route_of(bytes) else {
            return Ok(None);
        };
        let source = match self.routes.routed(&application, &facility).await {
            Ok(source) => source,
            Err(error) => {
                tracing::error!(error = %error, "the MLLP routes could not be read");
                return Err(());
            }
        };
        Ok(source
            .filter(|source| source.enabled)
            .and_then(|source| routed_by(&source, &application, &facility)))
    }

    /// Maps and ingests one parsed message and returns its acknowledgment.
    async fn settle(
        &self,
        inbound: &Inbound,
        stamped: &Stamped,
        peer: Option<SocketAddr>,
        routed: &Routed,
    ) -> Option<Answered> {
        let (settled, tally) = if routed.source.undomained() {
            (Settled::Undomained, Tally::default())
        } else if self.translates().await {
            self.ingest(inbound, stamped, peer, routed).await
        } else {
            (Settled::TableMaps, Tally::default())
        };
        Self::acknowledge(
            inbound,
            &settled,
            &tally,
            stamped,
            routed.mllp().log_outcomes,
        )
    }

    /// Returns whether the terminology server holds the table maps a message
    /// is read through, asking it until it has answered once.
    pub(super) async fn translates(&self) -> bool {
        let Some(tables) = self.tables.as_ref() else {
            return true;
        };
        match tables.missing().await {
            Ok(_named) => true,
            Err(error) => {
                tracing::warn!(error = %crate::indicators::reason(&error), "no message is read without the HL7 table maps");
                false
            }
        }
    }

    /// Returns the acknowledgment `settled` owes with its code, logging the
    /// code and the counts.
    fn acknowledge(
        inbound: &Inbound,
        settled: &Settled,
        tally: &Tally,
        stamped: &Stamped,
        log_outcomes: bool,
    ) -> Option<Answered> {
        let (code, mut errors) = answer::acknowledgment(settled);
        for error in &mut errors {
            error.text = printable(&error.text);
        }
        tracing::info!(
            ack = code.as_str(),
            committed = tally.committed,
            skipped = tally.skipped,
            errors = errors.len(),
            "message acknowledged"
        );
        if log_outcomes && code != Code::Accept {
            for (kind, count) in &tally.outcomes {
                tracing::debug!(outcome = kind, count, "counted outcome of the run");
            }
        }
        match inbound.answer(code, &errors, stamped.stamp()) {
            Ok(reply) => Some(Answered {
                code,
                reply,
                reason: answer::reason(settled),
            }),
            Err(error) => {
                tracing::warn!(error = %error, "the acknowledgment cannot be encoded");
                None
            }
        }
    }

    /// Returns who is responsible for `message`'s compositions: the facility
    /// it names, its composer, and the device it is an act of when its sender
    /// is a device.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Facility`] for a facility no route of the source
    /// names, and [`Settled::NoClinician`] for a result naming no clinician
    /// from a source that is no device.
    fn responsible(message: &Message, mllp: &Mllp) -> Result<origin::Responsible, Settled> {
        let facility = origin::facility(message, mllp.facility_identifier_issuer.as_deref());
        let senders: Vec<Sender> = mllp
            .routes
            .iter()
            .map(|route| Sender::of(&route.sending_facility))
            .collect();
        if let Some(facility) = facility.as_ref()
            && !facility.listed(&senders)
        {
            return Err(Settled::Facility(Box::new(facility.clone())));
        }
        let device = match (mllp.origin, mllp.device_identifier_issuer.as_deref()) {
            (Origin::Device, Some(issuer)) => Some(issuer),
            _ => None,
        };
        let composer = match device {
            Some(issuer) => origin::device(message, issuer),
            None => origin::clinician(message),
        };
        if composer.is_none() && origin::carries_results(message) {
            return Err(Settled::NoClinician);
        }
        let device_id = device
            .and(composer.as_ref())
            .and_then(|composer| composer.id.as_ref())
            .map(|id| id.id.clone());
        Ok(origin::Responsible {
            facility,
            composer,
            device_id,
        })
    }

    /// Returns MSH-10 of `inbound` and what the guide's maps make of it,
    /// every table value translated on the terminology server.
    ///
    /// A message that is no production message is never mapped (HL7 v2.4
    /// §2.16.9.11, "used to decide whether to process the message").
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Processing`] for an MSH-11 other than `P`,
    /// [`Settled::Specimen`] for a specimen that is not a patient's,
    /// [`Settled::Withdrawn`] for a result that withdraws an earlier one,
    /// [`Settled::Unkeyed`] for an empty MSH-10, which keys the identity map,
    /// and [`Settled::Unmapped`] for a run the guide refused.
    pub(super) async fn guided(
        &self,
        inbound: &Inbound,
        mllp: &Mllp,
    ) -> Result<(MessageControlId, Mapped), Settled> {
        let message = inbound.parsed().message();
        let processing = message.processing_id();
        if processing != Some(PRODUCTION) {
            return Err(Settled::Processing(processing.map(str::to_owned)));
        }
        if let Some(specimen) = origin::other_specimen(message)
            .or_else(|| control::marked(message, &mllp.control_marks))
        {
            return Err(Settled::Specimen(specimen));
        }
        if let Some(sequence) = origin::withdrawal(message) {
            return Err(Settled::Withdrawn(sequence));
        }
        let control = message
            .control_id()
            .and_then(|control| MessageControlId::new(control).ok())
            .ok_or(Settled::Unkeyed)?;
        let zone = mllp.zone();
        let mapped = ferrobridge_hl7v2::map::map(
            Reading::from(inbound.parsed()).in_zone(local(zone.as_ref())),
            Maps::corrected(),
            self.terminology.as_ref(),
        )
        .await
        .map_err(Settled::Unmapped)?;
        Ok((control, mapped))
    }

    /// Claims the profiles in `bundle`, links each resource to its subject, and
    /// returns who is responsible for the message's compositions.
    ///
    /// The profiles are the source's own. A source that names none goes to the
    /// shipped HL7 v2 sets this bridge runs, so a site's mapping takes the place
    /// of theirs and never stands beside it (no specification governs this: our
    /// own design).
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Lost`] for a result whose value the run lost, `lost`
    /// naming each, and the refusal of [`Face::responsible`].
    pub(super) fn edited(
        &self,
        (bundle, lost): (&mut Value, Vec<Location>),
        message: &Message,
        mllp: &Mllp,
    ) -> Result<origin::Responsible, Settled> {
        if !lost.is_empty() {
            return Err(Settled::Lost(lost));
        }
        if mllp.profiles.is_empty() {
            let shipped = messages::profiles(&self.facade.programs());
            edit::claim_profiles(bundle, &shipped);
        } else {
            edit::claim_profiles(bundle, &mllp.profiles);
        }
        edit::link_subjects(bundle);
        Self::responsible(message, mllp)
    }

    /// Runs one parsed message through the guide and the ingest service.
    async fn ingest(
        &self,
        inbound: &Inbound,
        stamped: &Stamped,
        peer: Option<SocketAddr>,
        routed: &Routed,
    ) -> (Settled, Tally) {
        let mllp = routed.mllp();
        let mut tally = Tally::default();
        let message = inbound.parsed().message();
        let guided = match self.guided(inbound, mllp).await {
            Ok(guided) => guided,
            Err(settled) => return (settled, tally),
        };
        self.directory.served(guided.1.applied());
        let ready = match self
            .ready(inbound, guided, (routed, Run::Delivery), &mut tally)
            .await
        {
            Ok(ready) => ready,
            Err(settled) => return (settled, tally),
        };
        let client = match crate::cdr::ids::RequestId::new(&stamped.control_id) {
            Ok(id) => self.facade.client().with_request_id(id),
            Err(_) => self.facade.client().clone(),
        };
        let place = match self.reserved().await {
            Ok(place) => place,
            Err(settled) => return (settled, tally),
        };
        let references = ready.references();
        let ingest = ready.ingest(&self.facade, client, &references);
        let run = || {
            ingest.ingest_bundle(
                &ready.bundle,
                mllp.unmapped_entries.into(),
                &ready.provenance,
            )
        };
        let mut outcome = run().await;
        match self
            .since_registered(
                &ready.bundle,
                outcome.as_ref().err(),
                self.registration_wait,
            )
            .await
        {
            Ok(true) => outcome = run().await,
            Ok(false) => {}
            Err(settled) => return (settled, tally),
        }
        match outcome {
            Ok(ingested) => {
                tally.committed = ingested.committed().count();
                tally.skipped = ingested.skipped().count();
                if let Err(error) = self.record(place, message, peer, &ingested).await {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: its import record could not be stored");
                    return (Settled::Unrecorded, tally);
                }
                (Settled::Ingested(Box::new(ingested)), tally)
            }
            Err(refused) => {
                let settled = registered(refused, message, ready.event);
                if let Settled::Registered { untaken } = settled {
                    tally.skipped = untaken;
                }
                (settled, tally)
            }
        }
    }

    /// Reserves the place of a message's import record, `None` for a face that
    /// keeps none.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unrecorded`] when no place can be reserved.
    async fn reserved(&self) -> Result<Option<Box<dyn ihe_atna::balp::Reserved>>, Settled> {
        let Some((log, _)) = self.access_log.as_ref() else {
            return Ok(None);
        };
        log.recorder().reserve().await.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message was refused: its import record has no place");
            Settled::Unrecorded
        })
    }

    /// Returns whether the patient of `bundle`, whom `refused` calls unknown,
    /// is registered now, so the message is to be taken again. A registration
    /// on its way is waited for, `bound` at most.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Registering`] when the registration did not arrive in
    /// time or the intake could not be read, and
    /// [`Settled::RegistrationParked`] when it failed for good.
    pub(super) async fn since_registered(
        &self,
        bundle: &Value,
        refused: Option<&Refused>,
        bound: Duration,
    ) -> Result<bool, Settled> {
        let unknown = refused.and_then(Refused::cause) == Some(Cause::PatientUnknown);
        let Some(inbox) = self.inbox.as_ref().filter(|_| unknown) else {
            return Ok(false);
        };
        let patient = wait::identifiers(bundle);
        let started = Instant::now();
        let arrival = wait::arrival(bound, || inbox.standing(&patient)).await;
        let waited = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::Span::current().record("waited_ms", waited);
        match arrival {
            Ok(Arrival::Nobody) => Ok(false),
            Ok(Arrival::Arrived) => Ok(true),
            Ok(Arrival::Late) => Err(Settled::Registering),
            Ok(Arrival::Parked(reason)) => Err(Settled::RegistrationParked(reason)),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the inbound intake could not be read for the patient of a message");
                Err(Settled::Registering)
            }
        }
    }

    /// Makes the mapped message ready for the ingest service, as `routed`'s
    /// source says, its patient events stored in a [`Run::Delivery`].
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`checked`], of the patient events and of
    /// [`Face::edited`].
    pub(super) async fn ready(
        &self,
        inbound: &Inbound,
        (control, mapped): (MessageControlId, Mapped),
        (routed, run): (&Routed, Run),
        tally: &mut Tally,
    ) -> Result<Ready, Settled> {
        let mllp = routed.mllp();
        let message = inbound.parsed().message();
        let Checked {
            message_type,
            mut bundle,
            lost,
        } = checked(inbound, mapped, mllp, tally)?;
        let (key, event) = self
            .admitted(message, (&message_type, &control), &bundle, (routed, run))
            .await?;
        let origin::Responsible {
            facility,
            composer,
            device_id,
        } = self.edited((&mut bundle, lost), message, mllp)?;
        let sending = origin::sending_system(message);
        let control_item =
            origin::control_item(control.as_str(), message_type.as_str(), sending.as_deref());
        let mut settings = self.facade.settings().clone();
        if let Some(policy) = mllp.policy() {
            settings.ehr_policy = policy;
        }
        settings.subject = settings.subject.accepting(mllp.domains());
        Ok(Ready {
            bundle,
            provenance: Provenance::Message {
                item: SourceItem::message(control, message_type),
                key,
            },
            event,
            settings,
            originating: device_id.or(sending),
            orders: origin::order_numbers(message),
            control: control_item,
            facility: facility.map(|facility| facility.party),
            performer: origin::performing_organisation(message),
            composer,
        })
    }

    /// Returns the key `message` is recognised by when it is sent again, once
    /// its patient events are stored, with what became of them.
    async fn admitted(
        &self,
        message: &Message,
        (message_type, control): (&MessageType, &MessageControlId),
        bundle: &Value,
        (routed, run): (&Routed, Run),
    ) -> Result<(MessageKey, Registration), Settled> {
        let named = (message_type.as_str(), control.as_str());
        // NOTE: no specification governs this: our own design; a control character is the
        // one thing a part of the key refuses, so the message has no usable number.
        let key = repeat::key_of(message, named, &routed.route, self.facade.store())
            .map_err(|_control_character| Settled::Unkeyed)?;
        let event = self
            .store_patient(message, bundle, (routed, run), &key)
            .await?;
        Ok((key, event))
    }

    /// Stores the patient events of `message`, an ADT patient trigger whose
    /// maps wrote `bundle`, in the inbound intake before the message is
    /// answered; any other message, a face with no intake, or a
    /// [`Run::Trial`], stores none.
    async fn store_patient(
        &self,
        message: &Message,
        bundle: &Value,
        (routed, run): (&Routed, Run),
        key: &MessageKey,
    ) -> Result<Registration, Settled> {
        let Some(trigger) = intake::trigger(message) else {
            return Ok(Registration::None);
        };
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(Registration::NoIntake);
        };
        let mut events = intake::events(message, bundle, (trigger, &routed.mllp().domains()), key)
            .map_err(Settled::Unidentified)?;
        if run == Run::Trial {
            return Ok(Registration::Stored);
        }
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let recorded = times::recorded(message, &zones).map(|at| at.to_string());
        for patient in &mut events {
            patient.event.stamp.clone_from(&recorded);
        }
        for patient in &events {
            if let Err(error) = inbox
                .accept_with_body(
                    routed.source.id,
                    &patient.tenant,
                    &patient.event,
                    &patient.body,
                )
                .await
            {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a patient event could not be stored");
                return Err(Settled::Unstored);
            }
        }
        Ok(Registration::Stored)
    }

    /// Records the import of `message` from `peer`, which committed
    /// `ingested`, in `place` or, with no place, through the recorder.
    ///
    /// A message whose every source an earlier delivery committed commits
    /// nothing, so it imports nothing and leaves no record.
    async fn record(
        &self,
        place: Option<Box<dyn ihe_atna::balp::Reserved>>,
        message: &Message,
        peer: Option<SocketAddr>,
        ingested: &Ingested,
    ) -> Result<(), ihe_atna::balp::AuditError> {
        let Some((log, listen)) = self.access_log.as_ref() else {
            return Ok(());
        };
        if ingested.contribution().is_none() {
            return Ok(());
        }
        let person = match self.facade.store().person_of(ingested.ehr_id()).await {
            Ok(person) => person,
            Err(error) => return Err(ihe_atna::balp::AuditError(Box::new(error))),
        };
        let exchange = crate::audit::hl7v2::import(
            crate::audit::hl7v2::Message {
                sender: sending_facility(message),
                peer,
                listen: *listen,
            },
            ingested
                .committed()
                .map(|committed| crate::audit::hl7v2::Imported {
                    version: committed.version.value(),
                    template_id: &committed.template_id,
                }),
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

impl Face {
    /// Counts one message answered with `code` in the traffic record: an
    /// `AA` mapped, an `AE` or `AR` refused.
    fn count(&self, code: Code) {
        let outcome = match code {
            Code::Accept => crate::traffic::Outcome::Mapped,
            Code::Error | Code::Reject => crate::traffic::Outcome::Refused,
        };
        self.traffic.record(
            ferrobridge_operator_api::overview::TrafficLane::Hl7v2,
            outcome,
            1,
            &jiff::Timestamp::now(),
        );
    }
}

impl Handler for Face {
    async fn handle(&self, message: Vec<u8>, connection: &Connection) -> Option<Vec<u8>> {
        self.answer(&message, connection).await
    }

    fn admits(&self, _peer: SocketAddr) -> bool {
        true
    }

    fn malformed(&self, kind: Malformed, partial: &[u8]) -> Option<Vec<u8>> {
        let stamped = Stamped::now();
        let reply = ack::reject_frame(partial, &kind.to_string(), stamped.stamp());
        if reply.is_some() {
            crate::usage_report::record_acknowledgment(&self.usage, Code::Reject);
            self.count(Code::Reject);
        }
        reply
    }
}

/// Returns the character set a message routed as `routed` is read in when
/// its MSH-18 is empty: its source's, or ASCII for a message no route takes.
pub(super) fn charset_of(routed: &Result<Option<Routed>, ()>) -> Charset {
    match routed {
        Ok(Some(routed)) => routed.mllp().charset(),
        Ok(None) | Err(()) => Charset::Ascii,
    }
}

/// Returns `zone` as the maps take the zone of a sender.
fn local(zone: Option<&SenderZone>) -> Option<&dyn LocalZone> {
    let zone: &dyn LocalZone = zone?;
    Some(zone)
}

/// A mapped message whose patient identifiers each name their system.
pub(super) struct Checked {
    /// The message type.
    pub(super) message_type: MessageType,
    /// The message Bundle.
    pub(super) bundle: Value,
    /// Where each result is whose value the run lost.
    pub(super) lost: Vec<Location>,
}

/// Counts the outcomes of the guide's run over `inbound` in `tally` and
/// returns what the message holds.
///
/// # Errors
///
/// Returns [`Settled::Unregistered`] for a PID-3 assigning authority the
/// identifier registry left unsettled, [`Settled::Time`] for a time whose
/// zone neither the message nor its source names and for a result from after
/// its own message,
/// [`Settled::PatientNumber`]
/// for a patient number the source does not take, and [`Settled::Unkeyed`]
/// for a message whose type cannot be read.
pub(super) fn checked(
    inbound: &Inbound,
    mapped: Mapped,
    mllp: &Mllp,
    tally: &mut Tally,
) -> Result<Checked, Settled> {
    tally.outcomes = mapped.counts();
    let unsettled = unsettled(mapped.outcomes());
    if !unsettled.is_empty() {
        return Err(Settled::Unregistered(unsettled));
    }
    if let Some(at) = times::without_zone(mapped.outcomes()) {
        return Err(Settled::Time(times::Fault::NoZone(at)));
    }
    let zone = mllp.zone();
    let zones = Zones::of(inbound.parsed().message(), local(zone.as_ref()));
    if let Some(at) = times::ahead(inbound.parsed().message(), &zones) {
        return Err(Settled::Time(times::Fault::Ahead(at)));
    }
    let message_type = message_type_of(inbound).ok_or(Settled::Unkeyed)?;
    let lost = lost(mapped.outcomes());
    let mut bundle = mapped.into_bundle();
    let message = inbound.parsed().message();
    number::identify(&mut bundle, message, mllp.patient_number_system.as_deref())
        .map_err(Settled::PatientNumber)?;
    Ok(Checked {
        message_type,
        bundle,
        lost,
    })
}

/// Returns the route of `source` that takes the sender `application` at
/// `facility`, `None` when it routes no such sender.
pub(super) fn routed_by(
    source: &Arc<crate::sources::Source>,
    application: &str,
    facility: &str,
) -> Option<Routed> {
    let Document::Mllp(mllp) = &source.parsed else {
        return None;
    };
    let route = mllp.routes.iter().find(|route| {
        route.sending_application == application && route.sending_facility == facility
    })?;
    Some(Routed {
        source: Arc::clone(source),
        route: route.clone(),
    })
}

/// Returns `text` with every character outside printable ASCII replaced by
/// `?`, so an `ERR-8` encodes in every character set a message can declare.
pub(super) fn printable(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_graphic() || character == ' ' {
                character
            } else {
                '?'
            }
        })
        .collect()
}

/// Returns how a message settles that the ingest `refused`, given its patient
/// `event`.
///
/// A patient trigger is about its patient. With that patient stored and no
/// result beside it, a Bundle no mapping takes anything of is no error of the
/// message, and HL7 v2.5.1 §2.9.2.2 keeps `AE` for one. A result that nothing
/// takes stays refused, since an `AA` would lose it. No specification governs
/// what a receiver leaves out: our own design.
pub(super) fn registered(refused: Refused, message: &Message, event: Registration) -> Settled {
    if refused.cause() != Some(Cause::NothingMapped) || origin::carries_results(message) {
        return Settled::Refused(refused);
    }
    match event {
        Registration::Stored => Settled::Registered {
            untaken: refused.issues().len().saturating_sub(1),
        },
        Registration::NoIntake => Settled::NoIntake,
        Registration::None => Settled::Refused(refused),
    }
}

#[cfg(test)]
mod tests {
    use super::printable;

    #[test]
    fn an_err_text_keeps_printable_ascii_only() {
        assert_eq!("M?ller: no mapping", printable("M\u{fc}ller: no mapping"));
        assert_eq!("a?b", printable("a\rb"));
    }
}
