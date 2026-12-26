// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message through the face: routed to its source, mapped, committed
//! through the ingest service, recorded and acknowledged.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrobridge_hl7v2::ack::{self, Code, Header, Severity};
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::zone::{LocalZone, Reading, Zones};
use ferrobridge_hl7v2::mllp::Malformed;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Message, Parsed};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::{ItemId, MessageControlId, MessageType, SourceItem};
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use tracing::Instrument;

use crate::config::hl7v2::Sender;
use crate::facade::ingest::{Cause, Ingest, Provenance, Refused};
use crate::facade::references::entries_of;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::{Settled, lost, unsettled};
use crate::hl7v2::beside::Beside;
use crate::hl7v2::kept::{Attempt, attributed, sender_of, waits};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::times::{self, SenderZone};
use crate::hl7v2::visit::stored;
use crate::hl7v2::wait::Arrival;
use crate::hl7v2::{
    Face, Routed, answer, author, beside, collection, control, document, edit, failed, groups,
    intake, known, message_type_of, number, origin, repeat, route_of, vaccination, wait,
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
    /// The intake stored the death a discharge states. The visit it ends has no
    /// place yet, so the discharge itself is still to be taken.
    Death,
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
    /// Who is responsible for its compositions.
    responsible: origin::Responsible,
    /// The observations and notes kept as text with its vaccinations.
    pub(super) beside: Beside,
    /// The identifier of the message in the bridge.
    control: ItemId,
}

impl Ready {
    /// Returns whether the intake stores a patient event of the message.
    pub(super) fn stores_patient(&self) -> bool {
        matches!(self.event, Registration::Stored | Registration::Death)
    }

    /// Returns the ingest service of `facade` for this message, calling the
    /// CDR through `client`, resolving through its `references`, and naming
    /// what `message` says of its compositions and what it does to its `visit`.
    pub(super) fn ingest<'a>(
        &'a self,
        (facade, client): (&'a crate::facade::Facade, crate::cdr::CdrClient),
        references: &'a BundleReferences<'a>,
        (message, visit): (&Message, Option<&stored::Due>),
    ) -> Ingest<'a> {
        let ingest = facade
            .ingest_under(client, &self.settings)
            .with_references(references)
            .with_original_contents(self.beside.contents());
        let responsible = self.responsible.clone();
        attributed(ingest, message, responsible, (self.control.clone(), visit))
    }
}

/// Returns the resources the references of `bundle`, a message's, name.
/// Whatever a message refers to is in the message, so nothing lies beyond its
/// entries.
pub(super) fn references_of(bundle: &Value) -> BundleReferences<'static> {
    BundleReferences::new(entries_of(bundle), &NoReferenceSource)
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
    /// What of the message the queue lists for a person, whatever its code.
    open: Vec<Open>,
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
                        open: Vec::new(),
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
                    Box::pin(self.settle(&inbound, &stamped, connection.peer(), &routed)).await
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
        if let (Some(answered), Some(queue)) = (answered.as_ref(), self.failures.as_deref()) {
            if !answered.open.is_empty() {
                failed::listed(queue, header.as_ref(), &answered.open).await;
            } else if answered.code != Code::Accept {
                failed::queued(
                    queue,
                    message,
                    header.as_ref(),
                    answered.code,
                    answered.reason,
                )
                .await;
            }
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
            Box::pin(self.ingest(inbound, stamped, peer, routed)).await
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
    /// code, the reason code of a refusal that has one, and the counts.
    fn acknowledge(
        inbound: &Inbound,
        settled: &Settled,
        tally: &Tally,
        stamped: &Stamped,
        log_outcomes: bool,
    ) -> Option<Answered> {
        let (code, mut errors) = answered(settled, tally);
        for error in &mut errors {
            error.text = printable(&error.text);
        }
        let reason = answer::reason(settled);
        tracing::info!(
            ack = code.as_str(),
            reason = reason.map(|(reason, _)| reason),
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
                open: match settled {
                    Settled::Known(refusal) => refusal.open.clone(),
                    _ if code == Code::Accept => tally.open.clone(),
                    _ => Vec::new(),
                },
                reason,
            }),
            Err(error) => {
                tracing::warn!(error = %error, "the acknowledgment cannot be encoded");
                None
            }
        }
    }

    /// Returns who is responsible for the compositions of the `checked` message
    /// `parsed`: the facility it names, the composer of each, and the device it
    /// is an act of when its sender is a device.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Facility`] for a facility no route of the source
    /// names, and [`Settled::NoClinician`] for a result naming no clinician
    /// from a source that is no device.
    fn responsible(
        parsed: &Parsed,
        checked: &Checked,
        mllp: &Mllp,
    ) -> Result<origin::Responsible, Settled> {
        let message = parsed.message();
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
        let composer = device.and_then(|issuer| origin::device(message, issuer));
        let named = match device {
            Some(_) => composer.is_some(),
            None => origin::clinician(message).is_some(),
        };
        if !named && origin::carries_results(message) {
            return Err(Settled::NoClinician);
        }
        let authors = match device {
            Some(_) => author::Authors::default(),
            None => author::authors(parsed, &checked.bundle, &checked.origins),
        };
        let device_id = composer
            .as_ref()
            .and_then(|composer| composer.id.as_ref())
            .map(|id| id.id.clone());
        Ok(origin::Responsible {
            facility,
            authors,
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
    /// [`Settled::DocumentEvent`] for a document message that brings no new
    /// document,
    /// [`Settled::Vaccination`] for an RXA that changes or deletes one sent before,
    /// [`Settled::Grouped`] for results that could be taken for another group's,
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
        if let Some(event) = document::other_event(message) {
            return Err(Settled::DocumentEvent(event.to_owned()));
        }
        if let Some(changed) = vaccination::changed(message) {
            return Err(Settled::Vaccination(changed));
        }
        if let Some(sequence) = origin::with_status(message, &origin::WITHDRAWN) {
            return Err(Settled::Withdrawn(sequence));
        }
        if let Some(at) = groups::ambiguous(message) {
            return Err(Settled::Grouped(at));
        }
        let control = message
            .control_id()
            .and_then(|control| MessageControlId::new(control).ok())
            .ok_or(Settled::Unkeyed)?;
        // A source is checked when it is saved, so one that fails here is a table that cannot be read.
        let types = mllp.files().map_err(|_refused| Settled::Routes)?;
        let zone = mllp.zone();
        let mapped = ferrobridge_hl7v2::map::map(
            Reading::from(inbound.parsed()).in_zone(local(zone.as_ref())),
            Maps::corrected(),
            self.terminology.as_ref(),
            &types,
        )
        .await
        .map_err(Settled::Unmapped)?;
        Ok((control, mapped))
    }

    /// Claims the profiles in the Bundle of the `checked` message `parsed`, links
    /// each resource to its subject, names who takes part in a vaccination, and
    /// returns who is responsible for the message's compositions, with the
    /// observations that are kept as text.
    ///
    /// The profiles are the source's own. A source that names none goes to the
    /// shipped HL7 v2 sets this bridge runs, so a site's mapping takes the place
    /// of theirs and never stands beside it (no specification governs this: our
    /// own design).
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Lost`] for a result whose value the run lost, and
    /// the refusal of `Face::responsible`.
    pub(super) fn edited(
        &self,
        checked: &mut Checked,
        parsed: &Parsed,
        mllp: &Mllp,
    ) -> Result<(origin::Responsible, Beside), Settled> {
        let beside = beside::keep(parsed.message(), &mut checked.bundle, &mut checked.lost);
        if !checked.lost.is_empty() {
            return Err(Settled::Lost(std::mem::take(&mut checked.lost)));
        }
        let bundle = &mut checked.bundle;
        if mllp.profiles.is_empty() {
            let shipped = messages::profiles(&self.facade.programs());
            edit::claim_profiles(bundle, &shipped);
        } else {
            edit::claim_profiles(bundle, &mllp.profiles);
        }
        edit::link_subjects(bundle);
        vaccination::name_parties(bundle);
        Ok((Self::responsible(parsed, checked, mllp)?, beside))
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
        let client = self.client(stamped);
        let run = (routed, Run::Delivery, &client);
        let (ready, visit) = match self.ready(inbound, guided, run, &mut tally).await {
            Ok(ready) => ready,
            Err(settled) => return (settled, tally),
        };
        let place = match self.place().await {
            Ok(place) => place,
            Err(settled) => return (settled, tally),
        };
        let references = references_of(&ready.bundle);
        let of_message = (message, visit.as_ref());
        let made = || ready.ingest((&self.facade, client.clone()), &references, of_message);
        let of_ready = (message, &ready);
        let mut tried = self.attempt(&made, of_ready, routed).await;
        let unknown = waits(&tried);
        if unknown && let Ok(attempt) = &mut tried {
            attempt.results.release();
            attempt.known.release();
        }
        match self
            .since_registered(&ready.bundle, unknown, self.registration_wait)
            .await
        {
            // Another message about the order may have come meanwhile, so it is settled again.
            Ok(true) => tried = self.attempt(&made, of_ready, routed).await,
            Ok(false) => {}
            Err(settled) => return (settled, tally),
        }
        let Attempt {
            results,
            known,
            ingest,
            outcome,
        } = match tried {
            Ok(attempt) => attempt,
            Err(settled) => return (settled, tally),
        };
        tally.settled(&results, &known, &ready.bundle);
        match outcome {
            Ok(ingested) => {
                tally.stored(&ingested);
                let settled = self
                    .kept(ingested, (visit, results, known), (place, message, peer))
                    .await;
                (settled, tally)
            }
            Err(refused)
                if (results.whole() || known.whole())
                    && refused.cause() == Some(Cause::NothingMapped) =>
            {
                (Settled::Repeated, tally)
            }
            Err(refused) => {
                let settled = match visit.filter(|_| alone(&refused, message)) {
                    Some(visit) => {
                        let stored = (&ingest, &ready.bundle);
                        self.visited(visit, stored, (place, message, peer), &refused)
                            .await
                    }
                    None => registered(refused, message, ready.event),
                };
                if let Settled::Registered { untaken } = settled {
                    tally.skipped = untaken;
                }
                (settled, tally)
            }
        }
    }

    /// Returns the CDR client whose requests name the acknowledgment `stamped`.
    fn client(&self, stamped: &Stamped) -> crate::cdr::CdrClient {
        match crate::cdr::ids::RequestId::new(&stamped.control_id) {
            Ok(id) => self.facade.client().with_request_id(id),
            Err(_) => self.facade.client().clone(),
        }
    }

    /// Returns whether the patient of `bundle`, when `unknown` to the identity
    /// source, is registered now, so the message is to be taken again. A
    /// registration on its way is waited for, `bound` at most.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Registering`] when the registration did not arrive in
    /// time or the intake could not be read, and
    /// [`Settled::RegistrationParked`] when it failed for good.
    pub(super) async fn since_registered(
        &self,
        bundle: &Value,
        unknown: bool,
        bound: Duration,
    ) -> Result<bool, Settled> {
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
    /// source says, its patient events stored in a [`Run::Delivery`], and
    /// reads through `client` what it does to its visit.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`checked`], of the patient events, of
    /// `Face::edited` and of `Face::visit`.
    pub(super) async fn ready(
        &self,
        inbound: &Inbound,
        (control, mapped): (MessageControlId, Mapped),
        (routed, run, client): (&Routed, Run, &crate::cdr::CdrClient),
        tally: &mut Tally,
    ) -> Result<(Ready, Option<stored::Due>), Settled> {
        let mllp = routed.mllp();
        let message = inbound.parsed().message();
        let mut checked = checked(inbound, mapped, mllp, tally)?;
        let (key, event) = self
            .admitted(
                message,
                (&checked.message_type, &control),
                &checked.bundle,
                (routed, run),
            )
            .await?;
        let (responsible, beside) = self.edited(&mut checked, inbound.parsed(), mllp)?;
        tally.beside = beside.told();
        tally
            .other_observers
            .clone_from(&responsible.authors.others);
        let Checked {
            message_type,
            mut bundle,
            ..
        } = checked;
        let visit = self
            .visit(client, message, routed, &mut bundle)
            .await
            .map_err(Settled::Visit)?;
        tally.visit_unkept = match visit {
            Some(_) => None,
            None => stored::unkept(message, sender_of(routed)),
        };
        let sending = origin::sending_system(message);
        let control_item =
            origin::control_item(control.as_str(), message_type.as_str(), sending.as_deref());
        let mut settings = self.facade.settings().clone();
        if let Some(policy) = mllp.policy() {
            settings.ehr_policy = policy;
        }
        settings.subject = settings.subject.accepting(mllp.domains());
        let ready = Ready {
            bundle,
            provenance: Provenance::Message {
                item: SourceItem::message(control, message_type),
                key,
            },
            event,
            settings,
            responsible,
            beside,
            control: control_item,
        };
        Ok((ready, visit))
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
            if trigger == intake::Trigger::Death {
                return Err(Settled::NoDeath);
            }
            return Ok(Registration::NoIntake);
        };
        let mut events = intake::events(message, bundle, (trigger, &routed.mllp().domains()), key)
            .map_err(Settled::Unidentified)?;
        let stored = match trigger {
            intake::Trigger::Death => Registration::Death,
            intake::Trigger::Upsert | intake::Trigger::Merge => Registration::Stored,
        };
        if run == Run::Trial {
            return Ok(stored);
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
        Ok(stored)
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
pub(super) fn local(zone: Option<&SenderZone>) -> Option<&dyn LocalZone> {
    let zone: &dyn LocalZone = zone?;
    Some(zone)
}

/// A mapped message whose patient identifiers each name their system.
pub(super) struct Checked {
    /// The message type.
    pub(super) message_type: MessageType,
    /// The message Bundle.
    pub(super) bundle: Value,
    /// Where the first value of each entry the maps wrote came from, by its
    /// `fullUrl`: an entry can be taken out later.
    pub(super) origins: BTreeMap<String, Location>,
    /// Where each result is whose value the run lost.
    pub(super) lost: Vec<Location>,
}

/// Counts the outcomes of the guide's run over `inbound` in `tally` and
/// returns what the message holds.
///
/// # Errors
///
/// Returns [`Settled::Unregistered`] for a PID-3 assigning authority the
/// identifier registry left unsettled, [`Settled::Time`] for the time of a
/// result that is none, for one whose zone neither the message nor its source
/// names and for a result from after its own message,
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
    if let Some(at) = times::unreadable(inbound.parsed().message()) {
        return Err(Settled::Time(times::Fault::Unreadable(at)));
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
    let origins = author::by_entry(mapped.bundle(), mapped.origins());
    let mut bundle = mapped.into_bundle();
    let message = inbound.parsed().message();
    number::identify(&mut bundle, message, mllp.patient_number_system.as_deref())
        .map_err(Settled::PatientNumber)?;
    let made = message.header().and_then(|header| header.text(7));
    let made = made.and_then(|made| times::instant(made, &zones));
    tally.untimed = collection::place(
        &mut bundle,
        (message, &zones),
        made.unwrap_or_else(jiff::Timestamp::now),
    );
    Ok(Checked {
        message_type,
        bundle,
        origins,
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

/// Returns the acknowledgment code and the errors `settled` owes, with the
/// reasons `tally` holds why the message's visit, a specimen or something it
/// says of a report is not kept: a warning beside an `AA`, as for a time nobody
/// states, and for a visit the first error of a message nothing takes. What is
/// kept as text is named beside an `AA` too.
pub(super) fn answered(settled: &Settled, tally: &Tally) -> (Code, Vec<ack::Error>) {
    let (code, mut errors) = answer::acknowledgment(settled);
    if code == Code::Accept {
        errors.extend(answer::vaccinations::kept_as_text(&tally.beside));
        errors.extend(known::answer::told(&tally.notes));
    }
    if let Some(why) = tally.visit_unkept {
        let visit = answer::left_aside(Location::segment("PV1", 1).with_field(19), why);
        match settled {
            _ if code == Code::Accept => errors.push(visit),
            Settled::Refused(refused) if refused.cause() == Some(Cause::NothingMapped) => {
                let severity = Severity::Error;
                errors.insert(0, ack::Error { severity, ..visit });
            }
            _ => {}
        }
    }
    if let Some(why) = tally.specimen_unkept.filter(|_| code == Code::Accept) {
        errors.push(answer::left_aside(Location::segment("SPM", 1), why));
    }
    if tally.untimed && code == Code::Accept {
        let at = Location::segment("OBR", 1).with_field(7);
        errors.push(answer::left_aside(at, answer::UNTIMED));
    }
    if code == Code::Accept {
        let others = tally.other_observers.iter().cloned();
        errors.extend(others.map(|at| answer::left_aside(at, answer::ANOTHER_OBSERVER)));
    }
    let left_out = tally.left_out.as_deref();
    if let Some(why) = left_out.filter(|_| code == Code::Accept) {
        errors.push(answer::left_aside(Location::segment("OBR", 1), why));
    }
    (code, errors)
}

/// Whether nothing of `message` was taken and it lost no result, so what it
/// does to its visit is all it does.
pub(super) fn alone(refused: &Refused, message: &Message) -> bool {
    refused.cause() == Some(Cause::NothingMapped) && !origin::carries_results(message)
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
    if !alone(&refused, message) {
        return Settled::Refused(refused);
    }
    match event {
        Registration::Stored => Settled::Registered {
            untaken: refused.issues().len().saturating_sub(1),
        },
        Registration::NoIntake => Settled::NoIntake,
        Registration::Death | Registration::None => Settled::Refused(refused),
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
