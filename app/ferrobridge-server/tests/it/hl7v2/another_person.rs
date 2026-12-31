// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose number the patient index gives to somebody else.
//!
//! No specification governs what a receiver does with it: our own design. Every name, date
//! and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::failures::{EntryKind, State};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::failures::uncompared;
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{Claimed, InboxStore, Returned};
use ferrobridge_server::inbound::worker::Handler as _;
use ferrobridge_server::sources::Source;
use ferrobridge_testkit::containers;
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::correction_record::disputed::Desk;
use super::{CONTROL_ID, FIXTURES, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::inbound::apply::{FEED_PATH, Holding, TENANT, Upstreams};
use crate::inbound::store::{create, replica, sources, webhook};
use crate::support::{
    PDQ_PATH, PIX_PATH, SOURCE_DOMAIN, mount_holder, mount_holder_from, mount_holders,
    mount_matches, mount_no_search, mount_nobody_once, without_patient_search,
};

/// The patient the fixture's PID names.
const NAMED: (&str, &str) = ("Sam", "1980-01-01");

/// Somebody else.
const OTHER: (&str, &str) = ("Bo", "1951-07-23");

/// Returns the fields of the PID that the warnings of `ack` name.
fn warned(ack: &str) -> Vec<String> {
    segments(ack, "ERR")
        .iter()
        .filter(|err| err.contains("|W|") && err.contains("patient index"))
        .filter_map(|err| err.split('|').nth(2).map(str::to_owned))
        .collect()
}

/// Returns the acknowledgment code of `ack`.
pub(super) fn code(ack: &str) -> Option<&str> {
    segments(ack, "MSA").first()?.split('|').nth(1)
}

impl Running {
    /// Has the identity source say from now on that the number is of a patient named `given`,
    /// born on `birth`: the `place`-th answer of a case is before the earlier ones.
    pub(crate) async fn number_is_of(&self, holder: (&str, &str), place: u8) {
        let priority = u8::MAX.saturating_sub(place);
        mount_holder(&self.cdr, holder, priority).await;
    }
}

/// Returns the result of the fixture without the birth date of its patient.
fn without_a_birth_date() -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    let born = "|19800101|";
    assert!(text.contains(born), "the fixture's PID-7");
    Ok(text.replacen(born, "||", 1).into_bytes())
}

#[tokio::test]
async fn a_result_of_another_person_is_refused_and_nothing_is_stored() -> Result<(), Box<dyn Error>>
{
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(OTHER, 1).await;
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    let errors = segments(&ack, "ERR");
    let [error] = errors.as_slice() else {
        return Err(format!("one ERR: {ack}").into());
    };
    assert!(error.starts_with("ERR||PID^1^3|"), "{error}");
    assert!(error.contains("another person"), "{error}");
    for value in ["Bo", "1951", "Sam", "1980", "synthetic-subject-0001"] {
        assert!(!error.contains(value), "no value of a patient: {error}");
    }
    assert_eq!(0, running.contributions().await);
    assert_eq!(1, running.requests("POST", PDQ_PATH).await.len());
    let asked = running.requests("POST", PIX_PATH).await;
    assert!(asked.is_empty(), "nobody gets a pseudonym");
    running.stop().await
}

#[tokio::test]
async fn what_the_maps_made_of_a_refused_message_is_thrown_away() -> Result<(), Box<dyn Error>> {
    // The question is asked while the maps run, so they have made everything by the answer.
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(OTHER, 1).await;
    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    assert_eq!(1, running.requests("POST", PDQ_PATH).await.len());
    let received = running.cdr.received_requests().await.unwrap_or_default();
    let written: Vec<String> = received
        .iter()
        .filter(|one| match one.method.as_str() {
            "GET" => false,
            "POST" => one.url.path().starts_with("/ehr") || one.url.path() == PIX_PATH,
            _ => true,
        })
        .map(|one| format!("{} {}", one.method, one.url.path()))
        .collect();
    assert_eq!(Vec::<String>::new(), written);
    // The same message is stored whole once the index names its patient.
    running.number_is_of(NAMED, 2).await;
    let taken = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&taken), "{taken}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn who_got_the_number_while_the_maps_ran_is_asked_again() -> Result<(), Box<dyn Error>> {
    // The first question is answered with nobody, and every later one names who was registered
    // since: the first is sent while the maps run, so its answer is older than what they made.
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(OTHER, 1).await;
    mount_nobody_once(&running.cdr).await;
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert!(ack.contains("another person"), "{ack}");
    assert_eq!(0, running.contributions().await);
    assert_eq!(2, running.requests("POST", PDQ_PATH).await.len());
    running.stop().await
}

#[tokio::test]
async fn a_message_the_maps_refuse_is_told_that_and_not_what_the_index_says()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(OTHER, 1).await;
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains("|P|2."), "the fixture's MSH-11");
    let ack = running
        .send(text.replacen("|P|2.", "|T|2.", 1).as_bytes())
        .await?;
    assert_ne!(Some("AA"), code(&ack), "{ack}");
    assert!(!ack.contains("another person"), "{ack}");
    assert_eq!(0, running.requests("POST", PDQ_PATH).await.len());
    running.stop().await
}

#[tokio::test]
async fn a_number_of_two_active_patients_is_nobodys() -> Result<(), Box<dyn Error>> {
    // Around the day a number is handed on, an index can name the one who had it and the one who
    // has it now, and nothing says whose the pseudonym is.
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(NAMED, true), (OTHER, true)], 1).await;
    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_result_that_can_be_of_either_of_two_active_patients_is_stored_for_neither()
-> Result<(), Box<dyn Error>> {
    // It agrees with the first of the two, and with the second in the birth date, in the given name
    // or in all that the index states of them. The pseudonym can be that of the second.
    for second in [
        (OTHER.0, NAMED.1),
        (NAMED.0, OTHER.1),
        ("", ""),
        (OTHER.0, ""),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        mount_holders(&running.cdr, &[(NAMED, true), (second, true)], 1).await;
        let refused = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(Some("AE"), code(&refused), "{second:?}: {refused}");
        assert!(refused.contains("PID^1^3"), "{refused}");
        assert!(refused.contains("two patients"), "{refused}");
        assert_eq!(0, running.contributions().await, "{second:?}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_one_patient_who_stands_twice_under_a_number_is_stored()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let merged = (OTHER, false);
    mount_holders(&running.cdr, &[(NAMED, true), (NAMED, true), merged], 1).await;
    let taken = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&taken), "{taken}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_result_without_a_birth_date_is_stored_for_neither_of_two_active_patients()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(NAMED, true), (OTHER, true)], 1).await;
    let ack = running.send(&without_a_birth_date()?).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert!(ack.contains("two patients"), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

/// Returns the result of the fixture with `patient` as PID-5 to PID-8.
fn of_patient(patient: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    let named = "Synthetic^Sam^^^^^L||19800101|M";
    assert!(text.contains(named), "the fixture's PID-5 to PID-8");
    Ok(text.replacen(named, patient, 1).into_bytes())
}

#[tokio::test]
async fn a_result_that_does_not_state_what_tells_two_active_patients_apart_is_stored_for_neither()
-> Result<(), Box<dyn Error>> {
    // The result agrees with both, and the two differ in what it leaves out, or in no more than an
    // initial and a birth year say.
    let whole = "Synthetic^Sam^^^^^L||19800101|M";
    for (second, stated) in [
        ((NAMED.0, OTHER.1), "Synthetic^Sam^^^^^L|||M"),
        ((OTHER.0, NAMED.1), "Synthetic|||M"),
        ((OTHER.0, NAMED.1), "Synthetic||19800101|M"),
        (("S", NAMED.1), whole),
        ((NAMED.0, "1980"), whole),
        ((NAMED.0, ""), whole),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        mount_holders(&running.cdr, &[(NAMED, true), (second, true)], 1).await;
        let ack = running.send(&of_patient(stated)?).await?;
        let told = format!("{second:?} and {stated}: {ack}");
        assert_eq!(Some("AE"), code(&ack), "{told}");
        assert!(ack.contains("two patients"), "{told}");
        assert_eq!(0, running.contributions().await, "{told}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_sex_is_stored_for_neither_of_two_who_differ_in_it()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let twins = ["female", "male"].map(|sex| {
        json!({
            "resourceType": "Patient",
            "id": sex,
            "active": true,
            "identifier": [{"system": SOURCE_DOMAIN, "value": NUMBER.1}],
            "name": [{"family": "Synthetic", "given": [NAMED.0]}],
            "gender": sex,
            "birthDate": NAMED.1
        })
    });
    mount_matches(&running.cdr, &twins, (1, Duration::ZERO)).await;
    let ack = running
        .send(&of_patient("Synthetic^Sam^^^^^L||19800101|")?)
        .await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert!(ack.contains("two patients"), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_result_that_states_less_is_stored_for_one_patient_who_stands_twice()
-> Result<(), Box<dyn Error>> {
    for stated in ["Synthetic^Sam^^^^^L|||M", "Synthetic||19800101|M"] {
        let running = Running::start(true, Duration::ZERO).await?;
        mount_holders(&running.cdr, &[(NAMED, true), (NAMED, true)], 1).await;
        let ack = running.send(&of_patient(stated)?).await?;
        assert_eq!(Some("AA"), code(&ack), "{stated}: {ack}");
        assert_eq!(1, running.contributions().await, "{stated}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_birth_date_is_stored_when_the_index_has_no_such_question()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_no_search(&running.cdr, (404, None), 1).await;
    let ack = running.send(&without_a_birth_date()?).await?;
    assert_eq!(Some("AA"), code(&ack), "{ack}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

/// The number of the fixture's patient, with its domain.
const NUMBER: (&str, &str) = (SOURCE_DOMAIN, "synthetic-subject-0001");

#[tokio::test]
async fn a_result_from_before_the_number_was_theirs_is_stored_only_for_the_same_patient()
-> Result<(), Box<dyn Error>> {
    // The fixture's result was taken on a day before 2027.
    let named = oru_r01(CONTROL_ID);
    let unnamed = without_a_birth_date()?;
    for (holder, first, message, expected) in [
        (NAMED, "2027-01-01", &named, "AA"),
        ((OTHER.0, NAMED.1), "2027-01-01", &named, "AE"),
        ((NAMED.0, OTHER.1), "2027-01-01", &named, "AE"),
        ((OTHER.0, NAMED.1), "2020-01-01", &named, "AA"),
        (OTHER, "2027-01-01", &unnamed, "AE"),
        (OTHER, "2020-01-01", &unnamed, "AA"),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        mount_holder_from(&running.cdr, holder, (NUMBER, first), 1).await;
        let ack = running.send(message).await?;
        let told = format!("{holder:?} from {first}: {ack}");
        assert_eq!(Some(expected), code(&ack), "{told}");
        if expected == "AE" {
            assert!(ack.contains("before the first day"), "{told}");
        }
        let stored = usize::from(expected == "AA");
        assert_eq!(stored, running.contributions().await, "{told}");
        running.stop().await?;
    }
    Ok(())
}

/// The day a number passes is written in one zone and the result in another. No clock is read: every
/// moment is stated.
#[tokio::test]
async fn a_result_around_the_first_day_of_a_number_is_compared_whatever_the_zone()
-> Result<(), Box<dyn Error>> {
    let unnamed = String::from_utf8(without_a_birth_date()?)?;
    for (first, taken, expected) in [
        // 20:00 on 31 December in New York.
        ("2026-01-01", "20260101010000+0000", "AE"),
        ("2026-01-01", "20260101130000+0000", "AA"),
        // An index in Amsterdam that writes the start of 1 January.
        ("2025-12-31T23:00:00Z", "20251231235000+0100", "AE"),
        ("2025-12-31T23:00:00Z", "20260101001000+0100", "AA"),
        ("2026-01-01", "20251231235000+0100", "AE"),
        ("2026-01-01", "20260101001000+0100", "AA"),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        mount_holder_from(&running.cdr, OTHER, (NUMBER, first), 1).await;
        let sent = unnamed
            .replace("20260925120000+0200", taken)
            .replace("20260925130000+0200", taken);
        assert!(sent.contains(taken), "the fixture's times");
        let ack = running.send(sent.as_bytes()).await?;
        let told = format!("taken at {taken}, theirs from {first}: {ack}");
        assert_eq!(Some(expected), code(&ack), "{told}");
        let stored = usize::from(expected == "AA");
        assert_eq!(stored, running.contributions().await, "{told}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_merged_patient_is_still_who_they_were() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(OTHER, true), (NAMED, false)], 1).await;
    let taken = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&taken), "{taken}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_merged_patient_of_whom_nothing_is_stated_vouches_for_nobody()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(OTHER, true), (("", ""), false)], 1).await;
    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn one_difference_is_stored_and_told_at_its_field() -> Result<(), Box<dyn Error>> {
    for (holder, fields) in [
        (NAMED, &[][..]),
        (("Bo", NAMED.1), &["PID^1^5"][..]),
        ((NAMED.0, OTHER.1), &["PID^1^7"][..]),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        running.number_is_of(holder, 1).await;
        let ack = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(Some("AA"), code(&ack), "{ack}");
        assert_eq!(fields, warned(&ack), "{ack}");
        assert_eq!(1, running.contributions().await);
        let asked = running.requests("POST", PDQ_PATH).await.len();
        assert_eq!(1, asked, "one question for one message");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_message_that_does_not_name_its_patient_is_no_other_person() -> Result<(), Box<dyn Error>>
{
    // Whether the number has one patient is asked all the same.
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(OTHER, 1).await;
    let ack = running.send(&without_a_birth_date()?).await?;
    assert_eq!(Some("AA"), code(&ack), "{ack}");
    assert_eq!(1, running.requests("POST", PDQ_PATH).await.len());
    running.stop().await
}

#[tokio::test]
async fn nothing_is_stored_when_the_index_does_not_say_who_has_the_number()
-> Result<(), Box<dyn Error>> {
    // A right that is missing is refused, one that may answer later is asked again, and an answer
    // that the index knows no such question is no word that it can be left out.
    for status in [401, 403, 404, 405, 501, 503] {
        let running = Running::start(true, Duration::ZERO).await?;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PDQ_PATH))
            .respond_with(ResponseTemplate::new(status))
            .with_priority(1)
            .mount(&running.cdr)
            .await;
        let ack = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(Some("AR"), code(&ack), "{status}: {ack}");
        assert_eq!(0, running.contributions().await, "{status}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_number_of_a_domain_the_index_does_not_know_is_told_as_that() -> Result<(), Box<dyn Error>>
{
    // PDQm 3.2.0 §2:3.78.4.1.3 Case 4, and PIXm 3.1.0 §2:3.83.4.2.2.3.
    let said = |code: &str| {
        json!({"resourceType": "OperationOutcome", "issue": [{"severity": "error", "code": code}]})
            .to_string()
    };
    let running = Running::start(true, Duration::ZERO).await?;
    for (path, status, code) in [
        (PDQ_PATH, 404, "not-found"),
        (PIX_PATH, 400, "code-invalid"),
    ] {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(path))
            .respond_with(
                ResponseTemplate::new(status).set_body_raw(said(code), "application/fhir+json"),
            )
            .with_priority(1)
            .mount(&running.cdr)
            .await;
    }
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&ack), "a repeat changes nothing: {ack}");
    assert!(ack.contains("domain"), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn an_index_said_to_have_no_patient_search_is_compared_only_where_it_answers()
-> Result<(), Box<dyn Error>> {
    // No specification governs this: our own design. The configuration says it, never an answer.
    let first = Running::start(true, Duration::ZERO).await?;
    let settings = without_patient_search(first.facade.settings().clone());
    let lane = face_settings(true);
    let wiring = (lane.listeners.clone(), lane.routes()?, None, None);
    let facade = (settings, Path::new(FIXTURES));
    let silent = first.replica_of(facade, wiring).await?;
    let answers = [
        ((404, None), "AA"),
        // A server that lacks the resource can answer as for an unknown domain.
        ((404, Some("not-found")), "AA"),
        ((405, None), "AA"),
        ((501, None), "AA"),
        ((401, None), "AR"),
        ((403, None), "AR"),
        ((500, None), "AR"),
        ((503, None), "AR"),
    ];
    let mut stored = 0;
    for (place, (answer, expected)) in (1..).zip(answers) {
        mount_no_search(&first.cdr, answer, place).await;
        // Each message is about an order of its own, so that each is stored by itself.
        let sent = String::from_utf8(oru_r01(&format!("MSG-{place}")))?;
        let sent = sent
            .replace("PLC-1", &format!("PLC-{place}"))
            .replace("FIL-1", &format!("FIL-{place}"));
        let ack = silent.send(sent.as_bytes()).await?;
        assert_eq!(Some(expected), code(&ack), "{answer:?}: {ack}");
        stored += usize::from(expected == "AA");
        assert_eq!(stored, first.contributions().await, "{answer:?}");
    }
    first.number_is_of(OTHER, 20).await;
    let ack = silent.send(&oru_r01("MSG-ANSWERED")).await?;
    assert_eq!(Some("AE"), code(&ack), "an index that does answer: {ack}");
    silent.stop().await?;
    first.stop().await
}

#[tokio::test]
async fn one_entry_stands_in_the_queue_while_nobody_is_compared() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    for _start in 0..2 {
        uncompared::keep(&queue, false).await?;
        let listed = open(&queue, uncompared::UNCOMPARED).await?;
        assert_eq!(1, listed.len(), "one entry, however often it starts");
    }
    uncompared::keep(&queue, true).await?;
    let closed = open(&queue, uncompared::UNCOMPARED).await?.len();
    assert_eq!(0, closed, "it closes at a start without the setting");
    Ok(())
}

#[tokio::test]
async fn a_message_sent_again_is_answered_as_the_first_time_whoever_has_the_number_now()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.number_is_of(NAMED, 1).await;
    let first = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&first), "{first}");
    for (place, holder) in [(2, OTHER), (3, ("Bo", NAMED.1))] {
        running.number_is_of(holder, place).await;
        let again = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(Some("AA"), code(&again), "{again}");
        assert!(warned(&again).is_empty(), "{again}");
        assert_eq!(1, running.contributions().await, "it is stored once");
    }
    running.number_is_of(OTHER, 4).await;
    let next = running.send(&oru_r01("MSG-NEXT")).await?;
    assert_eq!(Some("AE"), code(&next), "another message: {next}");
    running.stop().await
}

/// Returns the numbers of the open entries of `queue` with the reason code `code`.
pub(super) async fn open(queue: &Queue, code: &str) -> Result<Vec<u64>, Box<dyn Error>> {
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let open = page.failures.iter().filter(|one| {
        one.reason_code == code && !matches!(one.state, State::Resolved | State::Dismissed)
    });
    Ok(open.map(|one| one.id).collect())
}

/// The reason code of a message about another person.
const ANOTHER: &str = "number-of-another-person";

#[tokio::test]
async fn a_message_said_to_be_of_the_same_patient_is_taken_when_it_comes_again()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running.number_is_of(OTHER, 1).await;
    let desk = Desk::open(&queue).await;
    let same = async |ids: &[u64]| -> Result<Value, Box<dyn Error>> {
        let body = json!({"ids": ids, "reason": "the registry corrected both"});
        let path = "/operator/failures/same-patient";
        let (status, answer) = desk.post(&running.facade, path, &body).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        Ok(answer["outcomes"][0]["outcome"].clone())
    };

    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&refused), "{refused}");
    let listed = open(&queue, ANOTHER).await?;
    assert_eq!(1, listed.len(), "it waits for a person");
    assert_eq!(json!("sender-resends"), same(&listed).await?);

    // A third person under the number is another question.
    let third = String::from_utf8(oru_r01("MSG-THIRD"))?.replacen("|19800101|", "|19700303|", 1);
    let third = running.send(third.as_bytes()).await?;
    assert_eq!(Some("AE"), code(&third), "{third}");
    assert_eq!(0, running.contributions().await);

    // Another message about the two: with another MSH-10, another order and another value.
    let anew = String::from_utf8(oru_r01("MSG-ANEW"))?.replacen("|5.4|", "|5.5|", 1);
    let anew = anew.replace("PLC-1", "PLC-2").replace("FIL-1", "FIL-2");
    let taken = running.send(anew.as_bytes()).await?;
    assert_eq!(Some("AA"), code(&taken), "{taken}");
    assert_eq!(1, running.contributions().await);
    // Nobody can tell whether that was the refused one, so the refused one still waits.
    assert!(
        open(&queue, ANOTHER).await?.contains(&listed[0]),
        "the refused one is open"
    );
    let next = running.send(&oru_r01("MSG-NEXT")).await?;
    assert_eq!(Some("AE"), code(&next), "it holds for one other: {next}");
    assert_eq!(1, running.contributions().await);

    let itself = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&itself), "it holds for itself: {itself}");
    assert_eq!(2, running.contributions().await);
    let one = queue.one(listed[0]).await?.ok_or("the entry")?;
    assert_eq!(State::Resolved, one.summary.state);
    let noted = one
        .history
        .iter()
        .filter(|entry| entry.kind == EntryKind::Noted);
    assert_eq!(1, noted.count(), "the other message is told");
    let said: Vec<_> = one
        .history
        .iter()
        .filter(|entry| entry.kind == EntryKind::SamePatient)
        .collect();
    let [said] = said.as_slice() else {
        return Err("one decision".into());
    };
    assert!(said.by.is_some(), "who said it");
    assert_eq!(Some("the registry corrected both"), said.detail.as_deref());
    assert_eq!(json!("closed"), same(&listed).await?);

    let next = running.send(&oru_r01("MSG-LAST")).await?;
    assert_eq!(Some("AE"), code(&next), "it is used up: {next}");

    // What is open for another reason asks nothing about a patient.
    let again = String::from_utf8(oru_r01(CONTROL_ID))?.replacen("|5.4|", "|9.1|", 1);
    running.number_is_of(NAMED, 2).await;
    running.send(again.as_bytes()).await?;
    let numbered = open(&queue, "message-number-reused").await?;
    assert_eq!(1, numbered.len());
    assert_eq!(json!("needs-decision"), same(&numbered).await?);
    running.stop().await
}

/// Whether an event about `entity` is taken, or the reason it is held for.
async fn applied(
    upstreams: &Upstreams,
    (inbox, source, item): (&InboxStore, &Source, &Claimed),
) -> Result<(), String> {
    let handler = upstreams.handler(Arc::new(Holding));
    let handler = handler.with_inbox(Some(inbox.clone()));
    let applied = handler.apply(source, item).await;
    applied
        .map(|_came| ())
        .map_err(|failed| failed.reason.into_owned())
}

#[tokio::test]
async fn a_registration_of_another_person_replaces_nobody_until_a_person_said_so()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let sources = sources(&store, secrets.path())?;
    let source = create(&sources, &webhook("admission", &[TENANT], 4)).await?;
    let (inbox, queue) = (
        InboxStore::new(store.pool().clone()),
        Arc::new(Queue::new(store.pool().clone())),
    );
    let upstreams = Upstreams::start().await;
    mount_holder(&upstreams.cdr, OTHER, 9).await;
    let registration = |number: u8| Event {
        change: Change::Upsert,
        tenant: Some(TENANT.to_owned()),
        entity: String::from("local-0001"),
        dedupe_key: DedupeKey::of(vec![Value::from(number)]),
        stamp: None,
    };
    let worker = uuid::Uuid::from_u128(7);
    let claimed = async || -> Result<Claimed, Box<dyn Error>> {
        let claimed = inbox.claim(worker, Duration::from_secs(60), 1).await?.items;
        Ok(claimed.into_iter().next().ok_or("one item waits")?)
    };
    let running = Running::start(true, Duration::ZERO).await?;
    let desk = Desk::open(&queue).await;
    let say_same = async || -> Result<(), Box<dyn Error>> {
        let body = json!({"ids": open(&queue, ANOTHER).await?, "reason": "one patient"});
        let path = "/operator/failures/same-patient";
        let (status, answer) = desk.post(&running.facade, path, &body).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        assert_eq!(json!("done"), answer["outcomes"][0]["outcome"], "{answer}");
        Ok(())
    };

    inbox.accept(source.id, TENANT, &registration(1)).await?;
    let item = claimed().await?;
    let held = applied(&upstreams, (&inbox, &source, &item)).await;
    assert_eq!(Err(String::from(ANOTHER)), held);
    assert_eq!(
        0,
        upstreams.count("PUT", FEED_PATH).await,
        "nobody is replaced"
    );
    assert_eq!(0, upstreams.count("POST", "/ehr").await);
    let parked = Returned::Park(ANOTHER.into());
    inbox.give_back(&item, worker, parked).await?;
    say_same().await?;

    // The next event about the number can be about a third person.
    inbox.accept(source.id, TENANT, &registration(2)).await?;
    let item = claimed().await?;
    let held = applied(&upstreams, (&inbox, &source, &item)).await;
    assert_eq!(Err(String::from(ANOTHER)), held);
    let parked = Returned::Park(ANOTHER.into());
    inbox.give_back(&item, worker, parked).await?;

    say_same().await?;
    let item = claimed().await?;
    applied(&upstreams, (&inbox, &source, &item)).await?;
    assert_eq!(1, upstreams.count("PUT", FEED_PATH).await);
    running.stop().await
}
