// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message through the face: routed to its source, mapped, committed
//! through the ingest service, recorded and acknowledged.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use ferrobridge_hl7v2::ack::{self, Code, Header};
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::mllp::Malformed;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::{MessageControlId, MessageType, SourceItem};
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use tracing::Instrument;

use crate::config::hl7v2::Sender;
use crate::facade::ingest::{Cause, Ingest, Ingested, Provenance, Refused};
use crate::facade::references::entries_of;
use crate::hl7v2::answer::{Settled, Tally, lost, unsettled};
use crate::hl7v2::beside::Beside;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::vaccination::stored::{Settling, Unsettled, settle};
use crate::hl7v2::{
    Face, Routed, answer, beside, control, document, edit, failed, intake, message_type_of, number,
    origin, repeat, route_of, sending_facility, vaccination,
};
use crate::identity::message::MessageKey;
use crate::sources::document::{Document, Mllp, Origin};

/// The processing id (HL7 table 0103) of a production message.
const PRODUCTION: &str = "P";

/// What became of the patient event of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Registration {
    /// The message is no patient trigger.
    None,
    /// The message is a patient trigger, and the face has no intake.
    NoIntake,
    /// The intake stored the event.
    Stored,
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
        let span = tracing::info_span!(
            "hl7v2_message",
            control_id = header.as_ref().and_then(Header::control_id),
            message_type = header.as_ref().and_then(Header::type_code),
        );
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
        let Some(source) = source.filter(|source| source.enabled) else {
            return Ok(None);
        };
        let Document::Mllp(mllp) = &source.parsed else {
            return Ok(None);
        };
        let route = mllp.routes.iter().find(|route| {
            route.sending_application == application && route.sending_facility == facility
        });
        Ok(route.cloned().map(|route| Routed {
            source: Arc::clone(&source),
            route,
        }))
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
    async fn translates(&self) -> bool {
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
    /// [`Settled::Vaccination`] for a medicine given that another message corrects,
    /// [`Settled::DocumentEvent`] for a document message that brings no new
    /// document,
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
        if let Some(refusal) = vaccination::foreign_change(message) {
            return Err(Settled::Vaccination(refusal));
        }
        if let Some(event) = document::other_event(message) {
            return Err(Settled::DocumentEvent(event.to_owned()));
        }
        if let Some(sequence) = origin::withdrawal(message) {
            return Err(Settled::Withdrawn(sequence));
        }
        let control = message
            .control_id()
            .and_then(|control| MessageControlId::new(control).ok())
            .ok_or(Settled::Unkeyed)?;
        // A source is checked when it is saved, so one that fails here is a table that cannot be read.
        let types = mllp.files().map_err(|_refused| Settled::Routes)?;
        let mapped = ferrobridge_hl7v2::map::map(
            inbound.parsed(),
            Maps::corrected(),
            self.terminology.as_ref(),
            &types,
        )
        .await
        .map_err(Settled::Unmapped)?;
        Ok((control, mapped))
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
        let (control, mapped) = match self.guided(inbound, mllp).await {
            Ok(guided) => guided,
            Err(settled) => return (settled, tally),
        };
        self.directory.served(mapped.applied());
        let Checked {
            message_type,
            mut bundle,
            lost,
        } = match checked(inbound, mapped, mllp, &mut tally) {
            Ok(checked) => checked,
            Err(settled) => return (settled, tally),
        };
        let (key, event) = match self
            .admitted(message, (&message_type, &control), &bundle, routed)
            .await
        {
            Ok(admitted) => admitted,
            Err(settled) => return (settled, tally),
        };
        let (responsible, beside) = match edited((&mut bundle, lost), message, mllp) {
            Ok(found) => found,
            Err(settled) => return (settled, tally),
        };
        let origin::Responsible {
            facility,
            composer,
            device_id,
        } = responsible;
        let sending = origin::sending_system(message);
        let control_item =
            origin::control_item(control.as_str(), message_type.as_str(), sending.as_deref());
        let orders = origin::order_numbers(message);
        let provenance = Provenance::Message {
            item: SourceItem::message(control, message_type),
            key,
        };
        let client = match crate::cdr::ids::RequestId::new(&stamped.control_id) {
            Ok(id) => self.facade.client().with_request_id(id),
            Err(_) => self.facade.client().clone(),
        };
        let place = match self.reserved().await {
            Ok(place) => place,
            Err(settled) => return (settled, tally),
        };
        let settings = self.settings_of(mllp);
        // Whatever a message refers to is in the message, so nothing lies beyond its entries.
        let entries = BundleReferences::new(entries_of(&bundle), &NoReferenceSource);
        let mut ingest = self
            .facade
            .ingest_under(client, &settings)
            .with_references(&entries)
            .with_originating_system(device_id.or(sending))
            .with_original_contents(beside.contents())
            .with_item_ids(orders, vec![control_item])
            .with_parties(
                facility.map(|facility| facility.party),
                origin::performing_organisation(message),
            );
        if let Some(composer) = composer {
            ingest = ingest.with_composer(composer);
        }
        let carried = (message, &bundle, &provenance);
        let (outcome, vaccinations) = match self.carry(ingest, carried, routed).await {
            Ok(carried) => carried,
            Err(settled) => return (settled, tally),
        };
        match outcome {
            Ok(ingested) => {
                tally.committed = ingested.committed().count();
                tally.skipped = ingested.skipped().count();
                if let Err(error) = self.record(place, message, peer, &ingested).await {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: its import record could not be stored");
                    return (Settled::Unrecorded, tally);
                }
                if !self.placed(vaccinations, &ingested).await {
                    return (Settled::Unrecorded, tally);
                }
                (
                    Settled::Ingested {
                        ingested: Box::new(ingested),
                        beside: beside.places,
                    },
                    tally,
                )
            }
            Err(refused) => {
                let settled = registered(refused, message, event);
                if let Settled::Registered { untaken } = settled {
                    tally.skipped = untaken;
                }
                (settled, tally)
            }
        }
    }

    /// Hands `bundle`, which the maps wrote of `message`, to `ingest`, once it is
    /// settled what the message does to the vaccinations stored before, and
    /// returns what the ingest answered with those vaccinations.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the vaccinations; nothing is handed over then.
    async fn carry(
        &self,
        ingest: Ingest<'_>,
        (message, bundle, provenance): (&Message, &Value, &Provenance),
        routed: &Routed,
    ) -> Result<(Result<Ingested, Refused>, Settling<'_>), Settled> {
        let sender = (
            routed.route.sending_application.as_str(),
            routed.route.sending_facility.as_str(),
        );
        let vaccinations = settle(&self.facade, &ingest, (message, bundle), sender)
            .await
            .map_err(|unsettled| match unsettled {
                Unsettled::Refused(refusal) => Settled::Vaccination(refusal),
                Unsettled::Upstream(refused) => Settled::Refused(refused),
            })?;
        let ingest = vaccinations.apply_to(ingest);
        let unmapped = routed.mllp().unmapped_entries.into();
        let outcome = match (
            ingest.ingest_bundle(bundle, unmapped, provenance).await,
            vaccinations.settled_in(),
        ) {
            (Err(refused), Some(ehr)) if refused.cause() == Some(Cause::NothingMapped) => {
                ingest.withdraw_alone(ehr).await
            }
            (outcome, _) => outcome,
        };
        Ok((outcome, vaccinations))
    }

    /// Records where `ingested` put `vaccinations`, answering `false` when the
    /// message has to be sent again for it.
    async fn placed(&self, vaccinations: Settling<'_>, ingested: &Ingested) -> bool {
        match vaccinations.record(&self.facade, ingested).await {
            Ok(true) => true,
            Ok(false) => {
                tracing::warn!(
                    "a committed message is not acknowledged: another replica changed one of its vaccinations meanwhile"
                );
                false
            }
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: where its vaccinations stand could not be stored");
                false
            }
        }
    }

    /// Returns the place the import record of a message is kept in, `None`
    /// without an access log.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Unrecorded`] when the log has none.
    async fn reserved(&self) -> Result<Option<Box<dyn ihe_atna::balp::Reserved>>, Settled> {
        let Some((log, _)) = self.access_log.as_ref() else {
            return Ok(None);
        };
        log.recorder().reserve().await.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message was refused: its import record has no place");
            Settled::Unrecorded
        })
    }

    /// Returns the facade's settings as the source `mllp` has them: its policy
    /// for a patient without an EHR, and the domains of its patients.
    fn settings_of(&self, mllp: &Mllp) -> crate::facade::Settings {
        let mut settings = self.facade.settings().clone();
        if let Some(policy) = mllp.policy() {
            settings.ehr_policy = policy;
        }
        settings.subject = settings.subject.accepting(mllp.domains());
        settings
    }

    /// Returns the key `message` is recognised by when it is sent again, once
    /// its patient events are stored, with what became of them.
    async fn admitted(
        &self,
        message: &Message,
        (message_type, control): (&MessageType, &MessageControlId),
        bundle: &Value,
        routed: &Routed,
    ) -> Result<(MessageKey, Registration), Settled> {
        let named = (message_type.as_str(), control.as_str());
        // NOTE: no specification governs this: our own design; a control character is the
        // one thing a part of the key refuses, so the message has no usable number.
        let key = repeat::key_of(message, named, &routed.route, self.facade.store())
            .map_err(|_control_character| Settled::Unkeyed)?;
        let event = self.store_patient(message, bundle, routed, &key).await?;
        Ok((key, event))
    }

    /// Stores the patient events of `message`, an ADT patient trigger whose
    /// maps wrote `bundle`, in the inbound intake before the message is
    /// answered; any other message, or a face with no intake, stores none.
    async fn store_patient(
        &self,
        message: &Message,
        bundle: &Value,
        routed: &Routed,
        key: &MessageKey,
    ) -> Result<Registration, Settled> {
        let Some(trigger) = intake::trigger(message) else {
            return Ok(Registration::None);
        };
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(Registration::NoIntake);
        };
        let events = intake::events(message, bundle, (trigger, &routed.mllp().domains()), key)
            .map_err(Settled::Unidentified)?;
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
/// identifier registry left unsettled, [`Settled::PatientNumber`]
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

/// Claims the source's profiles in `bundle`, links each resource to its
/// subject, names who takes part in a vaccination, and returns who is
/// responsible for the message's compositions, with the observations that are
/// kept as text.
///
/// # Errors
///
/// Returns [`Settled::Lost`] for a result whose value the run lost, `lost`
/// naming each, and the refusal of [`Face::responsible`].
pub(super) fn edited(
    (bundle, mut lost): (&mut Value, Vec<Location>),
    message: &Message,
    mllp: &Mllp,
) -> Result<(origin::Responsible, Beside), Settled> {
    let beside = beside::keep(message, bundle, &mut lost);
    if !lost.is_empty() {
        return Err(Settled::Lost(lost));
    }
    edit::claim_profiles(bundle, &mllp.profiles);
    edit::link_subjects(bundle);
    vaccination::name_parties(bundle);
    Ok((Face::responsible(message, mllp)?, beside))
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
fn registered(refused: Refused, message: &Message, event: Registration) -> Settled {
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
