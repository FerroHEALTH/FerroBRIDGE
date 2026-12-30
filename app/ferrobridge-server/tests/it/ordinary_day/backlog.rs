// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Messages sent without a pause, as an interface engine sends what it kept in an outage, over the
//! whole bridge with a CDR and a patient index (#3813).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_testkit::containers;
use serde_json::json;

use super::hospital::{self, Hospital};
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
