// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies of a patient who was merged into another one, and of two who were
//! separated again (#3531, #3533): whatever becomes of an allergy, the visit beside it
//! is stored, and nothing is stored twice. The cases run over the reference CDR. No
//! specification governs where a change goes: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::visit::stored::PROFILE;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::misfiled::{MISFILED, Misfiled, Scope};
use serde_json::json;

use super::super::record::{OTHER, Record, listed};
use super::super::{PATIENT, lane, message};
use super::{PEANUT, PENICILLIN, SET, adt, held};

/// Returns the message `control` of `event` that says where the visit `number` of
/// `patient` is, with `allergies`.
fn visit(
    (event, control, patient): (&str, &str, &str),
    (number, ward): (&str, &str),
    allergies: &[&str],
) -> String {
    let place = format!(
        "PV1|1|I|{ward}^ROOM-1^BED-1{}{number}{}202612040845+0100",
        "|".repeat(16),
        "|".repeat(25)
    );
    let hour = control.rsplit('-').next().unwrap_or_default();
    let event_at = format!("EVN||20261204{hour}0000+0100");
    let mut body = vec![event_at.as_str(), place.as_str()];
    body.extend(allergies);
    let kind = format!("ADT^{event}^ADT_A01");
    message((&kind, control, patient), &body)
}

#[tokio::test]
async fn an_allergy_of_the_other_record_never_refuses_the_visit() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = lane();
    lane.source()["profiles"]["Encounter"] = json!(PROFILE);
    let settings = (lane, Some(Arc::clone(&queue)));
    let sets = [SET, "hl7v2-visit"];
    let map = Arc::new(MemoryStore::default());
    let started = Record::shipping_all(&sets, settings, map).await?;
    let record = started.ok_or("the harness is admitted")?;
    for (at, place, allergies) in [
        (
            ("A01", "V-10", PATIENT),
            ("VISIT-0", "WARD-0"),
            &[PENICILLIN][..],
        ),
        (("A01", "V-11", OTHER), ("VISIT-1", "WARD-1"), &[]),
    ] {
        let (code, errors) = record.answered(&visit(at, place, allergies)).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    let _merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    let hives = PENICILLIN.replace("Rash", "Hives");
    for (at, place, records) in [
        (("A08", "V-12", OTHER), ("VISIT-1", "WARD-5"), vec![2, 2]),
        (("A01", "V-13", OTHER), ("VISIT-2", "WARD-7"), vec![3, 2]),
    ] {
        let (code, errors) = record
            .answered(&visit(at, place, &[&hives, PEANUT]))
            .await?;
        assert_eq!("AA", code, "{errors:?}");
        assert!(
            (errors.iter())
                .any(|one| one.contains("AL1^1^3") && one.contains("the other record of a merged")),
            "{errors:?}"
        );
        assert_eq!(records, record.held().await?, "{place:?}");
        let query = "SELECT c FROM EHR e CONTAINS COMPOSITION c";
        let stands = record.rows(query).await?;
        assert!(
            stands.iter().any(|one| one.to_string().contains(place.1)),
            "the patient is at {}",
            place.1
        );
        let allergies = held(&record).await?;
        assert_eq!(2, allergies.len(), "{allergies:?}");
        assert!(
            (allergies.iter()).any(|(at, of)| at.ends_with("::1") && of.contains("Rash")),
            "the allergy is unchanged: {allergies:?}"
        );
    }
    let mut open = listed(&queue).await?;
    open.retain(|one| one.reason_code == "allergy-in-other-record");
    let [one] = open.as_slice() else {
        return Err(format!("one entry: {open:?}").into());
    };
    assert_eq!((State::NeedsDecision, 2), (one.state, one.tries));
    Ok(())
}

#[tokio::test]
async fn a_message_of_allergies_alone_changes_one_where_it_stands() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::shipping(SET, None).await? else {
        return Ok(());
    };
    for (control, patient, allergy) in [("A-10", PATIENT, PENICILLIN), ("A-11", OTHER, PEANUT)] {
        let (code, errors) = record
            .answered(&adt((control, 10, patient), &[allergy]))
            .await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    let _merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    let hives = PENICILLIN.replace("Rash", "Hives");
    let (code, errors) = record
        .answered(&adt(("A-12", 12, OTHER), &[&hives, PEANUT]))
        .await?;
    assert_eq!("AA", code, "{errors:?}");
    let stands = held(&record).await?;
    assert!(
        (stands.iter())
            .any(|(at, of)| at.ends_with("::2") && of.contains("7980") && of.contains("Hives")),
        "{stands:?}"
    );
    assert_eq!(vec![1, 1], record.held().await?);
    Ok(())
}

/// Penicillin of one patient is stored in the record of another while the two are one.
/// The other one is allergic to it too, in the same words.
#[tokio::test]
async fn an_allergy_goes_with_its_patient_after_an_undone_merge() -> Result<(), Box<dyn Error>> {
    const WAITS: &str = "two patients were separated again";
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let map = Arc::new(StateStore::open(&store).await?);
    let settings = (lane(), Some(Arc::clone(&queue)));
    let started = Record::shipping_all(&[SET], settings, map).await?;
    let record = started.ok_or("the harness is admitted")?;
    let sent = async |hour: u8, patient: &str, allergies: &[&str]| {
        let control = format!("A-{hour}");
        let (code, errors) = record
            .answered(&adt((&control, hour, patient), allergies))
            .await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
        Ok::<_, Box<dyn Error>>(errors.join("\n"))
    };
    sent(10, OTHER, &[PEANUT]).await?;
    let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    sent(11, PATIENT, &[PENICILLIN]).await?;
    assert_eq!(vec![2], record.held().await?, "in the merged record");
    drop(merge);

    let misfiled = Misfiled::open(Arc::clone(&record.facade), &store).await?;
    let hives = PENICILLIN.replace("Rash", "Hives");
    // It waits before the check has listed it as well as after (#3391).
    for first in [12, 16] {
        if first == 16 {
            let checked = misfiled.check(Scope::Reached(&[])).await?;
            assert_eq!(1, checked.misfiled, "{checked:?}");
        }
        for (hour, patient, allergies) in [
            (first, OTHER, &[PEANUT, PENICILLIN][..]),
            (first + 1, PATIENT, &[PENICILLIN]),
            (first + 2, PATIENT, &[&hives]),
            (first + 3, OTHER, &[PEANUT, &hives]),
        ] {
            let told = sent(hour, patient, allergies).await?;
            assert!(told.contains(WAITS), "{hour}: {told}");
            assert_eq!(vec![2], record.held().await?, "{hour}: nothing is stored");
        }
    }

    let page = queue
        .page(&Filter {
            states: vec![State::NeedsDecision],
            lane: Some(Lane::PatientRecord),
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let mut open = page.failures.iter();
    let found = open.find(|failure| failure.reason_code == MISFILED);
    let targets = queue.targets(&[found.ok_or("an entry")?.id]).await?;
    let target = targets.first().ok_or("the entry is there")?;
    let decided = ("operator-test", "two persons after all");
    misfiled.carry(&target.record_key, decided).await?;
    assert_eq!(vec![1, 1], record.held().await?, "each has one");

    let told = sent(20, PATIENT, &[PENICILLIN]).await?;
    assert!(!told.contains(WAITS), "{told}");
    assert_eq!(vec![1, 1], record.held().await?, "it is not stored again");
    let told = sent(21, OTHER, &[PEANUT, PENICILLIN]).await?;
    assert!(!told.contains(WAITS), "{told}");
    assert_eq!(vec![2, 1], record.held().await?, "the other one has it too");
    let mut waited = listed(&queue).await?;
    waited.retain(|one| one.reason_code == "allergy-awaits-decision");
    assert_eq!(2, waited.len(), "{waited:?}");
    assert!(
        waited.iter().all(|one| one.state == State::Resolved),
        "{waited:?}"
    );

    sent(22, PATIENT, &[&hives]).await?;
    let stands = held(&record).await?;
    assert!(
        (stands.iter()).any(|(at, of)| at.ends_with("::2") && of.contains("Hives")),
        "the copy is the bridge's own to change: {stands:?}"
    );
    let delete = "IAM|1|DA|7980^Penicillin^RXNORM|||D";
    sent(23, PATIENT, &[delete]).await?;
    assert_eq!(vec![2], record.held().await?, "the other one keeps theirs");
    Ok(())
}
