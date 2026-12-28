// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue asks about allergies that came in words, and the two answers.
//!
//! An entry holds ids and digests and never a word: a person reads the words from the CDR.
//! No specification governs this: our own design.

use ferrobridge_operator_api::failures::{EntryKind, Lane, State};
use ferrobridge_operator_api::words::Says;

use super::queue::Queue;
use super::{kind_name, lane_name, state_name};

/// The reason code of the entry on the words of one sender.
pub const IN_WORDS: &str = "allergy-stored-in-words";

/// The reason code of the entry on the allergies in words of one patient who has another one.
pub const IN_WORDS_BESIDE: &str = "allergy-in-words-beside-another";

/// Returns what the queue knows the entry on `words` by.
#[must_use]
pub fn in_words_key(words: &str) -> String {
    format!("allergy/{words}/{IN_WORDS}")
}

/// Returns the words the entry `record_key` is on, when it is one on the words of a sender.
#[must_use]
pub fn words_in(record_key: &str) -> Option<&str> {
    let words = record_key.strip_prefix("allergy/")?;
    words.strip_suffix(IN_WORDS)?.strip_suffix('/')
}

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
    /// What the queue knows it by.
    pub record_key: String,
    /// The composition it names.
    pub composition: Option<String>,
    /// The compositions an entry on the words of a sender asks about, the newest last.
    pub asked: Vec<String>,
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
        let row: Option<(String, Option<String>, Vec<String>)> = sqlx::query_as(
            "SELECT record_key, composition, asked FROM failure \
             WHERE id = $1 AND lane = $2 AND reason_code IN ($3, $4)",
        )
        .bind(id)
        .bind(lane_name(Lane::Hl7v2))
        .bind(IN_WORDS)
        .bind(IN_WORDS_BESIDE)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|(record_key, composition, asked)| Question {
            record_key,
            composition,
            asked,
        }))
    }

    /// Returns the open entries on the allergies in words of one patient each, with the
    /// composition it names.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn beside(&self) -> Result<Vec<(String, String)>, sqlx::Error> {
        sqlx::query_as(
            "SELECT record_key, composition FROM failure WHERE lane = $1 AND reason_code = $2 \
               AND composition IS NOT NULL AND state NOT IN ('resolved', 'dismissed') ORDER BY id",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind(IN_WORDS_BESIDE)
        .fetch_all(self.pool())
        .await
    }

    /// Adds `composition` to those the open entry `record_key` asks about.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the write fails.
    pub async fn asks(&self, record_key: &str, composition: &str) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE failure SET asked = array_append(asked, $3) WHERE lane = $1 \
               AND record_key = $2 AND state NOT IN ('resolved', 'dismissed') \
               AND $3 <> ALL(asked)",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .bind(composition)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Takes `composition` out of those the open entry `record_key` asks about, and answers
    /// whether that was the last one.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the write fails.
    pub async fn asks_no_more(
        &self,
        record_key: &str,
        composition: &str,
    ) -> Result<bool, sqlx::Error> {
        let left: Option<i32> = sqlx::query_scalar(
            "UPDATE failure SET asked = array_remove(asked, $3) WHERE lane = $1 \
               AND record_key = $2 AND state NOT IN ('resolved', 'dismissed') \
               AND $3 = ANY(asked) RETURNING cardinality(asked)",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .bind(composition)
        .fetch_optional(self.pool())
        .await?;
        Ok(left == Some(0))
    }

    /// Records what a person `said` in the history of the entry `record_key`, and closes it
    /// when it `is_over`.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the write fails.
    pub async fn answered(
        &self,
        record_key: &str,
        said: Said<'_>,
        is_over: bool,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "WITH done AS ( \
               UPDATE failure SET state = CASE WHEN $3 THEN $4 ELSE state END, \
                 asked = CASE WHEN $3 THEN '{}' ELSE asked END \
               WHERE lane = $1 AND record_key = $2 RETURNING id) \
             INSERT INTO failure_history (failure_id, kind, actor, detail) \
             SELECT id, $5, $6, $7 FROM done",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .bind(is_over)
        .bind(state_name(State::Resolved))
        .bind(kind_name(step_of(said.says)))
        .bind(said.by)
        .bind(said.reason)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{in_words_key, words_in};

    #[test]
    fn the_words_of_an_entry_are_read_back_from_what_it_is_known_by() {
        assert_eq!(Some("ab12/cd34"), words_in(&in_words_key("ab12/cd34")));
        for other in [
            "allergy/ab12/allergy-in-words-beside-another",
            "allergy/ab12/p/cd34",
        ] {
            assert_eq!(None, words_in(other), "{other}");
        }
    }
}
