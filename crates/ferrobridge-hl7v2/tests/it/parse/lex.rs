// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Escape sequences and the ERL rendering of a location.

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::parse::lex::{LexError, lex};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

#[test]
#[expect(clippy::panic_in_result_fn, reason = "test assertions")]
fn escape_sequences_decode_to_their_delimiters() -> Result<(), LexError> {
    let lexed = lex(
        "MSH|^~\\&|A\rNTE|||a\\F\\b\\S\\c\\E\\d\\X41\\",
        Charset::Ascii,
    )?;
    let note = lexed
        .message
        .segments()
        .get(1)
        .and_then(|segment| segment.text(3));
    assert_eq!(note, Some("a|b^c\\dA"));
    assert!(lexed.refusals.is_empty(), "{:?}", lexed.refusals);
    Ok(())
}

#[test]
#[expect(clippy::panic_in_result_fn, reason = "test assertions")]
fn an_undecoded_escape_sequence_is_refused_at_its_location() -> Result<(), LexError> {
    let lexed = lex("MSH|^~\\&|A\rNTE|||\\Zlocal\\", Charset::Ascii)?;
    let refusal = lexed.refusals.first();
    assert_eq!(
        refusal.map(|refusal| refusal.code),
        Some(ErrorCode::DataType)
    );
    assert_eq!(
        refusal.map(|refusal| refusal.location.erl('^')),
        Some(String::from("NTE^1^3^1^1^1"))
    );
    Ok(())
}

#[test]
fn a_location_renders_its_known_erl_components() {
    let location = Location::segment("PID", 1).with_field(5);
    assert_eq!(location.erl('^'), "PID^1^5");
    assert_eq!(location.to_string(), "PID[1]-5");
}

#[test]
fn the_truncation_escape_decodes_to_the_declared_truncation_character() -> Result<(), LexError> {
    let lexed = lex("MSH|^~\\&#|A\rNTE|||a\\P\\b", Charset::Ascii)?;
    assert!(lexed.refusals.is_empty(), "{:?}", lexed.refusals);
    assert_eq!(lexed.message.segments()[1].text(3), Some("a#b"));
    Ok(())
}

#[test]
fn a_truncation_escape_with_no_truncation_character_declared_is_refused() -> Result<(), LexError> {
    let lexed = lex("MSH|^~\\&|A\rNTE|||a\\P\\b", Charset::Ascii)?;
    assert_eq!(lexed.refusals.len(), 1);
    assert_eq!(lexed.refusals[0].code, ErrorCode::DataType);
    Ok(())
}

#[test]
fn a_field_is_written_in_a_segment_that_ends_before_it() {
    let text = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01^ORU_R01|M-1|P|2.5.1\rOBR|1\rOBX|1|NM|K^K^L||5.4\rOBX|2|NM|Na^Na^L||128||||||F\r";
    let parsed = crate::support::parsed(text.as_bytes());
    let at = |sequence, field| Location::segment("OBX", sequence).with_field(field);
    let read = parsed.with_text(&[at(1, 11), at(3, 11)], "I");
    let results: Vec<_> = (read.message().segments().iter())
        .filter(|one| one.id() == "OBX")
        .map(|one| (one.text(5), one.text(8), one.text(11)))
        .collect();
    let expected = [
        (Some("5.4"), None, Some("I")),
        (Some("128"), None, Some("F")),
    ];
    assert_eq!(expected, results.as_slice());
}

#[test]
fn a_value_the_sender_left_out_is_none_it_wrote() {
    let text = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01^ORU_R01|M-1|P|2.5.1\rOBR|1\rOBX|1|NM|INR^INR^L||2.4\r";
    let parsed = crate::support::parsed(text.as_bytes());
    let unit = Location::segment("OBX", 1).with_field(6);
    let read = parsed.with_unwritten(&[unit], "1");
    let results = read.message().segments().iter();
    let result = results.rev().find(|one| one.id() == "OBX");
    let unit = result.and_then(|one| one.field(6)).expect("a unit");
    assert_eq!((Some("1"), ""), (unit.text(), unit.written()));
}
