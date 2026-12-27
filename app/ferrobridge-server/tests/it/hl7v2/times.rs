// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of a message through the face: a source names the zone of its
//! sender, a message no zone is known for comes back until it does, and a
//! result from after its own message is refused.

use std::error::Error;

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Location;
use ferrobridge_hl7v2::parse::lex::lex;
use ferrobridge_server::hl7v2::times::{ahead, unreadable};
use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;

/// Returns the ORU^R01 of [`CONTROL_ID`] with no offset on any time and
/// `observed` as its OBX-14.
fn without_offsets(observed: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?.replace("+0200", "");
    let last = "20260925130000";
    assert!(text.contains(last), "the fixture's OBX-14");
    Ok(text.replacen(last, observed, 1).into_bytes())
}

/// Starts the face whose source names `zone`.
async fn start(zone: Option<&str>) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(true);
    if let Some(zone) = zone {
        lane.source()["time_zone"] = serde_json::json!(zone);
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane, lookup).await
}

#[tokio::test]
async fn a_message_without_offsets_is_taken_once_its_source_names_a_zone()
-> Result<(), Box<dyn Error>> {
    let message = without_offsets("20260925130000")?;
    let running = start(None).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("time_zone"), "the setting is named: {ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await?;

    let running = start(Some("Europe/Amsterdam")).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await?;
    Ok(())
}

/// The clocks of a device and its sender may differ by 15 minutes, and a date alone may be that of
/// the next day, since the message can name its own time in another zone.
#[tokio::test]
async fn a_result_from_after_its_own_message_is_refused() -> Result<(), Box<dyn Error>> {
    for (observed, code) in [
        ("20260925144501", "AE"),
        ("202609251446", "AE"),
        ("2026092515", "AE"),
        ("20260927", "AE"),
        ("20260925143000", "AA"),
        ("202609251431", "AA"),
        ("20260925144500", "AA"),
        ("202609251445", "AA"),
        ("20260925", "AA"),
        ("20260926", "AA"),
    ] {
        let running = start(Some("Europe/Amsterdam")).await?;
        let ack = running.send(&without_offsets(observed)?).await?;
        assert_eq!(
            vec![format!("MSA|{code}|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{observed}: {ack}"
        );
        if code == "AE" {
            assert!(ack.contains("OBX^1^14"), "{observed}: {ack}");
        }
        running.stop().await?;
    }
    Ok(())
}

/// A message made to the minute can be of its last second, and one without a time of the day is
/// compared by its day.
#[test]
fn a_message_made_less_precisely_is_compared_at_its_end() -> Result<(), Box<dyn Error>> {
    let made = "20260925143000+0200";
    for (made_at, observed, is_ahead) in [
        ("202609251430+0200", "20260925144559+0200", false),
        ("202609251430+0200", "20260925144600+0200", true),
        ("20260925", "20260926235959+0200", false),
        ("20260925", "20260927000000+0200", true),
        ("20261231120000+0100", "2027", false),
        ("20261230120000+0100", "2027", true),
        ("20260930120000+0200", "202610", false),
        ("", "29991231", false),
    ] {
        let text = edited(OBSERVED, observed)?;
        assert!(text.contains(made), "the MSH-7 of the fixture");
        let text = text.replacen(made, made_at, 1);
        let message = lex(&text, Charset::Ascii)?.message;
        let found = ahead(&message, &Zones::of(&message, None));
        assert_eq!(is_ahead, found.is_some(), "{observed} in {made_at}");
    }
    Ok(())
}

/// A year or a month alone is compared as far as it goes.
#[tokio::test]
async fn a_result_of_a_later_year_or_month_is_refused() -> Result<(), Box<dyn Error>> {
    for observed in ["2027", "202610", "29991231"] {
        let running = start(Some("Europe/Amsterdam")).await?;
        let ack = running.send(&without_offsets(observed)?).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{observed}: {ack}"
        );
        assert!(ack.contains("OBX^1^14"), "{observed}: {ack}");
        assert_eq!(0, running.contributions().await, "{observed}");
        running.stop().await?;
    }
    for observed in ["2026", "202609", "2025", "202512"] {
        let text = edited(OBSERVED, observed)?;
        let message = lex(&text, Charset::Ascii)?.message;
        assert_eq!(
            None,
            ahead(&message, &Zones::of(&message, None)),
            "{observed}"
        );
    }
    Ok(())
}

/// The time of the analysis is never that of the measurement, so the result stands without it.
#[tokio::test]
async fn a_time_of_an_analysis_that_is_none_is_told_at_its_field() -> Result<(), Box<dyn Error>> {
    for (analysed, told) in [("20261301090000", true), ("20260925131500+0200", false)] {
        let message = edited(OBSERVED, &format!("{OBSERVED}|||||{analysed}"))?;
        let running = start(None).await?;
        let ack = running.send(message.as_bytes()).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{analysed}: {ack}"
        );
        let errors = segments(&ack, "ERR");
        let of_it = errors
            .iter()
            .filter(|error| error.starts_with("ERR||OBX^1^19|"));
        assert_eq!(usize::from(told), of_it.count(), "{analysed}: {ack}");
        assert_eq!(
            1,
            running.contributions().await,
            "{analysed}: the result is stored"
        );
        running.stop().await?;
    }
    Ok(())
}

/// Returns the ORU^R01 of [`CONTROL_ID`] with `from` replaced by `to`.
fn edited(from: &str, to: &str) -> Result<String, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains(from), "the fixture has {from}");
    Ok(text.replacen(from, to, 1))
}

/// The OBX-14 of the fixture.
const OBSERVED: &str = "20260925130000+0200";

/// The OBR-7 of the fixture.
const ORDERED: &str = "20260925120000+0200";

/// A message whose specimen was `taken` (SPM-17).
fn with_specimen(taken: &str) -> Result<String, Box<dyn Error>> {
    let mut text = String::from_utf8(oru_r01(CONTROL_ID))?;
    text.push_str("SPM|1|SPC-1||BLD^Whole blood^HL70487|||||||||||||");
    text.push_str(taken);
    text.push('\r');
    Ok(text)
}

/// Asserts that `message` is answered `AE` as a data type error at `field`, in a
/// trial and on delivery alike, and that nothing of it is stored.
async fn is_unreadable_at(field: &str, message: &str) -> Result<(), Box<dyn Error>> {
    let running = Box::pin(start(None)).await?;
    let source = super::trial::source(&face_settings(true), true)?;
    Box::pin(super::trial::refused_alike(
        &running,
        &source,
        message.as_bytes(),
    ))
    .await?;
    let ack = running.send(message.as_bytes()).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{message}: {ack}"
    );
    let errors = segments(&ack, "ERR");
    let [error] = errors.as_slice() else {
        return Err(format!("one error for {message}: {ack}").into());
    };
    assert!(
        error.starts_with(&format!("ERR||{field}|102")),
        "{message}: {ack}"
    );
    assert_eq!(0, running.contributions().await, "{message}");
    running.stop().await
}

#[tokio::test]
async fn a_time_of_a_result_that_is_no_time_is_refused() -> Result<(), Box<dyn Error>> {
    for time in [
        "20261301090000",
        "20261301090000+0100",
        "20260230",
        "20260925250000",
        "2026092513000",
        "this morning",
        "^D",
    ] {
        is_unreadable_at("OBX^1^14", &edited(OBSERVED, time)?).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_time_of_an_order_that_is_no_time_is_refused() -> Result<(), Box<dyn Error>> {
    is_unreadable_at("OBR^1^7", &edited(ORDERED, "20261301090000")?).await
}

#[tokio::test]
async fn an_end_of_a_collection_that_is_no_time_is_refused() -> Result<(), Box<dyn Error>> {
    let end = edited("+0200|||||||||DR-1", "+0200|20261301090000||||||||DR-1")?;
    is_unreadable_at("OBR^1^8", &end).await
}

#[tokio::test]
async fn a_time_of_a_specimen_that_is_no_time_is_refused() -> Result<(), Box<dyn Error>> {
    for taken in [
        "20261301090000",
        "20260925120000+0200^20261301090000",
        "^20261301090000",
    ] {
        is_unreadable_at("SPM^1^17", &with_specimen(taken)?).await?;
    }
    Ok(())
}

// NOTE: HL7 v2.5.1 §2.5.3: `""` says that there is no value, as an empty field gives none.
#[tokio::test]
async fn a_result_without_a_time_of_its_own_is_taken() -> Result<(), Box<dyn Error>> {
    for message in [
        edited(OBSERVED, "")?,
        edited(OBSERVED, "\"\"")?,
        with_specimen("")?,
        with_specimen("20260925120000+0200")?,
        edited(OBSERVED, "2026092513+0200")?,
    ] {
        let running = start(None).await?;
        let ack = running.send(message.as_bytes()).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{message}: {ack}"
        );
        assert_eq!(1, running.contributions().await, "{message}");
        running.stop().await?;
    }
    Ok(())
}

// NOTE: HL7 v2.5.1 §2.A.77.2: the degree of precision "is either the same as or overrides the precision
// indicated by the first component. It may not indicate greater precision".
#[tokio::test]
async fn a_time_is_stored_as_precise_as_its_sender_says() -> Result<(), Box<dyn Error>> {
    let running = start(None).await?;
    for (observed, read) in [
        ("20260925130000+0200^D", "2026-09-25"),
        ("20260925130000+0200^L", "2026-09"),
        ("20260925130000+0200^Y", "2026"),
        ("20260925130000+0200^X", "2026-09-25T13:00:00+02:00"),
    ] {
        let message = edited(OBSERVED, observed)?;
        let run = running.serving.face.dry_run(message.as_bytes()).await?;
        let bundle = run.bundle.ok_or("the dry run has its Bundle")?;
        let time = format!("\"effectiveDateTime\":\"{read}\"");
        assert!(bundle.get().contains(&time), "{observed}: {bundle}");
    }
    let ack = running
        .send(edited(OBSERVED, "20260925130000+0200^X")?.as_bytes())
        .await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let errors = segments(&ack, "ERR");
    assert!(
        errors
            .iter()
            .any(|error| error.starts_with("ERR||OBX^1^14^1^2|") && error.contains("|W|")),
        "a degree that is none is told: {ack}"
    );
    running.stop().await
}

// A missing zone is the setting of the source, and a time that is none stays none with one.
#[tokio::test]
async fn a_time_that_is_none_is_the_fault_before_a_missing_zone() -> Result<(), Box<dyn Error>> {
    let running = start(None).await?;
    let ack = running.send(&without_offsets("20261301090000")?).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("OBX^1^14"), "{ack}");
    running.stop().await
}

// NOTE: HL7 v2.5.1 §2.A.75 `TS` and §2.A.22 `DTM`: a time is given to any precision from the year on.
#[test]
fn a_time_of_every_precision_is_one() -> Result<(), Box<dyn Error>> {
    for time in [
        "",
        "2026",
        "202609",
        "20260925",
        "2026092513",
        "202609251300",
        "20260925130000",
        "20260925130000.1234",
        "20260925130000.1234-0330",
        "20280229",
    ] {
        let text = edited(OBSERVED, time)?;
        let message = lex(&text, Charset::Ascii)?.message;
        assert_eq!(None, unreadable(&message), "{time}");
    }
    let text = edited(OBSERVED, "20260229")?;
    let message = lex(&text, Charset::Ascii)?.message;
    assert_eq!(
        Some(Location::segment("OBX", 1).with_field(14)),
        unreadable(&message),
        "a day that does not exist"
    );
    Ok(())
}
