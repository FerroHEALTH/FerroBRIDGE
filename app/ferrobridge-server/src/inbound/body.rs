// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bodies that wait in the inbound intake: the whole record of a patient,
//! or each change to it.
//!
//! A body is sealed under `[state.seal]` before it is written, and cleared once
//! it is applied. No specification governs an inbound intake: our own design.

use uuid::Uuid;

use super::store::{InboxStore, WorkKey};
use crate::store::seal::KeyId;

/// What an event carries, which the store seals before it is written and its
/// worker applies.
#[derive(Clone, PartialEq, Eq)]
pub enum Body {
    /// The whole record, a FHIR `Patient` as JSON. A newer one takes its place.
    Record(Vec<u8>),
    /// A change to the record, an HL7 v2 message. Every one is applied, in the
    /// order they arrived.
    Change(Vec<u8>),
}

impl Body {
    /// Returns the body's bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Record(bytes) | Self::Change(bytes) => bytes,
        }
    }

    /// Returns the body `bytes` hold: a message opens with its header segment,
    /// which no JSON does (HL7 v2.4 §2.16.9).
    fn of(bytes: Vec<u8>) -> Self {
        if bytes.starts_with(b"MSH") {
            Self::Change(bytes)
        } else {
            Self::Record(bytes)
        }
    }
}

/// The body of one event that still waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// The event.
    pub event: Uuid,
    /// Its body.
    pub body: Body,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Body(..)")
    }
}

/// Why an event's body could not be stored or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BodyError {
    /// A statement failed.
    #[error("the inbox statement failed")]
    Database(#[from] sqlx::Error),
    /// The store has no `[state.seal]` keys to seal a body under.
    #[error("the inbox has no [state.seal] keys to seal an event body under")]
    Unsealed,
    /// The body could not be sealed or did not open.
    #[error("an event body could not be sealed or did not open")]
    Seal(#[from] crate::store::seal::SealError),
    /// The stored key id does not read.
    #[error("an event body names a key id that does not read")]
    KeyId,
}

/// The sealed body of an event.
#[derive(Clone, Copy)]
pub struct Sealed<'a> {
    /// The id of the key it is sealed under.
    pub key_id: &'a str,
    /// The sealed bytes.
    pub bytes: &'a [u8],
    /// Whether it is a change to the record, and not the whole of it.
    pub change: bool,
}

impl std::fmt::Debug for Sealed<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealed(..)")
    }
}

impl InboxStore {
    /// Returns the opened bodies that still wait for `key`, in the order they
    /// arrived, up to the event that moved it to `generation`; none when the
    /// item moved on or no event of it has a body.
    ///
    /// # Errors
    /// Returns [`BodyError`] when a statement fails, the store has no keys
    /// or a body does not open.
    pub async fn waiting(&self, key: &WorkKey, generation: i64) -> Result<Vec<Waiting>, BodyError> {
        // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so they sort as they arrived.
        let rows: Vec<(Uuid, Vec<u8>, String)> = sqlx::query_as(
            "SELECT e.id, e.body, e.body_key_id FROM inbound_work w \
             JOIN inbound_event e ON e.source_id = w.source_id AND e.tenant = w.tenant \
               AND e.entity_key = w.entity_key AND e.id <= w.event_id \
             WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
               AND w.generation = $4 AND e.body IS NOT NULL ORDER BY e.id",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(generation)
        .fetch_all(self.pool())
        .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let keys = self.keys().ok_or(BodyError::Unsealed)?;
        let context = body_context(key.source_id, &key.tenant, &key.entity);
        rows.into_iter()
            .map(|(event, sealed, key_id)| {
                let key_id = KeyId::new(&key_id).map_err(|_invalid| BodyError::KeyId)?;
                let body = Body::of(keys.open(&key_id, &context, &sealed)?);
                Ok(Waiting { event, body })
            })
            .collect()
    }

    /// Clears the bodies of `events`, which their worker applied (GDPR Art
    /// 5(1)(e)).
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn clear_bodies(&self, events: &[Uuid]) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE inbound_event SET body = NULL, body_key_id = NULL WHERE id = ANY($1)")
            .bind(events)
            .execute(self.pool())
            .await?;
        Ok(())
    }
}

/// Returns the associated data an event body of `entity` is sealed with.
pub(super) fn body_context(source_id: Uuid, tenant: &str, entity: &str) -> Vec<u8> {
    format!("inbound-event:{source_id}:{tenant}:{entity}").into_bytes()
}
