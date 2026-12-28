// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statements that forget an erased composition, EHR or patient.
//!
//! Each erasure is one transaction, but for the patient numbers, which go last: a
//! repeat finds by them what a broken one left. No specification governs the
//! storage: our own design.

use std::collections::BTreeSet;

use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::ExposeSecret as _;
use sqlx::PgConnection;

use super::{StateStore, numbers};
use crate::cdr::ids::EhrId;
use crate::identity::allergy::Allergies;
use crate::identity::death::DeathRecord;
use crate::identity::erased::{Erased, Forgets, left};
use crate::identity::placed::{Digest, Issuer, Key, Record as _};
use crate::identity::store::{NumbersOf, StoreError};
use crate::identity::vaccination::Vaccinations;
use crate::identity::visit::VisitRecord;
use crate::store::listen::IDENTITY;

/// What the rows that went leave to be found by.
#[derive(Debug, Default)]
struct Gone {
    /// The version containers of the compositions.
    containers: Vec<String>,
    /// The resources they were served as.
    resources: BTreeSet<String>,
    /// The digests of the visits, as the row of a death names them.
    visits: Vec<String>,
    /// What the failures queue knows each row and each message by.
    entries: Vec<String>,
}

#[async_trait::async_trait]
impl Forgets for StateStore {
    async fn forget_erased(&self, erased: Erased<'_>) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        let mut gone = Gone::default();
        match erased {
            Erased::Composition(container) => {
                resources(&mut transaction, erased, &mut gone).await?;
                placed(&mut transaction, &mut gone).await?;
                failures(&mut transaction, &gone).await?;
                IDENTITY.notify(&mut transaction, "erased").await?;
                transaction.commit().await?;
                numbers::forget(&self.pool, &self.numbers, NumbersOf::Composition(container)).await
            }
            Erased::Ehr(ehr) => {
                let alone = self.numbers_alone_in(&mut transaction, ehr).await?;
                resources(&mut transaction, erased, &mut gone).await?;
                placed(&mut transaction, &mut gone).await?;
                self.patient_of(&mut transaction, ehr, &mut gone).await?;
                for number in &alone {
                    self.patient(&mut transaction, number, &mut gone).await?;
                }
                failures(&mut transaction, &gone).await?;
                IDENTITY.notify(&mut transaction, "erased").await?;
                transaction.commit().await?;
                numbers::forget(&self.pool, &self.numbers, NumbersOf::Ehr(ehr)).await
            }
            Erased::Party(party) => {
                sqlx::query("DELETE FROM party_person WHERE party_uid = $1")
                    .bind(party)
                    .execute(&mut *transaction)
                    .await?;
                Ok(transaction.commit().await?)
            }
        }
    }

    async fn forget_patient(&self, number: &SourceIdentifier) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        let mut gone = Gone::default();
        self.patient(&mut transaction, number, &mut gone).await?;
        failures(&mut transaction, &gone).await?;
        transaction.commit().await?;
        numbers::forget(&self.pool, &self.numbers, NumbersOf::Number(number)).await
    }
}

/// Forgets the resources of what was `erased` and the sources they came from.
async fn resources(
    connection: &mut PgConnection,
    erased: Erased<'_>,
    gone: &mut Gone,
) -> Result<(), StoreError> {
    let (bound, consumed, id) = match erased {
        Erased::Composition(container) => (
            "DELETE FROM composition_binding WHERE binding ->> 'versioned_object_uid' = $1 \
             RETURNING resource_type, internal_id, binding ->> 'versioned_object_uid'",
            "DELETE FROM consumed_source WHERE versioned_object_uid = $1 \
             RETURNING resource_type, source_id, version_id",
            container,
        ),
        Erased::Ehr(ehr) => (
            "DELETE FROM composition_binding WHERE binding ->> 'ehr_id' = $1 \
             RETURNING resource_type, internal_id, binding ->> 'versioned_object_uid'",
            "DELETE FROM consumed_source WHERE ehr_id = $1 \
             RETURNING resource_type, source_id, version_id",
            ehr,
        ),
        Erased::Party(_) => return Ok(()),
    };
    let rows: Vec<(String, String, String)> = sqlx::query_as(bound)
        .bind(id)
        .fetch_all(&mut *connection)
        .await?;
    let mut types = Vec::with_capacity(rows.len());
    let mut ids = Vec::with_capacity(rows.len());
    let mut containers = BTreeSet::new();
    if let Erased::Composition(container) = erased {
        containers.insert(container.to_owned());
    }
    for (resource_type, internal, container) in rows {
        types.push(resource_type);
        gone.resources.insert(internal.clone());
        ids.push(internal);
        containers.insert(container);
    }
    for table in [
        "DELETE FROM external_internal t USING UNNEST($1::text[], $2::text[]) AS g(kind, id) \
         WHERE t.resource_type = g.kind AND t.internal_id = g.id",
        "DELETE FROM resource_identifier t USING UNNEST($1::text[], $2::text[]) AS g(kind, id) \
         WHERE t.resource_type = g.kind AND t.internal_id = g.id",
    ] {
        sqlx::query(table)
            .bind(&types)
            .bind(&ids)
            .execute(&mut *connection)
            .await?;
    }
    let sources: Vec<(String, String, String)> = sqlx::query_as(consumed)
        .bind(id)
        .fetch_all(&mut *connection)
        .await?;
    let mut keys: [Vec<String>; 3] = Default::default();
    for (resource_type, source, version) in sources {
        let [types, ids, versions] = &mut keys;
        types.push(resource_type);
        ids.push(source);
        versions.push(version);
    }
    let [types, ids, versions] = &keys;
    sqlx::query(
        "DELETE FROM committed_source t \
         USING UNNEST($1::text[], $2::text[], $3::text[]) AS g(kind, id, version) \
         WHERE t.resource_type = g.kind AND t.source_id = g.id AND t.version_id = g.version",
    )
    .bind(types)
    .bind(ids)
    .bind(versions)
    .execute(&mut *connection)
    .await?;
    gone.containers.extend(containers);
    sqlx::query("DELETE FROM composition_move WHERE versioned_object_uid = ANY($1)")
        .bind(&gone.containers)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Takes the resources that are `gone` out of what messages told of before, and each
/// row with nothing left.
async fn placed(connection: &mut PgConnection, gone: &mut Gone) -> Result<(), StoreError> {
    let named: Vec<&str> = gone.resources.iter().map(String::as_str).collect();
    let rows: Vec<(String, Vec<u8>, String)> = sqlx::query_as(
        "SELECT kind, number_hmac, state::text FROM placed \
         WHERE placed_names(kind, state) && $1::text[] AND kind NOT IN ('death', 'underway') \
         ORDER BY kind, number_hmac FOR UPDATE",
    )
    .bind(&named)
    .fetch_all(&mut *connection)
    .await?;
    for (kind, digest, state) in rows {
        let stays = left(&kind, &state, &gone.resources).map_err(|source| StoreError::Record {
            key: format!("placed {kind}"),
            source: Box::new(source),
        })?;
        if let Some(stays) = stays {
            sqlx::query(
                "UPDATE placed SET state = $3::jsonb, revision = revision + 1, updated_at = now() \
                 WHERE kind = $1 AND number_hmac = $2",
            )
            .bind(&kind)
            .bind(&digest)
            .bind(&stays)
            .execute(&mut *connection)
            .await?;
            continue;
        }
        remove(connection, (kind.as_str(), digest.as_slice()), gone).await?;
        if kind == VisitRecord::KIND {
            gone.visits.push(Digest::of(&digest).to_string());
        }
    }
    Ok(())
}

/// Removes the row of `kind` with `digest`.
async fn remove(
    connection: &mut PgConnection,
    (kind, digest): (&str, &[u8]),
    gone: &mut Gone,
) -> Result<(), StoreError> {
    sqlx::query("DELETE FROM placed WHERE kind = $1 AND number_hmac = $2")
        .bind(kind)
        .bind(digest)
        .execute(&mut *connection)
        .await?;
    gone.entries
        .push(format!("placed.{kind}/{}", Digest::of(digest)));
    Ok(())
}

/// Removes what the failures queue lists of what is `gone`. Who decided what stays in
/// the record of the operators' actions, which names no patient.
async fn failures(connection: &mut PgConnection, gone: &Gone) -> Result<(), StoreError> {
    // NOTE: no specification governs this: our own design; the failures of the change feed and
    // of the intake go with the event and the work item they belong to.
    sqlx::query(
        "DELETE FROM failure WHERE lane NOT IN ('change-feed', 'inbound') AND ( \
           split_part(composition, '::', 1) = ANY($1) OR record_key = ANY($1) \
           OR EXISTS (SELECT 1 FROM UNNEST($2::text[]) AS gone(entry) \
             WHERE starts_with(record_key, gone.entry)))",
    )
    .bind(&gone.containers)
    .bind(&gone.entries)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

impl StateStore {
    /// Returns the patient numbers that no composition outside the EHR `ehr` came in
    /// under, and none in it that a person still has to place: such a number may be
    /// another patient's.
    async fn numbers_alone_in(
        &self,
        connection: &mut PgConnection,
        ehr: &str,
    ) -> Result<Vec<SourceIdentifier>, StoreError> {
        let rows = sqlx::query(
            "SELECT n.system, n.number_hmac, n.key_id, n.number_sealed FROM patient_number n \
             WHERE EXISTS (SELECT 1 FROM composition_number c WHERE c.ehr_id = $1 \
                 AND c.system = n.system AND c.number_hmac = n.number_hmac) \
               AND NOT EXISTS (SELECT 1 FROM composition_number c \
                 LEFT JOIN failure f ON f.lane = 'patient-record' \
                   AND f.composition = c.versioned_object_uid \
                   AND f.state NOT IN ('resolved', 'dismissed') \
                 WHERE c.system = n.system AND c.number_hmac = n.number_hmac \
                   AND (c.ehr_id <> $1 OR f.id IS NOT NULL))",
        )
        .bind(ehr)
        .fetch_all(&mut *connection)
        .await?;
        rows.iter()
            .map(|row| numbers::opened(&self.numbers, ehr, row))
            .collect()
    }

    /// Forgets whose EHR `ehr` is and what is known of the patient by it: the
    /// vaccinations, the allergies, the deaths known from the visits that are `gone`,
    /// and the messages that began to commit there.
    async fn patient_of(
        &self,
        connection: &mut PgConnection,
        ehr: &str,
        gone: &mut Gone,
    ) -> Result<(), StoreError> {
        for table in [
            "DELETE FROM person_ehr WHERE ehr_id = $1",
            "DELETE FROM ehr_subject WHERE ehr_id = $1",
            "DELETE FROM committed_source WHERE ehr_id = $1",
            "DELETE FROM composition_move WHERE from_ehr_id = $1 OR to_ehr_id = $1",
        ] {
            sqlx::query(table)
                .bind(ehr)
                .execute(&mut *connection)
                .await?;
        }
        // NOTE: an id that is no `ehr_id` legitimately keys no row.
        if let Ok(ehr_id) = EhrId::new(ehr) {
            for key in [
                Key::of_ehr::<Vaccinations>(self, &ehr_id),
                Key::of_ehr::<Allergies>(self, &ehr_id),
            ] {
                remove(connection, (key.kind(), key.digest()), gone).await?;
            }
        }
        let deaths: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT number_hmac FROM placed d WHERE kind = 'death' \
               AND placed_names(kind, state) && $1::text[] \
               AND NOT EXISTS (SELECT 1 FROM UNNEST(placed_names(d.kind, d.state)) AS visit \
                 JOIN placed v ON v.kind = 'visit' AND v.number_hmac = decode(visit, 'hex')) \
             FOR UPDATE",
        )
        .bind(&gone.visits)
        .fetch_all(&mut *connection)
        .await?;
        for digest in deaths {
            remove(connection, (DeathRecord::KIND, digest.as_slice()), gone).await?;
        }
        // A claim is emptied and keeps its revision, so a message that held it finds it gone.
        let claims: Vec<Vec<String>> = sqlx::query_scalar(
            "WITH held AS (SELECT kind, number_hmac, ARRAY(SELECT one #>> '{}' \
                 FROM jsonb_path_query(state, '$.**.contribution') AS one) AS messages \
               FROM placed WHERE kind = 'underway' \
                 AND placed_names(kind, state) && ARRAY[$1] FOR UPDATE), \
             emptied AS (UPDATE placed p SET state = '{\"by\": null, \"let_go\": []}', \
                 revision = p.revision + 1, updated_at = now() \
               FROM held WHERE p.kind = held.kind AND p.number_hmac = held.number_hmac) \
             SELECT messages FROM held",
        )
        .bind(ehr)
        .fetch_all(&mut *connection)
        .await?;
        for message in claims.into_iter().flatten() {
            gone.entries.push(format!("underway/{message}"));
        }
        // Nobody can say whose a claim is that names nothing. It is let go of within minutes,
        // so one a day old is used by no message.
        sqlx::query(
            "DELETE FROM placed WHERE kind = 'underway' AND updated_at < now() - interval '1 day' \
             AND state = '{\"by\": null, \"let_go\": []}'",
        )
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    /// Forgets what is known of the death of the patient `number` names, and their
    /// patient events, but those the patient index still has to be given.
    async fn patient(
        &self,
        connection: &mut PgConnection,
        number: &SourceIdentifier,
        gone: &mut Gone,
    ) -> Result<(), StoreError> {
        let (system, value) = (number.system(), number.value().expose_secret());
        let issuer = Issuer::Universal {
            id: system,
            kind: "system",
        };
        let death = Key::of::<DeathRecord>(self, issuer, value);
        remove(connection, (death.kind(), death.digest()), gone).await?;
        for table in [
            "DELETE FROM inbound_work w USING inbound_source s \
             WHERE w.source_id = s.id AND w.entity_key = $2 AND w.state IN ('done', 'discarded') \
               AND (w.tenant = $1 OR EXISTS (SELECT 1 FROM inbound_tenant t \
                 WHERE t.source_id = s.id AND t.tenant = w.tenant AND t.identifier_system = $1))",
            "DELETE FROM inbound_event e USING inbound_source s \
             WHERE e.source_id = s.id AND e.entity_key = $2 \
               AND (e.tenant = $1 OR EXISTS (SELECT 1 FROM inbound_tenant t \
                 WHERE t.source_id = s.id AND t.tenant = e.tenant AND t.identifier_system = $1)) \
               AND NOT EXISTS (SELECT 1 FROM inbound_work w WHERE w.source_id = e.source_id \
                 AND w.tenant = e.tenant AND w.entity_key = e.entity_key)",
        ] {
            sqlx::query(table)
                .bind(system)
                .bind(value)
                .execute(&mut *connection)
                .await?;
        }
        Ok(())
    }
}
