// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient number that comes to stand for somebody else: where what is sent
//! for each of the two persons goes, on every way that takes a number.
//!
//! Every person, number and value is invented. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::identity::store::{MemoryStore, Store};
use ferrobridge_server::inbound::apply::{Apply, Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::store::{Claimed, WorkKey};
use ferrobridge_server::inbound::worker::Handler as _;
use ferrobridge_server::sources::Source;
use ferrobridge_server::sources::document::Tenant;
use ferrobridge_testkit::containers;
use fhir_types::codec::{Json as _, Path};
use fhir_types::r4::patient::Patient;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::SecretString;
use serde_json::{Value, json};

use super::hospital::{self, Hospital, PATIENTS};
use super::one_question::{answered, index_decides};

/// The first holder of a number, as PID-5, PID-7 and PID-8.
const FIRST: (&str, &str) = ("Eersteling^Anna", "19400101|F");

/// The next holder of the same number.
const NEXT: (&str, &str) = ("Tweedeling^Bram", "19850615|M");

/// What each `Resolve` of a case answers, changed between two events.
#[derive(Debug, Default)]
struct Held(Mutex<Option<Value>>);

impl Resolve for Held {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, _: &'a str) -> Step<'a, Resolved> {
        let held = self
            .0
            .lock()
            .map_or_else(|_poisoned| None, |held| held.clone());
        Box::pin(std::future::ready(Ok(held
            .map_or(Resolved::Removed, |patient| {
                Resolved::Patient(serde_json::from_value(patient).expect("a legal Patient"))
            }))))
    }
}

/// The records of the CDR, each with its lines.
type Records = BTreeMap<String, Vec<String>>;

/// One case: a number and the steps told so far.
struct Told<'a> {
    hospital: &'a Hospital,
    /// The name of the case in the report.
    name: &'static str,
    /// The number both persons have.
    number: &'static str,
    /// What the CDR held after the last step.
    before: Records,
    /// The record of the first holder.
    first: Option<String>,
    /// The text of the steps.
    text: String,
    /// The steps after which something of the one person stands with the other.
    wrong: Vec<String>,
}

impl<'a> Told<'a> {
    async fn new(
        hospital: &'a Hospital,
        name: &'static str,
        number: &'static str,
    ) -> Result<Told<'a>, Box<dyn Error>> {
        Ok(Self {
            hospital,
            name,
            number,
            before: hospital.everything().await?,
            first: None,
            text: String::new(),
            wrong: Vec::new(),
        })
    }

    /// Returns the PID of `person` under the number, with `period` as CX-7 and CX-8.
    fn pid(&self, (name, rest): (&str, &str), period: &str) -> String {
        format!(
            "PID|1||{}^^^&2.999.1.1&ISO^PI{period}||{name}||{rest}",
            self.number
        )
    }

    /// Sends `message` and notes what it did; `whose` is the person it is about.
    async fn sent(
        &mut self,
        step: &str,
        whose: (&str, &str),
        message: &str,
    ) -> Result<(), Box<dyn Error>> {
        // The header names ISO 8859-1.
        let bytes: Vec<u8> = message
            .replace('\n', "\r")
            .chars()
            .map(|one| u8::try_from(u32::from(one)))
            .collect::<Result<_, _>>()?;
        let answer = self.hospital.exchange(&bytes).await?;
        let (code, words) = hospital::answered(&answer);
        self.noted(step, whose, &format!("{code} {words}")).await
    }

    /// Notes the `answer` to a step and what the CDR gained by it.
    async fn noted(
        &mut self,
        step: &str,
        whose: (&str, &str),
        answer: &str,
    ) -> Result<(), Box<dyn Error>> {
        // The intake registers a patient after the answer.
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        let after = self.hospital.everything().await?;
        let mut gained = Vec::new();
        for (record, lines) in &after {
            let held = self.before.get(record);
            if held.is_none() && self.first.is_none() {
                self.first = Some(record.clone());
            }
            let place = if self.first.as_ref() == Some(record) {
                "the record of the first"
            } else {
                "a record of its own"
            };
            if held.is_none() {
                gained.push(format!("NEW: {place}"));
            }
            let new: Vec<_> = lines
                .iter()
                .filter(|line| !held.is_some_and(|held| held.contains(line)))
                .collect();
            if new.is_empty() {
                continue;
            }
            gained.push(format!("{place} gained {new:?}"));
            if (self.first.as_ref() == Some(record)) != (whose == FIRST) {
                self.wrong.push(step.to_owned());
            }
        }
        self.before = after;
        let person = self.hospital.now(self.number).await?;
        let gained = if gained.is_empty() {
            String::from("nothing")
        } else {
            gained.join("; ")
        };
        if gained == "nothing"
            && answer.starts_with("AA")
            && !step.starts_with("A28")
            && !step.starts_with("A31")
        {
            self.wrong.push(format!("{step} is lost without a word"));
        }
        write!(
            self.text,
            "\n  {step}\n    answer: {answer}\n    index: {person}\n    CDR: {gained}"
        )?;
        Ok(())
    }

    /// Registers `person` with an A28 and `period`.
    async fn registered(
        &mut self,
        step: &str,
        person: (&str, &str),
        period: &str,
        trigger: &str,
    ) -> Result<(), Box<dyn Error>> {
        let text = format!(
            "{}\nEVN||{}\n{}\nPV1|1|N\n",
            header("ADT", &format!("ADT^{trigger}^ADT_A05")),
            stamp(),
            self.pid(person, period)
        );
        self.sent(step, person, &text).await
    }

    /// Sends a result of `value` for `person`.
    async fn result(
        &mut self,
        step: &str,
        person: (&str, &str),
        value: u32,
    ) -> Result<(), Box<dyn Error>> {
        let order = format!("{}{value}", self.number);
        let text = format!(
            "{}\n{}\nOBR|1|A{order}|L{order}|GLU^Glucose^L|||20261201094500|||||||||1001^Dokter^Dana^^^dr.^^^&2.999.8&ISO||||||20261201105500|||F\nOBX|1|NM|14749-6^Glucose^LN||{value}|mmol/L|4-8||||F\n",
            header("LAB", "ORU^R01^ORU_R01"),
            self.pid(person, "")
        );
        self.sent(step, person, &text).await
    }

    /// Sends a letter for `person`.
    async fn letter(&mut self, step: &str, person: (&str, &str)) -> Result<(), Box<dyn Error>> {
        let text = format!(
            "{}\nEVN|T02|{}\n{}\nPV1|1|O\nTXA|1|11488-4^Polibrief^LN|TX|20261203083000||20261203084500|||1002^Arts^Alex^^^dr.^^^&2.999.8&ISO|||B{}|||||AU||AV\nOBX|1|TX|11488-4^Polibrief^LN||Brief over {}.||||||F\n",
            header("DOC", "MDM^T02^MDM_T02"),
            stamp(),
            self.pid(person, ""),
            self.number,
            person.0.replace('^', " ")
        );
        self.sent(step, person, &text).await
    }

    /// Admits `person`.
    async fn visit(&mut self, step: &str, person: (&str, &str)) -> Result<(), Box<dyn Error>> {
        let text = format!(
            "{}\nEVN|A01|{}\n{}\nPV1|1|I|CHI^12^2||||1002^Arts^Alex^^^dr.^^^&2.999.8&ISO||||||||||||V{}^^^&2.999.2&ISO^VN|||||||||||||||||||||||||20261202084500\n",
            header("ADT", "ADT^A01^ADT_A01"),
            stamp(),
            self.pid(person, ""),
            self.number
        );
        self.sent(step, person, &text).await
    }

    /// Applies what a webhook source reads for the number: `held`, or its removal.
    async fn applied(
        &mut self,
        step: &str,
        source: (&Apply, &Held),
        held: Option<(&str, &str)>,
    ) -> Result<(), Box<dyn Error>> {
        *source.1.0.lock().map_err(|_poisoned| "the lock")? =
            held.map(|person| patient(self.number, person));
        let mut written = crate::inbound::store::webhook("ons", &["t1"], 1);
        written.document["tenants"][0]["identifier_system"] = json!(PATIENTS);
        let from = Source::fixed(&written)?;
        let item = Claimed {
            event: None,
            key: WorkKey {
                source_id: from.id,
                tenant: String::from("t1"),
                entity: self.number.to_owned(),
            },
            generation: 1,
            change: if held.is_some() {
                Change::Upsert
            } else {
                Change::Remove
            },
            attempts: 0,
            kept_for: None,
            holder: uuid::Uuid::from_u128(7),
            lease: crate::inbound::store::LEASE,
        };
        let answer = match source.0.apply(&from, &item).await {
            Ok(_came) => String::from("applied"),
            Err(failed) => format!("not applied: {}", failed.reason),
        };
        self.noted(step, held.unwrap_or(FIRST), &answer).await
    }

    /// Returns the text of the case and whether anything went wrong in it.
    fn told(self) -> (String, bool) {
        let bad = !self.wrong.is_empty();
        let verdict = if bad {
            format!("RED at {:?}", self.wrong)
        } else {
            String::from("holds")
        };
        (format!("\n== {}: {verdict}{}\n", self.name, self.text), bad)
    }
}

/// Says of every message that is held for its number that both are one patient, in the product that
/// asks it, and returns how many there were. `is_held` says whether one is.
async fn said_one_patient(hospital: &Hospital, is_held: bool) -> Result<usize, Box<dyn Error>> {
    if index_decides(hospital).await {
        if is_held {
            answered(hospital, "one-patient").await?;
        }
        return Ok(usize::from(is_held));
    }
    let queue: Value = serde_json::from_str(&hospital.queue().await?)?;
    let ids: Vec<&Value> = queue["failures"]
        .as_array()
        .ok_or("the failures")?
        .iter()
        .filter(|one| one["reason_code"] == "number-of-another-person")
        .map(|one| &one["id"])
        .collect();
    if !ids.is_empty() {
        let body = json!({"ids": ids, "reason": "the patient was identified"});
        hospital.settled("failures/same-patient", &body).await?;
    }
    Ok(ids.len())
}

/// The names an emergency department gives who it does not know, and who they turn out to be.
const UNKNOWN: [(&str, Person); 2] = [
    ("4830001", ("Onbekend^Onbekend", "19000101|F")),
    ("4830002", ("Onbekend^Onbekend^^^^^TEMP", "19000101|F")),
];

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_patient_who_is_identified_takes_one_decision() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "local",
        async |hospital: &mut Hospital| {
            for (number, unknown) in UNKNOWN {
                let mut one = Told::new(hospital, "an unknown patient", number).await?;
                one.registered("A28", unknown, "", "A28").await?;
                let known = format!(
                    "{}\nEVN|A08|{}\n{}\nPV1|1|N\n",
                    header("ADT", "ADT^A08^ADT_A01"),
                    stamp(),
                    one.pid(FIRST, "")
                );
                one.sent("A08 of the patient by name", FIRST, &known)
                    .await?;
                let is_held = !one
                    .text
                    .contains("A08 of the patient by name\n    answer: AA");
                let asked = said_one_patient(hospital, is_held).await?;
                if asked > 0 {
                    one.sent("A08 again after the decision", FIRST, &known)
                        .await?;
                }
                one.text.clear();
                one.result("ORU of the patient by name", FIRST, 41).await?;
                let is_held = !one.text.contains("answer: AA");
                let decided = said_one_patient(hospital, is_held).await?;
                assert_eq!(0, decided, "one decision is enough: {}", one.text);
                assert!(one.text.contains("answer: AA"), "{}", one.text);
                assert!(
                    one.text.contains("Anna"),
                    "the index has the name: {}",
                    one.text
                );
                let is_typed = number == "4830002";
                assert_eq!(!is_typed, asked > 0, "a name of the type TEMP asks nobody");
            }
            Ok(())
        },
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn who_is_written_over_another_in_the_index_is_taken_for_them() -> Result<(), Box<dyn Error>>
{
    // NOTE: no specification governs this: the bridge asks the index who has the number, so what an
    // index writes over the first patient itself is not seen here. One that states that it decides
    // writes nobody over another (FerroPIX#1427).
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "local",
        async |hospital: &mut Hospital| {
            let mut one = Told::new(hospital, "the index is written over", "4830003").await?;
            one.registered("A28 of the first", FIRST, "", "A28").await?;
            let number = SourceIdentifier::new(PATIENTS, SecretString::from("4830003"))?;
            let next = serde_json::from_str(&patient("4830003", NEXT).to_string())?;
            let fhir_types::codec::Value::Object(next) = next else {
                return Err("a Patient".into());
            };
            let next = Patient::from_json(&next, &mut Path::root("Patient"))
                .map_err(|_unread| "a legal Patient")?;
            let fed = hospital.index.feed(&number, &next).await;
            one.text.clear();
            one.result("ORU of the next", NEXT, 42).await?;
            if index_decides(hospital).await {
                assert!(fed.is_err(), "the index keeps the first");
                assert!(one.text.contains("answer: AE"), "{}", one.text);
                return Ok(());
            }
            fed?;
            assert!(one.text.contains("answer: AA"), "{}", one.text);
            assert!(
                one.text.contains("the record of the first gained"),
                "{}",
                one.text
            );
            Ok(())
        },
    ))
    .await
}

/// Returns the `Patient` of `person` under `number`.
fn patient(number: &str, (name, rest): (&str, &str)) -> Value {
    let (family, given) = name.split_once('^').unwrap_or((name, ""));
    let (born, sex) = rest.split_once('|').unwrap_or((rest, ""));
    let mut born = born.to_owned();
    born.insert(6, '-');
    born.insert(4, '-');
    json!({"resourceType": "Patient",
        "identifier": [{"system": PATIENTS, "value": number}],
        "name": [{"family": family, "given": [given]}],
        "birthDate": born,
        "gender": if sex == "F" { "female" } else { "male" }})
}

/// Returns the time of a message, later than that of every one before it.
fn stamp() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT_ONE: AtomicU32 = AtomicU32::new(0);
    let next = NEXT_ONE.fetch_add(1, Ordering::Relaxed);
    let minutes = next.checked_div(60).unwrap_or_default();
    let hours = minutes.checked_div(60).unwrap_or_default();
    format!("202612051{}{:02}{:02}", hours, minutes % 60, next % 60)
}

/// Returns the `MSH` of a message `kind` of the application `from`.
fn header(from: &str, kind: &str) -> String {
    let stamp = stamp();
    format!("MSH|^~\\&|{from}|EXAMPLE|EHR|EXAMPLE|{stamp}||{kind}|PO-{stamp}|P|2.5.1||||||8859/1")
}

/// Runs every way over a patient index whose domain of the numbers is `kind`.
async fn every_way(kind: &'static str) -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(kind, async |hospital: &mut Hospital| {
        let hospital = &*hospital;
        let mut report = String::new();
        let mut red = false;
        let mut add = |(text, bad): (String, bool)| {
            report += &text;
            red |= bad;
        };

        let mut one = Told::new(hospital, "HL7 v2, the next holder registered", "4810001").await?;
        one.registered("A28 of the first", FIRST, "", "A28").await?;
        one.result("ORU of the first", FIRST, 11).await?;
        one.registered("A28 of the next", NEXT, "", "A28").await?;
        one.result("ORU of the next", NEXT, 22).await?;
        one.letter("MDM of the next", NEXT).await?;
        one.visit("A01 of the next", NEXT).await?;
        one.result("a late ORU of the first", FIRST, 12).await?;
        add(one.told());

        let mut one = Told::new(
            hospital,
            "HL7 v2, the next holder never registered",
            "4810002",
        )
        .await?;
        one.registered("A28 of the first", FIRST, "", "A28").await?;
        one.result("ORU of the next", NEXT, 23).await?;
        one.letter("MDM of the next", NEXT).await?;
        add(one.told());

        let mut one = Told::new(hospital, "HL7 v2, the periods stated", "4810003").await?;
        one.registered("A28 of the first, from 2010", FIRST, "^^20100101", "A28")
            .await?;
        one.result("ORU of the first", FIRST, 13).await?;
        one.registered(
            "A31 of the first, until 2025",
            FIRST,
            "^^20100101^20251231",
            "A31",
        )
        .await?;
        one.registered("A28 of the next, from 2026", NEXT, "^^20260101", "A28")
            .await?;
        one.result("ORU of the next", NEXT, 24).await?;
        one.result("a late ORU of the first", FIRST, 14).await?;
        add(one.told());

        let held = Arc::new(Held::default());
        let source: Arc<dyn Resolve> = Arc::<Held>::clone(&held);
        let store: Arc<dyn Store> = Arc::new(MemoryStore::default());
        let apply = Apply::new(
            source,
            Arc::clone(&hospital.index),
            CdrClient::new(&hospital.client)?,
            store,
        );
        let mut one = Told::new(hospital, "webhook, not removed", "4810005").await?;
        one.applied("the first", (&apply, &held), Some(FIRST))
            .await?;
        one.result("ORU of the first", FIRST, 16).await?;
        one.applied("the next", (&apply, &held), Some(NEXT)).await?;
        one.result("ORU of the next", NEXT, 27).await?;
        add(one.told());

        let mut one = Told::new(hospital, "webhook, removed between", "4810006").await?;
        one.applied("the first", (&apply, &held), Some(FIRST))
            .await?;
        one.result("ORU of the first", FIRST, 17).await?;
        one.applied("the first is removed", (&apply, &held), None)
            .await?;
        one.applied("the next", (&apply, &held), Some(NEXT)).await?;
        one.result("ORU of the next", NEXT, 28).await?;
        one.result("a late ORU of the first", FIRST, 18).await?;
        add(one.told());

        let queue = hospital.queue().await?;
        assert!(
            !red,
            "domain {kind}\n{report}\n== the failures queue\n{queue}"
        );
        Ok(())
    }))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn passed_on_in_a_local_domain() -> Result<(), Box<dyn Error>> {
    every_way("local").await
}

#[tokio::test(flavor = "multi_thread")]
async fn passed_on_in_an_authoritative_domain() -> Result<(), Box<dyn Error>> {
    every_way("authoritative").await
}

/// A name as PID-5 has it, with PID-7 and PID-8.
pub(super) type Person = (&'static str, &'static str);

/// What an ordinary hospital sends of one patient: the case, the patient as registered, the
/// patient as the result names them, and what the sender is warned of.
pub(super) const ORDINARY: [(&str, Person, Person, &str); 10] = [
    (
        "a newborn is named",
        ("Kind^Baby", "20261130|F"),
        ("Kind^Sofie", "20261130|F"),
        "another given name",
    ),
    (
        "a marriage",
        ("Jansen^Eva", "19900302|F"),
        ("de Vries-Jansen^Eva", "19900302|F"),
        "",
    ),
    (
        "a corrected birth date",
        ("Bakker^Daan", "19750413|M"),
        ("Bakker^Daan", "19750314|M"),
        "another birth date",
    ),
    (
        "a result without PID-7",
        ("Visser^Noor", "19620809|F"),
        ("Visser^Noor", "|F"),
        "",
    ),
    (
        "two given names in another order",
        ("Smit^Anna^Maria", "19580221|F"),
        ("Smit^Maria^Anna", "19580222|F"),
        "another birth date",
    ),
    (
        "two given names in one field",
        ("Mulder^Jan^Pieter", "19480606|M"),
        ("Mulder^Pieter Jan", "19480606|M"),
        "",
    ),
    (
        "diacritics and case",
        ("Groot^Zoe", "20010102|F"),
        ("GROOT^ZO\u{cb}", "20010102|F"),
        "",
    ),
    (
        "an initial against a name",
        ("Bos^Willem", "19331224|M"),
        ("Bos^W.", "19331224|M"),
        "",
    ),
    (
        "an initial and a corrected birth date",
        ("Vos^Karin", "19700707|F"),
        ("Vos^K", "19700717|F"),
        "another birth date",
    ),
    (
        "the birth year alone",
        ("Kok^Ali", "19400101|M"),
        ("Kok^Ali", "1940|M"),
        "",
    ),
];

#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_an_ordinary_patient_is_held() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "local",
        async |hospital: &mut Hospital| {
            let numbers = [
                "4820001", "4820002", "4820003", "4820004", "4820005", "4820006", "4820007",
                "4820008", "4820009", "4820010",
            ];
            let mut wrong = String::new();
            for ((case, registered, named, warned), number) in ORDINARY.into_iter().zip(numbers) {
                let mut one = Told::new(hospital, case, number).await?;
                one.registered("A28", registered, "", "A28").await?;
                one.text.clear();
                one.result("ORU", named, 31).await?;
                let is_stored = one.text.contains("answer: AA")
                    && one.text.contains("the record of the first gained");
                let tells = ["another given name", "another birth date"];
                let is_told = tells
                    .iter()
                    .all(|text| one.text.contains(text) == (*text == warned));
                if !is_stored || !is_told {
                    write!(wrong, "\n== {case}{}", one.text)?;
                }
            }
            assert!(wrong.is_empty(), "{wrong}");
            Ok(())
        },
    ))
    .await
}
