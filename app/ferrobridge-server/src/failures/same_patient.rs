// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator says of a number that names another person: that both are one patient.
//!
//! It holds for the one message or patient event it is said of, until that is taken or
//! refused again. No specification governs this: our own design.

use ferrobridge_operator_api::failures::{EntryKind, Lane};
use sqlx::{PgConnection, PgPool};

use super::{kind_name, lane_name};

/// The reason code of what is held because its number names another person.
pub(crate) const NUMBER_OF_ANOTHER_PERSON: &str = "number-of-another-person";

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

/// Whether an operator said that the open failure `record_key` of `lane` is about the patient
/// who has the number, since it was last refused.
///
/// # Errors
/// Returns [`sqlx::Error`] when the query fails.
pub(crate) async fn is_said(
    pool: &PgPool,
    (lane, record_key): (Lane, &str),
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM failure f \
           JOIN failure_history said ON said.failure_id = f.id AND said.kind = $3 \
           WHERE f.lane = $1 AND f.record_key = $2 \
             AND f.state NOT IN ('resolved', 'dismissed') \
             AND NOT EXISTS (SELECT 1 FROM failure_history later \
               WHERE later.failure_id = f.id AND later.kind = $4 AND later.seq > said.seq))",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(kind_name(EntryKind::SamePatient))
    .bind(kind_name(EntryKind::Refused))
    .fetch_one(pool)
    .await
}
