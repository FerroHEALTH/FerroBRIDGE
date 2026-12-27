// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What messages told of before in the state store: the one table of the
//! identity map whose rows change, each write naming the revision it follows.

use std::time::Duration;

use sqlx::Row as _;

use super::StateStore;
use crate::identity::placed::{Key, Row, Rows};
use crate::identity::store::StoreError;

#[async_trait::async_trait]
impl Rows for StateStore {
    async fn row(&self, key: &Key) -> Result<Option<Row>, StoreError> {
        let found = sqlx::query(
            "SELECT revision, state::text AS state, \
             GREATEST(0, EXTRACT(EPOCH FROM clock_timestamp() - updated_at) * 1000)::bigint AS age \
             FROM placed WHERE kind = $1 AND number_hmac = $2",
        )
        .bind(key.kind())
        .bind(key.digest())
        .fetch_optional(&self.pool)
        .await?;
        let Some(found) = found else {
            return Ok(None);
        };
        let age: i64 = found.try_get("age")?;
        Ok(Some(Row {
            revision: found.try_get("revision")?,
            state: found.try_get("state")?,
            age: Duration::from_millis(age.unsigned_abs()),
        }))
    }

    async fn write_row(
        &self,
        key: &Key,
        state: &str,
        after: Option<i64>,
    ) -> Result<bool, StoreError> {
        let statement = if after.is_some() {
            "UPDATE placed SET state = $3::jsonb, revision = revision + 1, updated_at = now() \
             WHERE kind = $1 AND number_hmac = $2 AND revision = $4"
        } else {
            "INSERT INTO placed (kind, number_hmac, state, revision) \
             VALUES ($1, $2, $3::jsonb, COALESCE($4, 1)) \
             ON CONFLICT (kind, number_hmac) DO NOTHING"
        };
        let written = sqlx::query(statement)
            .bind(key.kind())
            .bind(key.digest())
            .bind(state)
            .bind(after)
            .execute(&self.pool)
            .await?;
        Ok(written.rows_affected() == 1)
    }
}
