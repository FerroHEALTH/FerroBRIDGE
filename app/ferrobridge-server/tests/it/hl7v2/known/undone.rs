// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter or a list of vaccinations that comes after a merge was undone, while one of them
//! still stands in the record of the other person.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::misfiled::{MISFILED, Misfiled, Scope};
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::record::{OTHER, Record, listed};
use super::{
    DOCUMENTS, INFLUENZA, LETTER, PATIENT, PNEUMOCOCCAL, Running, VACCINATIONS, lane, mdm, send,
    start, stored, vxu,
};
use crate::facade::{EHR_ID, ehr_body};
use crate::hl7v2::correction_record::moved::carried;
use crate::support::{PIX_PATH, pseudonym_answer};

/// The record of the patient after the merge was undone.
pub(super) const OWN_EHR: &str = "bbbbbbbb-0000-4000-8000-000000000002";

/// The pseudonym of the patient after the merge was undone.
pub(super) const OWN_PSEUDONYM: &str = "synthetic-pseudonym-2";

/// Has the identity source and the CDR know `patient` as a person with a record of
/// their own once the returned switch is on.
pub(super) async fn undoing(running: &Running, patient: &str) -> Arc<AtomicBool> {
    let undone = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&undone);
    let domain = running.facade.settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!("|{patient}")))
        .and(move |_: &Request| asked.load(Ordering::SeqCst))
        .respond_with(pseudonym_answer(&domain, OWN_PSEUDONYM))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(|request: &Request| {
            let query = request.url.query().unwrap_or_default();
            query.contains(OWN_PSEUDONYM)
        })
        .respond_with(
            ResponseTemplate::new(200).set_body_string(ehr_body().replace(EHR_ID, OWN_EHR)),
        )
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    undone
}

#[tokio::test]
async fn a_list_before_the_move_finds_the_dose_in_the_other_record() -> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let undone = undoing(&running, PATIENT).await;
    let list = |control| vxu(control, &[("V-1", &[INFLUENZA])]);
    let answer = send(&running, &list("M-1")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    assert_eq!(vec![1], stored(&running).await?, "in the merged record");

    undone.store(true, Ordering::SeqCst);
    for control in ["M-2", "M-3"] {
        let (code, errors) = send(&running, &list(control)).await?;
        assert_eq!("AA", code, "{errors:?}");
        let [error] = errors.as_slice() else {
            return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
        };
        assert!(
            error.contains("RXA^1") && error.contains("record of another person"),
            "{error}"
        );
        assert!(!error.contains(PATIENT), "no value is told: {error}");
    }
    let own = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(own.is_empty(), "the dose is not stored a second time");
    assert_eq!(vec![1], stored(&running).await?, "and it stands as it was");
    running.stop().await
}

/// A changed vaccination, or another one under its number, is not the one that waits: it
/// is told, and its sender keeps a message that brings nothing else.
#[tokio::test]
async fn a_changed_dose_before_the_move_is_told_and_kept_by_its_sender()
-> Result<(), Box<dyn Error>> {
    let running = start(VACCINATIONS).await?;
    let undone = undoing(&running, PATIENT).await;
    let list = vxu("M-1", &[("V-1", &[INFLUENZA]), ("V-2", &[PNEUMOCOCCAL])]);
    let answer = send(&running, &list).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);
    undone.store(true, Ordering::SeqCst);

    let lot = INFLUENZA.replace("LOT-1", "LOT-9");
    let vaccine = INFLUENZA.replace("141^Influenza, seasonal, injectable", "20^Another");
    for (control, other) in [("M-2", &lot), ("M-3", &lot), ("M-4", &vaccine)] {
        let (code, errors) = send(&running, &vxu(control, &[("V-1", &[other])])).await?;
        assert_eq!("AR", code, "{control}: {errors:?}");
        let [error] = errors.as_slice() else {
            return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
        };
        assert!(
            error.contains("ORC^1^3") && error.contains("was not stored: one with the same"),
            "{error}"
        );
        assert!(!error.contains("LOT-"), "no value is told: {error}");
    }

    let beside = vxu("M-5", &[("V-1", &[&lot]), ("V-2", &[PNEUMOCOCCAL])]);
    let (code, errors) = send(&running, &beside).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(2, errors.len(), "{errors:?}");
    for (place, why) in [
        ("ORC^1^3", "was not stored: one with the same"),
        ("RXA^2", "was not stored again"),
    ] {
        assert!(
            errors
                .iter()
                .any(|error| error.contains(place) && error.contains("|W|") && error.contains(why)),
            "{place}: {errors:?}"
        );
    }
    let own = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(
        own.is_empty(),
        "nothing is stored beside the one that waits"
    );
    assert_eq!(vec![2], stored(&running).await?, "which stands as it was");
    running.stop().await
}

/// Asserts that `answer` is one `AR` whose error says `why`, and names no value.
fn waits((code, errors): &(String, Vec<String>), why: &str) {
    assert_eq!("AR", code, "{errors:?}");
    assert!(
        errors.iter().any(|error| error.contains(why)),
        "{why}: {errors:?}"
    );
    for value in [PATIENT, OTHER, "DOC-0087", "LOT-"] {
        assert!(
            errors.iter().all(|error| !error.contains(value)),
            "no value is told: {errors:?}"
        );
    }
}

/// A letter that came in under the number of one patient stands in the record of the other,
/// and no check has listed it yet (#3606).
#[tokio::test]
async fn a_letter_of_another_person_is_not_changed_before_the_check() -> Result<(), Box<dyn Error>>
{
    let running = start(DOCUMENTS).await?;
    let undone = undoing(&running, PATIENT).await;
    let letter = |control: &str, status: &str| mdm(control, ("DOC-0087", "", status), &[LETTER]);
    let answer = send(&running, &letter("M-1", "DI")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);

    undone.store(true, Ordering::SeqCst);
    for (control, status, patient) in [
        ("M-2", "AU", OTHER),
        ("M-3", "DI", OTHER),
        ("M-4", "AU", PATIENT),
        ("M-5", "DI", PATIENT),
    ] {
        let message = letter(control, status).replace(PATIENT, patient);
        let answer = send(&running, &message).await?;
        waits(&answer, "separated again");
        waits(&answer, "TXA^1^12");
    }
    // The sender never got the answer to the first one.
    let answer = send(&running, &letter("M-1", "DI")).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer, "it is stored");
    assert_eq!(vec![1], stored(&running).await?, "the letter is unchanged");
    let own = running
        .requests("POST", &format!("/ehr/{OWN_EHR}/contribution"))
        .await;
    assert!(own.is_empty(), "and none is stored beside it");

    let another = mdm("M-6", ("DOC-0088", "", "DI"), &[LETTER]).replace(PATIENT, OTHER);
    let answer = send(&running, &another).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer, "their own letter");
    assert_eq!(vec![1, 1], stored(&running).await?);
    running.stop().await
}

/// The patient whose record holds the vaccination of another person had the same one, or one
/// that looks like a correction of it (#3606).
#[tokio::test]
async fn a_dose_beside_that_of_another_person_waits_and_the_rest_is_stored()
-> Result<(), Box<dyn Error>> {
    const WHY: &str = "belongs to another person";
    let running = start(VACCINATIONS).await?;
    let undone = undoing(&running, PATIENT).await;
    let answer = send(&running, &vxu("M-1", &[("V-1", &[INFLUENZA])])).await?;
    assert_eq!((String::from("AA"), Vec::new()), answer);

    undone.store(true, Ordering::SeqCst);
    let lot = INFLUENZA.replace("LOT-1", "LOT-9");
    for (control, dose) in [("M-2", lot.as_str()), ("M-3", INFLUENZA)] {
        let message = vxu(control, &[("V-1", &[dose])]).replace(PATIENT, OTHER);
        waits(&send(&running, &message).await?, WHY);
    }
    assert_eq!(vec![1], stored(&running).await?, "nothing is changed");

    let list = vxu("M-4", &[("V-1", &[&lot]), ("V-2", &[PNEUMOCOCCAL])]);
    let (code, errors) = send(&running, &list.replace(PATIENT, OTHER)).await?;
    assert_eq!("AA", code, "{errors:?}");
    let [error] = errors.as_slice() else {
        return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
    };
    assert!(error.contains("|W|") && error.contains(WHY), "{error}");
    assert_eq!(vec![1, 1], stored(&running).await?, "the rest is stored");
    running.stop().await
}

/// Listed by the check or not, nothing changes the letter or the vaccination. Once it was
/// moved, each patient has their own.
#[tokio::test]
async fn once_it_was_moved_each_patient_has_their_own() -> Result<(), Box<dyn Error>> {
    let signed = |control: &str| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    let dictated = |control: &str| mdm(control, ("DOC-0087", "", "DI"), &[LETTER]);
    let given = |control: &str| vxu(control, &[("V-1", &[INFLUENZA])]);
    let of_other = |message: String| message.replace(PATIENT, OTHER);
    // The other one has a record of their own, by which the check knows whose it is.
    let letter = mdm("M-0", ("DOC-0080", "", "AU"), &[LETTER]);
    let dose = vxu("M-0", &[("V-9", &[PNEUMOCOCCAL])]);
    let letters = ("hl7v2-document", [letter, dictated("M-1"), signed("M-2")]);
    let doses = ("hl7v2-vaccination", [dose, given("M-1"), given("M-2")]);
    for (set, [own, first, next]) in [letters, doses] {
        let Some((_postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(());
        };
        let map = Arc::new(StateStore::open(&store).await?);
        let started = Record::shipping_all(&[set], (lane(), None), map).await?;
        let record = started.ok_or("the harness is admitted")?;
        let (code, errors) = record.answered(&of_other(own)).await?;
        assert_eq!("AA", code, "{set}: {errors:?}");
        let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
        let (code, errors) = record.answered(&first).await?;
        assert_eq!("AA", code, "{set}: {errors:?}");
        drop(merge);

        let theirs = of_other(next.replace("M-2", "M-3"));
        let misfiled = Misfiled::open(Arc::clone(&record.facade), &store).await?;
        for is_listed in [false, true] {
            if is_listed {
                assert_eq!(1, misfiled.check(Scope::Reached(&[])).await?.misfiled);
            }
            let (code, errors) = record.answered(&theirs).await?;
            assert_eq!("AR", code, "{set}, listed {is_listed}: {errors:?}");
            assert_eq!(vec![2], record.held().await?, "{set}, listed {is_listed}");
        }

        carried(&record.facade, &store).await?;
        for (message, held) in [(&next, vec![1, 1]), (&theirs, vec![2, 1])] {
            let (code, errors) = record.answered(message).await?;
            assert_eq!("AA", code, "{set}: {errors:?}");
            assert_eq!(held, record.held().await?, "{set}");
        }
    }
    Ok(())
}

/// Two departments number their letters alike. While a person decides about the letter one
/// patient has in the record of the other, a third patient has nothing to wait for, and the
/// next version waits under each number of the patient it is of.
#[tokio::test]
async fn a_letter_waits_for_the_patient_it_can_be_of_and_for_nobody_else()
-> Result<(), Box<dyn Error>> {
    /// A second number of the patient.
    const NATIONAL: &str = "synthetic-subject-0003";
    let letter = |control: &str, status: &str, patient: &str| {
        mdm(control, ("DOC-0087", "", status), &[LETTER]).replace(PATIENT, patient)
    };
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let map = Arc::new(StateStore::open(&store).await?);
    let started = Record::shipping_all(&["hl7v2-document"], (lane(), None), map).await?;
    let record = started.ok_or("the harness is admitted")?;
    let own = mdm("M-0", ("DOC-0080", "", "AU"), &[LETTER]).replace(PATIENT, OTHER);
    let index = &record.answering.0;
    let (code, errors) = record.answered(&own).await?;
    assert_eq!("AA", code, "{errors:?}");
    let merge = crate::support::merged(index, (OTHER, PATIENT)).await;
    let (code, errors) = record.answered(&letter("M-1", "DI", PATIENT)).await?;
    assert_eq!("AA", code, "{errors:?}");
    drop(merge);
    let _one_patient = crate::support::merged(index, (PATIENT, NATIONAL)).await;

    let misfiled = Misfiled::open(Arc::clone(&record.facade), &store).await?;
    for (is_listed, third, controls, held) in [
        (false, "synthetic-subject-0004", ["M-2", "M-3"], vec![2, 1]),
        (
            true,
            "synthetic-subject-0005",
            ["M-4", "M-5"],
            vec![2, 1, 1],
        ),
    ] {
        if is_listed {
            assert_eq!(1, misfiled.check(Scope::Reached(&[])).await?.misfiled);
        }
        let [of_third, of_patient] = controls;
        let (code, errors) = record.answered(&letter(of_third, "DI", third)).await?;
        assert_eq!("AA", code, "listed {is_listed}: {errors:?}");
        assert_eq!(held, record.held().await?, "listed {is_listed}");
        let next = letter(of_patient, "AU", NATIONAL);
        let (code, errors) = record.answered(&next).await?;
        assert_eq!("AR", code, "listed {is_listed}: {errors:?}");
        assert_eq!(held, record.held().await?, "listed {is_listed}");
    }
    Ok(())
}

/// A person leaves the vaccination of an undone merge where it stands (*Leave it here*), so it
/// is the one the next list of that patient brings (#3699).
#[tokio::test]
async fn the_entry_of_a_dose_that_was_left_closes_with_the_next_list() -> Result<(), Box<dyn Error>>
{
    const WAITS: &str = "vaccination-awaits-decision";
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let map = Arc::new(StateStore::open(&store).await?);
    let settings = (lane(), Some(Arc::clone(&queue)));
    let started = Record::shipping_all(&["hl7v2-vaccination"], settings, map).await?;
    let record = started.ok_or("the harness is admitted")?;
    let own = vxu("M-0", &[("V-9", &[PNEUMOCOCCAL])]).replace(PATIENT, OTHER);
    assert_eq!("AA", record.answered(&own).await?.0);
    let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    assert_eq!("AA", record.answered(&first).await?.0);
    drop(merge);

    let misfiled = Misfiled::open(Arc::clone(&record.facade), &store).await?;
    assert_eq!(1, misfiled.check(Scope::Reached(&[])).await?.misfiled);
    let theirs = |control: &str| first.replace("M-1", control).replace(PATIENT, OTHER);
    let (code, errors) = record.answered(&theirs("M-2")).await?;
    assert_eq!("AR", code, "{errors:?}");
    let states = async || -> Result<Vec<State>, Box<dyn Error>> {
        let entries = listed(&queue).await?.into_iter();
        let waiting = entries.filter(|one| one.reason_code == WAITS);
        Ok(waiting.map(|one| one.state).collect())
    };
    assert_eq!(vec![State::NeedsDecision], states().await?);

    sqlx::query("UPDATE failure SET state = 'dismissed' WHERE reason_code = $1")
        .bind(MISFILED)
        .execute(store.pool())
        .await?;
    let (code, errors) = record.answered(&theirs("M-3")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(vec![2], record.held().await?, "nothing is stored again");
    assert_eq!(vec![State::Resolved], states().await?, "it asks no more");
    Ok(())
}
