// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The day of a vaccination against the message that tells of it and the birth
//! of its patient (#3385).

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};

use super::{answered, given, listing, refused, segments, started, taken};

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

/// The date of a dose told from history was often copied from paper. One that cannot be does not hold
/// up the list: its dose is stored as one whose date nobody states, and the sender is told at it.
#[tokio::test]
async fn a_historical_dose_with_a_date_that_cannot_be_is_stored_without_it()
-> Result<(), Box<dyn Error>> {
    let told = given("01^Historical information - source unspecified^NIP001");
    let seen = given("00^New immunization record^NIP001");
    for wrong in ["20261304", "20271204", "19000101"] {
        let first = told.replace(GIVEN, "20190310");
        let second = told.replace(GIVEN, wrong);
        let list = [
            "ORC|RE||V-1",
            &first,
            "ORC|RE||V-2",
            &second,
            "ORC|RE||V-3",
            &seen,
        ];
        let (compositions, ack) = taken(&list).await?;
        assert_eq!(3, compositions.len(), "every dose is stored: {ack}");
        let warned: Vec<&str> = (segments(&ack, "ERR").into_iter())
            .filter(|error| error.contains("RXA^2^3") && error.contains("cannot be"))
            .collect();
        assert!(
            matches!(warned.as_slice(), [one] if one.contains("|W|") && !one.contains(wrong)),
            "{wrong}: one warning without the date: {ack}"
        );
        assert!(
            !ack.contains("RXA^1^3") && !ack.contains("RXA^3^3"),
            "{ack}"
        );
        let undated: Vec<bool> = (compositions.iter())
            .map(|one| one.to_string().contains("names no time"))
            .collect();
        assert_eq!(vec![false, true, false], undated, "{wrong}");
    }

    // A dose that was given now keeps the whole message out.
    let new = seen.replace(GIVEN, "20271204");
    let first = told.replace(GIVEN, "19000101");
    refused(
        &["ORC|RE||V-1", &first, "ORC|RE||V-2", &new],
        "RXA^2^3",
        "207",
    )
    .await
}

#[tokio::test]
async fn a_list_with_such_a_date_stores_nothing_twice() -> Result<(), Box<dyn Error>> {
    let told = given("01^Historical information - source unspecified^NIP001");
    let wrong = told.replace(GIVEN, "20271204");
    let (running, message) = started(&["ORC|RE||V-1", &wrong]).await?;
    let again = String::from_utf8(message.clone())?.replacen("|VAX-1|", "|VAX-2|", 1);
    for (message, control) in [
        (message.as_slice(), "VAX-1"),
        (message.as_slice(), "VAX-1"),
        (again.as_bytes(), "VAX-2"),
    ] {
        let ack = running.send(message).await?;
        assert_eq!(
            vec![format!("MSA|AA|{control}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
    }
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

/// A wrong birth date makes every good date of the list one from before the birth. It is refused,
/// so the sender corrects the birth and no dose is stored without its date.
#[tokio::test]
async fn a_list_from_before_the_birth_as_a_whole_is_refused() -> Result<(), Box<dyn Error>> {
    let told = given("01^Historical information - source unspecified^NIP001");
    let doses = ["19860412", "1990", "20000105"].map(|date| told.replace(GIVEN, date));
    let list = [
        "ORC|RE||V-1",
        &doses[0],
        "ORC|RE||V-2",
        &doses[1],
        "ORC|RE||V-3",
        &doses[2],
    ];
    let (running, message) = started(&list).await?;
    let born = |date: &str, control: &str| -> Result<String, Box<dyn Error>> {
        Ok(String::from_utf8(message.clone())?
            .replacen("|19800101|", &format!("|{date}|"), 1)
            .replacen("|VAX-1|", &format!("|{control}|"), 1))
    };
    let ack = running.send(born("20250310", "VAX-1")?.as_bytes()).await?;
    assert_eq!(vec!["MSA|AE|VAX-1"], segments(&ack, "MSA"), "{ack}");
    assert!(
        matches!(segments(&ack, "ERR").as_slice(), [one] if one.starts_with("ERR||RXA^1^3|207^") && one.contains("|E|")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is stored");

    // Sent again with the right birth, every dose has its date.
    let ack = running.send(born("19850310", "VAX-2")?.as_bytes()).await?;
    assert_eq!(vec!["MSA|AA|VAX-2"], segments(&ack, "MSA"), "{ack}");
    assert!(!ack.contains("cannot be"), "{ack}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

/// One date from before the birth beside a good one is left out, and a person is asked to look
/// which of the two is wrong.
#[tokio::test]
async fn a_date_that_is_left_out_is_listed_in_the_queue() -> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let told = given("01^Historical information - source unspecified^NIP001");
    let good = told.replace(GIVEN, "20190310");
    let wrong = told.replace(GIVEN, "19000101");
    let list = ["ORC|RE||V-1", &good, "ORC|RE||V-2", &wrong];
    let (running, message) = listing(&list, Some(Arc::clone(&queue))).await?;
    let ack = running.send(&message).await?;
    assert_eq!(vec!["MSA|AA|VAX-1"], segments(&ack, "MSA"), "{ack}");
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let left_out: Vec<_> = (page.failures.iter())
        .filter(|failure| failure.reason_code == "vaccination-date-left-out")
        .collect();
    let [one] = left_out.as_slice() else {
        return Err(format!("{} entries, not one", left_out.len()).into());
    };
    assert_eq!(State::NeedsDecision, one.state);
    assert!(one.reason.starts_with("RXA[2]-3: "), "{}", one.reason);
    assert!(!one.reason.contains("1900"), "{}", one.reason);
    running.stop().await
}
