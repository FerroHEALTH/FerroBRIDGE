// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the registration of a patient stands, asked by the patient's own
//! identifier.
//!
//! The intake keeps one work item per entity of a source. A message of another
//! source names the same patient by identifier alone, so the item is found by
//! that. No specification governs an inbound intake: our own design.

use crate::hl7v2::wait::Standing;
use crate::inbound::store::InboxStore;

impl InboxStore {
    /// Returns where the registration of the patient stands who has one of
    /// `identifiers`, each a system and a value, whichever source it came
    /// from.
    ///
    /// A source names its patients under a tenant, which is the identifier
    /// system itself for an HL7 v2 sender and stands for the system its
    /// document gives it for any other. A registration on its way comes
    /// before one that failed, and that before one that was applied.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn standing(&self, identifiers: &[(&str, &str)]) -> Result<Standing, sqlx::Error> {
        let (systems, values): (Vec<&str>, Vec<&str>) = identifiers.iter().copied().unzip();
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT w.state, w.park_reason \
             FROM unnest($1::text[], $2::text[]) AS asked (system, value) \
             JOIN inbound_work w ON w.entity_key = asked.value AND w.change = 'upsert' \
             JOIN inbound_source s ON s.id = w.source_id \
             WHERE w.state IN ('pending', 'running', 'parked', 'done') \
               AND (w.tenant = asked.system OR EXISTS ( \
                 SELECT FROM jsonb_path_query(s.document, '$.tenants[*]') AS served \
                 WHERE served ->> 'tenant' = w.tenant \
                   AND served ->> 'identifier_system' = asked.system)) \
             ORDER BY array_position(ARRAY['running', 'pending', 'parked', 'done'], w.state) \
             LIMIT 1",
        )
        .bind(systems)
        .bind(values)
        .fetch_optional(self.pool())
        .await?;
        Ok(match row {
            None => Standing::None,
            Some((state, reason)) => match state.as_str() {
                "parked" => Standing::Parked(reason.unwrap_or_default()),
                "done" => Standing::Applied,
                _ => Standing::Coming,
            },
        })
    }
}
