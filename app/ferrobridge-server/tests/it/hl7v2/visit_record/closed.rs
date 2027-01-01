// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A visit whose number is the next patient's now, after a person looked and closed its entry
//! (#3894, #3895). No specification governs that: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{FailureSummary, Lane, State};
use ferrobridge_server::failures::decided;
use ferrobridge_server::failures::queue::Filter;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::misfiled::{Misfiled, PASSED_ON, Scope};
use ferrobridge_server::retry::{Decided, Decision};
use ihe_iti::pixm::identifier::SourceIdentifier;

use super::{ADMITTED, Adt, Hospital, TEMPLATE, accepted};
use crate::support::SOURCE_DOMAIN;

/// The number the first patient has now.
const FIRST: &str = "synthetic-subject-0003";

/// Checks the records under both numbers and returns the open entries about compositions.
async fn listed(
    hospital: &Hospital,
    misfiled: &Misfiled,
) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
    let numbers = [ADMITTED.patient, FIRST]
        .map(|value| SourceIdentifier::new(SOURCE_DOMAIN, value.into()))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    misfiled.check(Scope::Under(&numbers)).await?;
    let page = hospital
        .queue
        .page(&Filter {
            states: vec![State::NeedsDecision],
            lane: Some(Lane::PatientRecord),
            limit: 50,
            ..Filter::default()
        })
        .await?;
    Ok(page.failures)
}

/// The first patient's messages are taken again under the number they have now, the next one's are
/// refused, and nothing asks about the visit a second time.
#[tokio::test]
async fn a_visit_left_to_the_first_patient_goes_on_under_their_new_number()
-> Result<(), Box<dyn Error>> {
    let Some(state) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let store = state.1.clone();
    let map = Arc::new(StateStore::open(&store).await?);
    let hospital = Hospital::open_over(TEMPLATE, state, map).await?;
    let misfiled = Misfiled::open(Arc::clone(&hospital.facade), &store).await?;
    let index = &hospital.answering.0;
    let had = crate::support::first_had(index, (ADMITTED.patient, FIRST)).await;
    accepted(&hospital.send(ADMITTED).await?);
    drop(had);

    let open = listed(&hospital, &misfiled).await?;
    let [entry] = open.as_slice() else {
        return Err(format!("one entry about the visit: {open:?}").into());
    };
    assert_eq!(PASSED_ON, entry.reason_code);
    let targets = hospital.queue.targets(&[entry.id]).await?;
    let target = targets.first().ok_or("the entry is there")?;
    let closing = Decided {
        decision: Decision::Discard,
        by: String::from("operator-test"),
        reason: String::from("it is the first patient's"),
    };
    let mut transaction = hospital.queue.begin().await?;
    decided(
        &mut transaction,
        (Lane::PatientRecord, &target.record_key),
        &closing,
    )
    .await?;
    transaction.commit().await?;

    let moved = |control, patient| Adt {
        event: "A02",
        control,
        recorded: "1000",
        place: "WARD-2",
        patient,
        ..ADMITTED
    };
    accepted(&hospital.send(moved("ADT-2", FIRST)).await?);
    let stands = hospital.visit().await?;
    let (code, ack) = hospital.send(moved("ADT-3", ADMITTED.patient)).await?;
    assert_eq!("AE", code, "the next patient's: {ack}");
    assert_eq!(stands, hospital.visit().await?, "it changes nothing");

    let again = listed(&hospital, &misfiled).await?;
    assert!(again.is_empty(), "a person decided already: {again:?}");
    let cancel = Adt {
        event: "A11",
        control: "ADT-4",
        recorded: "1100",
        patient: FIRST,
        ..ADMITTED
    };
    accepted(&hospital.send(cancel).await?);
    assert_eq!(0, hospital.compositions().await?.len());
    hospital.serving.stop().await
}
