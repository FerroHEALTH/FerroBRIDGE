// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message down the face's path as a dry run, for the operator API's
//! `POST /operator/hl7v2/transform`.
//!
//! The run takes the listener's own steps: the route by MSH-3 and MSH-4,
//! the receive in the routed source's character set, the guide's maps with
//! every table value translated on the terminology server, the PID-3
//! registry check, the source's edits and the responsibility checks. It
//! stops where the listener stores the patient event and commits, so it
//! stores, commits, counts and acknowledges nothing, and it leaves out the
//! checks that belong to a connection (the client certificate, the peer's
//! network) and the face's switch. No byte of the message reaches a log
//! line. No specification governs a dry run of the face: our own design.

use ferrobridge_hl7v2::ack::{Code, Error, Header};
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::parse::Location;
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_operator_api::hl7v2::{AckError, Acknowledgment, Refused, Transformed};
use fhir_types::codec::Value;

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::{self, Settled};
use crate::hl7v2::checked::{checked, lost_in};
use crate::hl7v2::exchange::{charset_of, printable};
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::{Face, Routed, undated, unitless};

/// Why a dry run answers no document.
#[derive(Debug, thiserror::Error)]
pub enum DryRunError {
    /// No MSH segment can be read, so the listener would address no
    /// acknowledgment.
    #[error("the message names no readable MSH segment")]
    Unanswerable,
    /// The Bundle the guide wrote cannot be written as JSON.
    #[error("the Bundle of the dry run cannot be written as JSON")]
    Bundle(#[source] serde_json::Error),
}

impl Face {
    /// Runs `message`, one HL7 v2 message without its MLLP envelope, down
    /// the face's path up to the commit and answers what the listener would
    /// make of it.
    ///
    /// # Errors
    ///
    /// Returns [`DryRunError::Unanswerable`] for a message with no readable
    /// MSH segment, and [`DryRunError::Bundle`] for a Bundle that cannot be
    /// written as JSON.
    pub async fn dry_run(&self, message: &[u8]) -> Result<Transformed, DryRunError> {
        let header = Header::from_bytes(message).ok_or(DryRunError::Unanswerable)?;
        let mut transformed = Transformed {
            message_type: header.type_code(),
            ..Transformed::default()
        };
        let stamped = Stamped::now();
        let routed = self.route(message).await;
        let inbound =
            match inbound::receive(message, charset_of(&routed), structure_for, stamped.stamp()) {
                Received::Parsed(inbound) => inbound,
                Received::Answered { code, errors, .. } => {
                    transformed.refused = refused(code, &errors);
                    return Ok(transformed);
                }
                Received::Unanswerable => return Err(DryRunError::Unanswerable),
            };
        let parsed = inbound.parsed();
        transformed.structure = Some(parsed.structure_name().to_owned());
        transformed.version = parsed.message().version().map(str::to_owned);
        if let Ok(Some(routed)) = &routed {
            transformed.source = Some(routed.source.name.clone());
        }
        let mut tally = Tally::default();
        let ran = self.mapped(&inbound, routed, &mut tally).await;
        transformed.outcomes = tally
            .outcomes
            .into_iter()
            .map(|(kind, count)| (kind.to_owned(), u64::try_from(count).unwrap_or(u64::MAX)))
            .collect();
        match ran {
            Ok(bundle) => {
                transformed.bundle =
                    Some(serde_json::value::to_raw_value(&bundle).map_err(DryRunError::Bundle)?);
            }
            Err(settled) => {
                let (code, errors) = answer::acknowledgment(&settled);
                transformed.refused = refused(code, &errors);
            }
        }
        tracing::info!(
            message_type = transformed.message_type.as_deref(),
            refused = transformed.refused.is_some(),
            "an HL7 v2 dry run ran"
        );
        Ok(transformed)
    }

    /// Runs the parsed `inbound` from its route through the guide's maps
    /// and the source's checks, counting the run's outcomes in `tally`, and
    /// returns the message Bundle.
    async fn mapped(
        &self,
        inbound: &Inbound,
        routed: Result<Option<Routed>, ()>,
        tally: &mut Tally,
    ) -> Result<Value, Settled> {
        let routed = match routed {
            Ok(Some(routed)) if routed.source.enabled => routed,
            Ok(Some(_)) => return Err(Settled::Paused),
            Ok(None) => return Err(Settled::Sender),
            Err(()) => return Err(Settled::Routes),
        };
        let read = undated::read(inbound, routed.mllp(), tally);
        let inbound = &*unitless::read(read, routed.mllp());
        let (_control, mapped) = self.guided(inbound, routed.mllp()).await?;
        let message = inbound.parsed().message();
        let lost = lost_in(message, mapped.outcomes(), routed.mllp());
        tally.about.carried = mapped.carried().to_vec();
        let mut checked = checked(inbound, (mapped, lost), routed.mllp(), tally)?;
        self.own_tests(message, &routed, &mut checked, tally)
            .await?;
        self.edited(&mut checked, inbound.parsed(), routed.mllp())?;
        // The record is not asked, so nothing says yet that the other results are stored.
        if let Some(fault) = checked.faults.into_iter().next() {
            return Err(fault.settled());
        }
        Ok(checked.bundle)
    }
}

/// Returns the refusal an acknowledgment with `code` and `errors` answers;
/// `None` for an `AA`, which refuses nothing.
pub(super) fn refused(code: Code, errors: &[Error]) -> Option<Refused> {
    let code = match code {
        Code::Accept => return None,
        Code::Error => Acknowledgment::Error,
        Code::Reject => Acknowledgment::Reject,
    };
    Some(Refused {
        code,
        errors: errors
            .iter()
            .map(|error| AckError {
                location: places(&error.locations),
                code: error.code.code().to_owned(),
                text: printable(&error.text),
            })
            .collect(),
    })
}

/// Returns the places `at` as one text, `None` for none.
pub(super) fn places(at: &[Location]) -> Option<String> {
    let places: Vec<String> = at.iter().map(ToString::to_string).collect();
    (!places.is_empty()).then(|| places.join(", "))
}
