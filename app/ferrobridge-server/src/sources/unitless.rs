// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The tests each MLLP source sent a number of without a unit, so that a person can name
//! those that have none in its document (`tests_without_unit`).
//!
//! A row holds the code and the coding system of a test, how many messages brought it and
//! when. It holds no name, no value and no patient. No specification governs this: our own
//! design.

use ferrobridge_operator_api::sources::UnitlessTest;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use crate::hl7v2::unitless::Test;

/// The most tests of one source that are kept, those seen last.
const KEPT: i64 = 500;

/// One row as it is read.
type Row = (String, String, i64, String, String);

/// The tests of the sources in the state store behind one pool.
#[derive(Debug, Clone)]
pub struct UnitlessTests {
    /// The state store's pool.
    pool: PgPool,
}

impl UnitlessTests {
    /// Returns the tests the state store behind `pool` keeps.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Counts one more message of the source `id` for each of `tests`, which are sorted and
    /// each there once, and forgets those seen longest ago past [`KEPT`].
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the store refuses a write, also for a source that is
    /// deleted.
    pub async fn seen(&self, id: Uuid, tests: &[Test]) -> Result<(), sqlx::Error> {
        let systems: Vec<&str> = tests.iter().map(|test| test.system.as_str()).collect();
        let codes: Vec<&str> = tests.iter().map(|test| test.code.as_str()).collect();
        sqlx::query(
            "INSERT INTO unitless_test (source_id, system, code) \
             SELECT $1, system, code FROM unnest($2::text[], $3::text[]) AS seen (system, code) \
             ON CONFLICT (source_id, system, code) DO UPDATE \
             SET messages = unitless_test.messages + 1, last_seen = now()",
        )
        .bind(id)
        .bind(&systems)
        .bind(&codes)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "DELETE FROM unitless_test WHERE source_id = $1 AND (system, code) IN ( \
             SELECT system, code FROM unitless_test WHERE source_id = $1 \
             ORDER BY last_seen DESC, system, code OFFSET $2)",
        )
        .bind(id)
        .bind(KEPT)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns the tests of the source `id`, the one most messages brought first.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn of(&self, id: Uuid) -> Result<Vec<UnitlessTest>, sqlx::Error> {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT system, code, messages, \
             to_char(first_seen AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
             to_char(last_seen AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
             FROM unitless_test WHERE source_id = $1 \
             ORDER BY messages DESC, system, code LIMIT $2",
        )
        .bind(id)
        .bind(KEPT)
        .fetch_all(&self.pool)
        .await?;
        let tests = rows.into_iter();
        Ok(tests
            .map(
                |(system, code, messages, first_seen, last_seen)| UnitlessTest {
                    system,
                    code,
                    messages: messages.cast_unsigned(),
                    first_seen,
                    last_seen,
                },
            )
            .collect())
    }
}
