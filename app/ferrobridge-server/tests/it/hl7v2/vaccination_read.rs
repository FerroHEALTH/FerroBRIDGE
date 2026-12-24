// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each RXA of a vaccination message says, and what makes two of them
//! one vaccination. Every message and number here is invented.

use std::error::Error;

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::parse::{self, Message};
use ferrobridge_server::hl7v2::vaccination::plan::Action;
use ferrobridge_server::hl7v2::vaccination::read::{Administration, administrations};
use ferrobridge_server::identity::placed::Issuer;
use ferrobridge_server::identity::store::MemoryStore;

/// The sending application and facility of every message.
const SENDER: (&str, &str) = ("VAX", "EAST");

/// The VXU^V04 of `segments` after its header.
fn message(segments: &[&str]) -> Result<Message, Box<dyn Error>> {
    let mut text = String::from(
        "MSH|^~\\&|VAX|EAST|EHR|NORTH|20261204090000+0100||VXU^V04^VXU_V04|V-1|P|2.5.1\r",
    );
    for segment in segments {
        text.push_str(segment);
        text.push('\r');
    }
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
    Ok(parse::lex::lex(&decoded.text, decoded.charset)?.message)
}

/// The one RXA of `message`.
fn one(message: &Message) -> Result<Administration<'_>, Box<dyn Error>> {
    let mut found = administrations(message, SENDER, &MemoryStore::default())
        .ok_or("the message names its time")?;
    let one = found.pop().ok_or("one RXA")?;
    assert!(found.is_empty(), "one RXA alone");
    Ok(one)
}

/// An influenza vaccination with `rest` after its units.
fn influenza(rest: &str) -> String {
    format!("RXA|0|1|20261204090000+0100||141^Influenza^CVX|0.5|mL^mL^UCUM{rest}")
}

#[test]
fn each_vaccination_has_the_number_of_its_own_order() -> Result<(), Box<dyn Error>> {
    let first = influenza("||||||||||||||U");
    let message = message(&[
        "PID|1||PAT-1^^^EAST^MR",
        "ORC|RE||V-1",
        &first,
        "RXR|IM",
        "ORC|RE||V-2^REG",
        "RXA|0|1|20201204||133^Pneumococcal^CVX|999",
        "ORC|RE||V-3^REG^2.999.4^ISO",
        "RXA|0|1|20191204||133^Pneumococcal^CVX|999||||||||||||||D",
        "ORC|RE|P-4",
        "RXA|0|1|20181204||133^Pneumococcal^CVX|999",
    ])?;
    let found = administrations(&message, SENDER, &MemoryStore::default())
        .ok_or("the message names its time")?;
    let read: Vec<_> = found
        .iter()
        .map(|one| (one.sequence, one.number, one.said.action))
        .collect();
    let sender = Issuer::Sender {
        application: "VAX",
        facility: "EAST",
    };
    let registry = Issuer::Namespace {
        id: "REG",
        facility: "EAST",
    };
    let universal = Issuer::Universal {
        id: "2.999.4",
        kind: "ISO",
    };
    assert_eq!(
        vec![
            (1, Some((sender, "V-1")), Action::Update),
            (2, Some((registry, "V-2")), Action::Add),
            (3, Some((universal, "V-3")), Action::Delete),
            (4, None, Action::Add),
        ],
        read
    );
    Ok(())
}

#[test]
fn a_vaccination_sent_again_says_the_same() -> Result<(), Box<dyn Error>> {
    let short = influenza("");
    let long = influenza("|||||||||||||||A|20261205");
    let first = message(&["ORC|RE||V-1", &short, "RXR|IM"])?;
    let again = message(&["ORC|RE||V-1", &long, "RXR|IM|"])?;
    let (first, again) = (one(&first)?, one(&again)?);
    assert_eq!(first.said.what, again.said.what);
    assert_eq!(
        first.said.content, again.said.content,
        "the action, the time of entry and empty fields say nothing new"
    );
    Ok(())
}

#[test]
fn another_dose_or_site_is_the_same_vaccination_and_says_something_else()
-> Result<(), Box<dyn Error>> {
    let whole = influenza("");
    let half = whole.replace("|0.5|", "|0.25|");
    let known = message(&["ORC|RE||V-1", &whole, "RXR|IM"])?;
    let known = one(&known)?;
    for segments in [
        ["ORC|RE||V-1", half.as_str(), "RXR|IM"],
        ["ORC|RE||V-1", whole.as_str(), "RXR|IM|LA"],
    ] {
        let changed = message(&segments)?;
        let changed = one(&changed)?;
        assert_eq!(known.said.what, changed.said.what, "{segments:?}");
        assert_ne!(known.said.content, changed.said.content, "{segments:?}");
    }
    Ok(())
}

#[test]
fn another_vaccine_or_day_is_another_vaccination() -> Result<(), Box<dyn Error>> {
    let whole = influenza("");
    let known = message(&["ORC|RE||V-1", &whole])?;
    let known = one(&known)?;
    for other in [
        whole.replace("|141^", "|142^"),
        whole.replace("|20261204", "|20251204"),
    ] {
        let other = message(&["ORC|RE||V-1", &other])?;
        assert_ne!(known.said.what, one(&other)?.said.what);
    }
    let later = whole.replace("|20261204090000", "|20261204110000");
    let later = message(&["ORC|RE||V-1", &later])?;
    assert_eq!(known.said.what, one(&later)?.said.what, "the same day");
    Ok(())
}
