// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A message answered before it is mapped carries its errors beside the
//! acknowledgment's bytes, each the `ERR` the reply holds (HL7 v2.5.1
//! chapter 2 §2.9.2.2 for the codes, v2.9 §2.14.5 for `ERR`).

use ferrobridge_hl7v2::ack::Code;
use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::parse::ErrorCode;
use ferrobridge_hl7v2::parse::structure::structure_for;

use crate::support::STAMP;

/// Returns the code, the table 0357 codes and the texts a refused message
/// is answered with, and the reply.
fn refused(message: &[u8]) -> (Code, Vec<ErrorCode>, Vec<String>, String) {
    let received = inbound::receive(message, Charset::Ascii, structure_for, STAMP);
    assert!(
        matches!(received, Received::Answered { .. }),
        "the message is answered before it is mapped"
    );
    let Received::Answered {
        code,
        errors,
        reply,
    } = received
    else {
        return (Code::Accept, Vec::new(), Vec::new(), String::new());
    };
    let reply = String::from_utf8(reply).expect("the reply is ASCII");
    (
        code,
        errors.iter().map(|error| error.code).collect(),
        errors.into_iter().map(|error| error.text).collect(),
        reply,
    )
}

#[test]
fn a_version_outside_2_x_is_rejected_with_its_err() {
    let (code, codes, texts, reply) =
        refused(b"MSH|^~\\&|LAB|NORTH|EHR|SOUTH|20260925120000||ORU^R01|MSG-1|P|3.0\r");
    assert_eq!(Code::Reject, code);
    assert_eq!(vec![ErrorCode::UnsupportedVersion], codes);
    assert!(texts.iter().all(|text| reply.contains(text.as_str())));
}

#[test]
fn a_missing_required_field_is_answered_ae_with_one_error_per_refusal() {
    // MSH-10 empty leaves the answer no control id to acknowledge.
    let (code, codes, texts, reply) = refused(
        b"MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01||P|2.5.1\rPID|1||PAT-0007^^^NORTHLAB^MR||Doe^Sam\rORC|RE|PLC-1|FIL-1\rOBR|1|PLC-1|FIL-1|2345-7^Glucose^LN\rOBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|||||F\r",
    );
    assert_eq!(Code::Error, code);
    assert_eq!(vec![ErrorCode::RequiredFieldMissing], codes);
    assert!(
        texts.iter().all(|text| reply.contains(text.as_str())),
        "the reply carries every error's text"
    );
}

#[test]
fn bytes_outside_the_declared_set_are_rejected_with_an_application_error() {
    let (code, codes, _, _) = refused(
        b"MSH|^~\\&|LAB|NORTH|EHR|SOUTH|20260925120000||ORU^R01|MSG-3|P|2.5.1\rPID|1||\xE9\r",
    );
    assert_eq!(Code::Reject, code);
    assert_eq!(vec![ErrorCode::Application], codes);
}
