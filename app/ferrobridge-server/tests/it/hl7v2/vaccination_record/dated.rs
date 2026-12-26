// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The day of a vaccination against the message that tells of it and the birth
//! of its patient (#3385).

use std::error::Error;

use super::{answered, given, refused, segments, started};

/// The time [`given`] has in RXA-3.
const GIVEN: &str = "20261204080000+0100";

/// Nobody gave a vaccination after the message that tells of it, or before the birth of the patient
/// (PID-7, 1 January 1980). A date to a year or a month is held to it as far as it goes. Clocks may
/// differ by 15 minutes, and a day by the one beside it.
#[tokio::test]
async fn a_vaccination_after_its_message_or_before_the_birth_is_refused()
-> Result<(), Box<dyn Error>> {
    let seen = given("00^New immunization record^NIP001");
    for time in [
        "2027",
        "202701",
        "20261206",
        "202612041016+0100",
        "20261204101501+0100",
        "29991231",
        "19000101",
        "19791230235900+0100",
        "19791230",
        "197911",
        "1978",
    ] {
        let wrong = seen.replace(GIVEN, time);
        refused(&["ORC|RE||V-1", &wrong], "RXA^1^3", "207").await?;
    }
    for time in [
        "2026",
        "202612",
        "20261204",
        "20261205",
        "202612041000+0100",
        "202612041001+0100",
        "202612041015+0100",
        "20261204101500+0100",
        "19791231",
        "19800101",
        "198001",
        "1980",
    ] {
        let right = seen.replace(GIVEN, time);
        answered(&[&right]).await?;
    }
    Ok(())
}

/// Sends the vaccinations `given` (RXA-3), each with its order, in a message `made` then (MSH-7) for
/// a patient `born` then (PID-7), and returns its answer with how many contributions it made.
async fn sent(
    (made, born): (&str, &str),
    dates: &[&str],
) -> Result<(String, usize), Box<dyn Error>> {
    let seen = given("00^New immunization record^NIP001");
    let orders: Vec<String> = (1_usize..)
        .zip(dates)
        .flat_map(|(place, date)| [format!("ORC|RE||V-{place}"), seen.replace(GIVEN, date)])
        .collect();
    let orders: Vec<&str> = orders.iter().map(String::as_str).collect();
    let (running, message) = started(&orders).await?;
    let mut text = String::from_utf8(message)?;
    for (from, to) in [("|20261204100000+0100|", made), ("|19800101|", born)] {
        assert!(text.contains(from), "the message holds {from}");
        text = text.replacen(from, &format!("|{to}|"), 1);
    }
    let ack = running.send(text.as_bytes()).await?;
    let contributions = running.contributions().await;
    running.stop().await?;
    Ok((ack, contributions))
}

/// The date of a dose or a birth is that of the sender's own zone, and the time of the message or of
/// the dose can be in another one, such as UTC. About midnight the two name two days.
#[tokio::test]
async fn a_dose_or_a_birth_about_midnight_is_no_date_that_cannot_be() -> Result<(), Box<dyn Error>>
{
    let adult = "19800101";
    for (place, made, born, dose) in [
        // Half past midnight on the 27th, in UTC still the 26th.
        ("Amsterdam", "20261226233000+0000", adult, "20261227"),
        ("Sydney", "20261226133000+0000", adult, "20261227"),
        (
            "Amsterdam, a newborn",
            "20261226234000+0000",
            "20261227",
            "20261226233000+0000",
        ),
        (
            "Sydney, a newborn",
            "20261226134000+0000",
            "20261227",
            "20261226133000+0000",
        ),
        // Half past eleven in the evening of the 26th, in UTC already the 27th.
        ("New York", "20261227043000+0000", adult, "20261226"),
        (
            "New York, the date in UTC",
            "20261226233000-0500",
            adult,
            "20261227",
        ),
        (
            "New York, a newborn",
            "20261227044000+0000",
            "20261226",
            "20261227043000+0000",
        ),
        (
            "New York, a birth in UTC",
            "20261226234000-0500",
            "20261227",
            "20261226233000-0500",
        ),
        (
            "the last evening of a year",
            "20261231233000+0000",
            adult,
            "2027",
        ),
    ] {
        let (ack, contributions) = sent((made, born), &[dose]).await?;
        assert_eq!(
            vec![String::from("MSA|AA|VAX-1")],
            segments(&ack, "MSA"),
            "{place}: {ack}"
        );
        assert_eq!(1, contributions, "{place}");
    }
    for (made, born, dose) in [
        ("20261226233000+0000", adult, "20261228"),
        ("20261226233000+0000", adult, "2027"),
        ("20261227233000+0000", "20261227", "20261225233000+0000"),
    ] {
        let (ack, contributions) = sent((made, born), &[dose]).await?;
        assert_eq!(
            vec![String::from("MSA|AE|VAX-1")],
            segments(&ack, "MSA"),
            "{dose}: {ack}"
        );
        assert_eq!(0, contributions, "{dose}");
    }
    Ok(())
}

/// A list with a dose of just after midnight is stored whole, and one that holds a date that cannot
/// be names that one.
#[tokio::test]
async fn a_list_is_held_to_each_of_its_dates() -> Result<(), Box<dyn Error>> {
    let of = ("20261226233000+0000", "19800101");
    let (ack, contributions) = sent(of, &["20190310", "2020", "20261227"]).await?;
    assert_eq!(
        vec![String::from("MSA|AA|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, contributions, "one contribution for the list");
    let (ack, contributions) = sent(of, &["20190310", "20261227", "20261228"]).await?;
    assert_eq!(
        vec![String::from("MSA|AE|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        matches!(segments(&ack, "ERR").as_slice(), [one] if one.starts_with("ERR||RXA^3^3|207")),
        "{ack}"
    );
    assert_eq!(0, contributions, "nothing of the list is stored");
    Ok(())
}
