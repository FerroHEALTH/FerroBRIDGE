// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message through the face: routed to its source, mapped, committed
//! through the ingest service, recorded and acknowledged.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrobridge_hl7v2::ack::{self, Code, Header, Reply, Severity};
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::terminology::Terminology;
use ferrobridge_hl7v2::map::zone::{LocalZone, Reading, Zones};
use ferrobridge_hl7v2::mllp::Malformed;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Message, Parsed};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::{ItemId, MessageControlId, MessageType, SourceItem};
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use tracing::Instrument;

use crate::facade::ingest::{Cause, Ingest, Provenance, Refused};
use crate::facade::references::entries_of;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::beside::Beside;
use crate::hl7v2::checked::{Checked, checked};
use crate::hl7v2::correction::held::{Fault, HeldBack};
use crate::hl7v2::correction::marker;
use crate::hl7v2::kept::{attributed, sender_of};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::known::underway::{Ended, Held};
use crate::hl7v2::patient::Admitted;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::times::SenderZone;
use crate::hl7v2::visit::{encounter, stored};
use crate::hl7v2::wait::Arrival;
use crate::hl7v2::{
    Face, Routed, administered, answer, beside, control, correction, disposition, document, edit,
    failed, groups, intake, known, local_values, origin, parties, pending, repeat, status, uncoded,
    undated, unitless, untold, vaccination, wait,
};
use crate::identity::message::MessageKey;
use crate::mappings::shipped::messages;
use crate::sources::document::Mllp;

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
    /// The index was given a detail of the patient that the message leaves out, and
    /// holds the death that stands, so nothing is handed on to it.
    Withheld,
    /// The intake stored the death that stands, or its end, as a message about a
    /// visit leaves it. What the message does to the visit is still to be taken.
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
#[derive(Clone)]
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
    responsible: parties::Responsible,
    /// The observations and notes kept as text with its vaccinations.
    pub(super) beside: Beside,
    /// What the message alone shows to be wrong with some of its results, while it has
    /// others.
    pub(super) faults: Vec<Fault>,
    /// The types of its specimens as the maps wrote them.
    pub(super) types: local_values::Types,
    /// The allergies it brings that a mapping takes.
    pub(super) allergies: Vec<known::allergies::Place>,
    /// The identifier of the message in the bridge.
    control: ItemId,
    /// What the message holds in every replica while it is stored.
    pub(super) underway: Arc<Held>,
}

impl Ready {
    /// Returns this message with the results `faults` name as their lines alone
    /// ([`marker::state`]).
    pub(super) fn without(&self, read: (&Message, &Zones<'_>), faults: Vec<Fault>) -> Self {
        let mut parted = self.clone();
        marker::state(&mut parted.bundle, read, &faults);
        parted.faults = faults;
        parted
    }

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
        let mut contents = self.beside.contents();
        contents.extend(known::allergies::contents(&self.allergies));
        if let Some(visit) = visit
            && let Some(position) = visit.position()
        {
            let sent = untold::as_sent(message, visit.states_admission());
            contents.extend(sent.map(|sent| (position, sent)));
        }
        let ingest = facade
            .ingest_under(client, &self.settings)
            .with_references(references)
            .with_hold(self.underway.as_ref())
            .changing_its_own()
            .with_original_contents(contents);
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
pub(super) struct Answered {
    /// The acknowledgment code.
    pub(super) code: Code,
    /// The acknowledgment's bytes.
    pub(super) reply: Vec<u8>,
    /// The reason code and the reason a refusal enters the failures queue
    /// with, when it has its own.
    pub(super) reason: Option<(&'static str, &'static str)>,
    /// What of the message the queue lists for a person, whatever its code.
    pub(super) open: Vec<Open>,
    /// Whether the queue lists each result of a refused message already, and not the message.
    pub(super) is_listed: bool,
    /// What the queue lists of earlier messages that this one settles.
    pub(super) settled: Vec<String>,
    /// What it lists of the patient, beside the message itself when that is refused.
    pub(super) patient: Vec<Open>,
}

impl Answered {
    /// Returns the answer to a message that leaves nothing for a person to look at.
    const fn alone(
        code: Code,
        reply: Vec<u8>,
        reason: Option<(&'static str, &'static str)>,
    ) -> Self {
        Self {
            code,
            reply,
            reason,
            open: Vec::new(),
            is_listed: false,
            settled: Vec::new(),
            patient: Vec::new(),
        }
    }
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
    /// when no header can be read to address one, or when the sender asks for
    /// none (MSH-15 and MSH-16).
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
                Received::Answered {
                    code,
                    errors,
                    reply,
                } => {
                    tracing::info!(ack = code.as_str(), "answered before mapping");
                    let reason = failed::before_mapping(&errors);
                    Some(Answered::alone(code, reply, reason))
                }
                Received::Parsed(inbound) => match self.let_in(routed, connection).await {
                    Ok(routed) => {
                        Box::pin(self.settle(&inbound, &stamped, connection.peer(), &routed)).await
                    }
                    Err(settled) => {
                        Self::acknowledge(&inbound, &settled, &Tally::default(), &stamped, false)
                    }
                },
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
            let queue = (queue, self.facade.store());
            failed::noted(queue, message, header.as_ref(), answered).await;
        }
        let answered = answered?;
        if header.is_some_and(|header| header.reply_to(answered.code) == Reply::Nothing) {
            connection.leave_unanswered();
            return None;
        }
        Some(answered.reply)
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
            let (settled, mut tally) = Box::pin(self.ingest(inbound, stamped, peer, routed)).await;
            let message = inbound.parsed().message();
            let control = message.control_id().unwrap_or_default();
            let about = (message, tally.composition.as_deref());
            let listed = untold::queue::listed(&tally.untold, sender_of(routed), about);
            tally.open.extend(listed);
            let texts =
                pending::listed(&tally.pending, &tally.listing, (sender_of(routed), control));
            tally.open.extend(texts);
            let about = (control, tally.composition.as_deref());
            let gone = tally.parts_gone.iter();
            let gone = gone.map(|one| one.open(sender_of(routed), about));
            tally.open.extend(gone);
            let undated = undated::listed(&tally.undated, sender_of(routed), control);
            tally.open.extend(undated);
            (settled, tally)
        } else {
            (Settled::TableMaps, Tally::default())
        };
        let answered = Self::acknowledge(
            inbound,
            &settled,
            &tally,
            stamped,
            routed.mllp().log_outcomes,
        )?;
        if answered.code == Code::Accept {
            let tests = unitless::seen(inbound.parsed().message(), &tally);
            self.saw(routed, &tests).await;
        }
        Some(answered)
    }

    /// Keeps `tests`, of which a message from the source of `routed` has a number without a
    /// unit, for the person who names those that have none.
    async fn saw(&self, routed: &Routed, tests: &[unitless::Test]) {
        let Some(kept) = self.unitless.as_ref().filter(|_| !tests.is_empty()) else {
            return;
        };
        if let Err(error) = kept.seen(routed.source.id, tests).await {
            // NOTE: no specification governs this: our own design; the message is stored and its
            // sender is told, so the next one with these tests brings them again.
            tracing::warn!(reason = %crate::indicators::reason(&error), "the tests that came without a unit could not be kept");
        }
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
        let open = match settled {
            Settled::Known(refusal) => refusal.open.clone(),
            _ if code == Code::Accept => tally.open.clone(),
            _ => Vec::new(),
        };
        let brought = &tally.listing.settled;
        match inbound.answer(code, &errors, stamped.stamp()) {
            Ok(reply) => Some(Answered {
                code,
                reply,
                open,
                is_listed: matches!(settled, Settled::Results(refusal) if refusal.is_listed()),
                settled: brought
                    .iter()
                    .filter(|_| code == Code::Accept)
                    .cloned()
                    .collect(),
                patient: tally.patient.clone(),
                reason,
            }),
            Err(error) => {
                tracing::warn!(error = %error, "the acknowledgment cannot be encoded");
                None
            }
        }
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
    /// [`Settled::Results`] for a status that comes without its result,
    /// [`Settled::Status`] for a result that is still to come or cannot be obtained and
    /// holds a value and for a report without a status,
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
        let zone = mllp.zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        self.leaves_some(message, contradictions(message, &zones))?;
        // A source that stores results alone needs no status of their report.
        if let Some(fault) = status::reports_unstated(message)
            && self.takes(mllp, "DiagnosticReport")
        {
            return Err(Settled::Status(fault));
        }
        if let Some(at) = groups::ambiguous(message) {
            return Err(Settled::Grouped(at));
        }
        let control = message
            .control_id()
            .and_then(|control| MessageControlId::new(control).ok())
            .ok_or(Settled::Unkeyed)?;
        Ok((control, self.run_maps(inbound, mllp).await?))
    }

    /// Returns what the guide's maps make of `inbound`, a message of the source of `mllp`.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Routes`] for a table of the source that cannot be read, and
    /// [`Settled::Unmapped`] for a run the guide refused.
    pub(super) async fn run_maps(&self, inbound: &Inbound, mllp: &Mllp) -> Result<Mapped, Settled> {
        let zone = mllp.zone();
        // A source is checked when it is saved, so one that fails here is a table that cannot be read.
        let types = mllp.files().map_err(|_refused| Settled::Routes)?;
        ferrobridge_hl7v2::map::map(
            Reading::from(inbound.parsed()).in_zone(local(zone.as_ref())),
            Maps::corrected(),
            self.terminology.as_ref(),
            &types,
        )
        .await
        .map_err(Settled::Unmapped)
    }

    /// Returns `faults`, each of single results of `message`, when it has others and the
    /// failures queue is there to list the ones that are held back.
    ///
    /// # Errors
    ///
    /// Returns how the message settles that is refused whole for the first of them.
    fn leaves_some(&self, message: &Message, faults: Vec<Fault>) -> Result<Vec<Fault>, Settled> {
        if self.takes_part(message, &faults) {
            return Ok(faults);
        }
        faults
            .into_iter()
            .next()
            .map_or_else(|| Ok(Vec::new()), |fault| Err(fault.settled()))
    }

    /// Whether a mapping stores what a message of a sender whose source says `mllp` has
    /// of the type `resource`.
    fn takes(&self, mllp: &Mllp, resource: &str) -> bool {
        if mllp.profiles.is_empty() {
            messages::profiles(&self.facade.programs()).contains_key(resource)
        } else {
            mllp.profiles.contains_key(resource)
        }
    }

    /// Claims the profiles in the Bundle of the `checked` message `parsed`, links
    /// each resource to its subject, names where a vaccination was given and who
    /// takes part in it, and returns who is responsible for the message's
    /// compositions, with the observations that are kept as text and the parts of
    /// the places that are not stored.
    ///
    /// The profiles are the source's own. A source that names none goes to the
    /// shipped HL7 v2 sets this bridge runs, so a site's mapping takes the place
    /// of theirs and never stands beside it (no specification governs this: our
    /// own design).
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Status`] for a result with a value and no status,
    /// [`Settled::Empty`] for a document without content,
    /// [`Settled::Lost`] for one whose value the run lost, and the refusal of
    /// [`parties::responsible`].
    pub(super) fn edited(
        &self,
        checked: &mut Checked,
        parsed: &Parsed,
        mllp: &Mllp,
    ) -> Result<(parties::Responsible, Beside, Vec<Location>), Settled> {
        let beside = beside::keep(parsed.message(), &mut checked.bundle, &mut checked.lost);
        let message = parsed.message();
        let zone = mllp.zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let mut faults = std::mem::take(&mut checked.faults);
        faults.extend(contradictions(message, &zones));
        let unstated = status::unstated(message, &checked.lost);
        if unstated.is_none()
            && let Some(at) = document::without_content(message, &checked.lost)
        {
            return Err(Settled::Empty(at));
        }
        faults.extend(unstated.map(Fault::Status));
        let lost = std::mem::take(&mut checked.lost);
        faults.extend((!lost.is_empty()).then_some(Fault::Lost(lost)));
        checked.faults = self.leaves_some(message, faults)?;
        status::leave_out_units(&mut checked.bundle);
        marker::state(&mut checked.bundle, (message, &zones), &checked.faults);
        let bundle = &mut checked.bundle;
        if mllp.profiles.is_empty() {
            let shipped = messages::profiles(&self.facade.programs());
            edit::claim_profiles(bundle, &shipped);
        } else {
            edit::claim_profiles(bundle, &mllp.profiles);
        }
        edit::link_subjects(bundle);
        let places = administered::place(parsed.message(), bundle);
        vaccination::name_parties(bundle);
        let written = (&checked.bundle, &checked.origins);
        let responsible = parties::responsible(parsed, written, mllp)?;
        Ok((responsible, beside, places))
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
        let inbound = &*unitless::read(undated::read(inbound, mllp, &mut tally), mllp);
        let message = inbound.parsed().message();
        let guided = match self.guided(inbound, mllp).await {
            Ok(guided) => guided,
            Err(settled) => return (settled, tally),
        };
        self.directory.served(guided.1.applied());
        let client = self.client(stamped);
        let run = (routed, Run::Delivery, &client);
        let (ready, visit) = match Box::pin(self.ready(inbound, guided, run, &mut tally)).await {
            Ok(ready) => ready,
            Err(settled) => return (settled, tally),
        };
        let delivery = (message, peer, routed);
        let taken = Box::pin(self.taken(delivery, (&ready, visit), &client, &mut tally));
        let settled = taken.await;
        let ended = Ended::of(&settled);
        self.finished(&ready, ended).await;
        (settled, tally)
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

    /// Returns what the maps made of a message, as [`checked`] does, and notes in `tally`
    /// where each field went and what is left out for want of its status. What the message
    /// was sent for is among the values that are lost then.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`checked`].
    fn held(
        &self,
        inbound: &Inbound,
        (mapped, lost): (Mapped, Vec<Location>),
        mllp: &Mllp,
        tally: &mut Tally,
    ) -> Result<Checked, Settled> {
        tally.about.carried = mapped.carried().to_vec();
        let message = inbound.parsed().message();
        let uncoded = uncoded::of(message, mapped.outcomes(), |kind| self.takes(mllp, kind));
        let mut checked = checked(inbound, (mapped, lost), mllp, tally)?;
        checked.lost.extend(uncoded.refused);
        tally.about.uncoded = uncoded.told;
        Ok(checked)
    }

    /// Makes the mapped message ready for the ingest service, as `routed`'s
    /// source says, its patient events stored in a [`Run::Delivery`], and
    /// reads through `client` what it does to its visit.
    ///
    /// # Errors
    ///
    /// Returns the refusals of `Face::named`, of [`checked`], of the patient events, of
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
        let mapped = self.named(inbound, mapped, mllp).await?;
        let mut checked = self.held(inbound, mapped, mllp, tally)?;
        self.own_tests(message, routed, &mut checked, tally).await?;
        let (key, patient) = self
            .admitted(
                message,
                (&checked.message_type, &control),
                &checked.bundle,
                (routed, run),
            )
            .await?;
        // The patient is stored by now, so what became of it is told of a refused message too.
        patient.tell(tally);
        let edited = self.edited(&mut checked, inbound.parsed(), mllp);
        if edited.is_err() {
            patient.death.tell(patient.key.as_deref(), tally);
        }
        let (responsible, beside, places) = edited?;
        tally.beside = beside.told();
        tally.places = places;
        tally.unknown_amounts = vaccination::unknown_amounts(message, &checked.bundle);
        tally.other_observers.clone_from(&responsible.others);
        tally
            .other_laboratories
            .clone_from(&responsible.laboratories);
        let Checked {
            message_type,
            mut bundle,
            faults,
            types,
            ..
        } = checked;
        let visit = self
            .visit(client, message, (routed, patient.death), &mut bundle)
            .await;
        if !matches!(visit, Ok(Some(_))) {
            patient.death.tell(patient.key.as_deref(), tally);
        }
        let visit = visit.map_err(Settled::Visit)?;
        if let Some(due) = &visit {
            due.tell(tally);
        } else {
            tally.visit_unkept = stored::unkept(message, sender_of(routed));
        }
        tally.about.visit = match visit.as_ref().map(stored::Due::change) {
            Some(stored::Change::Withdrawn) => untold::Visit::Answered,
            Some(stored::Change::Opened | stored::Change::Changed) => untold::Visit::Written,
            Some(stored::Change::Unchanged) | None => untold::Visit::Named,
        };
        tally.about.is_death_told = visit.is_some() || is_death_told(patient.registration, tally);
        tally.about.disposition =
            disposition::of(message, self.terminology.as_ref().map(Terminology::client)).await;
        tally.is_unattended =
            tally.about.visit == untold::Visit::Written && !encounter::names_a_clinician(message);
        let translator = self.facade.translator();
        let carried = &tally.about.carried;
        let allergies = known::allergies::brought(message, carried, &mut bundle, translator);
        let allergies = Box::pin(allergies).await?;
        let (application, facility) = sender_of(routed);
        let sent = known::Sent {
            sender: format!("{application}^{facility}"),
            control: control.as_str().to_owned(),
        };
        let sending = origin::sending_system(message);
        let control_item =
            origin::control_item(control.as_str(), message_type.as_str(), sending.as_deref());
        let mut settings = self.facade.settings().clone();
        settings.ehr_policy = mllp.policy().unwrap_or(settings.ehr_policy);
        settings.subject = settings.subject.accepting(mllp.domains());
        let ready = Ready {
            bundle,
            underway: Arc::new(Held::new(
                (key.contribution(self.facade.store()), sent),
                self.facade.store_handle(),
                self.failures.clone(),
                self.order_wait,
            )),
            provenance: Provenance::Message {
                item: SourceItem::message(control, message_type),
                key,
            },
            event: patient.registration,
            settings,
            responsible,
            beside,
            faults,
            types,
            allergies,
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
    ) -> Result<(MessageKey, Admitted), Settled> {
        let named = (message_type.as_str(), control.as_str());
        // NOTE: no specification governs this: our own design; a control character is the
        // one thing a part of the key refuses, so the message has no usable number.
        let key = repeat::key_of(message, named, &routed.route, self.facade.store())
            .map_err(|_control_character| Settled::Unkeyed)?;
        let patient = self
            .store_patient(message, bundle, (routed, run), &key)
            .await?;
        Ok((key, patient))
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

/// Returns what the statuses of the results of `message` contradict in it, its times read
/// in `zones`.
fn contradictions(message: &Message, zones: &Zones<'_>) -> Vec<Fault> {
    let pending = status::pending_with_value(message, zones);
    let absent = status::absent_with_value(message, zones);
    let statuses = pending.into_iter().chain(absent).map(Fault::Status);
    let alone = correction::settle::status_alone(message).into_iter();
    alone.chain(statuses).collect()
}

/// Returns the acknowledgment code and the errors `settled` owes, with the
/// reasons `tally` holds why the message's visit, a specimen or something it
/// says of a report is not kept: a warning beside an `AA`, as for a time nobody
/// states, and for a visit the first error of a message nothing takes. What is
/// kept as text is named beside an `AA` too.
pub(super) fn answered(settled: &Settled, tally: &Tally) -> (Code, Vec<ack::Error>) {
    let (code, mut errors) = answer::acknowledgment(settled);
    errors.splice(0..0, answer::visits::unattended(settled, tally));
    if code == Code::Accept {
        // First, so that nobody reads the answer as one to a message that is stored whole.
        errors.splice(0..0, tally.held.iter().map(HeldBack::told));
        errors.extend(answer::vaccinations::kept_as_text(&tally.beside));
        errors.extend(tally.unknown_amounts.iter().map(|at| {
            let why = "999 is read as an amount that is not known, so neither a dose nor its unit is stored";
            answer::left_aside(vec![at.clone()], why)
        }));
        let places = tally.places.iter();
        errors
            .extend(places.map(|at| answer::left_aside(vec![at.clone()], administered::NOT_KEPT)));
        errors.extend(known::answer::told(&tally.notes));
        let undated = tally.undated.iter().cloned();
        errors.extend(undated.map(|at| answer::left_aside(vec![at], undated::NO_DATE)));
        let untold = tally.untold.iter().cloned();
        errors.extend(untold.map(|(at, why)| answer::left_aside(at, why.text())));
    }
    // What is said of the patient (PID) stands when the rest of the message is refused.
    let notices = tally.notices.iter().cloned();
    let notices = notices.filter(|(at, _)| code == Code::Accept || at.segment == "PID");
    errors.extend(notices.map(|(at, why)| answer::left_aside(vec![at], why)));
    if let Some(why) = tally.visit_unkept {
        let visit = answer::left_aside(vec![Location::segment("PV1", 1).with_field(19)], why);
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
        errors.push(answer::left_aside(vec![Location::segment("SPM", 1)], why));
    }
    if tally.untimed && code == Code::Accept {
        let at = Location::segment("OBR", 1).with_field(7);
        errors.push(answer::left_aside(vec![at], answer::UNTIMED));
    }
    if code == Code::Accept {
        let others = tally.other_observers.iter().cloned();
        errors.extend(others.map(|at| answer::left_aside(at, answer::ANOTHER_OBSERVER)));
        let others = tally.other_laboratories.iter().cloned();
        errors.extend(others.map(|at| answer::left_aside(at, answer::ANOTHER_LABORATORY)));
        let again = tally.again.iter().cloned();
        errors.extend(again.map(|(at, why)| answer::left_aside(at, why)));
        let unread = tally.unread_analyses.clone();
        errors.extend(
            (!unread.is_empty()).then(|| answer::left_aside(unread, answer::UNREAD_ANALYSIS)),
        );
        let asides = tally.asides.iter().cloned();
        errors.extend(asides.map(|(at, why)| answer::left_aside(at, why)));
        let gone = tally.gone.iter().cloned();
        errors.extend(gone.map(|(at, why)| answer::left_aside(at, &why)));
    }
    let left_out = tally.left_out.as_deref();
    if let Some(why) = left_out.filter(|_| code == Code::Accept) {
        errors.push(answer::left_aside(vec![Location::segment("OBR", 1)], why));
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
        Registration::Stored | Registration::Withheld => Settled::Registered {
            untaken: refused.issues().len().saturating_sub(1),
        },
        Registration::NoIntake => Settled::NoIntake,
        Registration::Death | Registration::None => Settled::Refused(refused),
    }
}

/// Whether what became of the patient event, the `registration`, or a notice of `tally` tells
/// of the death in a message.
fn is_death_told(registration: Registration, tally: &Tally) -> bool {
    let is_kept = matches!(
        registration,
        Registration::Stored | Registration::Death | Registration::Withheld
    );
    is_kept
        || tally.notices.iter().any(|(at, _)| {
            at.segment == "PID" && matches!(at.field, Some(intake::PID_29 | intake::PID_30))
        })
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
