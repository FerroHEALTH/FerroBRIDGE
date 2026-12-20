// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 to FHIR test tab: one pasted message run through the HL7 v2
//! face's dry run.
//!
//! `GET /test/hl7v2` reads `GET /operator/hl7v2` to learn whether the
//! bridge runs a face. `POST /test/hl7v2` posts the message to
//! `POST /operator/hl7v2/transform`, which stores, commits, counts and
//! acknowledges nothing, and goes back to the tab with what the face would
//! make of it. No specification governs the console's pages: our own
//! design.

use ferrobridge_operator_api::hl7v2::{Today, Transformed};
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::Valid;

use crate::bridge::{Bridge, Upload};
use crate::http::handlers::refused;
use crate::views::operator::OperatorToken;
use crate::views::test_pages::{Hl7v2Ran, Hl7v2Test, Hl7v2Transformed};

/// The session key of the dry run the tab shows once.
pub const HL7V2_RAN: &str = "hl7v2-ran";

/// The statuses whose answer the tab draws: a message with no readable MSH
/// segment.
const DRAWN: [StatusCode; 1] = [StatusCode::BAD_REQUEST];

/// A message to run.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Message {
    /// The message as pasted, its segments on separate lines.
    #[validate(required, max_length(1_048_576))]
    pub message: String,
}

/// `message` with each line break as the carriage return that ends an HL7
/// v2 segment (HL7 v2.5.1 chapter 2, section 2.5.4), since a pasted message
/// carries the line breaks of the operator's system.
fn segmented(message: &str) -> String {
    let mut segments = message.replace("\r\n", "\r").replace('\n', "\r");
    segments.truncate(segments.trim_end_matches('\r').len());
    segments.push('\r');
    segments
}

/// `GET /test/hl7v2`: the tab, with the last dry run when one ran.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let today = bridge
        .read_kept::<Today>(&token, &["operator", "hl7v2"], &[])
        .await
        .map_err(|error| refused(&error))?;
    let ran = request
        .session()
        .ok()
        .and_then(|session| session.get::<Hl7v2Ran>(HL7V2_RAN));
    let page = Hl7v2Test {
        face: today.is_some(),
        ran,
    };
    Ok(inertia::render("Test/Hl7v2", props! { test => page }).into_response())
}

/// `POST /test/hl7v2`: runs the message through the face's dry run and
/// opens the tab with what it answered.
///
/// # Errors
/// Fails with `503` for an answer the console cannot read, and with the
/// status of a refusal the tab does not draw.
pub async fn run(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(message): Valid<Message>,
) -> laravel::Result<Response> {
    let upload = Upload {
        method: Method::POST,
        segments: &["operator", "hl7v2", "transform"],
        query: &[],
        headers: &[],
        body: Some((
            "x-application/hl7-v2+er7",
            segmented(&message.message).into_bytes(),
        )),
    };
    let sent = bridge
        .upload_bytes(&token, upload, &DRAWN)
        .await
        .map_err(|error| refused(&error))?;
    let ran = if sent.status == StatusCode::BAD_REQUEST {
        Hl7v2Ran::BadSample
    } else {
        let transformed: Transformed =
            serde_json::from_slice(&sent.document).map_err(|_error| {
                tracing::warn!("an HL7 v2 dry run answered a document the console cannot read");
                laravel::abort(503)
            })?;
        Hl7v2Ran::Transformed(Hl7v2Transformed {
            message_type: transformed.message_type,
            structure: transformed.structure,
            version: transformed.version,
            source: transformed.source,
            refused: transformed.refused,
            outcomes: transformed.outcomes,
            bundle: transformed.bundle.map(|bundle| bundle.get().to_owned()),
        })
    };
    Ok(Redirect::to("/test/hl7v2")
        .status(303)
        .with(HL7V2_RAN, ran)
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::segmented;

    #[test]
    fn a_pasted_message_ends_each_segment_with_a_carriage_return() {
        assert_eq!(
            "MSH|^~\\&|A\rPID|1\rOBX|1\r",
            segmented("MSH|^~\\&|A\r\nPID|1\nOBX|1\n\n")
        );
    }
}
