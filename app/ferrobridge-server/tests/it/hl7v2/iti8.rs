// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Patient Identity Feed message the face makes of an ADT trigger (IHE ITI
//! TF-2 §3.8): each PID field as the sender wrote it, an omitted one empty and
//! `""` as it stands (HL7 v2.4 §2.7), every time with its zone.

use std::error::Error;

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::map::zone::{LocalZone, Zones};
use ferrobridge_hl7v2::parse::{Message, lex};
use ferrobridge_server::hl7v2::iti8::{About, Ends, about, change, merge};
use ferrobridge_server::hl7v2::times::SenderZone;
use ferrobridge_server::inbound::event::DedupeKey;

/// The domain of the cases.
const SYSTEM: &str = "urn:oid:2.999.1";

/// How the feed names both ends.
fn ends() -> Ends {
    Ends {
        sending: (String::from("BRIDGE"), String::from("SOUTH")),
        receiving: (String::from("PIX"), String::from("INDEX")),
    }
}

/// The key of the event of the cases.
fn key() -> DedupeKey {
    DedupeKey::of(vec!["the event".into()])
}

/// Reads `text` as a message.
fn read(text: &str) -> Result<Message, Box<dyn Error>> {
    Ok(lex::lex(text, Charset::Utf8)?.message)
}

/// An ADT message of `trigger` whose PID ends in `fields`, from PID-5 on.
fn adt(trigger: &str, fields: &str) -> Result<Message, Box<dyn Error>> {
    read(&format!(
        "MSH|^~\\&|ADT|NORTH|EHR|SOUTH|20260301100000||ADT^{trigger}|MSG-1|P|2.4\rEVN||20260301095900\rPID|1||SYN-1^^^NORTH^MR||{fields}\rPV1|1|I|WARD-1\r"
    ))
}

/// The segments of the A08 of `message`, whose sender is in Amsterdam.
fn changed(message: &Message) -> Result<Vec<String>, Box<dyn Error>> {
    let zone = SenderZone::named("Europe/Amsterdam")?;
    let local: &dyn LocalZone = &zone;
    let zones = Zones::of(message, Some(local));
    let text = change(message, &zones, &[(SYSTEM, "SYN-1")], &ends(), &key());
    Ok(text.split_terminator('\r').map(str::to_owned).collect())
}

#[test]
fn an_omitted_field_stays_empty_and_a_deleted_one_stays_deleted() -> Result<(), Box<dyn Error>> {
    let segments = changed(&adt("A31", "Synth\\T\\etic^Sam~Alias^Sam||\"\"|")?)?;
    assert_eq!(
        "PID|1||SYN-1^^^&2.999.1&ISO||Synth\\T\\etic^Sam~Alias^Sam||\"\"",
        segments[2].trim_end_matches('|')
    );
    let names: Vec<&str> = segments
        .iter()
        .filter_map(|segment| segment.split('|').next())
        .collect();
    assert_eq!(vec!["MSH", "EVN", "PID", "PV1"], names);
    assert_eq!("PV1||N", segments[3], "the visit is not told");
    Ok(())
}

#[test]
fn a_change_names_its_event_with_a_zone_and_both_ends() -> Result<(), Box<dyn Error>> {
    let segments = changed(&adt("A03", "Synthetic^Sam")?)?;
    // 09:59 in Amsterdam on 1 March is 08:59 in UTC.
    assert_eq!("EVN|A08|20260301085900+0000", segments[1]);
    let header: Vec<&str> = segments[0].split('|').collect();
    assert_eq!(["BRIDGE", "SOUTH", "PIX", "INDEX"], header[2..6]);
    assert!(header[6].ends_with("+0000"), "{}", header[6]);
    assert_eq!("ADT^A08^ADT_A01", header[8]);
    assert_eq!(20, header[9].len(), "MSH-10 holds 20 characters");
    assert_eq!(["P", "2.3.1"], header[10..12]);
    assert_eq!("UNICODE UTF-8", header[17]);
    let again = changed(&adt("A03", "Synthetic^Sam")?)?;
    assert_eq!(
        Some(header[9]),
        again[0].split('|').nth(9),
        "one event has one control id"
    );
    Ok(())
}

#[test]
fn a_death_goes_on_with_its_zone_and_ends_with_n() -> Result<(), Box<dyn Error>> {
    let died = format!("Synthetic^Sam{}20260301093000|Y", "|".repeat(24));
    let pid = changed(&adt("A03", &died)?)?.remove(2);
    let fields: Vec<&str> = pid.split('|').collect();
    assert_eq!(["20260301093000+0100", "Y"], fields[29..31]);
    let alive = format!("Synthetic^Sam{}20260301093000|N", "|".repeat(24));
    let pid = changed(&adt("A08", &alive)?)?.remove(2);
    let fields: Vec<&str> = pid.split('|').collect();
    assert_eq!(["\"\"", "N"], fields[29..31]);
    let silent = changed(&adt("A08", "Synthetic^Sam")?)?.join("\r");
    assert_eq!(
        Some((true, false, false)),
        about(&died_text(&died)?)
            .zip(about(&silent))
            .map(|(died, silent)| (died.death, silent.death, silent.merged_into.is_some()))
    );
    Ok(())
}

/// The whole A08 of an A03 with `fields`.
fn died_text(fields: &str) -> Result<String, Box<dyn Error>> {
    Ok(changed(&adt("A03", fields)?)?.join("\r"))
}

#[test]
fn a_message_no_zone_is_known_for_has_no_event_time() -> Result<(), Box<dyn Error>> {
    let message = adt("A08", "Synthetic^Sam")?;
    let zones = Zones::of(&message, None);
    let text = change(&message, &zones, &[(SYSTEM, "SYN-1")], &ends(), &key());
    assert_eq!(Some("EVN|A08"), text.split('\r').nth(1));
    Ok(())
}

#[test]
fn a_merge_names_the_survivor_in_pid_and_the_other_in_mrg() -> Result<(), Box<dyn Error>> {
    let message = adt("A40", "Synthetic^Sam")?;
    let zones = Zones::of(&message, None);
    let system = "https://hospital.example/patients";
    let text = merge(
        &message,
        &zones,
        (system, "SYN-2", "SYN-1"),
        &ends(),
        &key(),
    );
    let segments: Vec<&str> = text.split_terminator('\r').collect();
    assert!(segments[0].contains("|ADT^A40^ADT_A39|"), "{}", segments[0]);
    assert_eq!(
        "PID|1||SYN-1^^^&https://hospital.example/patients&URI||Synthetic^Sam",
        segments[2]
    );
    assert_eq!(
        "MRG|SYN-2^^^&https://hospital.example/patients&URI",
        segments[3]
    );
    assert_eq!(
        Some(About {
            merged_into: Some(String::from("SYN-1")),
            death: false
        }),
        about(&text)
    );
    Ok(())
}

#[test]
fn a_senders_own_delimiters_are_kept() -> Result<(), Box<dyn Error>> {
    let message = read(
        "MSH$*~\\&$ADT$NORTH$EHR$SOUTH$20260301100000+0100$$ADT*A08$MSG-1$P$2.4\rEVN$$20260301095900\rPID$1$$SYN-1$$Synthetic*Sam\r",
    )?;
    let zones = Zones::of(&message, None);
    let text = change(&message, &zones, &[(SYSTEM, "SYN-1")], &ends(), &key());
    assert!(
        text.starts_with("MSH$*~\\&$BRIDGE$SOUTH$PIX$INDEX$"),
        "{text}"
    );
    assert!(
        text.contains("\rPID$1$$SYN-1***&2.999.1&ISO$$Synthetic*Sam"),
        "{text}"
    );
    Ok(())
}
