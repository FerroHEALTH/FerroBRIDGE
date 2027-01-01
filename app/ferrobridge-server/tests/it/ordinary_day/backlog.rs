// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Messages sent without a pause, as an interface engine sends what it kept in an outage, over the
//! whole bridge with a CDR and a patient index (#3813).

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_testkit::containers;
use serde_json::json;

use super::hospital::{self, Hospital, PAUSE, WAIT};
use super::one_question::index_decides;
use super::removed::{LETTER, VISIT, landed, of, pid, registration, result, taken};

/// A merge right behind the registrations of its two patients, eight times, each followed by a
/// result under the number that ended: every message is taken, the merge is applied and nothing
/// waits for a person.
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_right_behind_its_registrations_is_applied() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        for nth in 1..=8 {
            let (old, new) = (format!("47020{nth}1"), format!("47020{nth}2"));
            taken(hospital, &registration(&[&old], &format!("REG-{old}"))).await?;
            taken(hospital, &registration(&[&new], &format!("REG-{new}"))).await?;
            let merge = format!(
                "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130130000||ADT^A40^ADT_A39|MERGE-{nth}|P|2.5.1\rEVN||20261130130000\r{}\rMRG|{old}^^^&2.999.1.1&ISO^PI\r",
                pid(&[&new])
            );
            taken(hospital, &merge).await?;
            taken(hospital, &result(&old, nth)).await?;
            let retired = hospital.person(&pid(&[&old]), "").await?;
            assert_eq!("", retired, "round {nth}: the index has the merge");
            let under: BTreeSet<String> = [
                landed(hospital, &result(&old, nth + 10)).await?,
                landed(hospital, &result(&new, nth + 20)).await?,
            ]
            .into();
            assert_eq!(1, under.len(), "round {nth}: one patient, one record");
        }
        let queue = hospital.operator("failures?lane=inbound").await?;
        assert_eq!(json!([]), queue["failures"], "nobody has to look: {queue}");
        Ok(())
    }))
    .await
}

/// A result, a letter and an admission, each right behind the registration of its patient.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_right_behind_the_registration_waits_for_it() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let messages = [
            ("4702101", result("4702101", 1)),
            ("4702102", of(LETTER, "4702102")),
            ("4702103", of(VISIT, "4702103")),
        ];
        for (number, message) in messages {
            taken(hospital, &registration(&[number], &format!("REG-{number}"))).await?;
            landed(hospital, &message).await?;
        }
        Ok(())
    }))
    .await
}

/// Waits until the failures queue asks whose `number` it is.
async fn asked_about(hospital: &Hospital, number: &str) -> Result<(), Box<dyn Error>> {
    let code = if index_decides(hospital).await {
        "waits-for-the-patient-index"
    } else {
        "number-of-another-person"
    };
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let queue = hospital.operator("failures?lane=inbound").await?;
        let entries = queue["failures"].as_array().ok_or("the entries")?;
        let is_asked = entries
            .iter()
            .any(|entry| entry["record"] == number && entry["reason_code"] == code);
        if is_asked {
            return Ok(());
        }
        if tokio::time::Instant::now() > deadline {
            return Err(format!("nobody is asked about {number}: {queue}").into());
        }
        tokio::time::sleep(PAUSE).await;
    }
}

/// Two people registered under one number at once, four times: the index keeps the first, the
/// failures queue asks about the second, and a result of the second reaches no record.
#[tokio::test(flavor = "multi_thread")]
async fn two_people_at_once_under_one_number_never_share_a_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let next = |message: &str| {
            message.replace(
                "Proefpersoon^Rens||19610203|M",
                "Tweedeling^Bram||19850615|M",
            )
        };
        for nth in 1..=4 {
            let number = format!("470220{nth}");
            taken(
                hospital,
                &registration(&[&number], &format!("ONE-{number}")),
            )
            .await?;
            taken(
                hospital,
                &next(&registration(&[&number], &format!("TWO-{number}"))),
            )
            .await?;
            asked_about(hospital, &number).await?;
            let before = hospital.everything().await?;
            hospital
                .exchange(next(&result(&number, nth)).as_bytes())
                .await?;
            assert_eq!(before, hospital.everything().await?, "round {nth}");
            let held = hospital.now(&number).await?;
            assert!(held.starts_with("Rens Proefpersoon"), "round {nth}: {held}");
        }
        Ok(())
    }))
    .await
}

/// A merge that the index has already, as it is told once more after a crash between the answer of
/// the index and the bridge's own note of it: the index takes it again, and nobody has to look.
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_the_index_has_already_is_taken_again() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let (old, new) = ("4702301", "4702302");
        for number in [old, new] {
            taken(hospital, &registration(&[number], &format!("REG-{number}"))).await?;
        }
        for time in ["first", "again"] {
            let merge = format!(
                "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130130000||ADT^A40^ADT_A39|MERGE-{time}|P|2.5.1\rEVN||20261130130000\r{}\rMRG|{old}^^^&2.999.1.1&ISO^PI\r",
                pid(&[new])
            );
            taken(hospital, &merge).await?;
            // A result under the number that ended waits until the merge before it is through.
            let nth = if time == "again" { 2 } else { 1 };
            landed(hospital, &result(old, nth)).await?;
            let retired = hospital.person(&pid(&[old]), "").await?;
            assert_eq!("", retired, "{time}: the index has the merge");
        }
        let queue = hospital.operator("failures?lane=inbound").await?;
        assert_eq!(json!([]), queue["failures"], "nobody has to look: {queue}");
        Ok(())
    }))
    .await
}
