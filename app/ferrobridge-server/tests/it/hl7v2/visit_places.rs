// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the patient of a visit is after its messages, and since when, whatever
//! order they are entered or arrive in (HL7 v2.4 §3.3.2 and §3.3.12).

use std::error::Error;

use ferrobridge_server::hl7v2::visit::places::{admitted_elsewhere, elsewhere, place_items};
use ferrobridge_server::hl7v2::visit::plan::{Plan, Refusal, decide};
use ferrobridge_server::hl7v2::visit::read::Said;
use ferrobridge_server::identity::placed::Digest;
use ferrobridge_server::identity::visit::VisitField;

use super::visit::{Adt, ELEVEN, NINE, NOON, TEN, at, made_at, run};

/// Returns a transfer to `ward` that happened at `occurred`, or its cancel.
fn moved(
    event: &str,
    (occurred, recorded): (&str, &str),
    ward: &str,
) -> Result<Said, Box<dyn Error>> {
    let mut message = at(recorded, ward);
    message.occurred = occurred;
    let mut said = message.said(event)?;
    said.ward = (!ward.is_empty()).then(|| Digest::of(ward.as_bytes()));
    Ok(said)
}

/// Returns the ward the patient is at after `messages`, and since when.
fn stands(messages: &[Said]) -> Result<(Option<Digest>, Vec<String>), Box<dyn Error>> {
    let (record, _) = run(messages)?;
    let record = record.ok_or("the visit is known")?;
    let ward = record.places.standing().and_then(|one| one.ward.clone());
    let items = place_items(&record, None);
    Ok((ward, items.into_iter().map(|item| item.id).collect()))
}

/// Returns what [`stands`] says of a patient at `ward` since `hour`, read from
/// `field`.
fn there(ward: &str, hour: &str, field: &str) -> (Option<Digest>, Vec<String>) {
    let since = format!("2026-03-01T{hour}:00:00+00:00");
    (
        Some(Digest::of(ward.as_bytes())),
        vec![since, field.to_owned()],
    )
}

const ONE: &str = "20260301130000+0000";
const THREE: &str = "20260301150000+0000";
const FOUR: &str = "20260301160000+0000";

/// Returns the message `event` of `adt`, whose place is `ward`.
fn placed(event: &str, adt: Adt<'_>, ward: &str) -> Result<Said, Box<dyn Error>> {
    let mut said = adt.said(event)?;
    said.ward = Some(Digest::of(ward.as_bytes()));
    Ok(said)
}

#[test]
fn an_admission_sent_again_moves_nobody_back() -> Result<(), Box<dyn Error>> {
    let admitted = moved("A01", ("", NINE), "W1")?;
    let transfer = moved("A02", ("", TEN), "W3")?;
    let again = moved("A01", ("", NOON), "W1")?;
    for order in [
        [admitted.clone(), transfer.clone(), again.clone()],
        [admitted.clone(), again.clone(), transfer.clone()],
    ] {
        assert_eq!(there("W3", "10", "EVN-2"), stands(&order)?);
    }
    let (record, _) = run(&[admitted.clone(), transfer.clone()])?;
    let record = record.ok_or("the visit")?;
    assert!(admitted_elsewhere(&record, &again), "the sender is told");
    let same = moved("A01", ("", NOON), "W3")?;
    assert!(
        !admitted_elsewhere(&record, &same),
        "PV1-3 is where they are"
    );
    // An admission that says when it took place is a new one.
    let new = moved("A01", (ELEVEN, NOON), "W1")?;
    assert!(!admitted_elsewhere(&record, &new));
    assert_eq!(
        there("W1", "11", "EVN-6"),
        stands(&[admitted, transfer, new])?
    );
    Ok(())
}

#[test]
fn two_transfers_of_one_minute_are_ordered_by_when_their_messages_were_made()
-> Result<(), Box<dyn Error>> {
    let admitted = moved("A01", ("", NINE), "W1")?;
    let first = placed("A02", made_at("20260301120010+0000", "W2"), "W2")?;
    let second = placed("A02", made_at("20260301120020+0000", "W3"), "W3")?;
    for order in [
        [admitted.clone(), first.clone(), second.clone()],
        [admitted, second, first],
    ] {
        assert_eq!(there("W3", "12", "EVN-2"), stands(&order)?);
    }
    Ok(())
}

#[test]
fn a_transfer_entered_late_moves_nobody_back() -> Result<(), Box<dyn Error>> {
    let admitted = moved("A01", ("", NINE), "W1")?;
    let to_three = moved("A02", (NOON, ONE), "W3")?;
    let late = moved("A02", (TEN, THREE), "W2")?;
    for order in [
        [admitted.clone(), to_three.clone(), late.clone()],
        [admitted, late, to_three],
    ] {
        assert_eq!(there("W3", "12", "EVN-6"), stands(&order)?);
    }
    Ok(())
}

#[test]
fn a_cancelled_transfer_puts_the_patient_back_with_the_time_they_came_there()
-> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", (TEN, TEN), "W2")?,
        moved("A02", (NOON, NOON), "W3")?,
        moved("A12", ("", ONE), "W2")?,
    ];
    assert_eq!(there("W2", "10", "EVN-6"), stands(&messages)?);
    // The right transfer is entered after the cancel, with the time it took place.
    let mut corrected = messages.to_vec();
    corrected.push(moved("A02", (NOON, THREE), "W4")?);
    assert_eq!(there("W4", "12", "EVN-6"), stands(&corrected)?);
    Ok(())
}

#[test]
fn a_cancel_of_the_late_transfer_leaves_the_patient_where_they_are() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", (NOON, ONE), "W3")?,
        moved("A02", (TEN, THREE), "W2")?,
        moved("A12", ("", FOUR), "W1")?,
    ];
    assert_eq!(there("W3", "12", "EVN-6"), stands(&messages)?);
    Ok(())
}

#[test]
fn a_transfer_that_arrives_after_its_cancel_moves_nobody() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A12", ("", ONE), "W1")?,
        moved("A02", (NOON, NOON), "W3")?,
    ];
    assert_eq!(there("W1", "09", "EVN-2"), stands(&messages)?);
    let mut corrected = messages.to_vec();
    corrected.push(moved("A02", (NOON, THREE), "W4")?);
    assert_eq!(there("W4", "12", "EVN-6"), stands(&corrected)?);
    Ok(())
}

#[test]
fn a_cancelled_transfer_without_a_place_is_refused() -> Result<(), Box<dyn Error>> {
    let (record, _) = run(&[
        moved("A01", ("", NINE), "W1")?,
        moved("A02", ("", TEN), "W2")?,
    ])?;
    let cancel = moved("A12", ("", NOON), "")?;
    assert_eq!(Err(Refusal::Unplaced), decide(record.as_ref(), &cancel));
    Ok(())
}

#[test]
fn an_update_that_names_the_ward_again_hides_no_transfer_entered_later()
-> Result<(), Box<dyn Error>> {
    const HALF_PAST_ONE: &str = "20260301133000+0000";
    const TWO: &str = "20260301140000+0000";
    for event in ["A08", "A03", "A13"] {
        let messages = [
            moved("A01", ("", NINE), "W1")?,
            moved(event, ("", TWO), "W1")?,
            moved("A02", (HALF_PAST_ONE, THREE), "W4")?,
        ];
        let since = String::from("2026-03-01T13:30:00+00:00");
        assert_eq!(
            (Some(Digest::of(b"W4")), vec![since, String::from("EVN-6")]),
            stands(&messages)?,
            "{event}"
        );
    }
    Ok(())
}

#[test]
fn an_older_transfer_that_arrives_after_an_update_moves_nobody() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A08", ("", NOON), "W3")?,
        moved("A02", ("", TEN), "W2")?,
    ];
    assert_eq!(Some(Digest::of(b"W3")), stands(&messages)?.0);
    Ok(())
}

#[test]
fn a_cancelled_transfer_takes_the_bed_named_during_it_along() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", ("", TEN), "W3")?,
        moved("A08", ("", ELEVEN), "W3 bed 4")?,
        moved("A12", ("", NOON), "W1")?,
    ];
    assert_eq!(there("W1", "09", "EVN-2"), stands(&messages)?);
    let (record, plan) = run(&messages)?;
    assert!(matches!(&plan, Plan::Change { edits, .. } if edits.contains_key(&VisitField::Place)));
    let [.., cancel] = &messages;
    assert!(!elsewhere(&record.ok_or("the visit")?, cancel));
    Ok(())
}

// HL7 v2.5.1 §3.4.1.6: "On a cancellation event, this field should contain the date/time that the
// event being cancelled occurred."
#[test]
fn a_cancel_takes_back_the_transfer_its_evn_6_names() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", (TEN, TEN), "W2")?,
        moved("A02", (NOON, NOON), "W3")?,
        moved("A12", (TEN, ONE), "W1")?,
    ];
    assert_eq!(there("W3", "12", "EVN-6"), stands(&messages)?);
    let [.., cancel] = &messages;
    let (record, _) = run(&messages)?;
    let record = record.ok_or("the visit")?;
    assert!(elsewhere(&record, cancel), "PV1-3 names another place");
    // The cancel of the other transfer leaves the place of the admission.
    let mut both = messages.to_vec();
    both.push(moved("A12", (NOON, THREE), "W1")?);
    assert_eq!(there("W1", "09", "EVN-2"), stands(&both)?);
    Ok(())
}

#[test]
fn a_cancel_that_names_a_transfer_not_here_yet_waits_for_it() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", (TEN, TEN), "W2")?,
        moved("A12", (NOON, ONE), "W2")?,
        moved("A02", (NOON, NOON), "W3")?,
    ];
    assert_eq!(there("W2", "10", "EVN-6"), stands(&messages)?);
    Ok(())
}

#[test]
fn a_message_that_names_the_same_place_again_moves_no_time() -> Result<(), Box<dyn Error>> {
    let messages = [
        moved("A01", ("", NINE), "W1")?,
        moved("A02", ("", TEN), "W2")?,
        moved("A08", ("", NOON), "W2")?,
    ];
    assert_eq!(there("W2", "10", "EVN-2"), stands(&messages)?);
    // A place that only an update names has no time.
    let mut updated = messages.to_vec();
    updated.push(moved("A08", ("", ONE), "W5")?);
    assert_eq!((Some(Digest::of(b"W5")), Vec::new()), stands(&updated)?);
    Ok(())
}
