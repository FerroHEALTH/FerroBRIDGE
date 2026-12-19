// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test cases in the state store: a synthetic sample per case, the
//! direction it runs in, the template or the profile it runs against, and
//! the output it is expected to give.
//!
//! A case is saved whole and removed whole; nothing changes one in place.
//! No specification governs the store: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a test case keeps its sample and its expected output as the JSON the operator posted"
)]

use ferrobridge_operator_api::test_cases::{Direction, Summary, TestCase, Write};
use sqlx::Row as _;
use sqlx::postgres::{PgPool, PgRow};
use uuid::Uuid;

/// The columns a case's summary is read with, as one literal for `concat!`.
macro_rules! summary_columns {
    () => {
        "id, name, direction, target, author, \
         to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created"
    };
}

/// The most cases the listing names.
pub const LISTED: i64 = 500;

/// Why the test-case store could not answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TestCaseError {
    /// PostgreSQL refused the statement or could not be reached.
    #[error("the test-case store refused the statement")]
    Store(#[from] sqlx::Error),
    /// A stored sample or expected output is no JSON.
    #[error("the test-case store holds a document that is no JSON")]
    Document(#[source] serde_json::Error),
    /// A stored direction is none the API names.
    #[error("the test-case store holds a direction the bridge does not name")]
    Direction,
}

/// The test cases of the state store.
#[derive(Debug, Clone)]
pub struct TestCases {
    /// The state store's pool.
    pool: PgPool,
}

impl TestCases {
    /// Returns the test cases in `store`.
    #[must_use]
    pub fn new(store: &crate::store::Store) -> Self {
        Self {
            pool: store.pool().clone(),
        }
    }

    /// Returns the newest [`LISTED`] cases, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`TestCaseError`] when the store cannot be read.
    pub async fn list(&self) -> Result<Vec<Summary>, TestCaseError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            summary_columns!(),
            " FROM mapping_test_case ORDER BY created_at DESC, id LIMIT $1"
        ))
        .bind(LISTED)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(summary).collect()
    }

    /// Returns the case `id`, `None` when the store holds none.
    ///
    /// # Errors
    ///
    /// Returns [`TestCaseError`] when the store cannot be read.
    pub async fn get(&self, id: Uuid) -> Result<Option<TestCase>, TestCaseError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            summary_columns!(),
            ", sample::text AS sample, expected::text AS expected FROM mapping_test_case WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok(TestCase {
                summary: summary(&row)?,
                sample: json(&row, "sample")?,
                expected: json(&row, "expected")?,
            })
        })
        .transpose()
    }

    /// Saves `write` as a new case by `author`, answering its summary.
    ///
    /// # Errors
    ///
    /// Returns [`TestCaseError`] when the store refuses the row.
    pub async fn create(&self, write: &Write, author: &str) -> Result<Summary, TestCaseError> {
        let row = sqlx::query(concat!(
            "INSERT INTO mapping_test_case (name, direction, target, sample, expected, author) \
             VALUES ($1, $2, $3, $4::jsonb, $5::jsonb, $6) RETURNING ",
            summary_columns!()
        ))
        .bind(&write.name)
        .bind(write.direction.as_str())
        .bind(&write.target)
        .bind(write.sample.to_string())
        .bind(write.expected.to_string())
        .bind(author)
        .fetch_one(&self.pool)
        .await?;
        summary(&row)
    }

    /// Removes the case `id`, answering whether the store held it.
    ///
    /// # Errors
    ///
    /// Returns [`TestCaseError`] when the store refuses the statement.
    pub async fn remove(&self, id: Uuid) -> Result<bool, TestCaseError> {
        let done = sqlx::query("DELETE FROM mapping_test_case WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

/// Reads the summary columns of `row`.
fn summary(row: &PgRow) -> Result<Summary, TestCaseError> {
    let direction: String = row.try_get("direction")?;
    Ok(Summary {
        id: row.try_get::<Uuid, _>("id")?.to_string(),
        name: row.try_get("name")?,
        direction: direction_of(&direction).ok_or(TestCaseError::Direction)?,
        target: row.try_get("target")?,
        author: row.try_get("author")?,
        created: row.try_get("created")?,
    })
}

/// Reads the JSON text column `column` of `row`.
fn json(row: &PgRow, column: &str) -> Result<serde_json::Value, TestCaseError> {
    let text: String = row.try_get(column)?;
    serde_json::from_str(&text).map_err(TestCaseError::Document)
}

/// Returns the direction `text` names, `None` for none.
fn direction_of(text: &str) -> Option<Direction> {
    [
        Direction::ToFhir,
        Direction::ToOpenehr,
        Direction::ToOmop,
        Direction::Validate,
    ]
    .into_iter()
    .find(|direction| direction.as_str() == text)
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::test_cases::Direction;

    use super::direction_of;

    #[test]
    fn every_direction_reads_back_from_its_text() {
        for direction in [
            Direction::ToFhir,
            Direction::ToOpenehr,
            Direction::ToOmop,
            Direction::Validate,
        ] {
            assert_eq!(Some(direction), direction_of(direction.as_str()));
        }
        assert_eq!(None, direction_of("to-hl7v2"));
    }
}
