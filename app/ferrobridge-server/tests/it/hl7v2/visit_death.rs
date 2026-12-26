// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who has the last word about the death of a patient, and what the cancel of a
//! discharge does to it (HL7 v2.4 §3.3.3 and §3.3.13).

use ferrobridge_server::hl7v2::death::{Outcome, Said, decide};
use ferrobridge_server::hl7v2::visit::read::Trigger;
use ferrobridge_server::identity::death::{By, DeathRecord};
use ferrobridge_server::identity::placed::Digest;
use jiff::Timestamp;

/// One message: what it does to a visit, the visit, its hour and what it says.
type Told = (Option<Trigger>, &'static str, i64, Said);

/// The discharge of the visit `one` at noon that states the death.
const DIED: Told = (Some(Trigger::Discharge), "one", 12, Said::Died);

/// The cancel of that discharge an hour later, which says nothing of the death.
const CANCEL: Told = (Some(Trigger::CancelDischarge), "one", 13, Said::Nothing);

/// Runs `messages` in order, and returns the outcome of the last one with
/// whether anybody still says that the patient died.
fn run(messages: &[Told]) -> (Outcome, bool) {
    let mut record = DeathRecord::default();
    let mut last = Outcome::AsSaid;
    for (trigger, visit, hour, said) in messages {
        let at = Timestamp::from_second(hour * 3600).expect("an instant");
        let visit = Digest::of(visit.as_bytes());
        last = decide(&mut record, (*trigger, &visit), (at, *said));
    }
    let dead = record.last.is_some_and(|word| word.by != By::Nobody);
    (last, dead)
}

#[test]
fn a_cancelled_discharge_takes_its_death_along() {
    assert_eq!((Outcome::TakenBack, false), run(&[DIED, CANCEL]));
}

#[test]
fn the_cancel_sent_again_leaves_nobody_dead() {
    assert_eq!((Outcome::Gone, false), run(&[DIED, CANCEL, CANCEL]));
}

#[test]
fn a_death_another_message_stated_stays_and_is_for_a_person() {
    for trigger in [None, Some(Trigger::Update), Some(Trigger::Open)] {
        let other = (trigger, "one", 11, Said::Died);
        assert_eq!((Outcome::StillStated, true), run(&[other, CANCEL]));
        let since = (trigger, "one", 12, Said::Died);
        assert_eq!((Outcome::StillStated, true), run(&[DIED, since, CANCEL]));
    }
}

#[test]
fn a_death_the_discharge_of_another_visit_stated_stays() {
    let other = (Some(Trigger::Discharge), "two", 12, Said::Died);
    assert_eq!((Outcome::StillStated, true), run(&[other, CANCEL]));
}

#[test]
fn a_cancel_that_states_the_death_itself_keeps_it() {
    let stating = (Some(Trigger::CancelDischarge), "one", 13, Said::Died);
    assert_eq!((Outcome::AsSaid, true), run(&[DIED, stating]));
}

#[test]
fn a_cancel_that_denies_the_death_takes_back_any() {
    let denying = (Some(Trigger::CancelDischarge), "one", 13, Said::Denied);
    let other = (None, "", 11, Said::Died);
    assert_eq!((Outcome::AsSaid, false), run(&[other, denying]));
}

#[test]
fn a_discharge_that_was_only_dated_again_leaves_the_patient_dead() {
    let again = (Some(Trigger::Discharge), "one", 14, Said::Died);
    for order in [
        [DIED, CANCEL, again],
        [DIED, again, CANCEL],
        [CANCEL, DIED, again],
    ] {
        assert!(run(&order).1, "the second discharge states the death");
    }
    let same_minute = (Some(Trigger::Discharge), "one", 13, Said::Died);
    assert!(run(&[DIED, CANCEL, same_minute]).1);
}

#[test]
fn a_discharge_that_arrives_after_its_cancel_states_no_death() {
    assert_eq!((Outcome::Unknown, false), run(&[CANCEL]));
    assert_eq!((Outcome::Cancelled, false), run(&[CANCEL, DIED]));
}

#[test]
fn a_cancelled_admission_leaves_the_death_and_names_it() {
    let cancel = (Some(Trigger::CancelOpen), "one", 13, Said::Nothing);
    assert_eq!((Outcome::StillStated, true), run(&[DIED, cancel]));
    assert_eq!((Outcome::AsSaid, false), run(&[cancel]));
}

#[test]
fn an_older_message_has_no_last_word() {
    let older = (None, "", 11, Said::Denied);
    assert_eq!((Outcome::AsSaid, true), run(&[DIED, older]));
}
