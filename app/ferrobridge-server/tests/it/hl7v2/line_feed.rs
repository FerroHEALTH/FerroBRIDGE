// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose segments end in a carriage return and a line feed (#3647). HL7 v2.5.1
//! §2.5.4 admits the carriage return alone, so the face takes such a message only from a
//! source that says so. Every value is invented.

use std::error::Error;

use wiremock::ResponseTemplate;

use super::authors::{DANA, request, result};
use super::trial::{source, tried};
use super::{CONTROL_ID, Lane, Running, face_settings, oru_r01, reports, segments};
use crate::facade::ehr_body;

/// `message` with a line feed after each of its segments.
fn with_line_feeds(message: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = std::str::from_utf8(message)?;
    Ok(text.replace('\r', "\r\n").into_bytes())
}

/// The face's settings, whose source says that a line feed follows each segment when
/// `says_so`.
fn lane(says_so: bool) -> Lane {
    let mut lane = face_settings(true);
    if says_so {
        lane.source()["line_feed_after_segment"] = true.into();
    }
    lane
}

/// Starts the face with [`lane`].
async fn start(says_so: bool) -> Result<Running, Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane(says_so), lookup).await
}

#[tokio::test]
async fn a_source_that_does_not_say_so_is_told_of_the_line_feed_and_the_setting()
-> Result<(), Box<dyn Error>> {
    let running = start(false).await?;
    let ack = running
        .send(&with_line_feeds(&oru_r01("MSG-LF-1"))?)
        .await?;
    assert_eq!(
        vec!["MSA|AR|MSG-LF-1"],
        segments(&ack, "MSA"),
        "the header is read all the same: {ack}"
    );
    for named in ["line feed", "line_feed_after_segment"] {
        assert!(ack.contains(named), "the answer names the {named}: {ack}");
    }
    assert_eq!(0, running.contributions().await, "nothing is committed");
    running.stop().await
}

#[tokio::test]
async fn a_trial_says_the_same() -> Result<(), Box<dyn Error>> {
    let running = start(false).await?;
    let source = source(&lane(false), true)?;
    let message = with_line_feeds(&oru_r01("MSG-LF-2"))?;
    let refused = tried(&running, &source, &message).await?.refused;
    let refused = refused.ok_or("the trial refuses it")?;
    assert!(
        (refused.errors.iter()).any(|error| error.text.contains("line_feed_after_segment")),
        "{refused:?}"
    );
    running.stop().await
}

#[tokio::test]
async fn a_source_that_says_so_is_stored_as_without_the_line_feeds() -> Result<(), Box<dyn Error>> {
    let sent = reports::message(
        "2.5.1",
        &[request("FILLED-1", DANA), result("1111-1", "30000", "")],
    );
    for message in [with_line_feeds(&sent)?, sent] {
        let (running, _) = reports::started_as(lane(true)).await?;
        let ack = running.send(&message).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        assert!(segments(&ack, "ERR").is_empty(), "{ack}");
        let stored = reports::compositions(&running).await?;
        let [report] = stored.as_slice() else {
            return Err(format!("{} reports, not one", stored.len()).into());
        };
        assert_eq!(Some("FILLED-1"), reports::filler(report));
        let report = report.to_string();
        assert!(report.contains("\"magnitude\":5.4"), "the result: {report}");
        assert!(!report.contains("\\n"), "no line feed is stored: {report}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_batch_file_of_such_a_source_is_answered_message_by_message() -> Result<(), Box<dyn Error>>
{
    let running = start(true).await?;
    let mut file = Vec::from(
        b"BHS|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||||B-1\r".as_slice(),
    );
    file.extend(oru_r01("MSG-LF-4"));
    file.extend_from_slice(b"BTS|1\r");
    let answer = running.send(&with_line_feeds(&file)?).await?;
    assert_eq!(
        vec!["MSA|AA|MSG-LF-4"],
        segments(&answer, "MSA"),
        "{answer}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await
}
