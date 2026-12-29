// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report says that a value is in dispute while another result of it waits for a person
//! (#3564), and stops saying so when the laboratory or a person settles it (#3565).
//!
//! No specification says what a receiver does with a result in dispute: our own design.

use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferrobridge_operator_api::failures::State;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::check::Report;
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::correction::signed::{self, Unaligned};
use ferrobridge_server::operator::Operator;
use ferrobridge_server::operator::overview::Sources;
use ferrobridge_server::operator::snapshot::Snapshot;
use ferrobridge_server::state::AppState;
use ferrohealth_health::registry::Registry;
use http::{Request, StatusCode, header};
use jsonwebtoken::Algorithm;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::super::segments;
use super::devices::BOTH;
use super::partly::{FINAL, ORGANISM, culture, of};
use super::pending::{listed_as, listing};
use super::{CHLORIDE, CdrConfig, Laboratory, MAPPING, Oru, PANEL, POTASSIUM, SODIUM, analyte};
use crate::facade::auth::{Issuer, SigningKey, authority, bearing, ec_key, mint};

/// What a report says of a test in dispute.
const SIGN: &str = "FerroBRIDGE: the laboratory sent something else about ";

/// What stands before each dispute.
const STANDS: [(&str, &str, &str); 2] = [(POTASSIUM, "5.4", "F"), (SODIUM, "140", "F")];

impl Laboratory {
    /// Sends the message `control` of `minute` with `results`, which is answered `AA`.
    pub(super) async fn takes(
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
    pub(super) async fn shows(&self) -> Result<(String, usize), Box<dyn Error>> {
        let text = self.compositions().await?.concat();
        Ok((self.lines().await?.0, text.matches(SIGN).count()))
    }

    /// Returns another replica over the same identity map, which reaches the CDR at `url`.
    pub(super) async fn replica(&self, url: &str) -> Result<Facade, Box<dyn Error>> {
        self.replica_of(std::path::Path::new(MAPPING), url).await
    }

    /// Returns what [`Laboratory::replica`] returns, with the mappings of the directory `mapping`.
    pub(super) async fn replica_of(
        &self,
        mapping: &std::path::Path,
        url: &str,
    ) -> Result<Facade, Box<dyn Error>> {
        let client = CdrClient::new(&CdrConfig::new(self.cdr.base_url().parse()?))?;
        let set = programs::read_set(mapping)?;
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

/// The entries that are still open.
pub(super) fn unsettled() -> Filter {
    Filter {
        states: vec![State::NeedsDecision],
        limit: 50,
        ..Filter::default()
    }
}

/// Returns what `queue` knows each entry by that is still open, in order.
pub(super) async fn open(queue: &Queue) -> Result<Vec<String>, Box<dyn Error>> {
    let ids: Vec<u64> = (queue.page(&unsettled()).await?.failures.iter())
        .map(|one| one.id)
        .collect();
    let mut keys: Vec<String> = (queue.targets(&ids).await?.into_iter())
        .map(|target| target.record_key)
        .collect();
    keys.sort();
    Ok(keys)
}

/// The message with which a laboratory settles a dispute by `results`, which calls its report
/// corrected as well (OBR-25 `C`).
const fn settling<'a>(results: &'a [(&'a str, &'a str, &'a str)]) -> Oru<'a> {
    Oru {
        control: "ORU-3",
        minute: 30,
        status: "C",
        results,
        ..PANEL
    }
}

/// The report as it is without a dispute.
pub(super) fn settled() -> (String, usize) {
    (String::from("Final"), 0)
}

/// The report with `tests` in dispute.
pub(super) fn disputed(tests: usize) -> (String, usize) {
    (String::from("Partial"), tests)
}

#[tokio::test]
async fn a_refused_result_shows_in_its_report_when_it_disputes_the_value()
-> Result<(), Box<dyn Error>> {
    for (name, value, status, minute) in [
        ("another value", "4.5", "F", 20),
        ("no result", "", "X", 20),
        ("a deleted value", "\"\"", "F", 20),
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
        let sentence = format!("{SIGN}Synthetic {POTASSIUM}, and it was not stored.");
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
            .accepted(settling(&[(POTASSIUM, value, status)]))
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
    let sentence =
        format!("{SIGN}Organism and the results that belong to it, and it was not stored.");
    assert!(text.contains(&sentence), "the sentence names both");
    Ok(())
}

/// What the sender of a message that is refused whole is told once the report says so.
const MARKED: &str = "The report in the record is marked";

impl Laboratory {
    /// Sends `message`, which is answered `AE`, and returns whether its sender is told that the
    /// report is marked.
    pub(super) async fn refuses(&self, message: &str) -> Result<bool, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{ack}");
        Ok(ack.contains(MARKED))
    }
}

#[tokio::test]
async fn a_message_refused_whole_shows_in_the_report_it_disputes() -> Result<(), Box<dyn Error>> {
    for (name, value, status, minute, settles) in [
        ("another value", "4.5", "F", 20, true),
        ("no result", "", "X", 20, true),
        ("a deleted value", "\"\"", "F", 20, false),
        ("an older correction", "4.5", "C", 5, false),
        ("an older withdrawal", "5.4", "D", 5, false),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory.takes(("ORU-1", 10), &STANDS).await?;
        let (_, stands) = laboratory.report().await?;
        let alone = of("ORU-2", minute, &[(POTASSIUM, value, status)], "");
        assert!(laboratory.refuses(&alone).await?, "{name}: it is told");
        assert_eq!(disputed(1), laboratory.shows().await?, "{name}");
        assert_eq!(stands, laboratory.report().await?.1, "{name}: as it was");
        let entries = open(&queue).await?;
        let [entry] = entries.as_slice() else {
            return Err(format!("{name}: one entry: {entries:?}").into());
        };
        let page = queue
            .page(&Filter {
                limit: 50,
                ..Filter::default()
            })
            .await?;
        assert_eq!(1, page.total, "{name}: the result and not the message");

        // The same message once more: one sign, one version, one entry.
        let before = laboratory.report_versions().await?;
        assert!(laboratory.refuses(&alone).await?, "{name}: told again");
        assert_eq!(before, laboratory.report_versions().await?, "{name}");
        assert_eq!(entries, open(&queue).await?, "{name}");

        if settles {
            laboratory
                .accepted(settling(&[(POTASSIUM, "4.5", "C")]))
                .await?;
            let shown = laboratory.shows().await?;
            assert_eq!(("Corrected", 0), (shown.0.as_str(), shown.1), "{name}");
            assert_eq!(0, open(&queue).await?.len(), "{name}: it is closed");
        } else {
            signed::close(&laboratory.facade, entry).await?;
            assert_eq!(settled(), laboratory.shows().await?, "{name}");
        }
    }
    Ok(())
}

/// The first fault of the message is a potassium without a status, and its sodium says something
/// else than the one that stands (#3611).
#[tokio::test]
async fn a_dispute_beside_an_unreadable_result_shows_as_well() -> Result<(), Box<dyn Error>> {
    let sodium = [(SODIUM, "128", "F")];
    for next in [
        [(POTASSIUM, "5.4", ""), (SODIUM, "130", "F")],
        [(SODIUM, "130", "F"), (POTASSIUM, "5.4", "")],
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory.takes(("ORU-1", 10), &sodium).await?;
        let both = of("ORU-2", 20, &next, "");
        let ack = laboratory.serving.send(both.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{ack}");
        // The header has a time and a number of its own, which can hold the digits of a value.
        let errors = segments(&ack, "ERR").join("\n");
        for (place, (test, value, _)) in (1..).zip(next) {
            assert!(ack.contains(&format!("OBX^{place}^")), "{test}: {ack}");
            assert!(!errors.contains(value), "no value: {ack}");
        }
        assert!(ack.contains(MARKED), "{ack}");
        assert_eq!(disputed(1), laboratory.shows().await?);
        let page = Filter {
            limit: 50,
            ..Filter::default()
        };
        let page = queue.page(&page).await?;
        assert_eq!(2, page.total, "the two results and not the message");

        // The same message once more: one sign, one version.
        let before = laboratory.report_versions().await?;
        assert!(laboratory.refuses(&both).await?, "it is told again");
        assert_eq!(before, laboratory.report_versions().await?);
        assert_eq!(2, open(&queue).await?.len());

        let settles = [(POTASSIUM, "5.4", "F"), (SODIUM, "130", "C")];
        laboratory.accepted(settling(&settles)).await?;
        assert_eq!(0, laboratory.shows().await?.1, "nothing is in dispute");
        let left = open(&queue).await?;
        assert_eq!(1, left.len(), "the dispute is over: {left:?}");
        let page = Filter {
            states: vec![State::NeedsDecision],
            limit: 50,
            ..Filter::default()
        };
        let page = queue.page(&page).await?;
        let codes = page.failures.iter().map(|one| one.reason_code.as_str());
        // Nothing of the refused message stands, so a person closes the unreadable one.
        assert_eq!(vec!["result-status-missing"], codes.collect::<Vec<_>>());
    }
    Ok(())
}

#[tokio::test]
async fn a_message_refused_for_another_reason_marks_no_report() -> Result<(), Box<dyn Error>> {
    let potassium = |status| of("ORU-2", 20, &[(POTASSIUM, "4.5", status)], "");
    for (name, message) in [
        ("no status", potassium("")),
        ("no number", potassium("C").replace("|FILLED-1|", "||")),
        (
            "another patient",
            potassium("C").replace("synthetic-subject-0001", "synthetic-subject-0002"),
        ),
    ] {
        let Some((laboratory, _queue, _state)) = listing().await? else {
            return Ok(());
        };
        laboratory.takes(("ORU-1", 10), &STANDS).await?;
        let before = laboratory.report_versions().await?;
        assert!(!laboratory.refuses(&message).await?, "{name}");
        assert_eq!(before, laboratory.report_versions().await?, "{name}");
        assert_eq!(settled(), laboratory.shows().await?, "{name}");
    }

    // Two devices have a value, and nothing says which of them it is about.
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let devices = [("5.4", "F", "DEV-1"), ("5.6", "F", "DEV-2")];
    let (code, ack) = laboratory.send_by(BOTH, &devices).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!laboratory.refuses(&potassium("F")).await?);
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_message_refused_for_a_comment_alone_is_for_the_queue() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let range = |control, minute, range: &str| {
        let results = [(POTASSIUM, "5.4", "F")];
        of(control, minute, &results, "").replacen("|mmol/L||", &format!("|mmol/L|{range}|"), 1)
    };
    let first = range("ORU-1", 10, "3.5-5.0");
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!laboratory.refuses(&range("ORU-2", 20, "3.0-6.0")).await?);
    assert_eq!(1, open(&queue).await?.len());
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_does_not_answer_changes_no_refusal() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let alone = of("ORU-2", 20, &[(POTASSIUM, "4.5", "F")], "");
    // RFC 6761 §6.4: nothing answers under `.invalid`.
    let deaf = Arc::new(laboratory.replica("http://cdr.invalid/").await?);
    let (serving, _source) = Laboratory::serve(deaf, Some(Arc::clone(&queue))).await?;
    let ack = serving.send(alone.as_bytes()).await?;
    assert!(ack.contains("MSA|AE|"), "{ack}");
    assert!(ack.contains("the old value still stands"), "{ack}");
    assert!(!ack.contains(MARKED), "nobody says what is not so: {ack}");
    assert_eq!(settled(), laboratory.shows().await?);
    assert_eq!(1, open(&queue).await?.len(), "the entry is there");

    assert!(laboratory.refuses(&alone).await?, "a repeat marks it");
    assert_eq!(disputed(1), laboratory.shows().await?);
    Ok(())
}

/// The failures routes of the operator API over a queue and a facade.
pub(in crate::hl7v2) struct Desk {
    /// The authorization server.
    issuer: Issuer,
    /// Its key.
    key: SigningKey,
    /// The queue.
    queue: Arc<Queue>,
}

impl Desk {
    /// Opens one over `queue`.
    pub(in crate::hl7v2) async fn open(queue: &Arc<Queue>) -> Self {
        let key = ec_key("k1", Algorithm::ES256);
        let issuer = Issuer::start(&[&key]).await;
        Self {
            issuer,
            key,
            queue: Arc::clone(queue),
        }
    }

    /// Dismisses the one open entry on a bridge that stores through `facade`, and returns what
    /// became of it.
    pub(in crate::hl7v2) async fn dismiss(
        &self,
        facade: &Arc<Facade>,
    ) -> Result<Value, Box<dyn Error>> {
        let filter = Filter {
            states: vec![State::NeedsDecision],
            limit: 50,
            ..Filter::default()
        };
        let page = self.queue.page(&filter).await?;
        let id = page.failures.first().ok_or("an open entry")?.id;
        let body = json!({"ids": [id], "reason": "the laboratory says that the value holds"});
        let (status, body) = self
            .post(facade, "/operator/failures/dismiss", &body)
            .await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        Ok(body["outcomes"][0]["outcome"].clone())
    }

    /// Posts `body` to `path` of a bridge that stores through `facade`, and returns the answer.
    pub(in crate::hl7v2) async fn post(
        &self,
        facade: &Arc<Facade>,
        path: &str,
        body: &Value,
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let smart = authority(self.issuer.settings()).await;
        let running = Snapshot::new(Report::default(), std::collections::BTreeMap::new());
        let operator = Arc::new(Operator::new(Vec::new(), running));
        let state = AppState::with_health(Registry::default());
        let sources = Sources {
            operator,
            health: state.health().clone(),
            lifecycle: state.lifecycle().clone(),
            traffic: Arc::clone(state.traffic()),
            change_feed: None,
            etl_history: None,
        };
        let settling = (
            Some(Arc::clone(&self.queue)),
            None,
            Some(Arc::clone(facade)),
        );
        let app: Router = ferrobridge_server::operator::routes(
            sources,
            &smart,
            None,
            None,
            settling,
            state.connections(),
        );
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))?;
        let token = mint(&self.key, &self.issuer.claims("__ferrobridge.operator"));
        let answered = app.oneshot(bearing(request, &token)).await?;
        let status = answered.status();
        let body = axum::body::to_bytes(answered.into_body(), 64 * 1024).await?;
        // A body that does not read is refused in plain text.
        let text = String::from_utf8_lossy(&body);
        Ok((status, serde_json::from_slice(&body).unwrap_or(json!(text))))
    }
}

#[tokio::test]
async fn a_person_dismisses_a_dispute_once_the_report_no_longer_shows_it()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let alone = of("ORU-2", 20, &[(POTASSIUM, "4.5", "F")], "");
    assert!(laboratory.refuses(&alone).await?);
    let desk = Desk::open(&queue).await;

    let deaf = Arc::new(laboratory.replica("http://cdr.invalid/").await?);
    assert_eq!(json!("report-not-reached"), desk.dismiss(&deaf).await?);
    assert_eq!(1, open(&queue).await?.len(), "it stays open");
    assert_eq!(disputed(1), laboratory.shows().await?);

    assert_eq!(json!("done"), desk.dismiss(&laboratory.facade).await?);
    assert_eq!(0, open(&queue).await?.len());
    assert_eq!(settled(), laboratory.shows().await?);

    // What a person closed is not opened by the same message.
    assert!(!laboratory.refuses(&alone).await?);
    assert_eq!(0, open(&queue).await?.len());
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_report_changed_by_hand_is_not_touched() -> Result<(), Box<dyn Error>> {
    // The report is changed before the dispute, or while it shows it.
    for is_before in [true, false] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let desk = Desk::open(&queue).await;
        laboratory.takes(("ORU-1", 10), &STANDS).await?;
        let alone = of("ORU-2", 20, &[(POTASSIUM, "4.5", "F")], "");
        if is_before {
            laboratory.written_by_hand("532").await?;
            let before = laboratory.report_versions().await?;
            assert!(!laboratory.refuses(&alone).await?, "it is not marked");
            assert_eq!(before, laboratory.report_versions().await?);
            assert_eq!(settled(), laboratory.shows().await?);
            // It shows no dispute, so nothing keeps a person from closing the entry.
            assert_eq!(json!("done"), desk.dismiss(&laboratory.facade).await?);
        } else {
            assert!(laboratory.refuses(&alone).await?);
            laboratory.written_by_hand("532").await?;
            let before = laboratory.report_versions().await?;
            let answered = desk.dismiss(&laboratory.facade).await?;
            assert_eq!(json!("report-changed"), answered);
            assert_eq!(1, open(&queue).await?.len(), "it stays open");
            assert_eq!(disputed(1), laboratory.shows().await?);
            assert_eq!(before, laboratory.report_versions().await?);
        }
    }
    Ok(())
}
