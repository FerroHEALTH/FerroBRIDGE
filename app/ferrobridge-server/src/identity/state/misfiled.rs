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
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use sqlx::Row as _;

use super::rows::checked;
use super::{StateStore, numbers};
use crate::cdr::ids::EhrId;
use crate::failures::lane_name;
use crate::failures::words::{IN_WORDS, IN_WORDS_BESIDE};
use crate::identity::PersonId;
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::derive::{self, EntryKey};
use crate::identity::placed::{Key, Record};
use crate::identity::record::CompositionBinding;
use crate::identity::store::StoreError;
use crate::identity::vaccination::{Dose, Vaccinations};
use crate::identity::visit::VisitRecord;
use crate::store::listen::IDENTITY;
use ferrobridge_operator_api::failures::Lane;

/// Commits `transaction`, which moved bindings, and has every replica drop its copy of them.
async fn told(mut transaction: sqlx::Transaction<'_, sqlx::Postgres>) -> Result<(), StoreError> {
    IDENTITY
        .notify(&mut transaction, "moved")
        .await
        .map_err(StoreError::from)?;
    transaction.commit().await?;
    Ok(())
}

/// The R4 type a vaccination is served as.
const VACCINATION: &str = "Immunization";

/// The R4 type an allergy is served as.
const ALLERGY: &str = "AllergyIntolerance";

/// The R4 type a visit is served as.
const VISIT: &str = "Encounter";

/// A row of what stands in one EHR, of which one thing goes along with its composition.
trait Carried: Record + Send + Sync + Unpin + 'static {
    /// The member of the row that lists the things.
    const MEMBER: &'static str;

    /// Takes the thing served as `id` out and returns a row of it alone, `None` when there
    /// is none. Its composition was copied at the version `copied` and stands at `moved`.
    fn leaving(&mut self, id: &str, versions: (&str, &str)) -> Option<Self>;
}

impl Carried for Vaccinations {
    const MEMBER: &'static str = "doses";

    fn leaving(&mut self, id: &str, _versions: (&str, &str)) -> Option<Self> {
        let is_it = |dose: &mut Dose| dose.immunization == id;
        let doses: Vec<Dose> = self.doses.extract_if(.., is_it).collect();
        (!doses.is_empty()).then_some(Self { doses })
    }
}

impl Carried for Allergies {
    const MEMBER: &'static str = "allergies";

    fn leaving(&mut self, id: &str, (copied, moved): (&str, &str)) -> Option<Self> {
        let is_it = |one: &mut Allergy| one.resource.as_deref() == Some(id);
        let mut allergies: Vec<Allergy> = self.allergies.extract_if(.., is_it).collect();
        for one in &mut allergies {
            // A version somebody else wrote stays another one than the bridge's.
            if one.version.as_deref() == Some(copied) {
                one.version = Some(moved.to_owned());
            }
        }
        (!allergies.is_empty()).then_some(Self { allergies })
    }
}

/// One composition, the record it stands in and one number it came in under.
#[derive(Debug, Clone)]
pub struct Held {
    /// The version container.
    pub container: String,
    /// The EHR.
    pub ehr_id: String,
    /// The number.
    pub number: SourceIdentifier,
    /// The digest of each pseudonym that was one patient with the one who had the number, when
    /// the composition was stored: none when no merge was told.
    pub joined: Vec<Vec<u8>>,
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
               n.number_sealed, c.joined FROM composition_number c \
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
                    joined: row.try_get::<Option<_>, _>("joined")?.unwrap_or_default(),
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

    /// Returns the EHR and the container of each composition that came in under
    /// one of `asked`, but of those a person left where they stand.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub(super) async fn not_left_under(
        &self,
        asked: &[SourceIdentifier],
    ) -> Result<Vec<(String, String)>, StoreError> {
        let (systems, digests): (Vec<&str>, Vec<Vec<u8>>) = asked
            .iter()
            .map(|number| (number.system(), numbers::digest(&self.numbers, number)))
            .unzip();
        Ok(sqlx::query_as(
            "SELECT DISTINCT c.ehr_id, c.versioned_object_uid FROM composition_number c \
             JOIN UNNEST($1::text[], $2::bytea[]) AS u(system, number_hmac) \
             USING (system, number_hmac) \
             WHERE NOT EXISTS (SELECT 1 FROM failure f WHERE f.lane = 'patient-record' \
               AND f.composition = c.versioned_object_uid AND f.state = 'dismissed') \
             ORDER BY c.ehr_id, c.versioned_object_uid",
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

    /// Returns whether the composition `container` is on its way to another record, as
    /// `connection` sees it.
    ///
    /// # Errors
    ///
    /// Returns [`sqlx::Error`] when the store cannot be read.
    pub(crate) async fn is_moving(
        connection: &mut sqlx::PgConnection,
        container: &str,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM composition_move WHERE versioned_object_uid = $1)",
        )
        .bind(container)
        .fetch_one(connection)
        .await
    }

    /// Returns whether the composition `container` is listed as one of two persons, or
    /// as one whose number is another patient's now, and for no other reason, and is not on its way to another record.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub(super) async fn mixed(&self, container: &str) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT COALESCE((SELECT bool_and(reason_code = ANY($2)) FROM failure \
               WHERE lane = 'patient-record' AND composition = $1 \
               AND state NOT IN ('resolved', 'dismissed')), false) \
             AND NOT EXISTS (SELECT 1 FROM composition_move WHERE versioned_object_uid = $1)",
        )
        .bind(container)
        .bind([crate::misfiled::MIXED, crate::misfiled::PASSED_ON])
        .fetch_one(&self.pool)
        .await?)
    }

    /// Returns how many open entries call a composition another person's that was stored without
    /// a word on who was one patient then.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub(crate) async fn unproven_moves(&self) -> Result<i64, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM failure f WHERE f.lane = 'patient-record' \
               AND f.reason_code = $1 AND f.state NOT IN ('resolved', 'dismissed') \
               AND NOT EXISTS (SELECT 1 FROM composition_number c \
                 WHERE c.versioned_object_uid = f.composition AND c.joined IS NOT NULL) \
               AND NOT EXISTS (SELECT 1 FROM composition_move m \
                 WHERE m.versioned_object_uid = f.composition)",
        )
        .bind(crate::misfiled::MISFILED)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Returns the digest `person` is kept under beside a number ([`Held::joined`]).
    pub(crate) fn joined_as(&self, person: &PersonId) -> Vec<u8> {
        self.person_key(person).1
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
    /// from and the numbers it came in under. What a sent vaccination, allergy or change
    /// of a visit is compared with goes along.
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
        self.bound_to(&mut transaction, underway, (to, version))
            .await?;
        sqlx::query(
            "UPDATE composition_move SET moved_version = $2 WHERE versioned_object_uid = $1",
        )
        .bind(&underway.container)
        .bind(version)
        .execute(&mut *transaction)
        .await?;
        told(transaction).await
    }

    /// Ends the move of `underway`, whose copy is deleted: every row names the composition
    /// again that was copied.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written; no row
    /// is changed then.
    pub async fn taken_back(
        &self,
        underway: &Underway,
        (origin, copy): (&HierObjectId, &ObjectVersionId),
    ) -> Result<(), StoreError> {
        let back = Underway {
            container: copy.versioned_object_id().value().to_owned(),
            from: underway.to.clone(),
            to: underway.from.clone(),
            contribution: underway.contribution.clone(),
            copied: copy.value().to_owned(),
            moved: None,
        };
        let mut transaction = self.pool.begin().await?;
        self.bound_to(&mut transaction, &back, (origin, &underway.copied))
            .await?;
        sqlx::query("DELETE FROM composition_move WHERE versioned_object_uid = $1")
            .bind(&underway.container)
            .execute(&mut *transaction)
            .await?;
        told(transaction).await
    }

    /// Makes every row that names the composition of `underway` name `version` in the
    /// container `to`.
    async fn bound_to(
        &self,
        transaction: &mut sqlx::PgConnection,
        underway: &Underway,
        (to, version): (&HierObjectId, &str),
    ) -> Result<(), StoreError> {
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
            let one = (internal_id.as_str(), version);
            match resource_type.as_str() {
                VACCINATION => {
                    self.carry::<Vaccinations>(transaction, underway, one)
                        .await?;
                }
                ALLERGY => {
                    self.carry::<Allergies>(transaction, underway, one).await?;
                }
                // A version somebody else wrote stays another one than the bridge's.
                VISIT => {
                    sqlx::query(
                        "UPDATE placed SET revision = revision + 1, updated_at = now(), \
                           state = jsonb_set(state, '{written,version}', to_jsonb($4::text)) \
                         WHERE kind = $1 AND state ->> 'encounter' = $2 \
                           AND state #>> '{written,version}' = $3",
                    )
                    .bind(VisitRecord::KIND)
                    .bind(&internal_id)
                    .bind(&underway.copied)
                    .bind(version)
                    .execute(&mut *transaction)
                    .await?;
                }
                _ => {}
            }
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
        // The question on an allergy in words goes with the allergy.
        for question in [
            "UPDATE failure SET composition = $2 WHERE composition = $1 AND reason_code = ANY($3)",
            "UPDATE failure_history SET detail = replace(detail, $1, $2) FROM failure \
             WHERE failure_id = failure.id AND failure.reason_code = ANY($3) \
               AND strpos(detail, $1) > 0",
        ] {
            sqlx::query(question)
                .bind(&underway.container)
                .bind(to.value())
                .bind([IN_WORDS, IN_WORDS_BESIDE])
                .execute(&mut *transaction)
                .await?;
        }
        Ok(())
    }

    /// Takes what the bridge knows of the resource `id` from the EHR `underway` leaves to
    /// the one it goes to, where its copy has the version `moved`, so a list sent again
    /// finds it.
    async fn carry<R: Carried>(
        &self,
        connection: &mut sqlx::PgConnection,
        underway: &Underway,
        (id, moved): (&str, &str),
    ) -> Result<(), StoreError> {
        let of = |ehr: &str| {
            let ehr = checked(id, "ehr_id", ehr.to_owned(), EhrId::new)?;
            Ok::<_, StoreError>(Key::of_ehr::<R>(self, &ehr))
        };
        let (from, to) = (of(&underway.from)?, of(&underway.to)?);
        let left: Option<sqlx::types::Json<R>> = sqlx::query_scalar(
            "SELECT state FROM placed WHERE kind = $1 AND number_hmac = $2 FOR UPDATE",
        )
        .bind(from.kind())
        .bind(from.digest())
        .fetch_optional(&mut *connection)
        .await?;
        // NOTE: what came as FHIR has no row, so there is legitimately nothing to take.
        let Some(sqlx::types::Json(mut left)) = left else {
            return Ok(());
        };
        let Some(gone) = left.leaving(id, (&underway.copied, moved)) else {
            return Ok(());
        };
        sqlx::query(
            "UPDATE placed SET state = $3, revision = revision + 1, updated_at = now() \
             WHERE kind = $1 AND number_hmac = $2",
        )
        .bind(from.kind())
        .bind(from.digest())
        .bind(sqlx::types::Json(&left))
        .execute(&mut *connection)
        .await?;
        sqlx::query(
            "INSERT INTO placed AS p (kind, number_hmac, state, revision) \
             VALUES ($1, $2, $3, 1) \
             ON CONFLICT (kind, number_hmac) DO UPDATE SET revision = p.revision + 1, \
             updated_at = now(), \
             state = jsonb_build_object($4::text, \
               (p.state -> $4::text) || (excluded.state -> $4::text))",
        )
        .bind(to.kind())
        .bind(to.digest())
        .bind(sqlx::types::Json(&gone))
        .bind(R::MEMBER)
        .execute(&mut *connection)
        .await?;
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
