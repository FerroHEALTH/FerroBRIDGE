// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator says of a number that names another person: that both are one patient.
//!
//! It holds for one patient event, or for the refused message itself until that is taken, and for
//! one other message about the same two people, since a sender can make a message anew. Whether the
//! other one is the refused one made anew cannot be told, so the refused one stays open then. No
//! specification governs this: our own design.

use ferrobridge_operator_api::failures::{Because, EntryKind, Lane};
use sqlx::{PgConnection, PgPool};

use super::{kind_name, lane_name};
use crate::identity::store::Asked;
use crate::inbound::store::WorkKey;

/// What the history of a refused message says once another one was taken by what was said of it.
const USED: &str = "another message about the same two people was taken by this decision";

/// A decision that a message is taken by.
#[derive(Debug)]
pub(crate) struct Decision {
    /// The key of the refused message it was said of.
    pub(crate) record_key: String,
    /// Whether that is the message that is taken now, by its sender and its number.
    pub(crate) is_of_this: bool,
}

/// The reason code of what is held because its number names another person.
pub(crate) const NUMBER_OF_ANOTHER_PERSON: &str = "number-of-another-person";

/// What [`NUMBER_OF_ANOTHER_PERSON`] asks of a person about a registration.
pub(crate) const REGISTRATION_ASKS: &str = "the patient index has another person under this patient number, with another given name and another birth date, or such a message came before and this one leaves out the given name or the birth date. The patient index was told nothing. Look whose number it is. One patient: say so here, and the patient index then shows this name and birth date, unless a later message of the patient was applied since: of the two, what was recorded last stays. A typing error that is put right since: dismiss this. Two persons: give the second one a number of their own at the source and dismiss this; never write them over the first one in the patient index, which mixes their records";

/// The reason code of a registration that the patient index keeps for a data steward.
pub(crate) const WAITS: &str = "waits-for-the-patient-index";

/// The reason code of [`WAITS`] for a registration that says that the patient died.
pub(crate) const DEATH_WAITS: &str = "death-waits-for-the-patient-index";

/// The reason code of a registration of whom a data steward said that they are another patient.
pub(crate) const OWN_NUMBER: &str = "needs-a-number-of-their-own";

/// The reason code of a death that the patient index does not write on the patient who has the
/// number, and does not keep.
pub(crate) const DEATH_REFUSED: &str = "death-before-its-correction";

/// The reason code of a registration that the patient index refused as another patient's, and does
/// not keep.
pub(crate) const REFUSED_THERE: &str = "refused-as-another-patient";

/// The reason code of a message that is held because the patient index decides whose its number is.
pub(crate) const DECIDED_IN_THE_INDEX: &str = "number-decided-in-the-patient-index";

/// The reason code of a question about whose a number is, once the message that asked it is cleared.
pub(crate) const STILL_IN_QUESTION: &str = "number-still-in-question";

/// What [`STILL_IN_QUESTION`] asks of a person.
pub(crate) const CLEARED_ASKS: &str = "the message that asked whose this patient number is waited longer than [inbound] parked_body_retention and is cleared. What it said is not stored, and nobody said yet whose the number is. Until you dismiss this, a message under this number waits here unless it is beyond doubt of the patient who has the number, and a result that differs from that patient is held. Look whose number it is. Two persons: give the second one a number of their own at the source, and have their registration sent again under it, their held results too. Then dismiss this. One patient: dismiss this, then have the registration sent again. Dismissing drops the registrations that wait here, so have those sent again as well";

/// Every reason code of a registration with which it is open whose its number is.
pub(crate) const OPEN_QUESTIONS: [&str; 7] = [
    STILL_IN_QUESTION,
    NUMBER_OF_ANOTHER_PERSON,
    WAITS,
    DEATH_WAITS,
    OWN_NUMBER,
    DEATH_REFUSED,
    REFUSED_THERE,
];

/// What each code of a registration that the patient index refused asks of a person.
const INDEX_ASKS: [(&str, &str); 5] = [
    (
        REFUSED_THERE,
        "the patient index refused this and keeps nothing of it: the patient who has this number there has another given name and another birth date or sex, and nobody is asked about it there. One patient: have the source send the new name first, with the birth date and the sex as the patient index has them, then the rest in a second message. Two persons: give the second one the right number at the source. Then dismiss this",
    ),
    (
        WAITS,
        "not yet in the patient index, kept there for a data steward: this patient number is of a patient who differs from this one. Answer it in the patient index, under Same patient?, and not here. Until then nothing of this message is in a record, and a result with another given name or birth date than the patient who has the number is held. The bridge sends this again by itself. One patient: it is stored then, and a name or birth date that the patient's source recorded later is put back after it, so a typing error that is put right since does not stay. Two persons: give the second one a number of their own at the source and dismiss this",
    ),
    (
        DEATH_WAITS,
        "this message says that the patient died, and the death is in no record yet. It is kept in the patient index for a data steward: this patient number is of a living patient who differs from this one. Answer it in the patient index, under Same patient?, and not here. The bridge sends this again by itself. One patient: it is stored then, and a name or birth date that the patient's source recorded later is put back after it. A correction is not taken before that, so have the data steward answer at once. Two persons: give the second one a number of their own at the source and dismiss this",
    ),
    (
        OWN_NUMBER,
        "a data steward said in the patient index that this is another patient than the one who has this patient number, so this person needs a number of their own. Nothing of this message is stored. Give them the number at the source, have what came for them sent again under it, their held results too, and dismiss this. Is it one patient after all: ask the data steward, then retry this",
    ),
    (
        DEATH_REFUSED,
        "this message says that the patient died, and nothing of it is stored: the living patient who has this number in the patient index differs from this one. One patient: send the correction first, then the death in a new message. Two persons: give the second one a number of their own at the source. Then dismiss this",
    ),
];

/// Returns the reason code and what is asked of a person for a registration parked for `reason`,
/// `None` for one about something else than whose its number is.
pub(crate) fn asks_of(reason: &str) -> Option<(&'static str, &'static str)> {
    [
        (NUMBER_OF_ANOTHER_PERSON, REGISTRATION_ASKS),
        (STILL_IN_QUESTION, CLEARED_ASKS),
    ]
    .into_iter()
    .chain(INDEX_ASKS)
    .find(|(code, _)| *code == reason)
}

/// Whether the patient index keeps what is parked for `reason`, so that it is sent again.
pub(crate) fn is_kept_there(reason: &str) -> bool {
    [WAITS, DEATH_WAITS].contains(&reason)
}

/// Returns who is asked whose the number `value` of the identifier system `system` is, by a
/// registration of any source that is still open, `None` when nobody is. A question that was
/// dismissed counts until an operator says that the number has one patient ([`has_one_patient`]):
/// the person it was about can still be sent under it.
///
/// # Errors
/// Returns [`sqlx::Error`] when the query fails.
pub(crate) async fn asked_whose(
    pool: &PgPool,
    (system, value): (&str, &str),
) -> Result<Option<Asked>, sqlx::Error> {
    let codes: Vec<String> = sqlx::query_scalar(
        "SELECT f.reason_code FROM failure f \
         WHERE f.inbound_entity = $2 AND f.lane = $3 AND f.reason_code = ANY($4) \
           AND f.state NOT IN ('resolved', 'dismissed') \
           AND (f.inbound_tenant = $1 OR EXISTS (SELECT FROM inbound_tenant t \
             WHERE t.source_id = f.inbound_source AND t.tenant = f.inbound_tenant \
               AND t.identifier_system = $1))",
    )
    .bind(system)
    .bind(value)
    .bind(lane_name(Lane::Inbound))
    .bind(OPEN_QUESTIONS)
    .fetch_all(pool)
    .await?;
    let asked = codes.iter().map(|code| match code.as_str() {
        NUMBER_OF_ANOTHER_PERSON | STILL_IN_QUESTION => Asked::Here,
        DEATH_REFUSED | REFUSED_THERE => Asked::Nobody,
        _ => Asked::InTheIndex,
    });
    if let Some(asked) = asked.max() {
        return Ok(Some(asked));
    }
    let is_told_apart: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM inbound_work w \
           WHERE w.entity_key = $2 AND w.told_apart_at IS NOT NULL \
             AND (w.tenant = $1 OR EXISTS (SELECT FROM inbound_tenant t \
               WHERE t.source_id = w.source_id AND t.tenant = w.tenant \
                 AND t.identifier_system = $1)))",
    )
    .bind(system)
    .bind(value)
    .fetch_one(pool)
    .await?;
    Ok(is_told_apart.then_some(Asked::Here))
}

/// Records on `connection` that `by` said, for `reason`, `because` of what the number of the item
/// `key` has one patient since its question was dismissed, and returns whether that was still to be
/// said.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn has_one_patient(
    connection: &mut PgConnection,
    (key, because): (&WorkKey, Because),
    (by, reason): (&str, &str),
) -> Result<bool, sqlx::Error> {
    let said = sqlx::query(
        "WITH said AS ( \
           UPDATE inbound_work w SET told_apart_at = NULL FROM failure f \
           WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
             AND w.told_apart_at IS NOT NULL AND f.lane = $4 AND f.record_key = $5 \
             AND f.state IN ('resolved', 'dismissed') \
           RETURNING f.id) \
         INSERT INTO failure_history (failure_id, kind, actor, detail) \
         SELECT id, $6, $7, $8 FROM said",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(lane_name(Lane::Inbound))
    .bind(super::inbound_key(key))
    .bind(kind_name(EntryKind::HasOnePatient))
    .bind(by)
    .bind(match because {
        Because::WasOnePatient => format!("the two are one patient: {reason}"),
        Because::OtherHasOwnNumber => {
            format!("the other person has a number of their own now: {reason}")
        }
    })
    .execute(connection)
    .await?;
    Ok(said.rows_affected() > 0)
}

/// Records on `connection` that `by` said, for `reason`, that the open failure `record_key` of
/// `lane` is about the patient who has the number, and returns whether it asks for that.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn say(
    connection: &mut PgConnection,
    (lane, record_key): (Lane, &str),
    (by, reason): (&str, &str),
) -> Result<bool, sqlx::Error> {
    let said = sqlx::query(
        "INSERT INTO failure_history (failure_id, kind, actor, detail) \
         SELECT id, $4, $5, $6 FROM failure \
         WHERE lane = $1 AND record_key = $2 AND reason_code = $3 \
           AND state NOT IN ('resolved', 'dismissed')",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(NUMBER_OF_ANOTHER_PERSON)
    .bind(kind_name(EntryKind::SamePatient))
    .bind(by)
    .bind(reason)
    .execute(connection)
    .await?;
    Ok(said.rows_affected() > 0)
}

/// Notes that the message `record_key` was refused for `people`, the digest of the two people under
/// its number.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn is_about(
    pool: &PgPool,
    record_key: &str,
    people: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE failure SET people = $3 WHERE lane = $1 AND record_key = $2")
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .bind(people)
        .execute(pool)
        .await
        .map(drop)
}

/// Returns what an operator said of an open message about `people` since it was refused: of the one
/// whose key begins with `own`, the message that asks, or else of the first one by which no other
/// message was taken since.
///
/// # Errors
/// Returns [`sqlx::Error`] when the query fails.
pub(crate) async fn said_of(
    pool: &PgPool,
    people: &str,
    own: &str,
) -> Result<Option<Decision>, sqlx::Error> {
    let said: Option<(String, bool)> = sqlx::query_as(
        "SELECT f.record_key, starts_with(f.record_key, $7) AS own FROM failure f \
           JOIN failure_history said ON said.failure_id = f.id AND said.kind = $3 \
           WHERE f.lane = $1 AND f.people = $2 AND f.reason_code = $6 \
             AND f.state NOT IN ('resolved', 'dismissed') \
             AND NOT EXISTS (SELECT 1 FROM failure_history later \
               WHERE later.failure_id = f.id AND later.kind IN ($4, $5) \
                 AND later.seq > said.seq) \
             AND (starts_with(f.record_key, $7) OR f.people_used_at IS NULL \
               OR f.people_used_at < said.at) \
           ORDER BY own DESC, said.seq LIMIT 1",
    )
    .bind(lane_name(Lane::Hl7v2))
    .bind(people)
    .bind(kind_name(EntryKind::SamePatient))
    .bind(kind_name(EntryKind::Resolved))
    .bind(kind_name(EntryKind::Dismissed))
    .bind(NUMBER_OF_ANOTHER_PERSON)
    .bind(own)
    .fetch_optional(pool)
    .await?;
    Ok(said.map(|(record_key, is_of_this)| Decision {
        record_key,
        is_of_this,
    }))
}

/// Notes that another message was taken by what was said of the message `record_key`, which stays
/// open: it is stored only when it is sent again.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn used(pool: &PgPool, record_key: &str) -> Result<(), sqlx::Error> {
    let mut transaction = pool.begin().await?;
    sqlx::query("UPDATE failure SET people_used_at = now() WHERE lane = $1 AND record_key = $2")
        .bind(lane_name(Lane::Hl7v2))
        .bind(record_key)
        .execute(&mut *transaction)
        .await?;
    super::noted(&mut transaction, (Lane::Hl7v2, record_key), USED).await?;
    transaction.commit().await
}

/// Returns when an operator said that the open failure `record_key` of `lane` is about the
/// patient who has the number, as the store writes it, `None` when nobody said so since it was
/// last closed.
///
/// # Errors
/// Returns [`sqlx::Error`] when the query fails.
pub(crate) async fn said_at(
    pool: &PgPool,
    (lane, record_key): (Lane, &str),
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT max(said.at)::text FROM failure f \
           JOIN failure_history said ON said.failure_id = f.id AND said.kind = $3 \
           WHERE f.lane = $1 AND f.record_key = $2 \
             AND f.state NOT IN ('resolved', 'dismissed') \
             AND NOT EXISTS (SELECT 1 FROM failure_history later \
               WHERE later.failure_id = f.id AND later.kind IN ($4, $5) \
                 AND later.seq > said.seq)",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(kind_name(EntryKind::SamePatient))
    .bind(kind_name(EntryKind::Resolved))
    .bind(kind_name(EntryKind::Dismissed))
    .fetch_one(pool)
    .await
}
