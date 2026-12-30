// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A registration that is taken and of which an operator hears afterwards, over the whole bridge
//! with a CDR and a patient index (#3783). Every name, date and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::hospital::{self, Hospital, PAUSE, WAIT};

/// The number of the newborn.
const NUMBER: &str = "4700921";

/// The PID of the newborn, named `given`, with a second number of one domain, which the index
/// does not keep.
fn pid(given: &str) -> String {
    format!(
        "PID|1||{NUMBER}^^^&2.999.1.1&ISO^PI~4700922^^^&2.999.1.1&ISO^PI||Proefpersoon^{given}||20261130|F"
    )
}

/// Sends the registration `trigger` of the newborn named `given`, which has to be taken, and
/// waits until the index has it.
async fn registered(hospital: &Hospital, trigger: &str, given: &str) -> Result<(), Box<dyn Error>> {
    let message = format!(
        "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130120000||ADT^{trigger}^ADT_A05|REG-{given}|P|2.5.1\rEVN||20261130120000\r{}\rPV1|1|N\r",
        pid(given)
    );
    let ack = hospital.exchange(message.as_bytes()).await?;
    assert!(ack.contains("\rMSA|AA|"), "{given} is taken: {ack}");
    let person = format!("{given} Proefpersoon 2026-11-30 female");
    let asked = format!("PID|1||{NUMBER}^^^&2.999.1.1&ISO^PI");
    let found = hospital.person(&asked, &person).await?;
    assert_eq!(person, found, "the index has the newborn");
    Ok(())
}

/// The kinds the newborn is listed for, once they are more than `fewer` or the time is over.
async fn listed(
    hospital: &Hospital,
    query: &str,
    fewer: usize,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let answer = hospital
            .operator(&format!("patients-to-look-at{query}"))
            .await?;
        let patients = answer["patients"].as_array().ok_or("the patients")?;
        let one = patients.iter().find(|one| one["entity"] == NUMBER);
        let kinds = one.and_then(|one| one["kinds"].as_array());
        let kinds = kinds.cloned().unwrap_or_default();
        if kinds.len() > fewer || tokio::time::Instant::now() >= deadline {
            return Ok(kinds);
        }
        tokio::time::sleep(PAUSE).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newborn_who_is_named_is_listed_and_so_is_a_number_the_index_does_not_keep()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        registered(hospital, "A28", "Baby").await?;
        assert_eq!(
            [json!("number")],
            *listed(hospital, "?kind=number", 0).await?
        );
        let another = hospital.operator("patients-to-look-at").await?;
        assert_eq!(json!([]), another["patients"], "nobody else has the number");

        registered(hospital, "A31", "Noor").await?;
        let kinds = listed(hospital, "", 1).await?;
        assert_eq!(
            [json!("given-name"), json!("patient")],
            *kinds,
            "the bridge and the index"
        );
        let failures = hospital.operator("failures").await?;
        assert_eq!(json!([]), failures["failures"], "nothing failed");
        Ok(())
    }))
    .await
}
