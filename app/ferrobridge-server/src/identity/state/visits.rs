// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visits of the identity map in the state store: the one table of it
//! whose rows change, each write naming the revision it follows.

use sqlx::Row as _;

use super::StateStore;
use crate::identity::store::StoreError;
use crate::identity::visit::{Visit, VisitKey, VisitRecord, Visits};

/// The key a refusal names, which says nothing of the visit.
const ROW: &str = "placed_visit";

#[async_trait::async_trait]
impl Visits for StateStore {
    async fn visit_of(&self, key: &VisitKey) -> Result<Option<Visit>, StoreError> {
        let row = sqlx::query(
            "SELECT revision, state::text AS state FROM placed_visit WHERE visit_hmac = $1",
        )
        .bind(key.as_bytes())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let state: String = row.try_get("state")?;
        Ok(Some(Visit {
            revision: row.try_get("revision")?,
            record: serde_json::from_str(&state).map_err(unreadable)?,
        }))
    }

    async fn record_visit(
        &self,
        key: &VisitKey,
        record: &VisitRecord,
        after: Option<i64>,
    ) -> Result<bool, StoreError> {
        let state = serde_json::to_string(record).map_err(unreadable)?;
        let statement = if after.is_some() {
            "UPDATE placed_visit SET state = $2::jsonb, revision = revision + 1, updated_at = now() \
             WHERE visit_hmac = $1 AND revision = $3"
        } else {
            "INSERT INTO placed_visit (visit_hmac, state, revision) \
             VALUES ($1, $2::jsonb, COALESCE($3, 1)) ON CONFLICT (visit_hmac) DO NOTHING"
        };
        let written = sqlx::query(statement)
            .bind(key.as_bytes())
            .bind(&state)
            .bind(after)
            .execute(&self.pool)
            .await?;
        Ok(written.rows_affected() == 1)
    }
}

/// Returns the refusal of a record this version cannot write or read.
fn unreadable(source: serde_json::Error) -> StoreError {
    StoreError::Record {
        key: String::from(ROW),
        source: Box::new(source),
    }
}
