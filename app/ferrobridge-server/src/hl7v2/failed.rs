// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face's refused messages in the failures queue
//! (`docs/architecture.md` §7, "The failures queue"). No specification
//! governs a failures queue: our own design.

use ferrobridge_hl7v2::ack::{Code, Error, Header};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::known::open::Open;
use super::route_of;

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
/// `errors`, enters the queue with, when it has its own.
pub(super) fn before_mapping(errors: &[Error]) -> Option<(&'static str, &'static str)> {
    errors
        .iter()
        .any(|error| error.code == ErrorCode::UnsupportedVersion)
        .then_some((
            "version-not-read",
            "MSH-12 names an HL7 version the face has no tables of (AR)",
        ))
}

/// Keeps the message `bytes` the face answered `code` in the failures
/// `queue`, named by its sender and MSH-10, with `reason` or, without one,
/// what its code says; a message without a control id names no record and is
/// left out.
pub(super) async fn queued(
    queue: &crate::failures::queue::Queue,
    bytes: &[u8],
    header: Option<&Header>,
    code: Code,
    reason: Option<(&'static str, &'static str)>,
) {
    let Some(control_id) = header.and_then(Header::control_id) else {
        return;
    };
    let sender = route_of(bytes).map_or_else(String::new, |(application, facility)| {
        format!("{application}^{facility}")
    });
    let record_key = format!("{sender}/{control_id}");
    let message_type = header.and_then(Header::type_code);
    let (reason_code, reason) = named(code, reason);
    let failed = crate::failures::Failed {
        lane: ferrobridge_operator_api::failures::Lane::Hl7v2,
        record_key: &record_key,
        record: control_id,
        reason_code,
        reason,
        mapping: message_type.as_deref(),
        place: [None; 3],
        composition: None,
        run: None,
        link: crate::failures::Link::None,
        state: ferrobridge_operator_api::failures::State::NeedsMappingChange,
    };
    if let Err(error) = queue.record(&failed).await {
        // NOTE: no specification governs this: our own design; the sender holds the
        // acknowledgment it was answered, so a queue that cannot keep it is logged.
        tracing::warn!(reason = %crate::indicators::reason(&error), "a refused HL7 v2 message could not be kept in the failures queue");
    }
}

/// Lists in the failures `queue` each of `open`, what of a message a person has
/// to look at. Another message that brings the same one counts as one more try.
pub(super) async fn listed(
    queue: &crate::failures::queue::Queue,
    header: Option<&Header>,
    open: &[Open],
) {
    let Some(control_id) = header.and_then(Header::control_id) else {
        return;
    };
    let message_type = header.and_then(Header::type_code);
    for one in open {
        let (reason_code, reason) = one.reason;
        let failed = crate::failures::Failed {
            lane: ferrobridge_operator_api::failures::Lane::Hl7v2,
            record_key: &one.key,
            record: control_id,
            reason_code,
            reason,
            mapping: message_type.as_deref(),
            place: [None; 3],
            composition: one.composition.as_deref(),
            run: None,
            link: crate::failures::Link::None,
            state: ferrobridge_operator_api::failures::State::NeedsDecision,
        };
        if let Err(error) = queue.record(&failed).await {
            // NOTE: no specification governs this: our own design; the sender holds the warning it
            // was answered with, so a queue that cannot keep it is logged.
            tracing::warn!(reason = %crate::indicators::reason(&error), "what a person has to look at could not be kept in the failures queue");
        }
    }
}
