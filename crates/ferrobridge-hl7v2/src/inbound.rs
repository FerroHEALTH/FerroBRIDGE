// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Receiving one message: decode, parse, group, and the answer each failure
//! owes.
//!
//! A message that cannot be read as HL7 v2 at all (no MSH, delimiters that do
//! not declare themselves, a character set outside the one declared, a
//! structure the definitions do not carry, a version there are no tables of) is
//! refused with `AR`, since the refusal is "for reasons unrelated to content" (HL7
//! v2.5.1 chapter 2 §2.9.2.2). A message that parses but carries a refusal
//! (a missing required field or segment, an undecoded escape) is answered
//! `AE` with an `ERR` per refusal. Anything else is handed to the caller to
//! map, who answers `AA` or `AE` once the message is committed or refused.
//! A message naming its sender in none of MSH-3, MSH-24 and MSH-4 is mapped
//! too: the guide's MSH-24 row writes a `data-absent-reason` into
//! `MessageHeader.source.endpoint` for it (`segment-msh-to-messageheader`).

use hl7v2_types::model::Structure;

use crate::ack::{self, Code, Error, Header, Severity, Stamp};
use crate::decode::{self, Charset, DecodeError};
use crate::parse::profile::Profile;
use crate::parse::structure::StructureError;
use crate::parse::{self, ErrorCode, Location, Message, Parsed};

/// A parsed message and what its answer is built from.
#[derive(Debug, Clone)]
pub struct Inbound {
    parsed: Parsed,
    header: Header,
    charset: Charset,
}

impl Inbound {
    /// Returns the parsed message.
    #[must_use]
    pub const fn parsed(&self) -> &Parsed {
        &self.parsed
    }

    /// Returns this message read without the fields at `places`
    /// ([`Parsed::without`]). Its answer stays the same.
    #[must_use]
    pub fn without(mut self, places: &[Location]) -> Self {
        self.parsed = self.parsed.without(places);
        self
    }

    /// Returns this message read with `text` as the value of the fields at `places`
    /// ([`Parsed::with_text`]). Its answer stays the same.
    #[must_use]
    pub fn with_text(mut self, places: &[Location], text: &str) -> Self {
        self.parsed = self.parsed.with_text(places, text);
        self
    }

    /// Returns this message read with `text` as the value of the fields at `places`, which its
    /// sender left out ([`Parsed::with_unwritten`]). Its answer stays the same.
    #[must_use]
    pub fn with_unwritten(mut self, places: &[Location], text: &str) -> Self {
        self.parsed = self.parsed.with_unwritten(places, text);
        self
    }

    /// Returns the header the answer echoes.
    #[must_use]
    pub const fn header(&self) -> &Header {
        &self.header
    }

    /// Builds the answer, encoded in the character set the message came in.
    ///
    /// # Errors
    ///
    /// Returns [`DecodeError::Undeclared`] when an echoed value has no byte in
    /// that set.
    pub fn answer(
        &self,
        code: Code,
        errors: &[Error],
        stamp: Stamp<'_>,
    ) -> Result<Vec<u8>, DecodeError> {
        ack::encoded(&self.header, code, errors, stamp, self.charset)
    }
}

/// What receiving one message produced.
#[derive(Debug, Clone)]
pub enum Received {
    /// The message parsed with no refusal and waits to be mapped.
    Parsed(Box<Inbound>),
    /// The message is answered here, `AR` or `AE`, and is not mapped.
    Answered {
        /// The acknowledgment code.
        code: Code,
        /// The errors the acknowledgment carries, one `ERR` each.
        errors: Vec<Error>,
        /// The acknowledgment's bytes.
        reply: Vec<u8>,
    },
    /// No header can be read, so no acknowledgment can be addressed.
    Unanswerable,
}

/// Receives one message's bytes.
///
/// `default` is the character set the connection agreed on for a message
/// whose MSH-18 is empty, and `select` picks the message structure from the
/// lexed message ([`parse::structure::structure_for`] selects it from the definitions).
///
/// # Examples
///
/// A synthetic admission is parsed and acknowledged with `AA` once the
/// caller has committed it:
///
/// ```
/// use ferrobridge_hl7v2::ack::{Code, Stamp};
/// use ferrobridge_hl7v2::decode::Charset;
/// use ferrobridge_hl7v2::inbound::{self, Received};
/// use ferrobridge_hl7v2::parse::structure::structure_for;
///
/// let message = "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTHCLINIC|20260925090000+0200||ADT^A01^ADT_A01|MSG00002|P|2.5.1\r\
///                EVN||20260925085900+0200\r\
///                PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna^^^^^L||19920304|F\r\
///                PV1|1|I|WARD1^101^A\r";
/// let stamp = Stamp { control_id: "ACK00002", timestamp: "20260925090001+0200" };
/// let Received::Parsed(inbound) =
///     inbound::receive(message.as_bytes(), Charset::Ascii, structure_for, stamp)
/// else {
///     panic!("the admission parses");
/// };
/// assert_eq!(inbound.parsed().structure_name(), "ADT_A01");
///
/// let reply = String::from_utf8(inbound.answer(Code::Accept, &[], stamp)?)?;
/// assert!(reply.contains("\rMSA|AA|MSG00002"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn receive(
    message: &[u8],
    default: Charset,
    select: impl Fn(&Message) -> Result<&'static Structure, StructureError>,
    stamp: Stamp<'_>,
) -> Received {
    let decoded = match decode::decode(message, default) {
        Ok(decoded) => decoded,
        Err(error) => return reject_bytes(message, &error.to_string(), stamp),
    };
    let Some(header) = Header::from_text(&decoded.text) else {
        return Received::Unanswerable;
    };
    let answer = |code: Code, errors: &[Error]| match ack::encoded(
        &header,
        code,
        errors,
        stamp,
        decoded.charset,
    ) {
        Ok(reply) => Received::Answered {
            code,
            errors: errors.to_vec(),
            reply,
        },
        Err(_) => Received::Unanswerable,
    };
    let lexed = match parse::lex::lex(&decoded.text, decoded.charset) {
        Ok(lexed) => lexed,
        Err(error) => {
            return answer(
                Code::Reject,
                &[error_of(ErrorCode::Application, &error.to_string())],
            );
        }
    };
    let version = lexed.message.version().unwrap_or_default();
    if !parse::structure::reads(version) {
        let text = format!(
            "MSH-12 names no HL7 version this server has the tables of: it reads {} and later",
            parse::structure::read_versions()
                .collect::<Vec<_>>()
                .join(", ")
        );
        return answer(
            Code::Reject,
            &[Error {
                locations: vec![Location::segment("MSH", 1).with_field(12)],
                ..error_of(ErrorCode::UnsupportedVersion, &text)
            }],
        );
    }
    let structure = match select(&lexed.message) {
        Ok(structure) => structure,
        Err(error) => {
            return answer(
                Code::Reject,
                &[error_of(
                    ErrorCode::UnsupportedMessageType,
                    &error.to_string(),
                )],
            );
        }
    };
    let profile = Profile::of(&lexed.message, structure);
    let parsed = parse::grouping::group(lexed, structure, profile);
    if !parsed.refusals().is_empty() {
        let errors: Vec<Error> = parsed.refusals().iter().map(Error::from).collect();
        return answer(Code::Error, &errors);
    }
    Received::Parsed(Box::new(Inbound {
        parsed,
        header,
        charset: decoded.charset,
    }))
}

/// The `AR` answer to bytes that could not be decoded, addressed from the
/// header read as ASCII.
fn reject_bytes(message: &[u8], detail: &str, stamp: Stamp<'_>) -> Received {
    match ack::reject_frame(message, detail, stamp) {
        Some(reply) => Received::Answered {
            code: Code::Reject,
            errors: vec![error_of(ErrorCode::Application, detail)],
            reply,
        },
        None => Received::Unanswerable,
    }
}

/// An `ERR` with no location.
fn error_of(code: ErrorCode, text: &str) -> Error {
    Error {
        severity: Severity::Error,
        locations: Vec::new(),
        code,
        text: String::from(text),
    }
}
