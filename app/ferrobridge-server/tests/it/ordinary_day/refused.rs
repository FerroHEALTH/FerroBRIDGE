// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Results under a number while the patient index refuses a registration under it, over the whole
//! bridge with a CDR and a patient index (#3839).
//!
//! No specification governs this: our own design. Every person, number and value is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::hospital::{self, Hospital, PAUSE, WAIT};
use super::one_question::index_decides;
use super::passed_on::ORDINARY;

/// The number that is passed on.
const NUMBER: &str = "4850001";

/// The first holder of the number, as PID-5, PID-7 and PID-8.
const FIRST: &str = "Eersteling^Anna||19400101|F";

/// Who has the number now.
const HOLDER: &str = "Tweedeling^Bram||19850615|M";

/// Somebody else with the given name of the holder, registered under the same number.
const THIRD: &str = "Derdeling^Bram||19900302|M";

/// Returns the message `kind` numbered `nth` of `patient` under `number`, with `period` as CX-7 and
/// CX-8 and `rest` behind the PID.
pub(super) fn message(
    kind: &str,
    nth: u32,
    (number, period, patient): (&str, &str, &str),
    rest: &str,
) -> String {
    let event = if kind.starts_with("ADT") {
        format!("EVN||202612051200{nth:02}\r")
    } else {
        String::new()
    };
    format!(
        "MSH|^~\\&|LAB|EXAMPLE|EHR|EXAMPLE|202612051200{nth:02}||{kind}|RF-{nth}|P|2.5.1||||||8859/1\r{event}PID|1||{number}^^^&2.999.1.1&ISO^PI{period}||{patient}\r{rest}"
    )
}

/// Returns the registration numbered `nth` of `who`.
pub(super) fn registration(nth: u32, who: (&str, &str, &str)) -> String {
    message("ADT^A28^ADT_A05", nth, who, "PV1|1|N\r")
}

/// Returns a result numbered `nth` of `patient` under `number`.
pub(super) fn result(nth: u32, (number, patient): (&str, &str)) -> String {
    let rest = format!(
        "OBR|1|RF-A{nth}|RF-L{nth}|GLU^Glucose^L|||20261201094500|||||||||1001^Dokter^Dana^^^dr.^^^&2.999.8&ISO||||||20261201105500|||F\rOBX|1|NM|14749-6^Glucose^LN||{nth}|mmol/L|4-80||||F\r"
    );
    message("ORU^R01^ORU_R01", nth, (number, "", patient), &rest)
}

/// Sends `message` and returns the answer.
pub(super) async fn answer(hospital: &Hospital, message: &str) -> Result<String, Box<dyn Error>> {
    // The header names ISO 8859-1.
    let bytes: Vec<u8> = message
        .chars()
        .map(|one| u8::try_from(u32::from(one)))
        .collect::<Result<_, _>>()?;
    hospital.exchange(&bytes).await
}

/// Waits for the failure of the registration under `number` and returns its entry.
async fn refusal(hospital: &Hospital, number: &str) -> Result<Value, Box<dyn Error>> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let queue = hospital.operator("failures?lane=inbound").await?;
        let entries = queue["failures"].as_array().ok_or("the failures")?;
        if let Some(entry) = entries.iter().find(|entry| entry["record"] == number) {
            return Ok(entry.clone());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("the registration is not refused".into());
        }
        tokio::time::sleep(PAUSE).await;
    }
}

/// Returns how many messages wait in the failures queue for their patient number.
async fn waiting(hospital: &Hospital) -> Result<usize, Box<dyn Error>> {
    let queue = hospital.operator("failures?lane=hl7v2").await?;
    let entries = queue["failures"].as_array().ok_or("the failures")?;
    let waits = |code: &str| code == "number-of-another-person";
    let codes = entries.iter().filter_map(|one| one["reason_code"].as_str());
    Ok(codes.filter(|code| waits(code)).count())
}

/// Has the index give [`NUMBER`] to [`FIRST`] until 2025 and to [`HOLDER`] from 2026 on.
async fn handed_on(hospital: &Hospital) -> Result<(), Box<dyn Error>> {
    let asked = format!("PID|1||{NUMBER}^^^&2.999.1.1&ISO^PI||{HOLDER}");
    // The index has each before the next is sent, as over the years.
    for (nth, period, patient, expected) in [
        (1, "^^20100101", FIRST, "Anna Eersteling 1940-01-01 female"),
        (2, "^^20100101^20251231", FIRST, ""),
        (3, "^^20260101", HOLDER, "Bram Tweedeling 1985-06-15 male"),
    ] {
        let taken = answer(hospital, &registration(nth, (NUMBER, period, patient))).await?;
        assert!(taken.contains("\rMSA|AA|"), "{taken}");
        let found = hospital.person(&asked, expected).await?;
        assert_eq!(expected, found, "{nth}: {}", hospital.queue().await?);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_is_held_while_the_index_refuses_a_registration_under_its_number()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            handed_on(hospital).await?;

            // The correction of a name with the result right behind it is not held.
            let renamed = "Tweedeling^Bram^Otto||19850615|M";
            let correction = registration(4, (NUMBER, "^^20260101", renamed));
            for message in [correction, result(5, (NUMBER, renamed))] {
                let taken = answer(hospital, &message).await?;
                assert!(taken.contains("\rMSA|AA|"), "{taken}");
            }

            // The index cannot tell whose the number is when the message does not say it.
            let third = registration(6, (NUMBER, "", THIRD));
            let taken = answer(hospital, &third).await?;
            assert!(taken.contains("\rMSA|AA|"), "the intake holds it: {taken}");
            let refused = refusal(hospital, NUMBER).await?;
            assert_eq!("feed-refused", refused["reason"], "{refused}");

            let before = hospital.everything().await?;
            for (nth, what, patient) in [
                (11, "the birth date", THIRD),
                (12, "the given name", "Tweedeling^Cas||19850615|M"),
                (13, "the sex", "Tweedeling^Bram||19850615|F"),
                (14, "nothing to compare", "Tweedeling||"),
            ] {
                let held = answer(hospital, &result(nth, (NUMBER, patient))).await?;
                assert!(held.contains("\rMSA|AE|"), "{what}: {held}");
                assert!(
                    held.contains("Nothing more of it is stored"),
                    "{what}: {held}"
                );
            }
            assert_eq!(before, hospital.everything().await?, "nothing is stored");
            assert_eq!(4, waiting(hospital).await?, "each waits for a person");

            let same = answer(hospital, &result(15, (NUMBER, HOLDER))).await?;
            assert!(same.contains("\rMSA|AA|"), "the one who has it: {same}");
            assert_ne!(before, hospital.everything().await?, "that one is stored");

            // The third person gets a number of their own.
            let own = "4850002";
            for message in [registration(16, (own, "", THIRD)), result(17, (own, THIRD))] {
                let taken = answer(hospital, &message).await?;
                assert!(taken.contains("\rMSA|AA|"), "{taken}");
            }
            let records = hospital.everything().await?.len();
            assert_eq!(before.len() + 1, records, "a record of their own");
            // A correction of the holder reaches the index in an A08 too, and ends the doubt.
            let born = "Tweedeling^Bram||19850616|M";
            let corrected = (NUMBER, "^^20260101", born);
            let corrected = message("ADT^A08^ADT_A01", 18, corrected, "PV1|1|N\r");
            for message in [corrected, result(19, (NUMBER, born))] {
                let taken = answer(hospital, &message).await?;
                assert!(taken.contains("\rMSA|AA|"), "nothing is open: {taken}");
            }
            Ok(())
        },
    ))
    .await
}

/// Somebody who shares nothing with a patient of [`ORDINARY`].
const STRANGER: &str = "Vreemdeling^Quirijn||19110411|M";

/// Those of [`ORDINARY`] that are stored without a warning and are held here: the same given names in
/// another order, and an initial. Twins can share both, and nobody knows yet whom the open question is
/// about: held is acceptable, stored with the wrong one is not.
/// `nothing_of_an_ordinary_patient_is_held` shows that they are stored where nothing is asked.
const OF_TWINS: [&str; 2] = ["two given names in one field", "an initial against a name"];

/// What an ordinary sender writes differently of the right patient. While a registration under the
/// number is refused, a result is held for what is told in a warning otherwise, and for what
/// twins can share.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_otherwise_a_warning_is_held_while_a_registration_is_refused()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "local",
        async |hospital: &mut Hospital| {
            let mut told = Vec::new();
            for (nth, (case, registered, named, warned)) in (20..).step_by(3).zip(ORDINARY) {
                let number = format!("48600{nth}");
                let written = |(name, rest): (&str, &str)| format!("{name}||{rest}");
                for (nth, patient) in [(nth, written(registered)), (nth + 1, STRANGER.to_owned())] {
                    let sent = registration(nth, (&number, "", &patient));
                    let taken = answer(hospital, &sent).await?;
                    assert!(taken.contains("\rMSA|AA|"), "{case}: {taken}");
                }
                refusal(hospital, &number).await?;
                let sent = result(nth + 2, (&number, &written(named)));
                let ack = answer(hospital, &sent).await?;
                let is_held = ack.contains("\rMSA|AE|");
                let is_in_doubt = !warned.is_empty() || OF_TWINS.contains(&case);
                assert_eq!(is_in_doubt, is_held, "{case}: {ack}");
                told.push((case, is_held));
            }
            let held = told.iter().filter(|(_, is_held)| *is_held).count();
            assert_eq!(
                (6, 10),
                (held, told.len()),
                "of the right patient: {told:?}"
            );
            Ok(())
        },
    ))
    .await
}

/// An allergy, as a registration brings it.
const ALLERGY: &str = "PV1|1|N\rAL1|1|DA|7980^Penicillin^RXNORM|SV^Severe^HL70128|Rash|20190504\r";

/// Returns the registration `event` numbered `nth` of `who`, with an allergy.
fn with_allergy(event: &str, nth: u32, who: (&str, &str, &str)) -> String {
    message(&format!("ADT^{event}^ADT_A05"), nth, who, ALLERGY)
}

/// The allergy of a registration goes to nobody else's record: each event that only registers, and
/// each difference from who has the number (#3869).
#[tokio::test(flavor = "multi_thread")]
async fn an_allergy_of_another_person_is_not_stored_with_the_one_who_has_the_number()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            handed_on(hospital).await?;
            let before = hospital.everything().await?;
            let mut wrong = Vec::new();
            let mut nth = 10;
            for event in ["A28", "A31", "A05"] {
                for (what, patient) in [
                    ("both", "Derdeling^Cas||19900302|M"),
                    ("the birth date", THIRD),
                    ("the given name", "Tweedeling^Cas||19850615|M"),
                    ("the sex", "Tweedeling^Bram||19850615|F"),
                ] {
                    nth += 1;
                    let sent = with_allergy(event, nth, (NUMBER, "", patient));
                    let ack = answer(hospital, &sent).await?;
                    // The second when the index decides whose the number is.
                    let is_told = ["Nothing more of it is stored", "Nothing of this is stored"];
                    let is_told = is_told.iter().any(|words| ack.contains(words));
                    if !ack.contains("\rMSA|AE|") || !is_told {
                        wrong.push(format!("{event}, {what}: {ack}"));
                    }
                }
            }
            let after = hospital.everything().await?;
            let is_same = before == after;
            assert!(
                wrong.is_empty() && is_same,
                "stored: {}, {wrong:#?}",
                !is_same
            );

            let queue = hospital.operator("failures?lane=hl7v2").await?;
            let entries = queue["failures"].as_array().ok_or("the failures")?;
            let told = entries.iter().filter(|one| {
                let reason = one["reason"].as_str().unwrap_or_default();
                reason.contains("The message holds: 1 AllergyIntolerance")
            });
            assert_eq!(12, told.count(), "each says what it holds: {queue}");
            assert!(!queue.to_string().contains("Penicillin"), "and no value");
            // An index that decides itself takes no word of an operator here.
            if index_decides(hospital).await {
                return Ok(());
            }
            said_the_same(hospital, entries, &before).await
        },
    ))
    .await
}

/// Has an operator say of the last of `entries` that both are one patient: sent again, its allergy
/// is stored.
async fn said_the_same(
    hospital: &Hospital,
    entries: &[Value],
    before: &BTreeMap<String, Vec<String>>,
) -> Result<(), Box<dyn Error>> {
    let last = entries.iter().find(|one| one["record"] == "RF-22");
    let id = &last.ok_or("the entry of the last message")?["id"];
    let body = json!({"ids": [id], "reason": "the sex was mistyped"});
    hospital.settled("failures/same-patient", &body).await?;
    let mistyped = (NUMBER, "", "Tweedeling^Bram||19850615|F");
    let taken = answer(hospital, &with_allergy("A05", 22, mistyped)).await?;
    assert!(taken.contains("\rMSA|AA|"), "{taken}");
    let after = hospital.everything().await?;
    assert_eq!(before.len(), after.len(), "no other record");
    assert_ne!(*before, after, "the allergy is stored");
    Ok(())
}

/// What a registration brings is stored for a patient nobody had, and for one whose correction the
/// index takes: the allergy waits for that, and no operator is asked.
#[tokio::test(flavor = "multi_thread")]
async fn an_allergy_of_a_new_or_a_corrected_patient_is_stored() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open_as(
        "authoritative",
        async |hospital: &mut Hospital| {
            for (nth, event) in (30..).step_by(3).zip(["A28", "A31", "A05"]) {
                let number = format!("48700{nth}");
                let before = hospital.everything().await?;
                let sent = with_allergy(event, nth, (&number, "", THIRD));
                let ack = answer(hospital, &sent).await?;
                assert!(ack.contains("\rMSA|AA|"), "{event}, a new patient: {ack}");
                let new = hospital.everything().await?;
                assert_eq!(
                    before.len() + 1,
                    new.len(),
                    "{event}: a record of their own"
                );

                // The birth date is corrected, and another allergy comes with it.
                let corrected = THIRD.replace("19900302", "19900203");
                let sent = with_allergy(event, nth + 1, (&number, "", &corrected));
                let sent = sent.replace("7980^Penicillin^RXNORM", "91935009^Allergy to peanut^SCT");
                let ack = answer(hospital, &sent).await?;
                assert!(ack.contains("\rMSA|AA|"), "{event}, a correction: {ack}");
                let after = hospital.everything().await?;
                assert_eq!(new.len(), after.len(), "{event}: the same record");
                assert_ne!(new, after, "{event}: the second allergy is stored");
            }
            assert_eq!(0, waiting(hospital).await?, "no operator is asked");
            Ok(())
        },
    ))
    .await
}
