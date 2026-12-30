// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator says of a number that names another person: that both are one patient.
//!
//! It holds for the one message or patient event it is said of, until that is taken. No specification governs this: our own design.

use ferrobridge_operator_api::failures::{EntryKind, Lane};
use sqlx::{PgConnection, PgPool};

use super::{kind_name, lane_name};

/// The reason code of what is held because its number names another person.
pub(crate) const NUMBER_OF_ANOTHER_PERSON: &str = "number-of-another-person";

/// What [`NUMBER_OF_ANOTHER_PERSON`] asks of a person about a registration.
pub(crate) const REGISTRATION_ASKS: &str = "the patient index has another person under this patient number, with another given name and another birth date, or such a message came before and this one leaves out the given name or the birth date. The patient index was told nothing. Look whose number it is. When both are one patient, say so here. Otherwise correct the number at the source, or the person in the patient index, and retry this";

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
