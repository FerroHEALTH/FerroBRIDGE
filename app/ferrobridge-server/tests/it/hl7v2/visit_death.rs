// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who says that a patient died, and what the cancel of a discharge does to it
//! (HL7 v2.4 §3.3.3 and §3.3.13).

use ferrobridge_server::hl7v2::death::{About, Dated, Outcome, Said, Word, decide};
use ferrobridge_server::hl7v2::visit::read::Trigger;
use ferrobridge_server::identity::death::DeathRecord;
use ferrobridge_server::identity::placed::Digest;
use ferrobridge_server::identity::recorded::Recorded;
use jiff::Timestamp;

/// One message: what it does to a visit, the visit, its hour and what it says.
type Told = (Option<Trigger>, &'static str, i64, Said);

/// The discharge of the visit `one` at noon that states the death.
const DIED: Told = (Some(Trigger::Discharge), "one", 12, Said::Died);

/// The cancel of that discharge an hour later, which says nothing of the death.
const CANCEL: Told = (Some(Trigger::CancelDischarge), "one", 13, Said::Nothing);

/// Applies one message to `record`, `dated` as it says.
fn apply(record: &mut DeathRecord, told: Told, dated: Dated) -> Outcome {
    let (trigger, visit, hour, said) = told;
    let about = About {
        trigger,
        visit: (!visit.is_empty()).then(|| Digest::of(visit.as_bytes())),
        kept: true,
    };
    let at = Timestamp::from_second(hour * 3600).expect("an instant");
    let at = at.into();
    decide(record, &about, Word { at, said, dated })
}

/// Runs `messages` in order, and returns the outcome of the last one with
/// whether anybody still says that the patient died.
fn run(messages: &[Told]) -> (Outcome, bool) {
    let mut record = DeathRecord::default();
    let mut last = Outcome::AsSaid;
    for told in messages {
        last = apply(&mut record, *told, Dated::Unsaid);
    }
    (last, record.dead())
}

#[test]
fn a_cancelled_discharge_takes_its_death_along() {
    assert_eq!((Outcome::TakenBack, false), run(&[DIED, CANCEL]));
}

#[test]
fn a_cancel_without_a_visit_number_takes_no_death_back() {
    let discharge = |hour| (Some(Trigger::Discharge), "", hour, Said::Died);
    let cancel = (Some(Trigger::CancelDischarge), "", 14, Said::Nothing);
    let two = [discharge(12), discharge(13), cancel];
    assert_eq!((Outcome::StillStated, true), run(&two), "a person looks");
    assert_eq!((Outcome::StillStated, true), run(&[discharge(12), cancel]));
    // The death of another discharge that arrives after the cancel is taken.
    assert_eq!((Outcome::AsSaid, true), run(&[cancel, discharge(13)]));
}

#[test]
fn a_death_and_its_cancel_of_one_minute_are_ordered_by_their_messages() {
    let word = |second: i64, said| {
        let noon = Timestamp::from_second(12 * 3600).expect("an instant");
        let made = Timestamp::from_second(12 * 3600 + second).expect("an instant");
        Word {
            at: Recorded::new(noon, Some(made)),
            said,
            dated: Dated::Unsaid,
        }
    };
    let about = |trigger| About {
        trigger: Some(trigger),
        visit: Some(Digest::of(b"one")),
        kept: true,
    };
    let died = |second| (about(Trigger::Discharge), word(second, Said::Died));
    let cancel = |second| (about(Trigger::CancelDischarge), word(second, Said::Nothing));
    for (messages, dead) in [
        ([died(1), cancel(2)], false),
        ([cancel(2), died(1)], false),
        ([cancel(1), died(2)], true),
        ([died(2), cancel(1)], true),
    ] {
        let mut record = DeathRecord::default();
        for (about, word) in messages {
            decide(&mut record, &about, word);
        }
        assert_eq!(dead, record.dead());
    }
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
fn an_earlier_message_that_states_the_death_too_keeps_it() {
    let update = (Some(Trigger::Update), "one", 11, Said::Died);
    for order in [
        [update, DIED, CANCEL],
        [DIED, update, CANCEL],
        [DIED, CANCEL, update],
    ] {
        assert!(run(&order).1, "the message of 11:00 still states it");
    }
    assert_eq!(Outcome::StillStated, run(&[update, DIED, CANCEL]).0);
}

#[test]
fn a_corrected_discharge_hides_no_other_statement() {
    let update = (Some(Trigger::Update), "one", 13, Said::Died);
    let corrected = (Some(Trigger::Discharge), "one", 14, Said::Died);
    let cancel = (Some(Trigger::CancelDischarge), "one", 15, Said::Nothing);
    let told = [DIED, update, corrected, cancel];
    assert_eq!((Outcome::StillStated, true), run(&told));
    assert_eq!(
        (Outcome::TakenBack, false),
        run(&[DIED, corrected, cancel]),
        "both discharges are of one visit"
    );
}

#[test]
fn a_death_the_discharge_of_another_visit_stated_stays_until_both_are_cancelled() {
    let other = (Some(Trigger::Discharge), "two", 12, Said::Died);
    let cancel = (Some(Trigger::CancelDischarge), "two", 14, Said::Nothing);
    assert_eq!((Outcome::StillStated, true), run(&[other, CANCEL]));
    assert_eq!((Outcome::StillStated, true), run(&[DIED, other, CANCEL]));
    assert_eq!((Outcome::StillStated, true), run(&[other, DIED, CANCEL]));
    let both = [DIED, other, CANCEL, cancel];
    assert_eq!((Outcome::TakenBack, false), run(&both));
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
    let echo = (Some(Trigger::Update), "one", 12, Said::Died);
    for told in [
        vec![DIED, echo, cancel],
        vec![echo, cancel],
        vec![echo, cancel, cancel],
    ] {
        assert_eq!((Outcome::StillStated, true), run(&told));
    }
}

#[test]
fn a_cancelled_admission_of_a_visit_without_a_death_names_none() {
    let cancel = (Some(Trigger::CancelOpen), "two", 13, Said::Nothing);
    assert_eq!((Outcome::AsSaid, false), run(&[cancel]));
    assert_eq!((Outcome::AsSaid, true), run(&[DIED, cancel]));
}

#[test]
fn a_denial_that_names_no_visit_says_which_still_holds_the_death() {
    let person = (None, "", 13, Said::Denied);
    assert_eq!((Outcome::InVisit, false), run(&[DIED, person]));
    let other = (Some(Trigger::Update), "two", 13, Said::Denied);
    assert_eq!((Outcome::InVisit, false), run(&[DIED, other]));
    let own = (Some(Trigger::Update), "one", 13, Said::Denied);
    assert_eq!((Outcome::AsSaid, false), run(&[DIED, own]));
    let later = (None, "", 14, Said::Denied);
    assert_eq!((Outcome::AsSaid, false), run(&[DIED, own, later]));
    assert_eq!((Outcome::AsSaid, false), run(&[DIED, CANCEL, later]));
}

#[test]
fn an_older_message_has_no_last_word() {
    let older = (None, "", 11, Said::Denied);
    assert_eq!((Outcome::AsSaid, true), run(&[DIED, older]));
}

#[test]
fn a_statement_without_a_time_takes_no_time_away() {
    let at = |time: &str| Dated::At(String::from(time));
    let update = (Some(Trigger::Update), "one", 14, Said::Died);
    let mut record = DeathRecord::default();
    apply(&mut record, DIED, at("2026-03-01T11:55:00Z"));
    apply(&mut record, update, Dated::Unsaid);
    assert_eq!(Some("2026-03-01T11:55:00Z"), record.time());
    let corrected = (Some(Trigger::Update), "one", 15, Said::Died);
    apply(&mut record, corrected, at("2026-03-01T11:50:00Z"));
    assert_eq!(Some("2026-03-01T11:50:00Z"), record.time());
    let deleted = (Some(Trigger::Update), "one", 16, Said::Died);
    apply(&mut record, deleted, Dated::Deleted);
    assert_eq!((None, true), (record.time(), record.dead()));
}

#[test]
fn an_update_that_leaves_a_standing_death_out_says_so_and_changes_nothing() {
    let silent = (Some(Trigger::Update), "one", 14, Said::Nothing);
    assert_eq!((Outcome::Omitted, true), run(&[DIED, silent]));
    assert_eq!((Outcome::AsSaid, false), run(&[DIED, CANCEL, silent]));
    assert_eq!(None, Outcome::Omitted.listed(), "nobody has to look");
}

#[test]
fn a_debug_rendering_shows_no_time_of_a_death() {
    let time = "2026-03-01T11:55:00Z";
    let dated = Dated::At(String::from(time));
    assert!(!format!("{dated:?}").contains(time));
    let mut record = DeathRecord::default();
    apply(&mut record, DIED, dated);
    record.given = record.death();
    let shown = format!("{record:?}");
    assert!(record.given.is_some() && !shown.contains(time), "{shown}");
}

#[test]
fn a_death_older_than_a_denial_is_an_outcome_of_its_own() {
    let denied = (None, "", 13, Said::Denied);
    let update = (None, "", 12, Said::Died);
    let unnumbered = (Some(Trigger::Discharge), "", 12, Said::Died);
    for late in [update, DIED, unnumbered] {
        assert_eq!((Outcome::DeniedSince, false), run(&[denied, late]));
        let later = (None, "", 14, Said::Denied);
        assert_eq!(
            (Outcome::AsSaid, false),
            run(&[denied, late, later]),
            "no visit holds a death that was not taken"
        );
    }
    let listed = Outcome::DeniedSince.listed().map(|(code, _)| code);
    assert_eq!(Some("death-denied-since"), listed);
}
