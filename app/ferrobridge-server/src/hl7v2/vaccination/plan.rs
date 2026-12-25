// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one RXA does to the vaccinations the earlier messages left.
//!
//! RXA-21 says whether a vaccination is added, changed or deleted (HL7 table
//! 0323). A registry also sends a patient's whole list again with every new
//! vaccination, each as an addition, so an addition of one the bridge knows
//! is that vaccination and never a second one. Messages can arrive out of
//! order, so an older one changes nothing a newer one set. No specification
//! governs these rules: our own design.

use jiff::Timestamp;

use crate::identity::vaccination::{Digest, Dose, Standing, VaccinationRecord};

/// What a message does to a vaccination (RXA-21, HL7 table 0323).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// It adds one (`A`, or none stated).
    Add,
    /// It changes one (`U`).
    Update,
    /// It deletes one (`D`).
    Delete,
}

/// What one RXA says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// What it does.
    pub action: Action,
    /// The vaccine and the day.
    pub what: Digest,
    /// All it says.
    pub content: Digest,
    /// When its message was made (MSH-7).
    pub at: Timestamp,
}

/// What an RXA does to the record, each index a place among its doses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// The vaccination is stored as a new composition.
    Create,
    /// The composition of a dose gets a new version.
    Change(usize),
    /// The composition of a dose is deleted.
    Withdraw(usize),
    /// The record says it already, or a newer message changed it since.
    Pass(usize),
}

/// Why an RXA is refused, for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// It deletes a vaccination the bridge never stored.
    #[error("the message deletes a vaccination this receiver does not know")]
    Unknown,
    /// Its number names several vaccinations, and neither the vaccine nor the
    /// day says which one it is about.
    #[error(
        "the order number names several vaccinations, and none of them has this vaccine and day"
    )]
    Ambiguous,
}

/// Returns what `said` does to the vaccinations of `record`, which its order
/// number names.
///
/// # Errors
///
/// Returns [`Refusal`] for an RXA a person has to look at.
pub fn decide(record: &VaccinationRecord, said: &Said) -> Result<Plan, Refusal> {
    let Some((index, dose)) = named(record, said)? else {
        return match said.action {
            // NOTE: no specification governs this: our own design; a correction of a vaccination this
            // receiver never stored is the one thing it knows of it, so it is stored.
            Action::Add | Action::Update => Ok(Plan::Create),
            Action::Delete => Err(Refusal::Unknown),
        };
    };
    if said.at < dose.at {
        return Ok(Plan::Pass(index));
    }
    Ok(match (dose.standing, said.action) {
        (Standing::Recorded, Action::Delete) => Plan::Withdraw(index),
        (Standing::Recorded, _) if said.content == dose.content => Plan::Pass(index),
        (Standing::Recorded, _) => Plan::Change(index),
        (Standing::Deleted, Action::Delete) => Plan::Pass(index),
        // NOTE: no specification governs this: our own design; the message that deleted it was sent
        // again or made in the same second, so only a later one records the vaccination anew.
        (Standing::Deleted, _) if said.at == dose.at => Plan::Pass(index),
        (Standing::Deleted, _) => Plan::Create,
    })
}

/// Returns the vaccination `said` is about, `None` for one the record does
/// not hold.
///
/// It is the one of the same vaccine and day. A change or a deletion can
/// correct the vaccine or the day itself, so it is about the one vaccination
/// that stands when none has them.
fn named<'r>(
    record: &'r VaccinationRecord,
    said: &Said,
) -> Result<Option<(usize, &'r Dose)>, Refusal> {
    // The last one of the same vaccine and day, since a deleted one can be followed by another.
    let same = record
        .doses
        .iter()
        .enumerate()
        .rfind(|(_, dose)| dose.what == said.what);
    if same.is_some() || said.action == Action::Add {
        return Ok(same);
    }
    let mut standing = record
        .doses
        .iter()
        .enumerate()
        .filter(|(_, dose)| dose.standing == Standing::Recorded);
    match (standing.next(), standing.next()) {
        (Some(_), Some(_)) => Err(Refusal::Ambiguous),
        (one, _) => Ok(one),
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Plan, Refusal, Said, decide};
    use crate::identity::vaccination::{Digest, Dose, Standing, VaccinationRecord};

    /// An RXA of the vaccine and day `what` that says `content`, in a message
    /// made at `minute`.
    fn said(action: Action, what: &str, content: &str, minute: u8) -> Said {
        Said {
            action,
            what: Digest::of(what.as_bytes()),
            content: Digest::of(content.as_bytes()),
            at: format!("2026-12-04T09:{minute:02}:00Z")
                .parse()
                .expect("an instant"),
        }
    }

    /// The dose `said` left, standing as `standing`.
    fn dose(said: &Said, standing: Standing) -> Dose {
        Dose {
            immunization: String::from("immunization-1"),
            what: said.what.clone(),
            content: said.content.clone(),
            at: said.at,
            standing,
        }
    }

    /// The record of `doses`.
    fn record(doses: &[Dose]) -> VaccinationRecord {
        VaccinationRecord {
            doses: doses.to_vec(),
        }
    }

    /// The record of one influenza vaccination a message made at ten past
    /// left.
    fn influenza(standing: Standing) -> VaccinationRecord {
        record(&[dose(
            &said(Action::Add, "influenza", "0.5 mL", 10),
            standing,
        )])
    }

    #[test]
    fn a_vaccination_nobody_knows_is_stored_and_never_deleted() {
        let none = VaccinationRecord::default();
        for action in [Action::Add, Action::Update] {
            assert_eq!(
                Ok(Plan::Create),
                decide(&none, &said(action, "influenza", "0.5 mL", 10)),
                "{action:?}"
            );
        }
        assert_eq!(
            Err(Refusal::Unknown),
            decide(&none, &said(Action::Delete, "influenza", "0.5 mL", 10))
        );
    }

    #[test]
    fn the_whole_list_sent_again_changes_what_changed_and_adds_nothing_twice() {
        let known = influenza(Standing::Recorded);
        assert_eq!(
            Ok(Plan::Pass(0)),
            decide(&known, &said(Action::Add, "influenza", "0.5 mL", 20)),
            "the same again"
        );
        assert_eq!(
            Ok(Plan::Change(0)),
            decide(&known, &said(Action::Add, "influenza", "0.25 mL", 20)),
            "another dose"
        );
        assert_eq!(
            Ok(Plan::Create),
            decide(&known, &said(Action::Add, "tetanus", "0.5 mL", 20)),
            "another vaccine under the number"
        );
    }

    #[test]
    fn a_correction_of_the_vaccine_itself_finds_the_one_that_stands() {
        let known = influenza(Standing::Recorded);
        assert_eq!(
            Ok(Plan::Change(0)),
            decide(
                &known,
                &said(Action::Update, "tetanus", "tetanus, 0.5 mL", 20)
            )
        );
        assert_eq!(
            Ok(Plan::Withdraw(0)),
            decide(
                &known,
                &said(Action::Delete, "tetanus", "tetanus, 0.5 mL", 20)
            )
        );
    }

    #[test]
    fn a_number_of_several_vaccinations_is_told_apart_by_vaccine_and_day() {
        let first = dose(&said(Action::Add, "influenza", "a", 10), Standing::Recorded);
        let second = dose(&said(Action::Add, "tetanus", "b", 10), Standing::Recorded);
        let known = record(&[first, second]);
        assert_eq!(
            Ok(Plan::Withdraw(1)),
            decide(&known, &said(Action::Delete, "tetanus", "b", 20))
        );
        for action in [Action::Update, Action::Delete] {
            assert_eq!(
                Err(Refusal::Ambiguous),
                decide(&known, &said(action, "measles", "c", 20)),
                "{action:?}"
            );
        }
    }

    #[test]
    fn an_older_message_changes_nothing_a_newer_one_set() {
        for standing in [Standing::Recorded, Standing::Deleted] {
            for action in [Action::Add, Action::Update, Action::Delete] {
                assert_eq!(
                    Ok(Plan::Pass(0)),
                    decide(&influenza(standing), &said(action, "influenza", "old", 5)),
                    "{standing:?}, {action:?}"
                );
            }
        }
    }

    #[test]
    fn a_deleted_vaccination_is_recorded_again_by_a_later_message_alone() {
        let deleted = influenza(Standing::Deleted);
        assert_eq!(
            Ok(Plan::Pass(0)),
            decide(&deleted, &said(Action::Add, "influenza", "0.5 mL", 10)),
            "a message of the same time"
        );
        assert_eq!(
            Ok(Plan::Create),
            decide(&deleted, &said(Action::Add, "influenza", "0.5 mL", 20))
        );
        assert_eq!(
            Ok(Plan::Pass(0)),
            decide(&deleted, &said(Action::Delete, "influenza", "0.5 mL", 20)),
            "deleted already"
        );
    }
}
