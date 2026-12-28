// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an admission during a visit (A06) and the way back (A07) do to it, in every
//! order of arrival (HL7 v2.5.1 §3.3.6 and §3.3.7).

use std::error::Error;

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_server::hl7v2::visit::plan::{Plan, Refusal, decide, keeps_its_start};
use ferrobridge_server::hl7v2::visit::read::{Edit, Trigger, renumbered};
use ferrobridge_server::identity::visit::{TimeSource, VisitField};

use super::visit::{
    AT_FIVE, AT_NINE, AT_TEN, Adt, ELEVEN, FIVE, NINE, NOON, TEN, at, orders, period, run,
};

/// A04 in the emergency department, A06 to a ward, and an A07 back (#3247).
#[test]
fn an_admitted_outpatient_changes_class_and_ward_and_keeps_the_start() -> Result<(), Box<dyn Error>>
{
    let arrived = Adt {
        class: "E",
        ..at(NINE, "ED")
    };
    let admitted = Adt {
        admitted: TEN,
        ..at(TEN, "W1")
    };
    let released = Adt {
        class: "O",
        ..at(ELEVEN, "CLINIC")
    };
    let first = [arrived.said("A04")?, admitted.said("A06")?];
    let (record, plan) = run(&first)?;
    let Plan::Change { edits, .. } = plan else {
        return Err(format!("a change, not {plan:?}").into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Class));
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Place));
    assert_eq!(None, edits.get(&VisitField::Start), "the visit goes on");
    let record = record.ok_or("the visit")?;
    assert!(keeps_its_start(&record, &admitted.said("A06")?));
    assert!(!keeps_its_start(&record, &at(TEN, "W1").said("A06")?));
    let (_, plan) = run(&[first[0].clone(), first[1].clone(), released.said("A07")?])?;
    let Plan::Change { edits, .. } = plan else {
        return Err(format!("a change, not {plan:?}").into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Class));
    Ok(())
}

/// The start of the visit is the arrival, also when every message from the A06 on repeats
/// its PV1-44 (#3247).
#[test]
fn a_repeated_time_of_admission_is_no_start_in_any_order() -> Result<(), Box<dyn Error>> {
    let stating = |event, recorded, admitted| {
        Adt {
            admitted,
            ..at(recorded, "W1")
        }
        .said(event)
    };
    let arrived = at(NINE, "ED").said("A04")?;
    let admitted = stating("A06", TEN, TEN)?;
    let moved = stating("A02", ELEVEN, TEN)?;
    let updated = stating("A08", NOON, TEN)?;
    let discharged = stating("A03", FIVE, TEN)?;
    let messages = [arrived, admitted.clone(), moved, updated, discharged];
    let mut taken = 0;
    for order in orders(&messages) {
        // A message that states no start finds no visit, so the A04 opens it or comes later.
        let (record, _) = run(&order)?;
        assert_eq!((Some(AT_NINE), Some(AT_FIVE)), period(record.as_ref()));
        let record = record.ok_or("the visit")?;
        for said in order.iter().filter(|said| said.trigger != Trigger::Open) {
            assert!(keeps_its_start(&record, said), "{:?} is told", said.trigger);
        }
        taken += 1;
    }
    assert_eq!(120, taken);

    // The first message the bridge has of a visit is all it knows of the start.
    let (record, _) = run(std::slice::from_ref(&admitted))?;
    assert_eq!((Some(AT_TEN), None), period(record.as_ref()));
    assert!(!keeps_its_start(&record.ok_or("the visit")?, &admitted));
    Ok(())
}

/// From the A06 on another PV1-44 corrects the admission and never the start (#3247).
#[test]
fn a_corrected_time_of_admission_moves_no_start() -> Result<(), Box<dyn Error>> {
    let stating = |event, recorded, admitted| {
        Adt {
            admitted,
            ..at(recorded, "W1")
        }
        .said(event)
    };
    let arrived = at(NINE, "ED").said("A04")?;
    let admitted = stating("A06", TEN, TEN)?;
    let repeated = stating("A02", ELEVEN, TEN)?;
    let corrected = stating("A08", NOON, ELEVEN)?;
    for order in orders(&[arrived, admitted, repeated, corrected.clone()]) {
        let (record, _) = run(&order)?;
        assert_eq!((Some(AT_NINE), None), period(record.as_ref()));
        let record = record.ok_or("the visit")?;
        let admission = record.times.admission().ok_or("the admission")?;
        assert_eq!("2026-03-01T11:00:00+00:00", admission.text);
        assert!(keeps_its_start(&record, &corrected), "the sender is told");
    }
    Ok(())
}

#[test]
fn a_visit_remembered_before_the_admissions_were_kept_has_its_start() -> Result<(), Box<dyn Error>>
{
    let (record, _) = run(&[at(NINE, "W1").said("A01")?])?;
    let mut record = record.ok_or("the visit")?;
    let row = serde_json::to_string(&record)?;
    for added in ["stated\":[", "admissions", "reclassed"] {
        assert!(!row.contains(added), "an earlier row has no {added}");
    }
    // A row of then held the one start that stood, stated or not.
    let start = record.times.start.as_mut().ok_or("a start")?;
    start.source = TimeSource::Stated;
    let admitted = Adt {
        admitted: TEN,
        ..at(FIVE, "W1")
    }
    .said("A06")?;
    let Plan::Change { next, .. } = decide(Some(&record), &admitted)? else {
        return Err("a change".into());
    };
    assert_eq!((Some(AT_NINE), None), period(Some(&next)));
    Ok(())
}

/// The A11 of an admission would take the arrival with it (#3577).
#[test]
fn a_cancel_after_an_a06_withdraws_no_arrival() -> Result<(), Box<dyn Error>> {
    let arrived = at(NINE, "ED").said("A04")?;
    let admitted = at(TEN, "W1").said("A06")?;
    let cancelled = at(ELEVEN, "W1").said("A11")?;
    let (record, _) = run(&[arrived.clone(), admitted.clone()])?;
    assert_eq!(
        Err(Refusal::AdmittedSince),
        decide(record.as_ref(), &cancelled)
    );
    // An A07 takes the admission back, and the A11 after it is about the arrival.
    let released = at(ELEVEN, "ED").said("A07")?;
    let gone = at(NOON, "ED").said("A11")?;
    for order in orders(&[admitted.clone(), released]) {
        let messages = [vec![arrived.clone()], order].concat();
        let (record, _) = run(&messages)?;
        let plan = decide(record.as_ref(), &gone)?;
        assert!(matches!(plan, Plan::Withdraw { .. }), "{plan:?}");
    }
    // The A11 arrived first: a person hears of the admission.
    let (record, _) = run(&[arrived, cancelled])?;
    assert_eq!(
        Err(Refusal::AdmittedSince),
        decide(record.as_ref(), &admitted)
    );
    Ok(())
}

#[test]
fn a_visit_that_gets_another_number_is_known_by_its_mrg() -> Result<(), Box<dyn Error>> {
    // MRG-3 is the prior account and MRG-5 the prior visit; the visit is V-1 and its account
    // ACC-1. A new account of a visit the bridge knows is no new visit.
    for (prior, expected) in [
        ("MRG|PAT-0002||V-1", (None, None)),
        ("MRG|PAT-0002||ACC-1", (None, None)),
        ("MRG|PAT-0002||ACC-0", (Some(3), None)),
        ("MRG|PAT-0002||ACC-0||V-1", (None, None)),
        ("MRG|PAT-0002||||V-0", (Some(5), Some(5))),
        ("MRG|PAT-0002", (None, None)),
    ] {
        let text = format!(
            "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|{NINE}||ADT^A06|MSG-1|P|2.4\rPID|1{}ACC-1\r{prior}\rPV1|1|I{}V-1",
            "|".repeat(17),
            "|".repeat(17)
        );
        let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
        let message = ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message;
        let found = (renumbered(&message, false), renumbered(&message, true));
        assert_eq!(expected, found, "{prior}: not known here, and known");
    }
    Ok(())
}
