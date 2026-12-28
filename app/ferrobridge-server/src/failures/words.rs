// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue asks about allergies that came in words, and the two answers.
//!
//! The question and its answer stand on the allergy of the patient, and an entry reads from
//! there whom it asks about (`allergies_in_words`, migration 0028). It names compositions
//! and never a word: a person reads the words in the application that shows the record. No
//! specification governs this: our own design.

use ferrobridge_operator_api::failures::{Asked, EntryKind, Lane, Says, State};
use sqlx::PgConnection;

use super::queue::{Queue, unreadable};
use super::{kind_name, lane_name, state_name, state_of};

/// The reason code of the entry on the words of one sender.
pub const IN_WORDS: &str = "allergy-stored-in-words";

/// The reason code of the entry on one allergy in words of a patient who has another one.
pub const IN_WORDS_BESIDE: &str = "allergy-in-words-beside-another";

/// The most compositions with an answer, and without one, that an entry names.
const NAMED: i64 = 50;

/// Returns what the queue knows the entry on the words `allergen` of `sender` by, both as
/// the rows of the allergies hold them.
#[must_use]
pub fn of_sender(sender: &str, allergen: &str) -> String {
    format!("allergy/{sender}/{allergen}/{IN_WORDS}")
}

/// Returns what the queue knows the entry on the allergy `resource` of one patient by.
#[must_use]
pub fn of_allergy(resource: &str) -> String {
    format!("allergy/{resource}/{IN_WORDS_BESIDE}")
}

/// Whether `record_key` is that of an entry on allergies in words.
#[must_use]
pub fn is_on_words(record_key: &str) -> bool {
    let code = record_key.rsplit('/').next();
    code.is_some_and(|code| [IN_WORDS, IN_WORDS_BESIDE].contains(&code))
}

/// Returns the history step an answer is kept as.
const fn step_of(says: Says) -> EntryKind {
    match says {
        Says::NamesAnAllergen => EntryKind::NamesAnAllergen,
        Says::SaysThereIsNone => EntryKind::SaysThereIsNone,
    }
}

/// Returns the answer the row of an allergy spells `name`, as its history step does.
fn says_of(name: &str) -> Result<Says, sqlx::Error> {
    [Says::NamesAnAllergen, Says::SaysThereIsNone]
        .into_iter()
        .find(|says| kind_name(step_of(*says)) == name)
        .ok_or_else(|| unreadable("answer", name))
}

/// What an entry asks about one allergy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// What the queue knows the entry by.
    record_key: String,
    /// The logical id of the allergy.
    pub resource: String,
    /// The composition it stands in.
    pub composition: String,
    /// The EHR of that.
    pub ehr: String,
    /// Its sender, by digest.
    sender: String,
    /// What it is an allergy to, by digest.
    pub allergen: String,
}

/// What a person answered, with who and why.
#[derive(Debug, Clone, Copy)]
pub struct Said<'a> {
    /// The answer.
    pub says: Says,
    /// Whether the allergy stood in the record then.
    pub is_in_record: bool,
    /// The subject of the operator's token.
    pub by: &'a str,
    /// Why, in the operator's words.
    pub reason: &'a str,
}

/// Returns the state of the entry of a sender that was in `state`, once a person `said` in it
/// what the words of one patient say and it still asks about others when `is_waiting`.
///
/// Words that name an allergen close it for the sender, so it opens for no later patient. An
/// allergy that is gone was not read just now, so an answer about it closes nothing for others.
fn after(state: State, said: Said<'_>, is_waiting: bool) -> State {
    let is_settled = said.is_in_record || state == State::Dismissed;
    if said.says == Says::NamesAnAllergen && is_settled {
        State::Dismissed
    } else if is_waiting {
        State::NeedsDecision
    } else {
        State::Resolved
    }
}

/// Resolves each open entry on allergies in words that waits for no answer any more, saying
/// `how`: those among `record_keys`, or without them every one of a sender. Answers whether
/// there was one.
///
/// `connection` is in a transaction: the entries are locked before the allergies are read, so
/// a patient who comes meanwhile is either seen here or opens the entry again.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn close_unasked(
    connection: &mut PgConnection,
    record_keys: Option<&[String]>,
    how: &str,
) -> Result<bool, sqlx::Error> {
    let open: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM failure WHERE lane = $1 AND state NOT IN ('resolved', 'dismissed') \
           AND CASE WHEN $2::text[] IS NULL THEN reason_code = $3 \
             ELSE record_key = ANY($2) AND reason_code IN ($3, $4) END \
         ORDER BY id FOR UPDATE",
    )
    .bind(lane_name(Lane::Hl7v2))
    .bind(record_keys)
    .bind(IN_WORDS)
    .bind(IN_WORDS_BESIDE)
    .fetch_all(&mut *connection)
    .await?;
    let closed = sqlx::query(
        "WITH done AS ( \
           UPDATE failure SET state = 'resolved' WHERE id = ANY($1) AND NOT EXISTS ( \
             SELECT 1 FROM allergies_in_words(failure.record_key) one WHERE one.says IS NULL) \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'resolved', $2 FROM done",
    )
    .bind(&open)
    .bind(how)
    .execute(&mut *connection)
    .await?;
    Ok(closed.rows_affected() > 0)
}

impl Queue {
    /// Returns what the entry `record_key` asks about the allergy in `composition`, answered
    /// or not, `None` when it asks nothing about that one.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn question(
        &self,
        record_key: &str,
        composition: &str,
    ) -> Result<Option<Question>, sqlx::Error> {
        let row: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT resource, ehr, sender, allergen FROM allergies_in_words($1) \
             WHERE composition = $2",
        )
        .bind(record_key)
        .bind(composition)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|(resource, ehr, sender, allergen)| Question {
            record_key: record_key.to_owned(),
            resource,
            composition: composition.to_owned(),
            ehr,
            sender,
            allergen,
        }))
    }

    /// Returns the compositions the failure `id` asks a person about, those without an answer
    /// first and the newest first, and how many have none; nothing for one that asks about no
    /// words.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails or a row does not read.
    pub(super) async fn asked(&self, id: i64) -> Result<(Vec<Asked>, u64), sqlx::Error> {
        let rows: Vec<(String, String, Option<String>, i64)> = sqlx::query_as(
            "SELECT composition, ehr, says, waiting FROM ( \
               SELECT one.*, count(*) FILTER (WHERE says IS NULL) OVER () AS waiting, \
                 row_number() OVER (PARTITION BY says IS NULL \
                   ORDER BY stated_at DESC, composition) AS place \
               FROM failure, allergies_in_words(failure.record_key) one \
               WHERE failure.id = $1 AND failure.lane = $2) listed \
             WHERE place <= $3 ORDER BY says IS NOT NULL, place",
        )
        .bind(id)
        .bind(lane_name(Lane::Hl7v2))
        .bind(NAMED)
        .fetch_all(self.pool())
        .await?;
        let waiting = rows.first().map_or(0, |(_, _, _, waiting)| *waiting);
        let asked = rows.into_iter().map(|(composition, ehr, says, _)| {
            let says = says.as_deref().map(says_of).transpose()?;
            Ok(Asked {
                composition,
                ehr,
                says,
            })
        });
        let asked: Result<_, sqlx::Error> = asked.collect();
        Ok((asked?, waiting.cast_unsigned()))
    }

    /// Records in the entry of `question` what a person `said`, once the row of the allergy
    /// holds it, and in each other open entry that asks about the same allergy. Answers
    /// whether the entry is closed.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails or a row does not read.
    pub async fn answered(&self, question: &Question, said: Said<'_>) -> Result<bool, sqlx::Error> {
        let of_sender = of_sender(&question.sender, &question.allergen);
        let mut transaction = self.begin().await?;
        // The entries are locked before the allergies are read, as in `close_unasked`.
        let entries: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, record_key, state FROM failure WHERE lane = $1 AND record_key = ANY($2) \
             ORDER BY id FOR UPDATE",
        )
        .bind(lane_name(Lane::Hl7v2))
        .bind([of_sender.as_str(), &of_allergy(&question.resource)])
        .fetch_all(&mut *transaction)
        .await?;
        let is_waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM allergies_in_words($1) WHERE says IS NULL)",
        )
        .bind(&of_sender)
        .fetch_one(&mut *transaction)
        .await?;
        let is_closed = |state| matches!(state, State::Resolved | State::Dismissed);
        let mut is_over = false;
        for (id, record_key, state) in entries {
            let state = state_of(&state).ok_or_else(|| unreadable("state", &state))?;
            let is_here = record_key == question.record_key;
            if is_closed(state) && !is_here {
                continue;
            }
            let next = if record_key != of_sender {
                State::Resolved
            } else if is_here {
                after(state, said, is_waiting)
            } else if is_waiting {
                state
            } else {
                State::Resolved
            };
            sqlx::query(
                "WITH done AS (UPDATE failure SET state = $2 WHERE id = $1) \
                 INSERT INTO failure_history (failure_id, kind, actor, detail) \
                 VALUES ($1, $3, $4, $5)",
            )
            .bind(id)
            .bind(state_name(next))
            .bind(kind_name(step_of(said.says)))
            .bind(said.by)
            .bind(format!("{} ({})", said.reason, question.composition))
            .execute(&mut *transaction)
            .await?;
            is_over |= is_here && is_closed(next);
        }
        transaction.commit().await?;
        Ok(is_over)
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::failures::{Says, State};

    use super::{Said, after, is_on_words, of_allergy, of_sender, says_of};

    /// What a person said of an allergy that stood in the record, or did not.
    const fn said(says: Says, is_in_record: bool) -> Said<'static> {
        Said {
            says,
            is_in_record,
            by: "operator-1",
            reason: "read in the record",
        }
    }

    #[test]
    fn words_that_name_an_allergen_close_the_entry_for_the_sender() {
        let said = said(Says::NamesAnAllergen, true);
        for is_waiting in [true, false] {
            assert_eq!(
                State::Dismissed,
                after(State::NeedsDecision, said, is_waiting)
            );
        }
    }

    #[test]
    fn words_that_say_none_leave_the_question_about_the_others() {
        let said = said(Says::SaysThereIsNone, false);
        assert_eq!(State::Resolved, after(State::NeedsDecision, said, false));
        for state in [State::NeedsDecision, State::Resolved, State::Dismissed] {
            assert_eq!(State::NeedsDecision, after(state, said, true), "{state:?}");
        }
        // The next patient opens it again, so the wrong answer before is taken back.
        assert_eq!(State::Resolved, after(State::Dismissed, said, false));
    }

    #[test]
    fn an_answer_about_an_allergy_that_is_gone_closes_nothing_for_others() {
        let said = said(Says::NamesAnAllergen, false);
        assert_eq!(State::NeedsDecision, after(State::Resolved, said, true));
        assert_eq!(State::Resolved, after(State::NeedsDecision, said, false));
        assert_eq!(State::Dismissed, after(State::Dismissed, said, true));
    }

    #[test]
    fn an_entry_on_words_is_known_by_its_key() {
        assert!(is_on_words(&of_sender("aa", "bb")) && is_on_words(&of_allergy("a-1")));
        assert!(!is_on_words("allergy/a-1/cc/allergy-changed-in-record"));
    }

    #[test]
    fn an_answer_is_read_as_the_row_of_the_allergy_spells_it() {
        for says in [Says::NamesAnAllergen, Says::SaysThereIsNone] {
            let spelled = serde_json::to_value(says).expect("it is written");
            let spelled = spelled.as_str().expect("a word");
            assert_eq!(says, says_of(spelled).expect("it reads"));
        }
        assert!(says_of("allergen").is_err());
    }
}
