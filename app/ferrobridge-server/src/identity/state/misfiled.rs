// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the identity map knows of the compositions an undone merge left in
//! the record of another person, and the move that brings one back.
//!
//! The bindings of a composition are the only rows of the map that change
//! after they were written, and only here: every replica drops its copy of
//! them in the transaction that moves them. No specification governs the
//! storage: our own design.

use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use sqlx::Row as _;

use super::{StateStore, numbers};
use crate::failures::lane_name;
use crate::identity::derive::{self, EntryKey};
use crate::identity::record::CompositionBinding;
use crate::identity::store::StoreError;
use crate::store::listen::IDENTITY;
use ferrobridge_operator_api::failures::Lane;

/// One composition, the record it stands in and one number it came in under.
#[derive(Debug, Clone)]
pub struct Held {
    /// The version container.
    pub container: String,
    /// The EHR.
    pub ehr_id: String,
    /// The number.
    pub number: SourceIdentifier,
}

/// A composition on its way to the record of the person it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Underway {
    /// The version container the composition leaves.
    pub container: String,
    /// The EHR it leaves.
    pub from: String,
    /// The EHR it goes to.
    pub to: String,
    /// The CONTRIBUTION its copy is committed in.
    pub contribution: String,
    /// The version that was copied.
    pub copied: String,
    /// The version the copy has, once the CDR is known to hold it.
    pub moved: Option<String>,
}

impl StateStore {
    /// Returns every composition of the EHRs `ehrs` with each number it came
    /// in under, leaving out one that is being moved.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or a number does
    /// not open.
    pub async fn held_in(&self, ehrs: &[String]) -> Result<Vec<Held>, StoreError> {
        let rows = sqlx::query(
            "SELECT c.versioned_object_uid, c.ehr_id, n.system, n.number_hmac, n.key_id, \
               n.number_sealed FROM composition_number c \
             JOIN patient_number n USING (system, number_hmac) \
             WHERE c.ehr_id = ANY($1) AND NOT EXISTS (SELECT 1 FROM composition_move m \
               WHERE m.versioned_object_uid = c.versioned_object_uid) \
             ORDER BY c.ehr_id COLLATE \"C\", c.versioned_object_uid COLLATE \"C\", \
               n.system COLLATE \"C\", n.number_hmac",
        )
        .bind(ehrs)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let container: String = row.try_get("versioned_object_uid")?;
                Ok(Held {
                    number: numbers::opened(&self.numbers, &container, row)?,
                    ehr_id: row.try_get("ehr_id")?,
                    container,
                })
            })
            .collect()
    }

    /// Returns the EHRs that hold a composition which came in under one of
    /// `asked`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn ehrs_under(&self, asked: &[SourceIdentifier]) -> Result<Vec<String>, StoreError> {
        let (systems, digests): (Vec<&str>, Vec<Vec<u8>>) = asked
            .iter()
            .map(|number| (number.system(), numbers::digest(&self.numbers, number)))
            .unzip();
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT c.ehr_id FROM composition_number c \
             JOIN UNNEST($1::text[], $2::bytea[]) AS u(system, number_hmac) \
             USING (system, number_hmac) ORDER BY c.ehr_id",
        )
        .bind(&systems)
        .bind(&digests)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Returns the EHRs a merge may have reached: one whose compositions came
    /// in under more than one number, and one that shares a number with
    /// another.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn ehrs_a_merge_may_have_reached(&self) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT c.ehr_id FROM composition_number c WHERE EXISTS ( \
               SELECT 1 FROM composition_number o WHERE o.ehr_id = c.ehr_id \
                 AND (o.system, o.number_hmac) <> (c.system, c.number_hmac)) \
             OR EXISTS (SELECT 1 FROM composition_number o WHERE o.system = c.system \
                 AND o.number_hmac = c.number_hmac AND o.ehr_id <> c.ehr_id) \
             ORDER BY c.ehr_id",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Returns every composition of `ehr` a number is kept for, and each one on
    /// its way out of it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn numbered_in(
        &self,
        ehr: &str,
    ) -> Result<std::collections::BTreeSet<String>, StoreError> {
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT versioned_object_uid FROM composition_number WHERE ehr_id = $1 \
             UNION SELECT versioned_object_uid FROM composition_move WHERE from_ehr_id = $1",
        )
        .bind(ehr)
        .fetch_all(&self.pool)
        .await?;
        Ok(found.into_iter().collect())
    }

    /// Waits until no other check writes what it found in `ehr`, and keeps the
    /// next one waiting until the transaction of `connection` ends.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store does not answer.
    pub async fn one_check_of(
        connection: &mut sqlx::PgConnection,
        ehr: &str,
    ) -> Result<(), StoreError> {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ferrobridge_misfiled:' || $1))")
            .bind(ehr)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Returns the compositions that stand in `ehr` under a number and are not
    /// being moved, as `connection` sees them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn standing_in(
        connection: &mut sqlx::PgConnection,
        ehr: &str,
    ) -> Result<std::collections::BTreeSet<String>, StoreError> {
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT c.versioned_object_uid FROM composition_number c \
             WHERE c.ehr_id = $1 AND NOT EXISTS (SELECT 1 FROM composition_move m \
               WHERE m.versioned_object_uid = c.versioned_object_uid)",
        )
        .bind(ehr)
        .fetch_all(connection)
        .await?;
        Ok(found.into_iter().collect())
    }

    /// Returns whether a person still has to decide about the composition
    /// `container`, or it is on its way to another record.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub(super) async fn undecided(&self, container: &str) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM failure WHERE lane = 'patient-record' \
               AND composition = $1 AND state NOT IN ('resolved', 'dismissed')) \
             OR EXISTS (SELECT 1 FROM composition_move WHERE versioned_object_uid = $1)",
        )
        .bind(container)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Returns the move of the composition `container`, when one is under
    /// way.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn underway(&self, container: &str) -> Result<Option<Underway>, StoreError> {
        let row: Option<(String, String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT from_ehr_id, to_ehr_id, contribution_uid, copied_version, moved_version \
             FROM composition_move WHERE versioned_object_uid = $1",
        )
        .bind(container)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(from, to, contribution, copied, moved)| Underway {
            container: container.to_owned(),
            from,
            to,
            contribution,
            copied,
            moved,
        }))
    }

    /// Records that `planned` is about to be committed, before the CDR hears
    /// of it; `false` when the composition is on its way already.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    pub async fn plan_move(&self, planned: &Underway) -> Result<bool, StoreError> {
        let planned = sqlx::query(
            "INSERT INTO composition_move (versioned_object_uid, from_ehr_id, to_ehr_id, \
               contribution_uid, copied_version) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (versioned_object_uid) DO NOTHING",
        )
        .bind(&planned.container)
        .bind(&planned.from)
        .bind(&planned.to)
        .bind(&planned.contribution)
        .bind(&planned.copied)
        .execute(&self.pool)
        .await?;
        Ok(planned.rows_affected() == 1)
    }

    /// Forgets the planned move of `container` whose copy the CDR does not
    /// hold.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    pub async fn unplan_move(&self, container: &str) -> Result<(), StoreError> {
        sqlx::query(
            "DELETE FROM composition_move WHERE versioned_object_uid = $1 AND moved_version IS NULL",
        )
        .bind(container)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Records that the CDR holds the copy of `underway` as `version` in the
    /// container `to`, and makes every row that named the composition name the
    /// copy: the resources it is served as, the messages and sources it came
    /// from and the numbers it came in under.
    ///
    /// A resource keeps its id, also for a later version of the copy.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written; no row
    /// is changed then.
    pub async fn rebind(
        &self,
        underway: &Underway,
        (to, version): (&HierObjectId, &str),
    ) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        let bound: Vec<(String, String, sqlx::types::Json<CompositionBinding>)> = sqlx::query_as(
            "SELECT resource_type, internal_id, binding FROM composition_binding \
             WHERE binding ->> 'versioned_object_uid' = $1 FOR UPDATE",
        )
        .bind(&underway.container)
        .fetch_all(&mut *transaction)
        .await?;
        for (resource_type, internal_id, sqlx::types::Json(mut binding)) in bound {
            binding.ehr_id.clone_from(&underway.to);
            binding.versioned_object_uid = to.value().to_owned();
            if binding.created.is_none() {
                let key = EntryKey::new(to.clone(), binding.entry_path.as_str());
                sqlx::query(
                    "INSERT INTO external_internal (resource_type, external_id, internal_id) \
                     VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                )
                .bind(&resource_type)
                .bind(derive::map_key(&key).as_str())
                .bind(&internal_id)
                .execute(&mut *transaction)
                .await?;
            }
            sqlx::query(
                "UPDATE composition_binding SET binding = $3 \
                 WHERE resource_type = $1 AND internal_id = $2",
            )
            .bind(&resource_type)
            .bind(&internal_id)
            .bind(sqlx::types::Json(&binding))
            .execute(&mut *transaction)
            .await?;
        }
        for table in [
            "UPDATE consumed_source SET versioned_object_uid = $2, ehr_id = $3 \
             WHERE versioned_object_uid = $1",
            "UPDATE composition_number SET versioned_object_uid = $2, ehr_id = $3 \
             WHERE versioned_object_uid = $1",
        ] {
            sqlx::query(table)
                .bind(&underway.container)
                .bind(to.value())
                .bind(&underway.to)
                .execute(&mut *transaction)
                .await?;
        }
        sqlx::query(
            "UPDATE composition_move SET moved_version = $2 WHERE versioned_object_uid = $1",
        )
        .bind(&underway.container)
        .bind(version)
        .execute(&mut *transaction)
        .await?;
        IDENTITY
            .notify(&mut transaction, "moved")
            .await
            .map_err(StoreError::from)?;
        transaction.commit().await?;
        Ok(())
    }

    /// Records that the copy of `container` is `moved` now, made of the version
    /// `copied`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    pub async fn copied_again(
        &self,
        container: &str,
        (copied, moved): (&str, &str),
    ) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE composition_move SET copied_version = $2, moved_version = $3 \
             WHERE versioned_object_uid = $1",
        )
        .bind(container)
        .bind(copied)
        .bind(moved)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Records that the composition `container` stands in the right record
    /// alone, and resolves its entry of the failures queue as `by` decided it
    /// for `reason`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    pub async fn moved(
        &self,
        container: &str,
        (by, reason): (&str, &str),
    ) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM composition_move WHERE versioned_object_uid = $1")
            .bind(container)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "WITH done AS (UPDATE failure SET state = 'resolved' \
               WHERE lane = $1 AND composition = $2 AND state NOT IN ('resolved', 'dismissed') \
               RETURNING id) \
             INSERT INTO failure_history (failure_id, kind, actor, detail) \
             SELECT id, 'resolved', $3, $4 FROM done",
        )
        .bind(lane_name(Lane::PatientRecord))
        .bind(container)
        .bind(by)
        .bind(reason)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}
