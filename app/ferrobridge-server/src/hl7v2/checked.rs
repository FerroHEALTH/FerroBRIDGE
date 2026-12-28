// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the maps made of a message, once its patient, its times and its results
//! are known to be ones the bridge can store.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::Mapped;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;
use fhirconnect::engine::origin::MessageType;

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::{Settled, lost, unsettled};
use crate::hl7v2::correction::held::Fault;
use crate::hl7v2::exchange::local;
use crate::hl7v2::{
    absent, author, collection, message_type_of, number, origin, pending, status, times,
};
use crate::sources::document::Mllp;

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
    /// What the message alone shows to be wrong with some of its results, while it has
    /// others.
    pub(super) faults: Vec<Fault>,
}

/// Counts the outcomes of the guide's run over `inbound` in `tally` and
/// returns what the message holds.
///
/// # Errors
///
/// Returns [`Settled::Unregistered`] for a PID-3 assigning authority the
/// identifier registry left unsettled, [`Settled::Time`] for the time of a
/// result that is none, for one whose zone neither the message nor its source
/// names, for one from after its own message and for a vaccination from before the
/// birth of its patient, [`Settled::PatientNumber`]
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
    if let Some(at) = times::before_birth(inbound.parsed().message()) {
        return Err(Settled::Time(times::Fault::BeforeBirth(at)));
    }
    let message_type = message_type_of(inbound).ok_or(Settled::Unkeyed)?;
    let mut lost = lost(mapped.outcomes());
    // The value of a result that is taken back is never stored.
    lost.retain(|at| !origin::is_withdrawn(inbound.parsed().message(), at));
    let origins = author::by_entry(mapped.bundle(), mapped.origins());
    let message = inbound.parsed().message();
    let texts = pending::texts(message, &zones);
    tally.about.valueless = status::valueless(message, &zones);
    let (words, judged) = (absent::words(message, &zones), absent::judged(message));
    // The words are stored as a comment, whatever their type says of them.
    lost.retain(|at| {
        let is_value = at.segment == "OBX" && at.field == Some(5);
        !(is_value && words.contains_key(&at.sequence))
    });
    let is_bare = |place: &usize| words.contains_key(place) || judged.contains_key(place);
    let bare = absent::resources(is_bare, mapped.carried());
    tally.about.judged = judged.keys().copied().collect();
    let pending = pending::resources(&texts, mapped.carried());
    tally.asides = times::unread_precisions(inbound.parsed());
    tally
        .asides
        .extend(times::without_an_hour(mapped.outcomes()));
    tally.asides.extend(pending::told(&texts));
    tally.asides.extend(absent::told(&words, &judged));
    tally.pending = texts;
    tally.hours = times::hours_alone(mapped.outcomes());
    let mut bundle = mapped.into_bundle();
    pending::leave_out(&mut bundle, &pending);
    absent::state(&mut bundle, &bare, (&words, &judged));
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
        faults: (!tally.unread_times.is_empty())
            .then(|| Fault::Time(tally.unread_times.clone()))
            .into_iter()
            .collect(),
    })
}
