// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue asks about allergies that came in words, and the two answers.
//!
//! An entry names the compositions it asks about, by id, and never a word: a person reads
//! the words in the application that shows the record. No specification governs this: our
//! own design.

use ferrobridge_operator_api::failures::{Asked, EntryKind, Lane, Says, State};

use super::queue::Queue;
use super::{kind_name, lane_name, state_name};

/// The reason code of the entry on the words of one sender.
pub const IN_WORDS: &str = "allergy-stored-in-words";

/// The reason code of the entry on the allergies in words of one patient who has another one.
pub const IN_WORDS_BESIDE: &str = "allergy-in-words-beside-another";

/// Returns the history step an answer is kept as.
const fn step_of(says: Says) -> EntryKind {
    match says {
        Says::NamesAnAllergen => EntryKind::NamesAnAllergen,
        Says::SaysThereIsNone => EntryKind::SaysThereIsNone,
    }
}

/// An entry that asks about allergies in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Its number.
    id: i64,
    /// Whether it is on the words of a sender, whatever patient has them.
    is_of_sender: bool,
    /// The compositions it asks about, the newest last.
    asked: Vec<String>,
    /// Those of them a person answered for.
    answered: Vec<String>,
}

impl Question {
    /// Whether it asks about `composition`, answered or not.
    #[must_use]
    pub fn is_about(&self, composition: &str) -> bool {
        self.asked.iter().any(|one| one == composition)
    }

    /// Returns the compositions the answer `says` about `composition` is for.
    ///
    /// Words that say that there is no allergy say so for every patient the entry on them
    /// still asks about, and each of those has to be gone from the record. Every other
    /// answer is for the one patient.
    #[must_use]
    pub fn covered(&self, says: Says, composition: &str) -> Vec<String> {
        let is_every = self.is_of_sender && says == Says::SaysThereIsNone;
        let is_covered = |one: &&String| {
            one.as_str() == composition || (is_every && !self.answered.contains(*one))
        };
        self.asked.iter().filter(is_covered).cloned().collect()
    }
}

/// What a person answered, with who and why.
#[derive(Debug, Clone, Copy)]
pub struct Said<'a> {
    /// The answer.
    pub says: Says,
    /// The subject of the operator's token.
    pub by: &'a str,
    /// Why, in the operator's words.
    pub reason: &'a str,
}

/// The compositions an entry asks about. One an earlier release opened names one alone.
macro_rules! asked {
    () => {
        "CASE WHEN asked = '{}' AND composition IS NOT NULL \
           THEN ARRAY[composition] ELSE asked END"
    };
}

impl Queue {
    /// Returns the question of the failure `id`, `None` when no failure has the number or
    /// it asks about no words.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn question(&self, id: u64) -> Result<Option<Question>, sqlx::Error> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        let row: Option<(bool, Vec<String>, Vec<String>)> = sqlx::query_as(concat!(
            "SELECT reason_code = $3, ",
            asked!(),
            ", answered FROM failure WHERE id = $1 AND lane = $2 AND reason_code IN ($3, $4)"
        ))
        .bind(id)
        .bind(lane_name(Lane::Hl7v2))
        .bind(IN_WORDS)
        .bind(IN_WORDS_BESIDE)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|(is_of_sender, asked, answered)| Question {
            id,
            is_of_sender,
            asked,
            answered,
        }))
    }

    /// Returns the compositions the failure `id` asks a person about, the newest first, each
    /// with the EHR it stands in; none for one that asks about no words.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub(super) async fn asked(&self, id: i64) -> Result<Vec<Asked>, sqlx::Error> {
        let rows: Vec<(String, Option<String>, bool)> = sqlx::query_as(concat!(
            "SELECT asks.one, held.ehr, asks.one = ANY(failure.answered) \
             FROM failure CROSS JOIN LATERAL UNNEST(",
            asked!(),
            ") WITH ORDINALITY AS asks(one, place) \
             LEFT JOIN LATERAL (SELECT binding ->> 'ehr_id' AS ehr FROM composition_binding \
               WHERE binding ->> 'versioned_object_uid' = asks.one LIMIT 1) held ON true \
             WHERE failure.id = $1 AND lane = $2 AND reason_code IN ($3, $4) \
             ORDER BY asks.place DESC"
        ))
        .bind(id)
        .bind(lane_name(Lane::Hl7v2))
        .bind(IN_WORDS)
        .bind(IN_WORDS_BESIDE)
        .fetch_all(self.pool())
        .await?;
        let asked = rows
            .into_iter()
            .map(|(composition, ehr, is_answered)| Asked {
                composition,
                ehr,
                is_answered,
            });
        Ok(asked.collect())
    }

    /// Adds `compositions` to those the open entry `record_key` asks about. One that opened
    /// again after every answer asks about these alone.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the write fails.
    pub async fn asks(&self, record_key: &str, compositions: &[String]) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE failure SET \
               asked = CASE WHEN asked <@ answered THEN $3::text[] ELSE asked || ARRAY( \
                 SELECT one FROM UNNEST($3::text[]) AS one WHERE one <> ALL(failure.asked)) END, \
               answered = CASE WHEN asked <@ answered THEN '{}' ELSE answered END \
             WHERE lane = $1 AND record_key = $2 AND state NOT IN ('resolved', 'dismissed')",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .bind(compositions)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Records what a person `said` of `compositions` in answer to `question`, there and in
    /// each other open entry that asks about one of them, and closes each that has an answer
    /// for all it asks. Answers whether `question` is closed.
    ///
    /// The entry on the words of a sender is closed as dismissed by words that name an
    /// allergen, so it opens for no later patient, and as resolved by words that say that
    /// there is none, so the next patient opens it again.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the write fails.
    pub async fn answered(
        &self,
        question: &Question,
        compositions: &[String],
        said: Said<'_>,
    ) -> Result<bool, sqlx::Error> {
        let is_for_all = question.is_of_sender && said.says == Says::NamesAnAllergen;
        let state: Option<String> = sqlx::query_scalar(
            concat!(
            "WITH done AS ( \
               UPDATE failure SET answered = answered || $2::text[], \
                 state = CASE WHEN id = $1 AND $3 THEN $4 \
                   WHEN asked <@ (answered || $2::text[]) THEN $5 ELSE state END \
               WHERE id = $1 OR (lane = $6 AND reason_code IN ($7, $8) AND asked && $2::text[] \
                 AND state NOT IN ('resolved', 'dismissed')) \
               RETURNING id, state, ",
            asked!(),
            " AS asked), \
             kept AS ( \
               INSERT INTO failure_history (failure_id, kind, actor, detail) \
               SELECT id, $9, $10, $11::text || ' (' || array_to_string(ARRAY( \
                 SELECT one FROM UNNEST($2::text[]) AS one WHERE one = ANY(done.asked)), ', ') || ')' \
               FROM done) \
             SELECT state FROM done WHERE id = $1"
        ))
        .bind(question.id)
        .bind(compositions)
        .bind(is_for_all)
        .bind(state_name(State::Dismissed))
        .bind(state_name(State::Resolved))
        .bind(lane_name(Lane::Hl7v2))
        .bind(IN_WORDS)
        .bind(IN_WORDS_BESIDE)
        .bind(kind_name(step_of(said.says)))
        .bind(said.by)
        .bind(said.reason)
        .fetch_optional(self.pool())
        .await?;
        let closed = [State::Resolved, State::Dismissed].map(state_name);
        Ok(state.is_some_and(|state| closed.contains(&state.as_str())))
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::failures::Says;

    use super::Question;

    /// An entry that asks about three compositions, of which the first has its answer.
    fn question(is_of_sender: bool) -> Question {
        Question {
            id: 1,
            is_of_sender,
            asked: ["c-1", "c-2", "c-3"].map(String::from).to_vec(),
            answered: vec![String::from("c-1")],
        }
    }

    #[test]
    fn words_that_name_an_allergen_are_answered_for_one_patient() {
        for is_of_sender in [true, false] {
            let covered = question(is_of_sender).covered(Says::NamesAnAllergen, "c-2");
            assert_eq!(vec![String::from("c-2")], covered, "{is_of_sender}");
        }
    }

    #[test]
    fn words_that_say_none_are_answered_for_all_the_entry_still_asks_about() {
        let covered = question(true).covered(Says::SaysThereIsNone, "c-3");
        assert_eq!(["c-2", "c-3"].map(String::from).to_vec(), covered);
        let covered = question(false).covered(Says::SaysThereIsNone, "c-3");
        assert_eq!(vec![String::from("c-3")], covered, "one patient's entry");
    }

    #[test]
    fn a_wrong_answer_is_answered_again() {
        let covered = question(true).covered(Says::SaysThereIsNone, "c-1");
        assert_eq!(3, covered.len());
        assert!(!question(true).is_about("c-9"));
    }
}
