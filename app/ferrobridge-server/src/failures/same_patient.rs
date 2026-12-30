// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator says of a number that names another person: that both are one patient.
//!
//! It holds for one patient event, or for the refused message itself until that is taken, and for
//! one other message about the same two people, since a sender can make a message anew. Whether the
//! other one is the refused one made anew cannot be told, so the refused one stays open then. No
//! specification governs this: our own design.

use ferrobridge_operator_api::failures::{EntryKind, Lane};
use sqlx::{PgConnection, PgPool};

use super::{kind_name, lane_name};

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
pub(crate) const REGISTRATION_ASKS: &str = "the patient index has another person under this patient number, with another given name and another birth date, or such a message came before and this one leaves out the given name or the birth date. The patient index was told nothing. Look whose number it is. One patient: say so here, and the patient index then shows this name and birth date instead of its own. Two persons: give the second one a number of their own at the source and dismiss this; never write them over the first one in the patient index, which mixes their records";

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
