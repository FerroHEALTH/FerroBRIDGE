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
fn a_version_outside_version_2_is_rejected_with_its_err() {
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

/// A result message that declares `version` in MSH-12.
fn declaring(version: &str) -> Vec<u8> {
    format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|MSG-4|P|{version}\rPID|1||PAT-0007^^^NORTHLAB^MR||Doe^Sam\rORC|RE|PLC-1|FIL-1\rOBR|1|PLC-1|FIL-1|2345-7^Glucose^LN\rOBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|||||F\r"
    )
    .into_bytes()
}

// NOTE: HL7 v2.4 §2.13.1.2.1: a version that is not acceptable to the receiver is rejected.
#[test]
fn a_version_without_tables_is_rejected_at_msh_12_with_the_versions_that_are_read() {
    for version in [
        "", "2.0", "2.1", "2.2", "2.3.2", "2.5.2", "2", "2.x", "22.5", "3.0",
    ] {
        let (code, codes, texts, reply) = refused(&declaring(version));
        assert_eq!(Code::Reject, code, "{version}");
        assert_eq!(vec![ErrorCode::UnsupportedVersion], codes, "{version}");
        assert!(reply.contains("\rERR||MSH^1^12|203^"), "{version}: {reply}");
        assert!(
            texts.iter().all(|text| text.contains(
                "2.3, 2.3.1, 2.4, 2.5, 2.5.1, 2.6, 2.7, 2.7.1, 2.8, 2.8.1, 2.8.2, 2.9.1 and later"
            )),
            "{texts:?}"
        );
    }
}

#[test]
fn a_version_with_tables_or_newer_than_them_is_read() {
    for version in [
        "2.3",
        "2.3.1",
        "2.4",
        "2.5",
        "2.5.1",
        "2.5.1 ",
        "2.5.1^NLD",
        "2.6",
        "2.7",
        "2.7.1",
        "2.8",
        "2.8.1",
        "2.8.2",
        "2.9",
        "2.9.1",
        "2.10",
    ] {
        let received = inbound::receive(&declaring(version), Charset::Ascii, structure_for, STAMP);
        assert!(matches!(received, Received::Parsed(_)), "{version}");
    }
}
