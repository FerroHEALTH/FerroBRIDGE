// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that somebody else changes while a message about it is being stored (#3772).
//!
//! ITS-REST 1.1.0 has a new version name the one it follows (`preceding_version_uid`). That is
//! the version the message was judged on, so a change in between is judged as well or refuses
//! the message. What is done then is said nowhere: our own design.

use std::cell::Cell;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::{CHLORIDE, Laboratory, Oru, POTASSIUM, SODIUM, TEMPLATE, analytes};
use crate::hl7v2::meanwhile::{At, Way};

/// What the sender is told of a result that somebody else changed.
const CHANGED: &str = "somebody else changed this result";

/// More requests than one message about a stored report makes.
const REQUESTS: usize = 60;

/// Makes each number below ten in `value`, which only the potassium has, `number`.
fn change(value: &mut Value, number: f64) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| change(item, number)),
        Value::Object(members) => {
            if (members.get("magnitude").and_then(Value::as_f64)).is_some_and(|one| one < 10.0) {
                members.insert(String::from("magnitude"), json!(number));
            }
            (members.values_mut()).for_each(|member| change(member, number));
        }
        _ => {}
    }
}

/// How a potassium stands after a message, and what its sender is told.
struct Ended {
    /// The code of the answer.
    code: String,
    /// The answer.
    ack: String,
    /// The number of the potassium.
    potassium: f64,
    /// How many results the report has.
    results: usize,
    /// For each change of the other one, whether the message was committed before.
    written: Vec<bool>,
}

impl Laboratory {
    /// Opens a laboratory that reaches the CDR over a way, with `failures` as the queue.
    async fn open_beside(
        failures: Option<Arc<Queue>>,
    ) -> Result<Option<(Self, Way)>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let cdr = containers::cdr().await?;
        let way = Way::open(cdr.base_url()).await?;
        let of_cdr = (cdr, way.base_url());
        let kept = (Policy::CreateOnFirstWrite, TEMPLATE);
        let map = Arc::new(MemoryStore::default());
        let laboratory = Self::open_at(of_cdr, kept, map, failures).await?;
        Ok(Some((laboratory, way)))
    }

    /// Returns the EHR, the version and the content of the report of the order `filler`.
    async fn report_of(&self, filler: &str) -> Result<(String, String, Value), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let named = format!("\"{filler}\"");
        let mut found = (rows.iter()).filter(|row| row[2].to_string().contains(&named));
        let row = found
            .next()
            .ok_or_else(|| format!("no report of {filler}"))?;
        assert!(found.next().is_none(), "one report of {filler}");
        let text = |place: usize| row[place].as_str().ok_or("a text").map(str::to_owned);
        Ok((text(0)?, text(1)?, row[2].clone()))
    }

    /// Has another application make the potassium of the order `filler` the `number` in the CDR.
    async fn changed_to(&self, filler: &str, number: f64) -> Result<(), Box<dyn Error>> {
        let (ehr, version, mut report) = self.report_of(filler).await?;
        change(&mut report["content"], number);
        let container = version.split("::").next().ok_or("a container")?;
        let base = self.cdr.base_url();
        let stored = reqwest::Client::new()
            .put(format!("{base}/ehr/{ehr}/composition/{container}"))
            .header("If-Match", format!("\"{version}\""))
            .json(&report)
            .send()
            .await?;
        let status = stored.status();
        assert!(status.is_success(), "{status}: {}", stored.text().await?);
        Ok(())
    }

    /// Stores a panel for the order `filler` and sends `next` of it over `way`, while another
    /// application makes the potassium 4.5, or a tenth less for each further time, at `at`.
    async fn sent_while(
        &self,
        (way, at): (&Way, At),
        next: Oru<'_>,
    ) -> Result<Ended, Box<dyn Error>> {
        let Oru {
            filler, patient, ..
        } = next;
        let first = format!("{}-FIRST", next.control);
        self.accepted(Oru {
            control: &first,
            filler,
            patient,
            ..OBSERVED
        })
        .await?;
        let mut number = 4.6;
        let ((code, ack), written) = way
            .during(at, self.send(next), async |_| {
                number -= 0.1;
                self.changed_to(filler, number).await
            })
            .await?;
        let (_, _, report) = self.report_of(filler).await?;
        let results = analytes(&report)?;
        let found = results.iter().find(|(code, ..)| code == POTASSIUM);
        Ok(Ended {
            code,
            ack,
            potassium: found.ok_or("the potassium")?.1,
            results: results.len(),
            written,
        })
    }

    /// Sends a message with `results` of the OBX-11 `status` about a new order over `way` for
    /// each request it makes, with a change before that request, and has `judge` look at each
    /// that was changed before its commit. Returns how many these were.
    async fn at_each_request(
        &self,
        way: &Way,
        (results, status): (&[(&str, &str, &str)], &str),
        judge: impl Fn(&Ended, usize),
    ) -> Result<usize, Box<dyn Error>> {
        let mut judged = 0;
        for place in 1..=REQUESTS {
            let control = format!("ORU-{place}");
            let filler = format!("FILLED-{place}");
            let patient = format!("synthetic-subject-1{place:03}");
            let next = Oru {
                control: &control,
                minute: 20,
                filler: &filler,
                patient: &patient,
                status,
                results,
                ..OBSERVED
            };
            let ended = self.sent_while((way, At::Request(place)), next).await?;
            match ended.written.as_slice() {
                [] => return Ok(judged),
                [false, ..] => {
                    judge(&ended, place);
                    judged += 1;
                }
                [true, ..] => {
                    let Ended { code, ack, .. } = &ended;
                    assert_eq!("AA", code, "it was stored at request {place}: {ack}");
                }
            }
        }
        Err(format!("a message makes more than {REQUESTS} requests").into())
    }
}

#[tokio::test]
async fn a_correction_says_that_somebody_changed_the_result_at_any_moment()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, way)) = Laboratory::open_beside(None).await? else {
        return Ok(());
    };
    let judged = laboratory
        .at_each_request(&way, (&[(POTASSIUM, "4.9", "C")], "C"), |ended, place| {
            let Ended { code, ack, .. } = ended;
            let (stands, is_told) = (ended.potassium, ack.contains(CHANGED));
            let is_judged = code == "AA" && is_told && (stands - 4.9).abs() < 0.01;
            let is_refused = code == "AE" && (stands - 4.5).abs() < 0.01;
            assert!(
                is_judged || is_refused,
                "changed at request {place}, {stands} stands: {ack}"
            );
        })
        .await?;
    assert!(judged > 1, "a change falls between two requests: {judged}");
    Ok(())
}

/// The result that is taken back is another one than somebody changed, so both are done, and the
/// sender hears of the change that the correction takes the place of.
#[tokio::test]
async fn a_withdrawal_beside_a_correction_says_that_somebody_changed_the_result()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, way)) = Laboratory::open_beside(None).await? else {
        return Ok(());
    };
    let both = [(POTASSIUM, "4.9", "C"), (SODIUM, "140", "D")];
    let taken = Cell::new(0);
    let judged = laboratory
        .at_each_request(&way, (&both, "C"), |ended, place| {
            let Ended { code, ack, .. } = ended;
            let stands = ended.potassium;
            let is_done = (stands - 4.9).abs() < 0.01 && ended.results == 1;
            let is_judged = code == "AA" && ack.contains(CHANGED) && is_done;
            let is_left = (stands - 4.5).abs() < 0.01 && ended.results == 2;
            taken.set(taken.get() + usize::from(is_judged));
            assert!(
                is_judged || (code == "AE" && is_left),
                "at request {place}, {stands} stands: {ack}"
            );
        })
        .await?;
    assert!(judged > 1, "a change falls between two requests: {judged}");
    assert!(taken.get() > 0, "none was taken of {judged}");
    Ok(())
}

/// One contribution holds both reports, so a change of one has both judged again.
#[tokio::test]
async fn two_reports_of_a_message_are_both_stored_after_a_change_of_one()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, way)) = Laboratory::open_beside(None).await? else {
        return Ok(());
    };
    let of = |control: &'static str, filler: &'static str| Oru {
        control,
        filler,
        ..OBSERVED
    };
    laboratory.accepted(of("ORU-A", "FILLED-A")).await?;
    laboratory.accepted(of("ORU-B", "FILLED-B")).await?;
    let corrected = |filler| {
        let corrected = Oru {
            minute: 20,
            status: "C",
            results: &[(POTASSIUM, "4.9", "C")],
            ..of("ORU-2", filler)
        };
        corrected.message()
    };
    let mut message = corrected("FILLED-A");
    let second = corrected("FILLED-B").replace("OBR|1|", "OBR|2|");
    let (_, order) = second.split_once("OBR|").ok_or("an order")?;
    message.push_str("OBR|");
    message.push_str(order);
    let sending = laboratory.serving.send(message.as_bytes());
    let changing = async |time: usize| {
        if time == 1 {
            laboratory.changed_to("FILLED-B", 4.5).await?;
        }
        Ok(())
    };
    let (ack, written) = way.during(At::Commit, sending, changing).await?;
    assert!(ack.contains("MSA|AA|ORU-2"), "{ack}");
    assert_eq!(2, written.len(), "it is stored at the second time: {ack}");
    assert_eq!(1, ack.matches(CHANGED).count(), "one was changed: {ack}");
    let mut reports = laboratory.reports().await?;
    reports.sort_by(|one, other| one.0.cmp(&other.0));
    let versions: Vec<&str> = (reports.iter()).map(|(one, _)| one.as_str()).collect();
    assert_eq!(
        vec!["2", "3"],
        versions,
        "the change of the other one stays"
    );
    for (version, results) in &reports {
        assert!(
            (results.iter()).any(|(_, value, _)| (value - 4.9).abs() < 0.01),
            "version {version}: {results:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_repeated_final_report_with_a_new_result_leaves_a_change_of_any_moment()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, way)) = Laboratory::open_beside(None).await? else {
        return Ok(());
    };
    let whole = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "140", "F"),
        (CHLORIDE, "101", "F"),
    ];
    let judged = laboratory
        .at_each_request(&way, (&whole, "F"), |ended, place| {
            let Ended { code, ack, .. } = ended;
            let stands = ended.potassium;
            assert!(
                (stands - 4.5).abs() < 0.01,
                "changed at request {place}, {stands} stands: {ack}"
            );
            let is_judged = code == "AA" && ack.contains(CHANGED) && ended.results == 3;
            let is_refused = code == "AE" && ended.results == 2;
            assert!(is_judged || is_refused, "at request {place}: {ack}");
        })
        .await?;
    assert!(judged > 1, "a change falls between two requests: {judged}");
    Ok(())
}

#[tokio::test]
async fn a_correction_that_comes_too_late_each_time_is_refused_and_speaks_of_no_withdrawal()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let opened = Laboratory::open_beside(Some(Arc::clone(&queue))).await?;
    let Some((laboratory, way)) = opened else {
        return Ok(());
    };
    let next = Oru {
        control: "ORU-2",
        minute: 20,
        status: "C",
        results: &[(POTASSIUM, "4.9", "C")],
        ..OBSERVED
    };
    let ended = laboratory.sent_while((&way, At::Commit), next).await?;
    let Ended { code, ack, .. } = &ended;
    assert_eq!("AE", code, "{ack}");
    assert_eq!(vec![false, true, true], ended.written, "three times: {ack}");
    assert!(
        (ended.potassium - 4.3).abs() < 0.01,
        "the last change stands"
    );
    let why = "nothing of the message is stored";
    assert!(ack.contains(why) && !ack.contains("withdr"), "{ack}");
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let [listed] = page.failures.as_slice() else {
        return Err(format!("one entry: {:?}", page.failures).into());
    };
    assert_eq!("changed-while-stored", listed.reason_code);
    let reason = &listed.reason;
    assert!(
        reason.contains(why) && !reason.contains("withdr"),
        "{reason}"
    );
    // Sent again while nobody writes, it is judged on what stands.
    let (code, ack) = laboratory.send(next).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(CHANGED), "{ack}");
    let (_, _, report) = laboratory.report_of(OBSERVED.filler).await?;
    assert!(
        (analytes(&report)?.iter()).any(|(_, value, _)| (value - 4.9).abs() < 0.01),
        "{report}"
    );
    Ok(())
}

/// The CDR takes a correction of a result that somebody changed, and the answer is lost. The
/// sender hears of the change when it sends the message again, and once.
#[tokio::test]
async fn a_change_is_told_when_the_answer_to_the_correction_was_lost() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let opened = Laboratory::open_beside(Some(Arc::clone(&queue))).await?;
    let Some((laboratory, way)) = opened else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory.changed_to(OBSERVED.filler, 4.5).await?;
    let next = Oru {
        control: "ORU-2",
        minute: 20,
        status: "C",
        results: &[(POTASSIUM, "4.9", "C")],
        ..OBSERVED
    };
    let (code, ack) = way.losing(laboratory.send(next)).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {ack}");
    for is_told in [true, false] {
        let (code, ack) = laboratory.send(next).await?;
        assert_eq!("AA", code, "{ack}");
        assert_eq!(is_told, ack.contains(CHANGED), "{ack}");
    }
    let (version, _, report) = laboratory.report_of(OBSERVED.filler).await?;
    let results = analytes(&report)?;
    let stands = results.iter().find(|(code, ..)| code == POTASSIUM);
    let stands = stands.ok_or("the potassium")?.1;
    assert!((stands - 4.9).abs() < 0.01, "{version}: {stands}");
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let open = queue.page(&filter).await?.failures;
    let of_it = (open.iter()).filter(|one| one.reason_code == "changed-result-replaced");
    assert_eq!(1, of_it.count(), "{open:?}");
    Ok(())
}

/// The CDR takes the withdrawal, and the answer is lost. The message is done when it is sent
/// again, whether somebody changed the result before or not.
#[tokio::test]
async fn a_withdrawal_whose_answer_was_lost_is_done_when_it_comes_again()
-> Result<(), Box<dyn Error>> {
    for (is_changed, told) in [
        (false, "the record no longer shows it"),
        (true, "it stands there as entered in error"),
    ] {
        let Some((laboratory, way)) = Laboratory::open_beside(None).await? else {
            return Ok(());
        };
        laboratory.accepted(OBSERVED).await?;
        if is_changed {
            laboratory.changed_to(OBSERVED.filler, 4.5).await?;
        }
        let taken = Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[(POTASSIUM, "5.4", "W")],
            ..OBSERVED
        };
        let (code, ack) = way.losing(laboratory.send(taken)).await?;
        assert_ne!("AA", code, "nobody knows whether it is stored: {ack}");
        let (_, made, _) = laboratory.report_of(OBSERVED.filler).await?;
        let (code, ack) = laboratory.send(taken).await?;
        assert_eq!("AA", code, "{is_changed}: {ack}");
        assert!(ack.contains(told), "{is_changed}: {ack}");
        let (_, stands, report) = laboratory.report_of(OBSERVED.filler).await?;
        assert_eq!(made, stands, "it is taken back once");
        let report = report.to_string();
        assert_eq!(
            is_changed,
            report.contains("\"code_string\":\"at0022\""),
            "{report}"
        );
        for value in ["\"magnitude\":5.4", "\"magnitude\":4.5"] {
            assert!(!report.contains(value), "{value}: {report}");
        }
    }
    Ok(())
}
