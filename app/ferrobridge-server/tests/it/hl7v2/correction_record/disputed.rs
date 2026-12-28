// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report says that a value is in dispute while another result of it waits for a person
//! (#3564), and stops saying so when the laboratory or a person settles it (#3565).
//!
//! No specification says what a receiver does with a result in dispute: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::correction::signed::{self, Unaligned};

use super::partly::{FINAL, ORGANISM, culture, of};
use super::pending::{listed_as, listing};
use super::{CHLORIDE, CdrConfig, Laboratory, MAPPING, POTASSIUM, SODIUM, analyte};

/// What a report says of a test in dispute.
const SIGN: &str = "FerroBRIDGE: another result of ";

/// What stands before each dispute.
const STANDS: [(&str, &str, &str); 2] = [(POTASSIUM, "5.4", "F"), (SODIUM, "140", "F")];

impl Laboratory {
    /// Sends the message `control` of `minute` with `results`, which is answered `AA`.
    async fn takes(
        &self,
        (control, minute): (&str, u8),
        results: &[(&str, &str, &str)],
    ) -> Result<(), Box<dyn Error>> {
        let message = of(control, minute, results, "");
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{control}: {ack}");
        Ok(())
    }

    /// Returns the status of the one report, and how many tests it calls in dispute.
    async fn shows(&self) -> Result<(String, usize), Box<dyn Error>> {
        let text = self.compositions().await?.concat();
        Ok((self.lines().await?.0, text.matches(SIGN).count()))
    }

    /// Returns another replica over the same identity map, which reaches the CDR at `url`.
    async fn replica(&self, url: &str) -> Result<Facade, Box<dyn Error>> {
        let client = CdrClient::new(&CdrConfig::new(self.cdr.base_url().parse()?))?;
        let set = programs::read_set(std::path::Path::new(MAPPING))?;
        let sets = std::slice::from_ref(&set);
        let templates = programs::fetch_templates(sets, &client, None).await?;
        let compiled = programs::compile_sets(sets, &templates)?;
        let client = CdrClient::new(&CdrConfig::new(url.parse()?))?;
        let settings = self.facade.settings().clone();
        Ok(Facade::new(
            compiled,
            self.facade.store_handle(),
            client,
            settings,
        ))
    }
}

/// Returns what `queue` knows each entry by that is still open, in order.
async fn open(queue: &Queue) -> Result<Vec<String>, Box<dyn Error>> {
    let filter = Filter {
        states: vec![State::NeedsDecision],
        limit: 50,
        ..Filter::default()
    };
    let ids: Vec<u64> = (queue.page(&filter).await?.failures.iter())
        .map(|one| one.id)
        .collect();
    let mut keys: Vec<String> = (queue.targets(&ids).await?.into_iter())
        .map(|target| target.record_key)
        .collect();
    keys.sort();
    Ok(keys)
}

/// The report as it is without a dispute.
fn settled() -> (String, usize) {
    (String::from("Final"), 0)
}

/// The report with `tests` in dispute.
fn disputed(tests: usize) -> (String, usize) {
    (String::from("Partial"), tests)
}

#[tokio::test]
async fn a_refused_result_shows_in_its_report_when_it_disputes_the_value()
-> Result<(), Box<dyn Error>> {
    for (name, value, status, minute) in [
        ("another value", "4.5", "F", 20),
        ("no result", "", "X", 20),
        ("an older correction", "4.5", "C", 5),
        ("a value without a status", "4.5", "", 20),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory.takes(("ORU-1", 10), &STANDS).await?;
        let next = [(POTASSIUM, value, status), (CHLORIDE, "101", "F")];
        laboratory.takes(("ORU-2", minute), &next).await?;
        assert_eq!(disputed(1), laboratory.shows().await?, "{name}");
        let (_, results) = laboratory.report().await?;
        assert!(
            results.contains(&analyte(POTASSIUM, 5.4, "Final")),
            "{name}: the analyte is as the laboratory verified it: {results:?}"
        );
        let text = laboratory.compositions().await?.concat();
        let sentence = format!("{SIGN}Synthetic {POTASSIUM} arrived and was not stored.");
        assert!(text.contains(&sentence), "{name}: it names the test");
        assert_eq!(1, open(&queue).await?.len(), "{name}");

        // The same message once more: one sign, one version.
        let before = laboratory.report_versions().await?;
        laboratory.takes(("ORU-2", minute), &next).await?;
        assert_eq!(before, laboratory.report_versions().await?, "{name}");
        assert_eq!(1, open(&queue).await?.len(), "{name}: it stays open");
    }
    Ok(())
}

#[tokio::test]
async fn the_same_value_with_another_comment_is_for_the_queue_alone() -> Result<(), Box<dyn Error>>
{
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let range = |control, minute, range: &str| {
        let results = [(POTASSIUM, "5.4", "F"), (SODIUM, "140", "F")];
        of(control, minute, &results, "").replacen("|mmol/L||", &format!("|mmol/L|{range}|"), 1)
    };
    for message in [range("ORU-1", 10, "3.5-5.0"), range("ORU-2", 20, "3.0-6.0")] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
    }
    assert_eq!(1, open(&queue).await?.len());
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn the_laboratory_settles_a_dispute() -> Result<(), Box<dyn Error>> {
    for (name, value, status, expected) in [
        ("a correction", "4.5", "C", "Corrected"),
        ("a withdrawal", "", "D", "Corrected"),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory.takes(("ORU-1", 10), &STANDS).await?;
        let next = [(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "F")];
        laboratory.takes(("ORU-2", 20), &next).await?;
        assert_eq!(disputed(1), laboratory.shows().await?, "{name}");
        // The sign is the bridge's own version, so it still takes the result back itself.
        laboratory
            .takes(("ORU-3", 30), &[(POTASSIUM, value, status)])
            .await?;
        let shown = laboratory.shows().await?;
        assert_eq!((expected, 0), (shown.0.as_str(), shown.1), "{name}");
        let states: Vec<State> = (listed_as(&queue, FINAL).await?.into_iter())
            .map(|(_, state, _)| state)
            .collect();
        assert_eq!(vec![State::Resolved], states, "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn one_of_two_disputes_that_a_person_closes_leaves_the_other() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let next = [
        (POTASSIUM, "4.5", "F"),
        (SODIUM, "130", "F"),
        (CHLORIDE, "101", "F"),
    ];
    laboratory.takes(("ORU-2", 20), &next).await?;
    assert_eq!(disputed(2), laboratory.shows().await?);
    let entries = open(&queue).await?;
    let [one, other] = entries.as_slice() else {
        return Err(format!("two entries: {entries:?}").into());
    };
    signed::close(&laboratory.facade, one).await?;
    assert_eq!(disputed(1), laboratory.shows().await?);
    signed::close(&laboratory.facade, other).await?;
    assert_eq!(settled(), laboratory.shows().await?);
    let before = laboratory.report_versions().await?;
    signed::close(&laboratory.facade, other).await?;
    assert_eq!(before, laboratory.report_versions().await?, "it is done");
    Ok(())
}

#[tokio::test]
async fn a_report_with_a_pending_result_stays_partial() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let next = [(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "P")];
    laboratory.takes(("ORU-2", 20), &next).await?;
    assert_eq!(disputed(1), laboratory.shows().await?);
    for entry in open(&queue).await? {
        signed::close(&laboratory.facade, &entry).await?;
    }
    assert_eq!(
        disputed(0),
        laboratory.shows().await?,
        "chloride is to come"
    );
    laboratory
        .takes(("ORU-3", 30), &[(CHLORIDE, "101", "F")])
        .await?;
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_does_not_answer_leaves_the_dispute() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let next = [(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "F")];
    laboratory.takes(("ORU-2", 20), &next).await?;
    let entries = open(&queue).await?;
    let entry = entries.first().ok_or("one entry")?;
    // RFC 6761 §6.4: nothing answers under `.invalid`.
    let deaf = laboratory.replica("http://cdr.invalid/").await?;
    let failed = signed::close(&deaf, entry).await;
    assert!(matches!(failed, Err(Unaligned::Cdr(_))), "{failed:?}");
    assert_eq!(disputed(1), laboratory.shows().await?);
    signed::close(&laboratory.facade, entry).await?;
    assert_eq!(settled(), laboratory.shows().await?, "asking again goes on");
    Ok(())
}

#[tokio::test]
async fn two_replicas_that_settle_one_report_write_one_version() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let next = [(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "F")];
    laboratory.takes(("ORU-2", 20), &next).await?;
    let entries = open(&queue).await?;
    let entry = entries.first().ok_or("one entry")?;
    let number = |versions: Vec<String>| -> Option<u64> {
        let last = versions.first()?.trim_matches('"').rsplit("::").next()?;
        last.parse().ok()
    };
    let before = number(laboratory.report_versions().await?).ok_or("a version")?;
    let other = Arc::new(laboratory.replica(laboratory.cdr.base_url()).await?);
    let (one, two) = tokio::join!(
        signed::close(&laboratory.facade, entry),
        signed::close(&other, entry)
    );
    one?;
    two?;
    assert_eq!(settled(), laboratory.shows().await?);
    let after = number(laboratory.report_versions().await?);
    assert_eq!(Some(before + 1), after, "one version");
    Ok(())
}

#[tokio::test]
async fn an_organism_in_dispute_names_its_antibiogram() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let stands = format!("ST|{ORGANISM}^Organism^LN|ID|Synthetic one||||||F");
    let other = stands.replace("Synthetic one", "Synthetic other");
    for message in [
        culture("ORU-1", 10, &stands, "group"),
        culture("ORU-2", 20, &other, "group"),
    ] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
    }
    let text = laboratory.compositions().await?.concat();
    let sentence = format!("{SIGN}Organism and its antibiogram arrived and was not stored.");
    assert!(text.contains(&sentence), "the sentence names both");
    Ok(())
}
