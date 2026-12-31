// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient index that states that it decides itself whose a number is: the bridge sends it the
//! registration of another person and asks nobody, and holds what came for the second person until
//! a data steward answered. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::{Asked, Store as _};
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::retry::Decision;
use http::StatusCode;
use ihe_iti::pixm::identifier::SourceIdentifier;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::another_person::code;
use super::backlog::Backlog;
use super::correction_record::disputed::Desk;
use super::doubt::{BRAM, CORRECTED, HOLDER, waits};
use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::inbound::apply::{FEED_PATH, LOCAL};
use crate::support::mount_holder;

/// The reason code of what the index keeps.
pub(super) const WAITS: &str = "waits-for-the-patient-index";

/// The reason code of a message that is held meanwhile.
const HELD: &str = "number-decided-in-the-patient-index";

/// What an index answers who asks whether it writes one person over another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Says {
    /// That it never does.
    Never,
    /// Nothing, as an older index.
    Nothing,
    /// An outage.
    Outage,
}

/// The statement of an index, which a case changes as it goes.
#[derive(Clone)]
pub(super) struct Statement(Arc<Mutex<Says>>);

impl Statement {
    /// Mounts on `server` an index that `says` so.
    pub(super) async fn mount(server: &MockServer, says: Says) -> Self {
        let statement = Self(Arc::new(Mutex::new(says)));
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/pix/metadata"))
            .respond_with(statement.clone())
            .with_priority(1)
            .mount(server)
            .await;
        statement
    }

    /// Has the index say so from now on.
    pub(super) fn says(&self, says: Says) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = says;
    }
}

impl Respond for Statement {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        match *self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            Says::Never => stated(),
            Says::Nothing => ResponseTemplate::new(404),
            Says::Outage => ResponseTemplate::new(503),
        }
    }
}

/// The answer of an index that states that it never writes one person over another.
fn stated() -> ResponseTemplate {
    let statement = json!({
        "resourceType": "CapabilityStatement", "status": "active", "date": "2026-12-31",
        "kind": "instance", "fhirVersion": "4.0.1", "format": ["application/fhir+json"],
        "implementation": {"description": "a PIX Manager"},
        "extension": [{
            "url": "https://ferropix.eu/fhir/StructureDefinition/number-holder-kept",
            "valueBoolean": true
        }]
    });
    ResponseTemplate::new(200).set_body_raw(statement.to_string(), "application/fhir+json")
}

/// Has the index on `server` state that from now on.
pub(crate) async fn mount_statement(server: &MockServer) {
    Statement::mount(server, Says::Never).await;
}

/// What the index answers each registration with: `None` takes it, a code refuses it, and an empty
/// one is an outage. It keeps the names and birth dates it was sent, and that
/// somebody died.
#[derive(Clone, Default)]
pub(super) struct Steward(Arc<Mutex<(Option<&'static str>, Vec<Value>)>>);

impl Steward {
    /// Has the index answer so from now on.
    pub(super) fn says(&self, answer: Option<&'static str>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0 = answer;
    }

    /// What it was sent, each with its given names and birth date.
    pub(super) fn sent(&self) -> Vec<Value> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone()
    }

    /// Answers the registrations of `backlog` from now on, whose index states that it decides.
    pub(super) async fn decides(&self, backlog: &Backlog) {
        mount_statement(&backlog.upstreams.cdr).await;
        self.answers(backlog).await;
    }

    /// Answers the registrations of `backlog` from now on, whatever its index states.
    pub(super) async fn answers(&self, backlog: &Backlog) {
        Mock::given(matchers::method("PUT"))
            .and(matchers::path(FEED_PATH))
            .respond_with(self.clone())
            .with_priority(1)
            .mount(&backlog.upstreams.cdr)
            .await;
    }
}

impl Respond for Steward {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let sent: Value = serde_json::from_slice(&request.body).expect("an update is JSON");
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut said = vec![
            sent["name"][0]["given"][0].clone(),
            sent["birthDate"].clone(),
        ];
        if sent["deceasedBoolean"] == json!(true) {
            said.push(json!("died"));
        }
        state.1.push(Value::Array(said));
        match state.0 {
            None => ResponseTemplate::new(200),
            Some("") => ResponseTemplate::new(503),
            Some(code) => {
                let system = "https://ferropix.eu/fhir/CodeSystem/feed-refusal";
                let outcome = json!({"resourceType": "OperationOutcome", "issue": [{
                    "severity": "error", "code": "business-rule",
                    "details": {"coding": [{"system": system, "code": code}]}
                }]});
                ResponseTemplate::new(422)
                    .set_body_raw(outcome.to_string(), "application/fhir+json")
            }
        }
    }
}

/// Another person under the number `one`, whom the index `answer`s so, after one round of work.
pub(super) async fn asked(
    answer: Option<&'static str>,
) -> Result<Option<(Backlog, Steward)>, Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(None);
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    let steward = Steward::default();
    steward.says(answer);
    steward.decides(&backlog).await;
    backlog.person = BRAM;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    Ok(Some((backlog, steward)))
}

/// Brings the time to send again, as the clock of the store would.
pub(super) async fn is_due(backlog: &Backlog) -> Result<(), Box<dyn Error>> {
    sqlx::query("UPDATE inbound_work SET looks_again_at = now() WHERE looks_again_at IS NOT NULL")
        .execute(backlog.inbox.pool())
        .await?;
    Ok(())
}

/// Works once what waits is due.
async fn later(backlog: &Backlog) -> Result<(), Box<dyn Error>> {
    is_due(backlog).await?;
    backlog.work().await
}

/// The one open entry of the failures queue, as the operator API answers it.
pub(super) async fn entry(backlog: &Backlog) -> Result<Value, Box<dyn Error>> {
    let queue = Queue::new(backlog.inbox.pool().clone());
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let [one] = page.failures.as_slice() else {
        return Err(format!("one entry, not {}", page.failures.len()).into());
    };
    let one = queue.one(one.id).await?.ok_or("the entry")?;
    Ok(serde_json::to_value(one)?)
}

/// What the bridge sends for [`BRAM`], whole.
pub(super) fn whole() -> Value {
    json!(["Bram", "1985-06-15"])
}

#[tokio::test]
async fn one_patient_in_the_index_is_stored_once() -> Result<(), Box<dyn Error>> {
    let Some((backlog, steward)) = asked(Some("kept-for-data-steward")).await? else {
        return Ok(());
    };
    assert_eq!(vec![whole()], steward.sent(), "one whole registration");
    assert_eq!(vec![waits("one", WAITS)], backlog.parked().await?);
    assert_eq!(0, backlog.upstreams.count("POST", "/ehr").await);
    let listed = entry(&backlog).await?;
    assert!(listed["sent_again_at"].is_string(), "{listed}");
    let words = listed["reason"].as_str().unwrap_or_default();
    assert!(words.contains("under Same patient?"), "{words}");

    backlog.work().await?;
    assert_eq!(1, steward.sent().len(), "it is not sent before its time");
    later(&backlog).await?;
    assert_eq!(2, steward.sent().len());
    assert_eq!(1, backlog.open_entries().await?, "it is one entry");
    // An index that cannot be asked keeps it all the same.
    steward.says(Some(""));
    later(&backlog).await?;
    assert_eq!(vec![waits("one", WAITS)], backlog.parked().await?);

    // The client asks an index in an outage more than once.
    let before = steward.sent().len();
    steward.says(None);
    later(&backlog).await?;
    assert_eq!(vec![whole(); before + 1], steward.sent());
    assert_eq!(0, backlog.parked().await?.len());
    assert_eq!(0, backlog.open_entries().await?);
    later(&backlog).await?;
    assert_eq!(before + 1, steward.sent().len(), "it is stored once");
    Ok(())
}

#[tokio::test]
async fn another_patient_in_the_index_needs_a_number_of_their_own() -> Result<(), Box<dyn Error>> {
    let Some((backlog, steward)) = asked(Some("kept-for-data-steward")).await? else {
        return Ok(());
    };
    steward.says(Some("said-another-patient"));
    later(&backlog).await?;
    let own = waits("one", "needs-a-number-of-their-own");
    assert_eq!(vec![own], backlog.parked().await?);
    let listed = entry(&backlog).await?;
    assert_eq!(Value::Null, listed["sent_again_at"], "it is answered");
    later(&backlog).await?;
    assert_eq!(2, steward.sent().len(), "it is not sent again");
    assert_eq!(0, backlog.upstreams.count("POST", "/ehr").await);
    Ok(())
}

/// Each code of the index, with the entry it becomes.
#[tokio::test]
async fn a_refusal_is_told_by_its_code() -> Result<(), Box<dyn Error>> {
    for (code, reason) in [
        ("death-refused", "death-before-its-correction"),
        ("another-patient", "refused-as-another-patient"),
        ("a-code-of-tomorrow", "feed-refused"),
    ] {
        let Some((backlog, _)) = asked(Some(code)).await? else {
            return Ok(());
        };
        assert_eq!(
            vec![waits("one", reason)],
            backlog.parked().await?,
            "{code}"
        );
    }
    Ok(())
}

/// Who is asked whose the number is follows from what the index answered.
#[tokio::test]
async fn who_is_asked_follows_the_answer_of_the_index() -> Result<(), Box<dyn Error>> {
    for (code, expected) in [
        ("kept-for-data-steward", Some(Asked::InTheIndex)),
        ("said-another-patient", Some(Asked::InTheIndex)),
        ("death-refused", Some(Asked::Nobody)),
        ("another-patient", Some(Asked::Nobody)),
        // Refused for another reason, so an operator here has to look at it.
        ("a-code-of-tomorrow", Some(Asked::Here)),
    ] {
        let Some((backlog, _)) = asked(Some(code)).await? else {
            return Ok(());
        };
        let numbers = StateStore::open(&backlog.store).await?;
        let number = SourceIdentifier::new(LOCAL, "one".into())?;
        assert_eq!(expected, numbers.asked_whose(&number).await?, "{code}");
    }
    Ok(())
}

/// What the index refused and keeps nowhere ends with an update that corrects one thing.
#[tokio::test]
async fn a_correction_ends_what_the_index_keeps_nowhere() -> Result<(), Box<dyn Error>> {
    for code in ["death-refused", "another-patient", "a-code-of-tomorrow"] {
        let Some((mut backlog, steward)) = asked(Some(code)).await? else {
            return Ok(());
        };
        steward.says(None);
        backlog.person = CORRECTED;
        backlog.send("A08", "one", None).await?;
        backlog.work().await?;
        let corrected = json!(["Bram", "1992-03-04"]);
        assert_eq!(Some(&corrected), steward.sent().last(), "{code}");
        assert_eq!(0, backlog.parked().await?.len(), "{code}");
        assert_eq!(0, backlog.open_entries().await?, "{code}");
    }
    Ok(())
}

/// An index that does not state it is asked nothing new: an operator of the bridge says whose the
/// number is. Once it states it, that goes for nothing, and the index asks.
#[tokio::test]
async fn what_was_said_here_before_the_upgrade_answers_nothing() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.person = BRAM;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    let here = waits("one", "number-of-another-person");
    assert_eq!(vec![here], backlog.parked().await?);
    assert_eq!(Vec::<String>::new(), backlog.index.sent());
    sqlx::query(
        "INSERT INTO failure_history (failure_id, kind, actor, detail) \
         SELECT id, 'same-patient', 'operator-test', 'one patient' FROM failure",
    )
    .execute(backlog.inbox.pool())
    .await?;

    let steward = Steward::default();
    steward.says(Some("kept-for-data-steward"));
    steward.decides(&backlog).await;
    assert_eq!(Settled::Done, backlog.settle("one", Decision::Retry).await?);
    backlog.work().await?;
    assert_eq!(vec![whole()], steward.sent());
    assert_eq!(vec![waits("one", WAITS)], backlog.parked().await?);
    assert_eq!(0, backlog.upstreams.count("POST", "/ehr").await);
    Ok(())
}

/// A merge of the number, and an update that leaves the name out, wait behind the question, and an
/// update that names the first person again ends it.
#[tokio::test]
async fn what_came_later_waits_for_the_answer() -> Result<(), Box<dyn Error>> {
    let Some((mut backlog, steward)) = asked(Some("kept-for-data-steward")).await? else {
        return Ok(());
    };
    backlog.person = ("", "");
    backlog.send("A31", "one", None).await?;
    backlog.send("A40", "one", Some("old")).await?;
    backlog.work().await?;
    assert!(steward.sent().iter().all(|one| *one == whole()), "none");
    assert!(backlog.parked().await?.contains(&waits("one", WAITS)));
    assert_eq!(1, backlog.open_entries().await?);
    Ok(())
}

/// Whether the message of `given` and `born` is taken while whose its number is, is asked in the
/// index, or by the bridge while the index states that it decides.
#[tokio::test]
async fn one_difference_holds_a_result_while_the_index_is_asked() -> Result<(), Box<dyn Error>> {
    // The message names Sam, 1980-01-01. The last two: whether it is taken, and whether the answer
    // is to be given in the index.
    for (holder, asked, states, (taken, there)) in [
        (
            ("Sam", "1980-01-01"),
            Some(Asked::InTheIndex),
            true,
            (true, false),
        ),
        (
            ("Sam", "1951-07-23"),
            Some(Asked::InTheIndex),
            true,
            (false, true),
        ),
        (
            ("Bo", "1980-01-01"),
            Some(Asked::InTheIndex),
            true,
            (false, true),
        ),
        (
            ("Bo", "1980-01-01"),
            Some(Asked::InTheIndex),
            false,
            (false, true),
        ),
        (("", ""), Some(Asked::InTheIndex), true, (false, true)),
        (
            ("Bo", "1980-01-01"),
            Some(Asked::Nobody),
            true,
            (false, true),
        ),
        (
            ("Bo", "1980-01-01"),
            Some(Asked::Here),
            true,
            (false, false),
        ),
        (
            ("Bo", "1980-01-01"),
            Some(Asked::Here),
            false,
            (false, false),
        ),
        (("Bo", "1951-07-23"), Some(Asked::Here), true, (false, true)),
        (("Bo", "1980-01-01"), None, true, (true, false)),
        (("Bo", "1951-07-23"), None, true, (false, true)),
        (("Bo", "1951-07-23"), None, false, (false, false)),
    ] {
        let running = Running::start(true, Duration::ZERO).await?;
        running.number_is_of(holder, 1).await;
        if states {
            mount_statement(&running.cdr).await;
        }
        // What the PID of the message names.
        let number = SourceIdentifier::new("urn:oid:2.999.1", "synthetic-subject-0001".into())?;
        if let Some(asked) = asked {
            running.state.ask_whose(&number, asked)?;
        }
        let ack = running.send(&oru_r01(CONTROL_ID)).await?;
        let of = format!("{holder:?}, {asked:?}, {states}: {ack}");
        assert_eq!(Some(if taken { "AA" } else { "AE" }), code(&ack), "{of}");
        assert_eq!(usize::from(taken), running.contributions().await, "{of}");
        let is_told_where = segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("Same patient?"));
        assert_eq!(there, is_told_where, "{of}");
        running.stop().await?;
    }
    Ok(())
}

/// Who is asked is read from the open entries of the registrations.
#[tokio::test]
async fn a_held_result_offers_no_same_patient() -> Result<(), Box<dyn Error>> {
    let Some((backlog, _)) = asked(Some("kept-for-data-steward")).await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(backlog.inbox.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running.number_is_of(("Bo", "1951-07-23"), 1).await;
    // Refused before the upgrade, and once the index states that it decides.
    running.send(&oru_r01("MSG-OLD")).await?;
    mount_statement(&running.cdr).await;
    running.send(&oru_r01("MSG-NEW")).await?;
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let codes: Vec<&str> = page
        .failures
        .iter()
        .map(|one| one.reason_code.as_str())
        .collect();
    for expected in [WAITS, HELD, "number-of-another-person"] {
        assert!(codes.contains(&expected), "{expected}: {codes:?}");
    }
    let ids: Vec<u64> = page.failures.iter().map(|one| one.id).collect();
    let desk = Desk::open(&queue).await;
    let body = json!({"ids": ids, "reason": "one patient"});
    let path = "/operator/failures/same-patient";
    let (status, answer) = desk.post(&running.facade, path, &body).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let outcomes = answer["outcomes"].as_array().ok_or("the outcomes")?;
    assert_eq!(3, outcomes.len());
    for one in outcomes {
        assert_eq!(json!("answered-in-the-index"), one["outcome"], "{answer}");
    }
    let again = running.send(&oru_r01("MSG-OLD")).await?;
    assert_eq!(Some("AE"), code(&again), "{again}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}
