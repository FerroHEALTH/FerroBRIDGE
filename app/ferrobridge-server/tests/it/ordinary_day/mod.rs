// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ordinary day: the plain messages of a hospital, sent over MLLP to the
//! bridge with the configuration of the quickstart, and what stands in the
//! record afterwards.
//!
//! [`expected::CASES`] says for each message under `messages/` how it is
//! answered and what a clinician finds, from HL7 v2 and the book. An answer alone
//! is no reason to change one. [`differs::DIFFERS`] says what this bridge does
//! otherwise, each row with its issue. That list only shrinks: a row that no
//! longer holds fails the case. Every person, number and value is invented.
//! The case runs only when `FERROBRIDGE_E2E=1` admits the harness.

mod backlog;
mod differs;
mod ended;
mod expected;
mod hospital;
mod looked_at;
mod one_question;
mod passed_on;
mod record;
mod refused;
mod removed;

use std::error::Error;
use std::fmt::Write as _;

use differs::DIFFERS;
use expected::CASES;
use ferrobridge_testkit::containers;
use hospital::Hospital;

/// A message and what it leads to.
struct Case {
    /// The file under `messages/`, without its extension.
    name: &'static str,
    /// The answer: MSA-1, and the severity and place of each `ERR`.
    answer: &'static str,
    /// What the record of the patient holds afterwards, a line for each fact.
    record: &'static [&'static str],
    /// The person as the patient index has them, empty where it is not asked.
    person: &'static str,
}

/// What this bridge does otherwise than [`CASES`] says.
struct Differs {
    /// The name of the case.
    name: &'static str,
    /// The issue that says why.
    issue: u32,
    /// Words of the `ERR` the message is answered with, empty for none.
    because: &'static str,
    /// The answer today.
    answer: &'static str,
    /// What the record holds today.
    record: &'static [&'static str],
    /// The person today, empty where the index is not asked.
    person: &'static str,
}

/// What came of one message.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// The answer, as [`Case::answer`] writes it.
    answer: String,
    /// The lines of the record.
    record: Vec<String>,
    /// The person in the patient index.
    person: String,
}

impl Outcome {
    /// Returns the outcome these lines describe.
    fn of(answer: &str, record: &[&str], person: &str) -> Self {
        let mut record: Vec<String> = record.iter().map(|&line| line.to_owned()).collect();
        record.sort();
        Self {
            answer: answer.to_owned(),
            record,
            person: person.to_owned(),
        }
    }
}

/// Returns what is wrong with `found`, the outcome of `case`, whose `ERR` texts
/// are `told`; `None` when it is the expected one or a listed difference.
fn judged(case: &Case, found: &Outcome, told: &str) -> Option<String> {
    let expected = Outcome::of(case.answer, case.record, case.person);
    let listed = DIFFERS.iter().find(|row| row.name == case.name);
    let Some(row) = listed else {
        return (*found != expected)
            .then(|| format!("expected {expected:#?}\nfound {found:#?}\ntold: {told}"));
    };
    let known = Outcome::of(row.answer, row.record, row.person);
    if *found == expected {
        return Some(format!(
            "goes right now: take its row (#{}) out of the list",
            row.issue
        ));
    }
    (*found != known || !told.contains(row.because)).then(|| {
        format!(
            "differs in another way than #{} says: {known:#?}\nwith {:?}\nfound {found:#?}\ntold: {told}",
            row.issue, row.because
        )
    })
}

#[test]
fn every_difference_is_one_of_a_case() {
    let mut seen = std::collections::BTreeSet::new();
    for row in DIFFERS {
        let case = CASES.iter().find(|case| case.name == row.name);
        assert!(case.is_some(), "{} is no case", row.name);
        assert!(seen.insert(row.name), "{} is listed twice", row.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ordinary_day() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let mut wrong = String::new();
        for case in CASES {
            let (found, told) = hospital.sent(case).await?;
            if let Some(why) = judged(case, &found, &told) {
                write!(wrong, "\n== {}: {why}\n", case.name)?;
            }
        }
        assert!(wrong.is_empty(), "{wrong}");
        Ok(())
    }))
    .await
}
