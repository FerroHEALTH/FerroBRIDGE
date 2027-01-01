// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What is surely of the patient who has a number passes the question about somebody else under it,
//! a death above all, and a death that the index took stays there. Each case sends its messages to
//! the face, has the workers apply them, and looks at what the patient index holds in the end. No
//! specification governs this: our own design. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_server::failures::queue::Filter;
use ferrobridge_server::inbound::apply::Apply;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::worker::{Pool, Settings};
use ferrobridge_server::notify::Notifier;
use ferrobridge_server::retry::{Backoff, Decided, Decision, Policy};
use ferrobridge_server::settings::{Register, Registers};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers};

use super::another_person::code;
use super::index_waits::same_patient_at;
use super::patient_index::{Adt, Desk};
use crate::inbound::apply::{FEED_PATH, Holding};
use crate::inbound::store::settings;
use crate::support::PDQ_PATH;

/// Who has the number: PID-5.2, PID-7 and PID-8.
const SAM: (&str, &str) = ("Sam", "19800214|M");

/// Somebody else.
const BO: (&str, &str) = ("Bo", "19510723|F");

/// What a data steward says of whoever differs from the patient who has the number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// Nothing yet.
    Open,
    /// That both are one patient.
    One,
    /// That they are two.
    Another,
}

/// The patient index: whom it holds under the number, and what it was sent.
struct Held {
    /// The patient, `null` before the first registration.
    patient: Value,
    /// The answer to the open question.
    answer: Answer,
    /// Whether it never writes one person over another by itself.
    decides: bool,
    /// Every registration it was sent, with whether it took it.
    sent: Vec<(Value, bool)>,
}

/// A patient index that holds one patient as a whole, as the one behind ITI-104 does.
#[derive(Clone)]
struct Index(Arc<Mutex<Held>>);

/// The given name and the birth date of `patient`, and whether they died.
fn who(patient: &Value) -> (String, String, bool) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let died = patient["deceasedBoolean"] == json!(true) || patient["deceasedDateTime"].is_string();
    (
        text(&patient["name"][0]["given"][0]),
        text(&patient["birthDate"]),
        died,
    )
}

impl Index {
    /// What `read` makes of its state.
    fn with<T>(&self, read: impl FnOnce(&mut Held) -> T) -> T {
        read(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Whom it holds, and whether they died.
    fn holds(&self) -> (String, bool) {
        let (given, _, died) = self.with(|held| who(&held.patient));
        (given, died)
    }

    /// Whether it was ever sent the registration of `given` with their death `died`.
    fn was_sent(&self, given: &str, died: bool) -> bool {
        let is_it = |one: &(Value, bool)| {
            let (name, _, dead) = who(&one.0);
            name == given && dead == died
        };
        self.with(|held| held.sent.iter().any(is_it))
    }
}

impl Respond for Index {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        if request.method.as_str() != "PUT" {
            let holder = self.with(|held| held.patient.clone());
            let mut found = json!({
                "resourceType": "Bundle", "type": "searchset", "total": 0,
                "link": [{"relation": "self", "url": "https://pix.example.org/fhir/Patient/_search"}]
            });
            if !holder.is_null() {
                let mut patient = holder;
                patient["id"] = json!("holder-0");
                patient["active"] = json!(true);
                found["total"] = json!(1);
                found["entry"] = json!([{
                    "fullUrl": "https://pix.example.org/fhir/Patient/holder-0",
                    "resource": patient, "search": {"mode": "match"}
                }]);
            }
            return ResponseTemplate::new(200)
                .set_body_raw(found.to_string(), "application/fhir+json");
        }
        let sent: Value = serde_json::from_slice(&request.body).expect("an update is JSON");
        self.with(|held| {
            let ((given, born, _), (holder, since, _)) = (who(&sent), who(&held.patient));
            let differs = !held.patient.is_null() && (given, born) != (holder, since);
            let is_taken = !held.decides || !differs || held.answer == Answer::One;
            held.sent.push((sent.clone(), is_taken));
            if is_taken {
                if differs && held.answer == Answer::One {
                    held.answer = Answer::Open;
                }
                held.patient = sent;
                return ResponseTemplate::new(200);
            }
            let code = if held.answer == Answer::Another {
                "said-another-patient"
            } else {
                "kept-for-data-steward"
            };
            let outcome = json!({"resourceType": "OperationOutcome", "issue": [{
                "severity": "error", "code": "business-rule", "details": {"coding": [{
                    "system": "https://ferropix.eu/fhir/CodeSystem/feed-refusal", "code": code
                }]}
            }]});
            ResponseTemplate::new(422).set_body_raw(outcome.to_string(), "application/fhir+json")
        })
    }
}

/// The face, the intake, its workers and the patient index.
struct Ward {
    /// The face and the intake.
    desk: Desk,
    /// The patient index.
    index: Index,
    /// The workers.
    workers: Pool,
}

/// A message of `event` about `person`, recorded at `minute`, that says `died` in PID-29 and PID-30.
fn adt(
    event: &'static str,
    minute: u8,
    (given, born): (&str, &'static str),
    died: &'static str,
) -> String {
    let adt = Adt {
        event,
        minute,
        born,
        died,
        visit: if event == "A03" || event == "A13" {
            "|V-1"
        } else {
            ""
        },
    };
    adt.message().replace("^Sam^", &format!("^{given}^"))
}

impl Ward {
    /// Starts it with [`SAM`] registered, `None` without the harness. The index `decides` who has a
    /// number, or writes what it is sent.
    async fn open(decides: bool) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(desk) = Desk::open().await? else {
            return Ok(None);
        };
        let index = Index(Arc::new(Mutex::new(Held {
            patient: Value::Null,
            answer: Answer::Open,
            decides,
            sent: Vec::new(),
        })));
        let cdr = &desk.running.cdr;
        if decides {
            super::index_decides::mount_statement(cdr).await;
        }
        for (method, path) in [("PUT", FEED_PATH), ("POST", PDQ_PATH)] {
            Mock::given(matchers::method(method))
                .and(matchers::path(path))
                .respond_with(index.clone())
                .with_priority(1)
                .mount(cdr)
                .await;
        }
        let identity = desk.running.facade.settings().subject.identity().clone();
        let handler = Apply::new(
            Arc::new(Holding),
            Arc::new(identity),
            crate::facade::client(cdr),
            crate::facade::handle(&desk.running.state),
        )
        .with_inbox(Some(desk.inbox.clone()));
        let at_once = Settings {
            policy: Policy {
                backoff: Backoff {
                    initial: Duration::ZERO,
                    max: Duration::ZERO,
                },
                max_attempts: 4,
            },
            ..settings(1)
        };
        let workers = Pool::new(
            desk.inbox.clone(),
            Arc::clone(&desk.sources),
            Arc::new(handler),
            at_once,
        );
        let ward = Self {
            desk,
            index,
            workers,
        };
        ward.takes("A31", 1, SAM, "").await?;
        assert_eq!(Vec::<String>::new(), ward.parked().await?, "it is taken");
        assert_eq!(
            (String::from("Sam"), false),
            ward.index.holds(),
            "they are registered"
        );
        Ok(Some(ward))
    }

    /// Sends the message, has it answered `answer`, and works.
    async fn tells(&self, message: &str, answer: &str) -> Result<(), Box<dyn Error>> {
        let ack = self.desk.running.send(message.as_bytes()).await?;
        assert_eq!(Some(answer), code(&ack), "{message}: {ack}");
        self.work().await
    }

    /// Sends a message that is taken, and works.
    async fn takes(
        &self,
        event: &'static str,
        minute: u8,
        person: (&str, &'static str),
        died: &'static str,
    ) -> Result<(), Box<dyn Error>> {
        self.tells(&adt(event, minute, person, died), "AA").await
    }

    /// Works until nothing is due.
    async fn work(&self) -> Result<(), Box<dyn Error>> {
        while self.workers.step().await? {}
        Ok(())
    }

    /// The reasons for which the number waits for a person.
    async fn parked(&self) -> Result<Vec<String>, Box<dyn Error>> {
        Ok(
            sqlx::query_scalar("SELECT park_reason FROM inbound_work WHERE state = 'parked'")
                .fetch_all(self.desk.inbox.pool())
                .await?,
        )
    }

    /// How many events still have a record.
    async fn kept(&self) -> Result<i64, Box<dyn Error>> {
        let kept = "SELECT count(*) FROM inbound_event WHERE body IS NOT NULL";
        Ok(sqlx::query_scalar(kept)
            .fetch_one(self.desk.inbox.pool())
            .await?)
    }

    /// What the one open entry says of what waits behind it.
    async fn behind(&self) -> Result<Value, Box<dyn Error>> {
        let filter = Filter {
            limit: 50,
            ..Filter::default()
        };
        let page = self.desk.queue.page(&filter).await?;
        for one in page.failures {
            let one = self.desk.queue.one(one.id).await?.ok_or("the entry")?;
            let one = serde_json::to_value(one)?;
            if one["lane"] == json!("inbound") {
                return Ok(one["behind"].clone());
            }
        }
        Err("no entry of the intake".into())
    }

    /// Has the data steward `answer`, and the bridge send what is kept there again.
    async fn answers(&self, answer: Answer) -> Result<(), Box<dyn Error>> {
        self.index.with(|held| held.answer = answer);
        sqlx::query(
            "UPDATE inbound_work SET looks_again_at = now() WHERE looks_again_at IS NOT NULL",
        )
        .execute(self.desk.inbox.pool())
        .await?;
        self.work().await?;
        if answer == Answer::Another {
            let own = vec!["needs-a-number-of-their-own"];
            assert_eq!(own, self.parked().await?, "the entry says the answer");
            self.index.with(|held| held.answer = Answer::Open);
            self.dismiss().await?;
        }
        Ok(())
    }

    /// Dismisses what is asked about the number, and works.
    async fn dismiss(&self) -> Result<(), Box<dyn Error>> {
        let (source_id, tenant, entity) =
            sqlx::query_as("SELECT source_id, tenant, entity_key FROM inbound_work")
                .fetch_one(self.desk.inbox.pool())
                .await?;
        let item = ferrobridge_server::inbound::store::WorkKey {
            source_id,
            tenant,
            entity,
        };
        let decided = Decided {
            decision: Decision::Discard,
            by: String::from("operator-test"),
            reason: String::from("synthetic"),
        };
        let settled = self.desk.inbox.settle(&item, &decided, None).await?;
        assert_eq!(Settled::Done, settled, "it is dismissed");
        self.work().await
    }

    /// Checks that the index holds `given`, who `died` or not, and that nothing waits.
    async fn ends_with(&self, given: &str, died: bool, of: &str) -> Result<(), Box<dyn Error>> {
        assert_eq!((given.to_owned(), died), self.index.holds(), "{of}");
        assert_eq!(Vec::<String>::new(), self.parked().await?, "{of}");
        assert_eq!(0, self.kept().await?, "{of}: every record is cleared");
        Ok(())
    }
}

/// The death of the patient who has the number reaches the index while a data steward is asked
/// about somebody else, and stays there whatever the answer is.
#[tokio::test]
async fn a_death_of_the_holder_passes_the_question_and_stays() -> Result<(), Box<dyn Error>> {
    for (answer, given) in [(Answer::One, "Bo"), (Answer::Another, "Sam")] {
        let Some(ward) = Ward::open(true).await? else {
            return Ok(());
        };
        let of = format!("{answer:?}");
        ward.takes("A31", 10, BO, "").await?;
        assert_eq!(vec!["waits-for-the-patient-index"], ward.parked().await?);
        ward.takes("A31", 20, SAM, "20260925140000+0200|Y").await?;
        assert_eq!((String::from("Sam"), true), ward.index.holds(), "{of}");
        assert_eq!(vec!["waits-for-the-patient-index"], ward.parked().await?);
        assert_eq!(Value::Null, ward.behind().await?, "{of}: nothing waits");
        assert!(!ward.index.was_sent("Bo", true), "{of}: nobody is asked so");

        ward.answers(answer).await?;
        ward.ends_with(given, true, &of).await?;
        let died_at = ward
            .index
            .with(|held| held.patient["deceasedDateTime"].clone());
        assert_eq!(json!("2026-09-25T14:00:00+02:00"), died_at, "{of}");
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// A plain update passes too, and messages of both in turn neither hold each other up nor take the
/// death back.
#[tokio::test]
async fn messages_of_two_people_in_turn_leave_the_death_where_it_is() -> Result<(), Box<dyn Error>>
{
    for (answer, given) in [(Answer::One, "Bo"), (Answer::Another, "Sam")] {
        let Some(ward) = Ward::open(true).await? else {
            return Ok(());
        };
        let of = format!("{answer:?}");
        ward.takes("A31", 10, BO, "").await?;
        ward.takes("A31", 15, SAM, "").await?;
        assert_eq!(Value::Null, ward.behind().await?, "{of}: nothing waits");
        ward.takes("A31", 20, BO, "").await?;
        ward.takes("A31", 30, SAM, "|Y").await?;
        assert_eq!((String::from("Sam"), true), ward.index.holds(), "{of}");

        ward.answers(answer).await?;
        if answer == Answer::Another {
            // The second message of the other person asks the same once more.
            assert_eq!(vec!["waits-for-the-patient-index"], ward.parked().await?);
            assert_eq!((String::from("Sam"), true), ward.index.holds(), "{of}");
            ward.answers(answer).await?;
        }
        ward.ends_with(given, true, &of).await?;
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// What leaves out the sex or the birth date, or differs, is not surely of the patient who has the
/// number. It waits with the death it says, and the entry tells so.
#[tokio::test]
async fn a_death_in_doubt_waits_and_is_told() -> Result<(), Box<dyn Error>> {
    for (what, person) in [
        ("no sex", ("Sam", "19800214|")),
        ("a name more", ("Sam Lee", "19800214|M")),
    ] {
        for answer in [Answer::One, Answer::Another] {
            let Some(ward) = Ward::open(true).await? else {
                return Ok(());
            };
            let of = format!("{what}, {answer:?}");
            ward.takes("A31", 10, BO, "").await?;
            // The face compares it already, and an update that says no death is the same doubt.
            let waiting = adt("A31", 20, person, "|Y");
            let ack = ward.desk.running.send(waiting.as_bytes()).await?;
            ward.work().await?;
            assert!(ack.contains("MSA|A"), "{of}: {ack}");
            assert_eq!((String::from("Sam"), false), ward.index.holds(), "{of}");
            let waits = json!({"messages": 1, "deaths": 1, "merges": 0});
            assert_eq!(waits, ward.behind().await?, "{of}");

            ward.answers(answer).await?;
            if answer == Answer::One {
                // The name of the one in doubt is another one than the answer gave.
                assert_eq!(
                    vec!["death-waits-for-the-patient-index"],
                    ward.parked().await?,
                    "{of}"
                );
                ward.answers(Answer::One).await?;
            } else if ward.parked().await? != Vec::<String>::new() {
                ward.answers(Answer::One).await?;
            }
            assert!(ward.index.holds().1, "{of}: the death is there in the end");
            ward.desk.running.stop().await?;
        }
    }
    Ok(())
}

/// A refused message says that its patient died. After "one patient" an update that does not speak of
/// it leaves the death where it is, one that waited and one that comes later, and a denial takes it
/// out. After "another patient" nothing of it is known under the number.
#[tokio::test]
async fn a_death_that_the_answer_brought_stays_until_it_is_denied() -> Result<(), Box<dyn Error>> {
    for event in ["A31", "A03"] {
        let Some(ward) = Ward::open(true).await? else {
            return Ok(());
        };
        ward.tells(&adt(event, 10, BO, "|Y"), "AE").await?;
        let asked = vec!["death-waits-for-the-patient-index"];
        assert_eq!(asked, ward.parked().await?, "{event}");
        ward.takes("A31", 20, BO, "").await?;
        ward.answers(Answer::One).await?;
        ward.ends_with("Bo", true, event).await?;
        ward.takes("A31", 30, BO, "").await?;
        ward.ends_with("Bo", true, event).await?;
        ward.takes("A31", 40, BO, "|N").await?;
        ward.ends_with("Bo", false, event).await?;
        ward.desk.running.stop().await?;

        let Some(ward) = Ward::open(true).await? else {
            return Ok(());
        };
        ward.tells(&adt(event, 10, BO, "|Y"), "AE").await?;
        ward.answers(Answer::Another).await?;
        ward.takes("A31", 30, SAM, "").await?;
        ward.ends_with("Sam", false, event).await?;
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// The patient who has the number lives, says a later message of them: "one patient" does not bring
/// back the death of the older message.
#[tokio::test]
async fn an_older_death_gives_way_to_a_denial_that_passed() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open(true).await? else {
        return Ok(());
    };
    ward.tells(&adt("A31", 10, BO, "|Y"), "AE").await?;
    ward.takes("A31", 20, SAM, "|N").await?;
    ward.answers(Answer::One).await?;
    ward.ends_with("Bo", false, "one patient").await?;
    ward.takes("A31", 30, BO, "").await?;
    ward.ends_with("Bo", false, "a later update").await?;
    ward.desk.running.stop().await
}

/// Where an operator of the bridge answers, the death passes too, and "one patient" never has the
/// index hold the other name without the death. A correction that came later keeps the death as well.
#[tokio::test]
async fn an_answer_here_never_takes_the_death_out() -> Result<(), Box<dyn Error>> {
    for is_corrected in [false, true] {
        let Some(ward) = Ward::open(false).await? else {
            return Ok(());
        };
        ward.takes("A31", 10, BO, "").await?;
        assert_eq!(vec!["number-of-another-person"], ward.parked().await?);
        ward.takes("A31", 20, SAM, "|Y").await?;
        assert_eq!((String::from("Sam"), true), ward.index.holds());
        assert_eq!(Value::Null, ward.behind().await?, "nothing waits");
        if is_corrected {
            ward.takes("A31", 30, ("Bo", "19800214|F"), "").await?;
        } else {
            let said = same_patient_at(&ward.desk.running, &ward.desk.queue).await?;
            assert_eq!(json!(["done"]), said);
            ward.work().await?;
            assert!(!ward.index.was_sent("Bo", false), "not for a moment");
        }
        ward.ends_with("Bo", true, &format!("corrected: {is_corrected}"))
            .await?;
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// A father and a son of one name, and a message of the father under the number of the son. What
/// comes of the son says nothing about the father, whether it is beyond doubt of the son, says that
/// the son died too, or leaves out the sex as well and waits. The question about the father stays.
#[tokio::test]
async fn a_son_of_the_same_name_answers_nothing_about_his_father() -> Result<(), Box<dyn Error>> {
    const FATHER: (&str, &str) = ("Sam", "19510723|M");
    let waits = json!({"messages": 1, "deaths": 1, "merges": 0});
    for (son, died, asked, waiting) in [
        (SAM, "", "waits-for-the-patient-index", Value::Null),
        (SAM, "|Y", "death-waits-for-the-patient-index", Value::Null),
        (
            ("Sam", "19800214|"),
            "|Y",
            "death-waits-for-the-patient-index",
            waits,
        ),
    ] {
        let Some(ward) = Ward::open(true).await? else {
            return Ok(());
        };
        let of = format!("{son:?}, {died}");
        for (minute, person) in [(10, FATHER), (20, son)] {
            // What the face answers while it asks is another case's.
            let message = adt("A31", minute, person, died);
            let ack = ward.desk.running.send(message.as_bytes()).await?;
            assert!(ack.contains("MSA|A"), "{of}: {ack}");
            ward.work().await?;
            assert_eq!(vec![asked], ward.parked().await?, "{of}: {minute}");
        }
        let is_dead = !died.is_empty();
        let born = ward.index.with(|held| held.patient["birthDate"].clone());
        assert_eq!(json!("1980-02-14"), born, "{of}: the son is there");
        let is_told = is_dead && waiting.is_null();
        assert_eq!((String::from("Sam"), is_told), ward.index.holds(), "{of}");
        assert_eq!(waiting, ward.behind().await?, "{of}: what waits");

        ward.answers(Answer::Another).await?;
        ward.ends_with("Sam", is_dead, &of).await?;
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// A merge of the number stands between: what came after it can be of the next one who has the
/// number, so it never passes.
#[tokio::test]
async fn nothing_passes_a_merge() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open(true).await? else {
        return Ok(());
    };
    ward.takes("A31", 10, BO, "").await?;
    let (number, next) = ("synthetic-subject-0001", "synthetic-subject-0002");
    let merge = adt("A40", 15, SAM, "").replace(number, next);
    let ended = format!("\rMRG|{number}^^^&2.999.1&ISO^MR\rPV1");
    let merge = merge.replace("\rPV1", &ended);
    let ack = ward.desk.running.send(merge.as_bytes()).await?;
    assert!(ack.contains("MSA|A"), "{ack}");
    ward.work().await?;
    ward.takes("A31", 20, SAM, "|Y").await?;
    assert_eq!((String::from("Sam"), false), ward.index.holds());
    let waits = json!({"messages": 2, "deaths": 1, "merges": 1});
    assert_eq!(waits, ward.behind().await?);
    ward.desk.running.stop().await
}

/// A notification goes out for the question, and one more for a death that waits behind it, once.
#[tokio::test]
async fn a_death_that_waits_is_notified_once() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open(true).await? else {
        return Ok(());
    };
    let store = &ward.desk.store;
    let hook = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&hook)
        .await;
    let registers = Arc::new(Registers::new(store));
    let named = json!({"webhook": hook.uri(), "events": {"parked": true}});
    registers
        .write(Register::Notifications, 0, &named, "operator-test")
        .await?;
    let settings = ferrobridge_server::notify::Settings::default();
    let notifier = Notifier::new(&settings, store, registers, Arc::default())?;
    let told = async || -> Result<Vec<bool>, Box<dyn Error>> {
        notifier.pass().await;
        let sent = hook.received_requests().await.ok_or("the requests")?;
        sent.iter()
            .map(|one| {
                let message: Value = serde_json::from_slice(&one.body)?;
                let summary = message["summary"].as_str().unwrap_or_default();
                Ok(summary.contains("the patient died"))
            })
            .collect()
    };
    ward.takes("A31", 10, BO, "").await?;
    assert_eq!(vec![false], told().await?, "the question");
    ward.takes("A31", 20, SAM, "|Y").await?;
    assert_eq!(vec![false], told().await?, "a death that passed waits not");
    let doubt = adt("A31", 30, ("Sam Lee", "19800214|M"), "|Y");
    ward.desk.running.send(doubt.as_bytes()).await?;
    ward.work().await?;
    assert_eq!(vec![false, true], told().await?, "a death in doubt waits");
    assert_eq!(vec![false, true], told().await?, "it is told once");
    ward.desk.running.stop().await
}
