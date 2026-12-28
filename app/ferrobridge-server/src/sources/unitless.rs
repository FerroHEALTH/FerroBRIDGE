// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The tests each MLLP source sent a number of without a unit, so that a person can name
//! those that have none in its document (`tests_without_unit`).
//!
//! A row holds the code and the coding system of a test, how many messages brought it without
//! a unit and with one, and when. It holds no name, no value and no patient. No specification
//! governs this: our own design.

use ferrobridge_operator_api::sources::UnitlessTest;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use crate::hl7v2::unitless::Seen;

/// The most tests of one source that are kept, those seen last.
const KEPT: i64 = 500;

/// One row as it is read.
type Row = (String, String, i64, i64, String, String);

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

    /// Counts one more message of the source `id` for each of `tests`, and keeps the 500 it saw
    /// last. A test that came with its unit is counted when the list has it or the source names
    /// it, and a named one that came without is counted when the list has it.
    ///
    /// The rows are locked in the order of system and code, and one another message is
    /// counting is not deleted, so two messages with the same tests never block each other
    /// for good.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the store refuses a write, also for a source that is
    /// deleted.
    pub async fn seen(&self, id: Uuid, tests: &[Seen]) -> Result<(), sqlx::Error> {
        let systems: Vec<&str> = tests.iter().map(|one| one.test.system.as_str()).collect();
        let codes: Vec<&str> = tests.iter().map(|one| one.test.code.as_str()).collect();
        let units: Vec<bool> = tests.iter().map(|one| one.has_unit).collect();
        let named: Vec<bool> = tests.iter().map(|one| one.is_named).collect();
        let counted = sqlx::query(
            "INSERT INTO unitless_test (source_id, system, code, messages, with_unit) \
             SELECT $1, system, code, bool_or(NOT has_unit)::int, bool_or(has_unit)::int \
             FROM unnest($2::text[], $3::text[], $4::bool[], $5::bool[]) \
             AS seen (system, code, has_unit, is_named) \
             WHERE has_unit = is_named OR EXISTS (SELECT FROM unitless_test AS kept \
             WHERE (kept.source_id, kept.system, kept.code) = ($1, seen.system, seen.code)) \
             GROUP BY system, code ORDER BY system, code \
             ON CONFLICT (source_id, system, code) DO UPDATE \
             SET messages = unitless_test.messages + EXCLUDED.messages, \
             with_unit = unitless_test.with_unit + EXCLUDED.with_unit, last_seen = now()",
        )
        .bind(id)
        .bind(&systems)
        .bind(&codes)
        .bind(&units)
        .bind(&named)
        .execute(&self.pool)
        .await?;
        if counted.rows_affected() == 0 {
            return Ok(());
        }
        sqlx::query(
            "WITH old AS (SELECT system, code FROM unitless_test WHERE source_id = $1 \
             ORDER BY last_seen DESC, system, code OFFSET $2), \
             free AS (SELECT system, code FROM unitless_test \
             WHERE source_id = $1 AND (system, code) IN (SELECT system, code FROM old) \
             FOR UPDATE SKIP LOCKED) \
             DELETE FROM unitless_test AS kept USING free WHERE kept.source_id = $1 \
             AND (kept.system, kept.code) = (free.system, free.code)",
        )
        .bind(id)
        .bind(KEPT)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns the tests of the source `id`, the one most messages brought
    /// without a unit first.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn of(&self, id: Uuid) -> Result<Vec<UnitlessTest>, sqlx::Error> {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT system, code, messages, with_unit, \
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
                |(system, code, messages, with_unit, first_seen, last_seen)| UnitlessTest {
                    system,
                    code,
                    messages: messages.cast_unsigned(),
                    with_unit: with_unit.cast_unsigned(),
                    first_seen,
                    last_seen,
                },
            )
            .collect())
    }
}
