// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face's refused messages in the failures queue
//! (`docs/architecture.md` §7, "The failures queue").
//!
//! A message is known by its sender, its MSH-10 and a digest of its content, so
//! the same message sent again and taken resolves its entry, and another one under
//! the same number leaves it open. No specification governs a failures queue: our
//! own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::ack::{Code, Error, Header};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};
use ferrobridge_operator_api::failures::State;

use super::correction::fault::{INACTIVE, STILL_STANDS};
use super::exchange::Answered;
use super::known::open::Open;
use super::{repeat, route_of};
use crate::failures::queue::Queue;
use crate::identity::store::Store;

/// What the queue shows for a message that has no number, or whose header does not
/// read.
const UNNUMBERED: &str = "a message without a readable number (MSH-10)";

/// What the history of an entry says once its message is taken.
const TAKEN: &str = "the sender sent the message again, and it was taken";

/// Returns what the queue knows the message `bytes` by, whose number is `control`.
/// It shows no value of the content.
pub(super) fn key_of(store: &dyn Store, bytes: &[u8], control: Option<&str>) -> String {
    let control = control.unwrap_or_default();
    let numbered = route_of(bytes).map_or_else(
        || format!("/{control}/"),
        |(application, facility)| numbered((&application, &facility), control),
    );
    let digest = repeat::digest_of(store, bytes);
    format!("{numbered}{digest}")
}

/// Returns what the key of each message of the `sender` with the number `control` begins with.
pub(super) fn numbered(sender: (&str, &str), control: &str) -> String {
    format!("{}^{}/{control}/", sender.0, sender.1)
}

/// Resolves the entry of the message `bytes` in the failures `queue`, which was
/// refused before and is taken now.
pub(super) async fn taken(queue: &Queue, store: &dyn Store, bytes: &[u8], header: Option<&Header>) {
    let key = key_of(store, bytes, header.and_then(Header::control_id));
    let lane = ferrobridge_operator_api::failures::Lane::Hl7v2;
    if let Err(error) = queue.resolve(lane, &[key], TAKEN).await {
        // NOTE: no specification governs this: our own design; the message is stored, so an entry
        // that stays open is one a person closes.
        tracing::warn!(reason = %crate::indicators::reason(&error), "the entry of a message that was taken could not be resolved in the failures queue");
    }
}

/// Returns the reason code and the reason a message answered `code` enters
/// the queue with: `reason`, or without one what the code says.
pub(super) fn named(
    code: Code,
    reason: Option<(&'static str, &'static str)>,
) -> (&'static str, &'static str) {
    reason.unwrap_or(match code {
        Code::Reject => ("message-rejected", "the face rejected the message (AR)"),
        Code::Error | Code::Accept => (
            "message-refused",
            "the face answered the message with an application error (AE)",
        ),
    })
}

/// Returns the reason a message that is answered before it is mapped, with
/// `errors` and `code`, enters the queue with, when it has its own.
pub(super) fn before_mapping(code: Code, errors: &[Error]) -> Option<(&'static str, &'static str)> {
    let mut codes = errors.iter().map(|error| error.code);
    if codes.any(|code| code == ErrorCode::UnsupportedVersion) {
        return Some((
            "version-not-read",
            "MSH-12 names an HL7 version the face has no tables of (AR)",
        ));
    }
    (code == Code::Error).then_some((
        "message-refused",
        "the message does not have the form HL7 gives it (AE), so nothing of it was done: what it corrects or cancels still stands",
    ))
}

/// Keeps the message `bytes` the face answered `code` in the failures
/// `queue`, with `reason` or, without one, what its code says. `standing` is the order that
/// was refused for what a composition holds, and the version of that one, and `holds` is how many
/// resources of each kind a message brings that is refused for its number.
pub(super) async fn queued(
    (queue, store): (&Queue, &dyn Store),
    bytes: &[u8],
    header: Option<&Header>,
    (code, reason): (Code, Option<(&'static str, &'static str)>),
    (standing, people, holds): (Option<&(Location, String)>, Option<&str>, Option<&str>),
) {
    let control_id = header.and_then(Header::control_id);
    let record_key = key_of(store, bytes, control_id);
    let message_type = header.and_then(Header::type_code);
    let (reason_code, reason) = named(code, reason);
    let reason = standing.map_or(Cow::Borrowed(reason), |(order, _)| {
        Cow::Owned(format!("{order}: {reason}"))
    });
    let reason = match holds {
        Some(holds) => Cow::Owned(format!("{reason}. The message holds: {holds}")),
        None => reason,
    };
    let failed = crate::failures::Failed {
        lane: ferrobridge_operator_api::failures::Lane::Hl7v2,
        record_key: &record_key,
        record: control_id.unwrap_or(UNNUMBERED),
        reason_code,
        reason: &reason,
        mapping: message_type.as_deref(),
        place: [None; 3],
        composition: standing.map(|(_, version)| version.as_str()),
        run: None,
        link: crate::failures::Link::None,
        state: if STILL_STANDS.contains(&reason_code) || reason_code == INACTIVE {
            State::NeedsDecision
        } else {
            State::NeedsMappingChange
        },
    };
    let mut kept = queue.record(&failed).await;
    if let (Ok(()), Some(people)) = (&kept, people) {
        let pool = queue.pool();
        kept = crate::failures::same_patient::is_about(pool, &record_key, people).await;
    }
    if let Err(error) = kept {
        // NOTE: no specification governs this: our own design; the sender holds the
        // acknowledgment it was answered, so a queue that cannot keep it is logged.
        tracing::warn!(reason = %crate::indicators::reason(&error), "a refused HL7 v2 message could not be kept in the failures queue");
    }
}

/// Returns `one`, what of the message `control` (MSH-10) of the type `kind` a person has to
/// look at, as the failures queue takes it.
fn brought<'a>(
    one: &'a Open,
    (control, kind): (&'a str, Option<&'a str>),
) -> crate::failures::Failed<'a> {
    crate::failures::Failed {
        lane: ferrobridge_operator_api::failures::Lane::Hl7v2,
        record_key: &one.key,
        record: control,
        reason_code: one.code,
        reason: &one.reason,
        mapping: kind,
        place: [None; 3],
        composition: one.composition.as_deref(),
        run: None,
        link: crate::failures::Link::None,
        state: State::NeedsDecision,
    }
}

/// Lists in the failures `queue` each result of the message `control` (MSH-10) of the type
/// `kind` that is held back, the `open` ones, before the others are stored.
///
/// # Errors
///
/// Returns [`sqlx::Error`] when one cannot be kept, so that nothing is stored without it.
pub(super) async fn held(
    queue: &Queue,
    (control, kind): (&str, &str),
    open: &[Open],
) -> Result<(), sqlx::Error> {
    for one in open {
        let failed = brought(one, (control, Some(kind)));
        queue.brought_again(&failed).await?;
    }
    Ok(())
}

/// Lists in the failures `queue` each of `open`, what of a message a person has
/// to look at. Another message that brings the same one counts as one more try.
pub(super) async fn listed(queue: &Queue, header: Option<&Header>, open: &[Open]) {
    let Some(control_id) = header.and_then(Header::control_id) else {
        return;
    };
    let message_type = header.and_then(Header::type_code);
    for one in open {
        let failed = brought(one, (control_id, message_type.as_deref()));
        if let Err(error) = queue.brought_again(&failed).await {
            // NOTE: no specification governs this: our own design; the sender holds the warning it
            // was answered with, so a queue that cannot keep it is logged.
            tracing::warn!(reason = %crate::indicators::reason(&error), "what a person has to look at could not be kept in the failures queue");
        }
    }
}

/// Lists in `queue` what a person has to look at of the `message` that is `answered`:
/// the message itself when it is refused, and what stands of its patient. What it
/// settles of earlier messages is closed.
pub(super) async fn noted(
    (queue, store): (&Queue, &dyn Store),
    message: &[u8],
    header: Option<&Header>,
    answered: &Answered,
) {
    let lane = ferrobridge_operator_api::failures::Lane::Hl7v2;
    if let Err(error) = queue
        .resolve(lane, &answered.settled, "a later message settled this")
        .await
    {
        // NOTE: no specification governs this: our own design; an entry that stays open asks a
        // person once too often, which loses nothing.
        tracing::warn!(reason = %crate::indicators::reason(&error), "what a message settled could not be closed in the failures queue");
    }
    if let Some(used) = &answered.used
        && let Err(error) = crate::failures::same_patient::used(queue.pool(), used).await
    {
        // NOTE: no specification governs this: our own design; the decision then holds for one more
        // message about the same two people, of whom the operator said that they are one.
        tracing::warn!(reason = %crate::indicators::reason(&error), "that a decision about a patient number was used could not be kept");
    }
    if !answered.open.is_empty() {
        listed(queue, header, &answered.open).await;
    }
    if answered.is_taken {
        taken(queue, store, message, header).await;
    } else if answered.open.is_empty() && !answered.is_listed {
        let refusal = (answered.code, answered.reason);
        queued(
            (queue, store),
            message,
            header,
            refusal,
            (
                answered.standing.as_ref(),
                answered.people.as_deref(),
                answered.holds.as_deref(),
            ),
        )
        .await;
    }
    if !answered.patient.is_empty() {
        listed(queue, header, &answered.patient).await;
    }
}
