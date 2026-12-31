// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The registered patients an operator looks at.
//!
//! A patient is one when the source states another given name or birth date than the identity
//! source had, and when the identity source answers the feed with a warning (`PIXm` 3.1.0
//! §2:3.104.4.1.4 leaves the answer to FHIR R4), and when the last day the source states of their
//! number is over and the identity source names nobody by it. The registration is applied all the same, so
//! this is a list to look through and no failure: a hospital names newborns and corrects names
//! every day. No specification governs it: our own design.

use std::collections::BTreeSet;

use ferrobridge_operator_api::inbound::{
    NoticeCount, NoticeKind, NoticedPatient, PatientsToLookAt,
};
use fhir_types::r4::patient::Patient;
use ihe_iti::pixm::source::{Receipt, Warning};

use super::store::{InboxStore, WorkKey};

/// The most patients one answer lists.
const LISTED: i64 = 200;

/// A listed patient as the store answers one.
type Row = (String, String, String, Vec<String>, String);

/// What was fed: the patient, and the system and the value of their own number.
pub(super) type Sent<'a> = (&'a Patient, &'a str, &'a str);

/// Whether the identifier of the patient at `place` is the number they were fed by.
fn is_own((patient, system, value): Sent<'_>, place: usize) -> bool {
    patient.identifier.get(place).is_some_and(|one| {
        let stated = one
            .system
            .as_ref()
            .and_then(|system| system.value.as_deref());
        let number = one.value.as_ref().and_then(|value| value.value.as_deref());
        (stated, number) == (Some(system), Some(value))
    })
}

/// Returns the kind of `warning`, by the place in the `Patient` it names. One about the number
/// the patient was fed by is about who the patient is, such as one that another patient had.
fn kind_of(warning: &Warning, sent: Sent<'_>) -> NoticeKind {
    match warning.identifier() {
        Some(place) if !is_own(sent, place) => NoticeKind::Number,
        None if warning.link().is_some() => NoticeKind::Link,
        _ => NoticeKind::Patient,
    }
}

/// Returns the kinds of the warnings of `receipt` about what was `sent`, `None` when the answer could not be read
/// whole, and logs how many there are of each, without a value.
pub(super) fn warned(
    receipt: &Receipt,
    source: &str,
    sent: Sent<'_>,
) -> Option<BTreeSet<NoticeKind>> {
    let Some(warnings) = receipt.warnings() else {
        tracing::warn!(
            source,
            "the identity source took a patient, and its answer could not be read whole, so its warnings are not known"
        );
        return None;
    };
    let kinds: Vec<_> = warnings.iter().map(|one| kind_of(one, sent)).collect();
    let count = |kind| kinds.iter().filter(|one| **one == kind).count();
    if !warnings.is_empty() {
        tracing::info!(
            name: "patient_index_warned",
            source,
            number = count(NoticeKind::Number),
            link = count(NoticeKind::Link),
            patient = count(NoticeKind::Patient),
            "the identity source took a patient and warned"
        );
    }
    Some(kinds.into_iter().collect())
}

/// Returns the kind the store writes as `name`.
fn named(name: &str) -> Result<NoticeKind, sqlx::Error> {
    NoticeKind::ALL
        .into_iter()
        .find(|kind| kind.as_str() == name)
        .ok_or_else(|| sqlx::Error::Decode("a kind of notice the bridge does not know".into()))
}

impl InboxStore {
    /// Records that the patient of the item `key` was changed as `kind` says.
    ///
    /// It stays when a later event changes nothing, since nobody may have looked yet. Returns
    /// whether it was not recorded before.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn changed(
        &self,
        key: &WorkKey,
        kind: NoticeKind,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "INSERT INTO index_notice (source_id, tenant, entity_key, kind) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (source_id, tenant, entity_key, kind) DO UPDATE SET seen_at = now() \
             RETURNING xmax = 0",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(kind.as_str())
        .fetch_one(self.pool())
        .await
    }

    /// Takes back that the patient of the item `key` was changed as `kinds` say, since the patient
    /// index refused it.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn unchanged(
        &self,
        key: &WorkKey,
        kinds: &[NoticeKind],
    ) -> Result<(), sqlx::Error> {
        let kinds: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
        sqlx::query(
            "DELETE FROM index_notice \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND kind = ANY($4)",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(kinds)
        .execute(self.pool())
        .await
        .map(drop)
    }

    /// Records the `kinds` of the warnings of the newest feed of the item `key`.
    ///
    /// A number or a link that is kept now is no longer listed, and neither is a last day, which is
    /// listed again when it is still over. A warning about the patient as
    /// a whole stays, as [`Self::changed`] does.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn index_warned(
        &self,
        key: &WorkKey,
        kinds: &BTreeSet<NoticeKind>,
    ) -> Result<(), sqlx::Error> {
        let kinds: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
        sqlx::query(
            "WITH kept AS (DELETE FROM index_notice \
               WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 \
                 AND kind IN ('number', 'link', 'last-day') AND kind <> ALL($4)) \
             INSERT INTO index_notice (source_id, tenant, entity_key, kind) \
             SELECT $1, $2, $3, kind FROM unnest($4::text[]) AS kind \
             ON CONFLICT (source_id, tenant, entity_key, kind) \
               DO UPDATE SET seen_at = now() WHERE index_notice.kind = 'patient'",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(&kinds)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Returns how many patients there are to look at, and the newest ones of `kinds`.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn to_look_at(&self, kinds: &[NoticeKind]) -> Result<PatientsToLookAt, sqlx::Error> {
        let counts: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT s.name, n.kind, count(*) FROM index_notice n \
             JOIN inbound_source s ON s.id = n.source_id \
             GROUP BY s.name, n.kind ORDER BY s.name, n.kind",
        )
        .fetch_all(self.pool())
        .await?;
        let kinds: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
        let patients: Vec<Row> = sqlx::query_as(
            "SELECT s.name, n.tenant, n.entity_key, array_agg(n.kind ORDER BY n.kind), \
               to_char(max(n.seen_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
             FROM index_notice n JOIN inbound_source s ON s.id = n.source_id \
             WHERE n.kind = ANY($1) GROUP BY s.name, n.tenant, n.entity_key \
             ORDER BY max(n.seen_at) DESC, s.name, n.tenant, n.entity_key LIMIT $2",
        )
        .bind(&kinds)
        .bind(LISTED)
        .fetch_all(self.pool())
        .await?;
        Ok(PatientsToLookAt {
            counts: counts
                .into_iter()
                .map(|(source, kind, patients)| {
                    Ok(NoticeCount {
                        source,
                        kind: named(&kind)?,
                        patients: patients.unsigned_abs(),
                    })
                })
                .collect::<Result<_, sqlx::Error>>()?,
            patients: patients
                .into_iter()
                .map(|(source, tenant, entity, kinds, seen_at)| {
                    Ok(NoticedPatient {
                        source,
                        tenant,
                        entity,
                        kinds: kinds
                            .iter()
                            .map(|kind| named(kind))
                            .collect::<Result<_, _>>()?,
                        seen_at,
                    })
                })
                .collect::<Result<_, sqlx::Error>>()?,
        })
    }
}
