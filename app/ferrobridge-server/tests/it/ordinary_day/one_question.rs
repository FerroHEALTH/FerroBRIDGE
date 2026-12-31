// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Another person under a patient number, over the whole bridge with a CDR and a patient index
//! (#3847): one of the two products asks whose the number is, and never both. An index that states
//! that it decides asks its data steward, and the bridge does what they said. Any other index is
//! told nothing, and an operator of the bridge is asked. Every name, date and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::identity_source::index::Keeps;
use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::hospital::{self, Hospital, PAUSE, WAIT};
use super::removed::taken;

/// A laboratory report of one test.
const REPORT: &str = include_str!("messages/lab-inr.hl7");

/// Who has each number, with their given name, birth date and what the index says of them.
const FIRST: (&str, &str, &str) = ("Mira", "19500102", "Mira Proefpersoon 1950-01-02 female");

/// Who comes after them.
const SECOND: (&str, &str, &str) = ("Ilse", "19751130", "Ilse Proefpersoon 1975-11-30 female");

/// [`SECOND`] with the birth date of [`FIRST`]: one difference with either.
const BETWEEN: (&str, &str, &str) = ("Ilse", "19500102", "Ilse Proefpersoon 1950-01-02 female");

/// The reason code of a registration that an operator of the bridge is asked about.
const HERE: &str = "number-of-another-person";

/// The PID of the patient `number` who is `person`, with `died` in PID-30.
fn pid(number: &str, (given, born, _): (&str, &str, &str), died: &str) -> String {
    let rest = "|".repeat(22);
    format!("PID|1||{number}^^^&2.999.1.1&ISO^PI||Proefpersoon^{given}||{born}|F{rest}{died}")
}

/// The message `id` that registers or updates the patient of `pid`.
fn registration(trigger: &str, id: &str, pid: &str) -> String {
    let structure = if trigger == "A08" {
        "ADT_A01"
    } else {
        "ADT_A05"
    };
    format!(
        "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130120000||ADT^{trigger}^{structure}|{id}|P|2.5.1\rEVN||20261130120000\r{pid}\rPV1|1|N\r"
    )
}

/// The laboratory report about the patient of `pid`.
fn report(pid: &str, number: &str) -> String {
    REPORT
        .lines()
        .map(|line| if line.starts_with("PID|") { pid } else { line })
        .fold(String::new(), |all, line| all + line + "\r")
        .replace("OD-LAB-04", &format!("ONE-{number}"))
        .replace("100004", &format!("3{number}"))
}

/// The open entry of the registration of `number` once its reason code is `code`, or as it is when
/// the time is over, null when there is none.
async fn listed(hospital: &Hospital, number: &str, code: &str) -> Result<Value, Box<dyn Error>> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let queue = hospital.operator("failures?lane=inbound").await?;
        let entries = queue["failures"].as_array().ok_or("the failures")?;
        let is_open = |entry: &&Value| {
            entry["record"] == number
                && !["resolved", "dismissed"].contains(&entry["state"].as_str().unwrap_or_default())
        };
        let entry = entries.iter().find(is_open).cloned().unwrap_or_default();
        let is_so = entry["reason_code"].as_str().unwrap_or_default() == code;
        if is_so || tokio::time::Instant::now() >= deadline {
            return Ok(entry);
        }
        tokio::time::sleep(PAUSE).await;
    }
}

/// Registers [`FIRST`] under `number`, and then sends `next` under it with `died` in PID-30, which
/// is refused when they died.
async fn both(
    hospital: &Hospital,
    number: &str,
    (next, died): ((&str, &str, &str), &str),
) -> Result<(), Box<dyn Error>> {
    let first = pid(number, FIRST, "");
    let registered = registration("A28", &format!("ONE-{number}"), &first);
    taken(hospital, &registered).await?;
    assert_eq!(
        FIRST.2,
        hospital.person(&first, FIRST.2).await?,
        "the index has the first"
    );
    let second = pid(number, next, died);
    let next = registration("A31", &format!("TWO-{number}"), &second);
    let ack = hospital.exchange(next.as_bytes()).await?;
    let code = if died.is_empty() { "AA" } else { "AE" };
    assert!(ack.contains(&format!("\rMSA|{code}|")), "{ack}");
    Ok(())
}

/// Returns the open entry of the registration of `number`, which has to come to `code`: the index
/// still has the first person, and a result of the second one is stored for nobody.
async fn asked(hospital: &Hospital, number: &str, code: &str) -> Result<Value, Box<dyn Error>> {
    let entry = listed(hospital, number, code).await?;
    assert_eq!(json!(code), entry["reason_code"], "{entry}");
    is_the_first(hospital, number).await?;
    Ok(entry)
}

/// Asserts that the first person has `number` in the index and that a result of the second one is
/// stored for nobody.
async fn is_the_first(hospital: &Hospital, number: &str) -> Result<(), Box<dyn Error>> {
    assert_eq!(FIRST.2, hospital.now(number).await?, "nobody is replaced");
    let before = hospital.everything().await?;
    let second = report(&pid(number, SECOND, ""), number);
    let ack = hospital.exchange(second.as_bytes()).await?;
    assert!(ack.contains("\rMSA|AE|"), "{ack}");
    assert_eq!(before, hospital.everything().await?, "nothing is stored");
    Ok(())
}

/// Whether the index states that it decides whose a number is.
pub(super) async fn index_decides(hospital: &Hospital) -> bool {
    hospital.index.keeps_holder().await == Keeps::Stated
}

/// Has the data steward of the index give `verdict` on its one question, once it is asked.
pub(super) async fn answered(hospital: &Hospital, verdict: &str) -> Result<(), Box<dyn Error>> {
    let deadline = tokio::time::Instant::now() + WAIT;
    let open = loop {
        let open = hospital.steward("questions", None).await?;
        if open["total"] != 0 || tokio::time::Instant::now() >= deadline {
            break open;
        }
        tokio::time::sleep(PAUSE).await;
    };
    assert_eq!(json!(1), open["total"], "one question: {open}");
    let id = open["rows"][0]["id"].as_str().ok_or("a question")?;
    let question = hospital.steward(&format!("questions/{id}"), None).await?;
    let messages = question["messages"].as_array().ok_or("the messages")?;
    let last = messages.last().ok_or("a message waits")?;
    let answer = json!({"verdict": verdict, "version": question["record"]["version"],
        "message": last["id"], "reason": "the hospital was asked"});
    let at = format!("questions/{id}/answer");
    hospital.steward(&at, Some(&answer)).await.map(drop)
}

/// Has the data steward answer `verdict`, and an operator of the bridge send `entry` again at once.
async fn said(hospital: &Hospital, verdict: &str, entry: &Value) -> Result<(), Box<dyn Error>> {
    answered(hospital, verdict).await?;
    let again = json!({"ids": [entry["id"]], "reason": "answered in the patient index"});
    hospital.settled("failures/retry", &again).await
}

/// Asserts that the second person has `number` in the index and that a result of theirs is taken.
async fn is_the_second(hospital: &Hospital, number: &str) -> Result<(), Box<dyn Error>> {
    let gone = listed(hospital, number, "").await?;
    assert_eq!(Value::Null, gone, "nobody is asked any more");
    let second = pid(number, SECOND, "");
    assert_eq!(
        SECOND.2,
        hospital.person(&second, SECOND.2).await?,
        "the index has the second"
    );
    taken(hospital, &report(&second, number)).await
}

/// Sends the A31 `id` of `next` with an allergy, which is refused while it is open whose `number` is,
/// and returns it. Nothing of it is stored, and the index still has the first person.
async fn allergy_held(
    hospital: &Hospital,
    (number, id): (&str, &str),
    next: (&str, &str, &str),
) -> Result<String, Box<dyn Error>> {
    let allergy = "AL1|1|DA|7980^Penicillin^RXNORM|SV^Severe^HL70128|Rash|20190504\r";
    let sent = registration("A31", id, &pid(number, next, "")) + allergy;
    let before = hospital.everything().await?;
    let ack = hospital.exchange(sent.as_bytes()).await?;
    assert!(ack.contains("\rMSA|AE|"), "{ack}");
    assert_eq!(before, hospital.everything().await?, "nothing is stored");
    Ok(sent)
}

/// Asserts that the index comes to have `next` under `number` by the refused message `sent`, and that
/// its allergy is stored when it is sent again.
async fn allergy_stored(
    hospital: &Hospital,
    (number, sent): (&str, &str),
    next: (&str, &str, &str),
) -> Result<(), Box<dyn Error>> {
    let found = hospital.person(&pid(number, next, ""), next.2).await?;
    assert_eq!(next.2, found, "its registration was handed on");
    let gone = listed(hospital, number, "").await?;
    assert_eq!(Value::Null, gone, "nobody is asked any more");
    let before = hospital.everything().await?;
    taken(hospital, sent).await?;
    assert_ne!(
        before,
        hospital.everything().await?,
        "the allergy is stored"
    );
    Ok(())
}

/// The number of the hospital, whose patients the index is told of by the hospital alone.
#[tokio::test(flavor = "multi_thread")]
async fn one_of_the_two_products_asks_whose_a_number_is() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        if !index_decides(hospital).await {
            both(hospital, "4700951", (SECOND, "")).await?;
            let entry = asked(hospital, "4700951", HERE).await?;
            let same = json!({"ids": [entry["id"]], "reason": "the hospital was asked"});
            hospital.settled("failures/same-patient", &same).await?;
            return is_the_second(hospital, "4700951").await;
        }
        let waits = "waits-for-the-patient-index";
        both(hospital, "4700951", (SECOND, "")).await?;
        let entry = asked(hospital, "4700951", waits).await?;
        said(hospital, "one-patient", &entry).await?;
        is_the_second(hospital, "4700951").await?;

        let death = "death-waits-for-the-patient-index";
        both(hospital, "4700952", (SECOND, "Y")).await?;
        let entry = asked(hospital, "4700952", death).await?;
        said(hospital, "another-patient", &entry).await?;
        let own = "needs-a-number-of-their-own";
        asked(hospital, "4700952", own).await?;

        // A corrected birth date of the first person comes while the data steward is asked about the
        // second one, with an allergy: it waits behind that.
        both(hospital, "4700953", (SECOND, "")).await?;
        let entry = asked(hospital, "4700953", waits).await?;
        let corrected = ("Mira", "19500103", "Mira Proefpersoon 1950-01-03 female");
        let sent = allergy_held(hospital, ("4700953", "THREE-4700953"), corrected).await?;
        is_the_first(hospital, "4700953").await?;
        said(hospital, "another-patient", &entry).await?;
        let entry = asked(hospital, "4700953", own).await?;
        let dismissed = json!({"ids": [entry["id"]], "reason": "they get a number of their own"});
        hospital.settled("failures/dismiss", &dismissed).await?;
        allergy_stored(hospital, ("4700953", &sent), corrected).await
    }))
    .await
}

/// Asserts that the A08 `id` of [`BETWEEN`] is refused while `number` has a refused registration, that the
/// index corrects its patient by it all the same, which closes the entry, and that it is taken then.
async fn corrects(hospital: &Hospital, number: &str, id: &str) -> Result<(), Box<dyn Error>> {
    let next = pid(number, BETWEEN, "");
    let correction = registration("A08", id, &next);
    let ack = hospital.exchange(correction.as_bytes()).await?;
    assert!(ack.contains("\rMSA|AE|"), "{ack}");
    assert_eq!(
        BETWEEN.2,
        hospital.person(&next, BETWEEN.2).await?,
        "the index has the correction"
    );
    let gone = listed(hospital, number, "").await?;
    assert_eq!(Value::Null, gone, "nobody is asked any more");
    taken(hospital, &correction).await
}

/// A number of a domain that the index holds to be authoritative: it refuses another patient, and a
/// death with one difference, asks nobody and keeps nothing. The entry says to send the correction
/// first, and that works with an A08.
#[tokio::test(flavor = "multi_thread")]
async fn another_patient_under_an_authoritative_number_is_kept_nowhere()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            both(hospital, "4700961", (SECOND, "Y")).await?;
            if !index_decides(hospital).await {
                return is_the_first(hospital, "4700961").await;
            }
            let code = "refused-as-another-patient";
            asked(hospital, "4700961", code).await?;
            corrects(hospital, "4700961", "THREE-4700961").await?;
            let rest = pid("4700961", SECOND, "");
            taken(hospital, &registration("A08", "FOUR-4700961", &rest)).await?;
            is_the_second(hospital, "4700961").await?;

            both(hospital, "4700962", (BETWEEN, "Y")).await?;
            let code = "death-before-its-correction";
            asked(hospital, "4700962", code).await?;
            corrects(hospital, "4700962", "THREE-4700962").await?;
            let death = pid("4700962", BETWEEN, "Y");
            taken(hospital, &registration("A31", "TWO-4700962", &death)).await?;

            both(hospital, "4700963", (SECOND, "")).await?;
            asked(hospital, "4700963", "refused-as-another-patient").await?;
            let of = ("4700963", "THREE-4700963");
            let sent = allergy_held(hospital, of, BETWEEN).await?;
            allergy_stored(hospital, ("4700963", &sent), BETWEEN).await
        },
    ))
    .await
}
