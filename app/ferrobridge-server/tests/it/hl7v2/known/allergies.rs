// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the reference CDR holds of the allergies ADT messages repeat, change and
//! delete (#3406), through the shipped `hl7v2-allergy` set. The cases run only
//! when `FERROBRIDGE_E2E=1` admits the harness. HL7 v2.5.1 §2.10.4, §3.4.6 and
//! §3.4.7 say what each segment does; every message here is invented.

mod again;
mod answered;
mod apart;
mod kept_out;
mod moved_number;
mod next_holder;
mod refused;
mod refused_again;
mod replicas;
mod unbound;
mod unnamed;

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use serde_json::Value;

use super::record::{Record, listed};
use super::{PATIENT, message};

/// The set.
const SET: &str = "hl7v2-allergy";

/// An allergy with a severity, a reaction and a date.
const PENICILLIN: &str = "AL1|1|DA|7980^Penicillin^RXNORM|SV^Severe^HL70128|Rash|20190504";

/// Another one.
const PEANUT: &str = "AL1|2|FA|91935009^Allergy to peanut^SCT|MO|Hives";

/// The first one, stated under a number by a message of changes.
const NUMBERED: &str = "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|A|77^NORTH";

/// Returns the ADT message `control` about `patient`, recorded at the `hour`,
/// with `allergies`.
fn adt((control, hour, patient): (&str, u8, &str), allergies: &[&str]) -> String {
    let event = format!("EVN||20261204{hour:02}0000+0100");
    let is_change = allergies.iter().any(|one| one.starts_with("IAM"));
    let kind = if is_change {
        "ADT^A60^ADT_A60"
    } else {
        "ADT^A08^ADT_A01"
    };
    let mut body = vec![event.as_str(), "PV1|1|N"];
    body.extend(allergies);
    message((kind, control, patient), &body)
}

/// Sends the allergies of each of `messages` in turn, one hour after the other,
/// and returns what the sender was told of the last.
async fn sent(record: &Record, messages: &[&[&str]]) -> Result<String, Box<dyn Error>> {
    let mut told = String::new();
    for (hour, allergies) in (10_u8..).zip(messages) {
        let control = format!("A-{hour}");
        let (code, errors) = record
            .answered(&adt((&control, hour, PATIENT), allergies))
            .await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
        told = errors.join("\n");
    }
    Ok(told)
}

/// Returns each allergy the CDR holds, with its version.
async fn held(record: &Record) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let query = "SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c CONTAINS EVALUATION x[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]";
    let mut held: Vec<(String, String)> = (record.rows(query).await?.iter())
        .filter_map(|row| Some((row[0].as_str()?.to_owned(), row[1].to_string())))
        .collect();
    held.sort();
    Ok(held)
}

/// The pseudonym the index gives the patient, by which their record is searched.
fn pseudonym() -> String {
    crate::support::pseudonym_of(crate::support::SOURCE_DOMAIN, PATIENT)
}

/// Whether each of `versions` is the first of its composition.
fn are_first(held: &[(String, String)]) -> bool {
    held.iter().all(|(version, _)| version.ends_with("::1"))
}

#[tokio::test]
async fn a_list_that_comes_again_is_stored_once_and_grows() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    let told = sent(&record, &[&[PENICILLIN]]).await?;
    assert!(told.contains("AL1^1^4"), "the severity is no data: {told}");
    let first = held(&record).await?;
    let [(_, composition)] = first.as_slice() else {
        return Err(format!("{} allergies, not one", first.len()).into());
    };
    for part in ["7980", "Rash", "2019-05-04", "SV, Severe", "AL1|1|DA|"] {
        assert!(composition.contains(part), "{part}: {composition}");
    }
    // The other one comes first, so the place in the list says nothing.
    let (peanut, penicillin) = (PEANUT, PENICILLIN);
    sent(
        &record,
        &[
            &[PENICILLIN],
            &[penicillin],
            &[peanut, penicillin],
            &[penicillin, peanut],
        ],
    )
    .await?;
    let both = held(&record).await?;
    assert_eq!(2, both.len(), "{both:?}");
    assert!(are_first(&both), "no new version: {both:?}");
    Ok(())
}

#[tokio::test]
async fn an_allergy_goes_out_over_fhir() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    sent(&record, &[&[PENICILLIN]]).await?;
    let found = record
        .read(&format!(
            "AllergyIntolerance?patient=Patient/{}",
            pseudonym()
        ))
        .await?;
    let allergy = &found["entry"][0]["resource"];
    assert_eq!("7980", allergy["code"]["coding"][0]["code"], "{found}");
    let reaction = &allergy["reaction"][0]["manifestation"][0]["text"];
    assert_eq!("Rash", reaction, "{found}");
    assert_eq!(Value::Null, allergy["criticality"], "nobody stated one");
    Ok(())
}

#[tokio::test]
async fn a_changed_allergy_is_a_new_version_and_one_left_out_stays() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    let itch = PENICILLIN.replace("Rash", "Itch");
    sent(&record, &[&[PENICILLIN, PEANUT], &[&itch, PEANUT]]).await?;
    let both = held(&record).await?;
    assert_eq!(2, both.len(), "{both:?}");
    let changed: Vec<&(String, String)> = (both.iter())
        .filter(|(version, _)| version.ends_with("::2"))
        .collect();
    let [(_, composition)] = changed.as_slice() else {
        return Err(format!("one of them changed: {both:?}").into());
    };
    assert!(composition.contains("Itch") && !composition.contains("Rash"));

    let told = record
        .answered(&adt(("A-20", 20, PATIENT), &[&itch]))
        .await?;
    assert!(
        told.1.iter().any(|one| one.contains("leaves out")),
        "{told:?}"
    );
    assert_eq!(both, held(&record).await?, "nothing is deleted");

    // What an older message says does not come back.
    let told = record
        .answered(&adt(("A-08", 8, PATIENT), &[PENICILLIN]))
        .await?;
    assert!(told.1.iter().any(|one| one.contains("older")), "{told:?}");
    assert_eq!(both, held(&record).await?);
    Ok(())
}

#[tokio::test]
async fn an_action_code_changes_or_deletes_its_own_allergy() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    let peanut = "IAM|2|FA|91935009^Allergy to peanut^SCT|MO|Hives|A|78^NORTH";
    let itch = NUMBERED.replace("Rash|A", "Itch|U");
    sent(&record, &[&[NUMBERED, peanut], &[&itch]]).await?;
    let both = held(&record).await?;
    assert_eq!(2, both.len(), "{both:?}");
    assert!(
        both.iter()
            .any(|(at, of)| at.ends_with("::2") && of.contains("Itch"))
    );

    let delete = "IAM|1|||||D|77^NORTH";
    for control in ["A-20", "A-21"] {
        let (code, errors) = record
            .answered(&adt((control, 20, PATIENT), &[delete]))
            .await?;
        assert_eq!(
            ("AA", true),
            (code.as_str(), errors.is_empty()),
            "{errors:?}"
        );
        let left = held(&record).await?;
        let [(_, composition)] = left.as_slice() else {
            return Err(format!("the other one stays: {left:?}").into());
        };
        assert!(composition.contains("91935009"), "{composition}");
    }

    let unknown = NUMBERED.replace("|A|77", "|U|99");
    let (code, errors) = record
        .answered(&adt(("A-22", 22, PATIENT), &[&unknown]))
        .await?;
    assert_eq!("AA", code);
    assert!(
        errors.iter().any(|one| one.contains("never got")),
        "{errors:?}"
    );
    assert_eq!(
        1,
        held(&record).await?.len(),
        "it is not stored as a new one"
    );
    Ok(())
}

#[tokio::test]
async fn what_a_clinician_corrected_is_told_and_never_overwritten() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    sent(&record, &[&[PENICILLIN]]).await?;
    record.correct("Rash", "Anaphylaxis").await?;
    let corrected = held(&record).await?;
    let itch = PENICILLIN.replace("Rash", "Itch");
    for (control, allergy) in [("A-11", PENICILLIN), ("A-12", itch.as_str())] {
        let (code, errors) = record
            .answered(&adt((control, 12, PATIENT), &[allergy]))
            .await?;
        assert_eq!("AA", code);
        assert!(
            errors.iter().any(|one| one.contains("changed or removed")),
            "{errors:?}"
        );
        assert_eq!(corrected, held(&record).await?, "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn no_known_allergies_is_no_allergy_and_is_told() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    for (index, none) in [
        "AL1|1||716186003^No known allergy^SCT",
        "AL1|1||^NKDA",
        "AL1|1||NKA^No known allergies^L|U",
    ]
    .into_iter()
    .enumerate()
    {
        let control = format!("N-{index}");
        let (code, errors) = record
            .answered(&adt((&control, 10, PATIENT), &[none, PEANUT]))
            .await?;
        assert_eq!("AA", code, "{none}: {errors:?}");
        assert!(
            (errors.iter()).any(|one| one.contains("AL1^1") && one.contains("not stored")),
            "{none}: {errors:?}"
        );
        let stands = held(&record).await?;
        assert_eq!(1, stands.len(), "the other one alone: {none}");
    }
    Ok(())
}

#[tokio::test]
async fn one_allergy_of_two_patients_is_one_of_each() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    for (control, patient) in [
        ("P-1", PATIENT),
        ("P-2", "synthetic-subject-0002"),
        ("P-3", PATIENT),
    ] {
        let (code, errors) = record
            .answered(&adt((control, 10, patient), &[PENICILLIN]))
            .await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
    }
    assert_eq!(vec![1, 1], record.held().await?);
    Ok(())
}

/// An IAM that calls penicillin suspected or inactive (HL7 table 0438).
fn with_status(status: &str) -> String {
    format!("IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|A|77^NORTH||||||||||{status}")
}

#[tokio::test]
async fn a_list_never_makes_a_doubted_allergy_active() -> Result<(), Box<dyn Error>> {
    for (status, display) in [("S", "suspect"), ("I", "confirmed but inactive")] {
        let Some(record) = Record::shipping(SET, None).await? else {
            return Ok(());
        };
        let list = "AL1|1|DA|7980^Penicillin^RXNORM|SV^Severe^HL70128|Rash";
        sent(&record, &[&[&with_status(status)]]).await?;
        let stated = held(&record).await?;
        let told = sent(&record, &[&[&with_status(status)], &[list], &[list]]).await?;
        assert!(!told.contains("not stored"), "{told}");
        assert_eq!(stated, held(&record).await?, "the same list writes nothing");

        let itch = list.replace("Rash", "Itch");
        let (code, errors) = record
            .answered(&adt(("A-20", 20, PATIENT), &[&itch]))
            .await?;
        assert_eq!("AA", code);
        assert!(
            errors.iter().any(|one| one.contains("this list differs")),
            "{errors:?}"
        );
        assert_eq!(stated, held(&record).await?, "nor one that differs");
        let found = record
            .read(&format!(
                "AllergyIntolerance?patient=Patient/{}",
                pseudonym()
            ))
            .await?;
        let allergy = &found["entry"][0]["resource"];
        assert_eq!(Value::Null, allergy["clinicalStatus"], "{allergy}");
        let note = allergy["note"].to_string();
        assert!(note.contains(&format!("{status}, {display}")), "{note}");
    }
    Ok(())
}

#[tokio::test]
async fn an_iam_after_a_list_is_a_new_version_with_its_doubt() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    sent(&record, &[&[PENICILLIN], &[&with_status("S")]]).await?;
    let stands = held(&record).await?;
    let [(version, composition)] = stands.as_slice() else {
        return Err(format!("{} allergies, not one", stands.len()).into());
    };
    assert!(version.ends_with("::2"), "{version}");
    assert!(composition.contains("S, suspect"), "{composition}");
    Ok(())
}

/// Penicillin is stated at 10:00 and again at 12:00; what was sent at 11:00 comes last.
#[tokio::test]
async fn what_arrives_late_never_takes_back_what_was_said_again() -> Result<(), Box<dyn Error>> {
    let delete = NUMBERED.replace("|A|77^NORTH", "|D");
    let itch = PENICILLIN.replace("Rash", "Itch");
    for late in [delete.as_str(), itch.as_str()] {
        let Some(record) = Record::shipping(SET, None).await? else {
            return Ok(());
        };
        for (control, hour) in [("A-10", 10), ("A-12", 12)] {
            let message = adt((control, hour, PATIENT), &[PENICILLIN]);
            assert_eq!("AA", record.answered(&message).await?.0, "{control}");
        }
        let before = held(&record).await?;
        assert!(are_first(&before) && before.len() == 1, "{before:?}");
        let (code, errors) = record
            .answered(&adt(("A-11", 11, PATIENT), &[late]))
            .await?;
        assert_eq!("AA", code);
        assert!(
            errors.iter().any(|one| one.contains("older")),
            "{late}: {errors:?}"
        );
        assert_eq!(before, held(&record).await?, "{late}");
    }
    Ok(())
}

#[tokio::test]
async fn a_message_that_deletes_and_states_an_allergy_changes_nothing() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::shipping(SET, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let add = NUMBERED.replace("|A|77^NORTH", "|A");
    let delete = NUMBERED.replace("|A|77^NORTH", "|D");
    sent(&record, &[&[&add]]).await?;
    let before = held(&record).await?;
    let (code, errors) = record
        .answered(&adt(("A-20", 20, PATIENT), &[&delete, &add]))
        .await?;
    assert_eq!("AA", code);
    for place in ["IAM^1^6", "IAM^2^6"] {
        assert!(
            (errors.iter()).any(|one| one.contains(place) && one.contains("deletes this allergy")),
            "{place}: {errors:?}"
        );
    }
    assert_eq!(before, held(&record).await?);
    let open = listed(&queue).await?;
    assert!(
        open.iter()
            .any(|one| one.reason_code == "allergy-contradicted"),
        "{open:?}"
    );
    Ok(())
}
