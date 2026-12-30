// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the guide's maps make of a message, and what of it the site's mappings take.

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::zone::{Reading, Zones};
use ferrobridge_hl7v2::parse::{Location, Message, Parsed};
use fhirconnect::engine::origin::MessageControlId;

use super::local;
use crate::facade::ingest::whose::Ahead;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::beside::Beside;
use crate::hl7v2::blocks::Blocks;
use crate::hl7v2::checked::Checked;
use crate::hl7v2::correction::held::Fault;
use crate::hl7v2::correction::marker;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::{
    Face, administered, beside, control, correction, document, edit, file, groups, origin, parties,
    status, vaccination,
};
use crate::mappings::shipped::messages;
use crate::sources::document::Mllp;

/// The processing id (HL7 table 0103) of a production message.
const PRODUCTION: &str = "P";

impl Face {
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
    pub(in crate::hl7v2) async fn guided(
        &self,
        inbound: &Inbound,
        (mllp, run): (&Mllp, Run),
    ) -> Result<(MessageControlId, Mapped, Option<Ahead>), Settled> {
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
        if let Some(at) = groups::ambiguous(message).filter(|at| !Blocks::of(message).holds(at)) {
            return Err(Settled::Grouped(at));
        }
        let control = message
            .control_id()
            .and_then(|control| MessageControlId::new(control).ok())
            .ok_or(Settled::Unkeyed)?;
        // NOTE: no specification governs this: our own design; the question is sent first and
        // always waited for, so its audit record is written when the maps refuse the message too.
        let (ahead, mapped) = tokio::join!(
            biased;
            self.asked_ahead(inbound, (mllp, run)),
            self.run_maps(inbound, mllp),
        );
        Ok((control, mapped?, ahead))
    }

    /// Returns what the guide's maps make of `inbound`, a message of the source of `mllp`.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::Routes`] for a table of the source that cannot be read, and
    /// [`Settled::Unmapped`] for a run the guide refused.
    pub(in crate::hl7v2) async fn run_maps(
        &self,
        inbound: &Inbound,
        mllp: &Mllp,
    ) -> Result<Mapped, Settled> {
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
    pub(super) fn takes(&self, mllp: &Mllp, resource: &str) -> bool {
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
    pub(in crate::hl7v2) fn edited(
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
        if document::is_cancel(message) {
            // A cancel stores nothing of its text, so it is taken without one.
            checked.lost.retain(|at| at.segment != "OBX");
        }
        let unstated = status::unstated(message, &checked.lost);
        if unstated.is_none()
            && let Some(at) = document::without_content(message, &checked.lost)
        {
            return Err(Settled::Empty(at));
        }
        faults.extend(unstated.map(Fault::Status));
        let mut lost = std::mem::take(&mut checked.lost);
        faults.extend(file::faults(message, &mut lost, mllp)?);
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
