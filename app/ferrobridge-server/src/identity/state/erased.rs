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

use super::rows::checked;
use super::{StateStore, numbers};
use crate::cdr::ids::EhrId;
use crate::failures::words::{IN_WORDS, close_unasked, of_sender};
use crate::identity::allergy::Allergies;
use crate::identity::death::DeathRecord;
use crate::identity::erased::{Erased, Forgets, left};
use crate::identity::placed::{Digest, Issuer, Key};
use crate::identity::store::{NumbersOf, StoreError};
use crate::identity::vaccination::Vaccinations;
use crate::shl::store::{Gone as EndedLink, LinkStore};
use crate::store::listen::IDENTITY;

/// The sender and the allergen of each allergy in a row of `placed`, by digest, none for a row of
/// another kind.
macro_rules! words {
    () => {
        "ARRAY(SELECT concat(one ->> 'sender', '/', one ->> 'allergen') \
         FROM jsonb_path_query(state, '$.allergies[*]') AS one)"
    };
}

/// What the rows that went leave to be found by.
#[derive(Debug, Default)]
struct Gone {
    /// The version containers of the compositions.
    containers: Vec<String>,
    /// The resources they were served as.
    resources: BTreeSet<String>,
    /// What the failures queue knows each row and each message by.
    entries: Vec<String>,
    /// The sender and the allergen of each allergy of the rows, by digest.
    words: BTreeSet<(String, String)>,
}

impl Gone {
    /// Adds `words`, each the sender and the allergen of an allergy.
    fn told(&mut self, words: &[String]) {
        let words = words.iter().filter_map(|one| one.split_once('/'));
        let words = words.map(|(sender, allergen)| (sender.to_owned(), allergen.to_owned()));
        self.words.extend(words);
    }
}

#[async_trait::async_trait]
impl Forgets for StateStore {
    async fn end_links(&self, erased: Erased<'_>) -> Result<Vec<EndedLink>, StoreError> {
        let owner = match erased {
            Erased::Composition(_) => None,
            Erased::Ehr(ehr) => {
                let mut connection = self.pool.acquire().await?;
                self.address_of(&mut connection, ehr).await?
            }
            Erased::Party(party) => Some(party.to_owned()),
        };
        let Some(owner) = owner else {
            return Ok(Vec::new());
        };
        let links = LinkStore::over(self.pool.clone(), self.keys.clone());
        Ok(links.erase(&owner).await?)
    }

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
                resources(&mut transaction, erased, &mut gone).await?;
                placed(&mut transaction, &mut gone).await?;
                if let Some(id) = self.address_of(&mut transaction, ehr).await? {
                    self.addressed(&mut transaction, &id).await?;
                }
                self.record_of(&mut transaction, ehr, &mut gone).await?;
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
                self.addressed(&mut transaction, party).await?;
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
    let rows: Vec<(String, Vec<u8>, String, Vec<String>)> = sqlx::query_as(concat!(
        "SELECT kind, number_hmac, state::text, ",
        words!(),
        " FROM placed \
         WHERE placed_names(kind, state) && $1::text[] AND kind <> 'underway' \
         ORDER BY kind, number_hmac FOR UPDATE",
    ))
    .bind(&named)
    .fetch_all(&mut *connection)
    .await?;
    for (kind, digest, state, words) in rows {
        gone.told(&words);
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
    }
    Ok(())
}

/// Removes the row of `kind` with `digest`.
async fn remove(
    connection: &mut PgConnection,
    (kind, digest): (&str, &[u8]),
    gone: &mut Gone,
) -> Result<(), StoreError> {
    let words: Option<Vec<String>> = sqlx::query_scalar(concat!(
        "DELETE FROM placed WHERE kind = $1 AND number_hmac = $2 RETURNING ",
        words!()
    ))
    .bind(kind)
    .bind(digest)
    .fetch_optional(&mut *connection)
    .await?;
    gone.told(&words.unwrap_or_default());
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
    // An entry on the words of a sender is of several patients, and stays for the others.
    sqlx::query(
        "UPDATE failure_history SET detail = replace(detail, gone.one, 'erased') \
         FROM failure, UNNEST($1::text[]) AS gone(one) \
         WHERE failure_id = failure.id AND failure.reason_code = $2 \
           AND strpos(detail, gone.one) > 0",
    )
    .bind(&gone.containers)
    .bind(IN_WORDS)
    .execute(&mut *connection)
    .await?;
    // Nothing says whose message such an entry names last, so it names none until the next one.
    let senders: Vec<&str> = (gone.words.iter())
        .map(|(sender, _)| sender.as_str())
        .collect();
    sqlx::query(
        "UPDATE failure SET record = 'erased' \
         WHERE lane = 'hl7v2' AND reason_code = $2 AND split_part(record_key, '/', 2) = ANY($1)",
    )
    .bind(&senders)
    .bind(IN_WORDS)
    .execute(&mut *connection)
    .await?;
    let words = gone.words.iter();
    let words: Vec<String> = words
        .map(|(sender, allergen)| of_sender(sender, allergen))
        .collect();
    close_unasked(connection, &words, "no patient has these words any more").await?;
    Ok(())
}

impl StateStore {
    /// Returns the id of the patient whose EHR `ehr` is, under which the bridge keeps
    /// things for apps and links where that address is their pseudonym.
    async fn address_of(
        &self,
        connection: &mut PgConnection,
        ehr: &str,
    ) -> Result<Option<String>, StoreError> {
        let row = sqlx::query("SELECT key_id, person_sealed FROM ehr_subject WHERE ehr_id = $1")
            .bind(ehr)
            .fetch_optional(&mut *connection)
            .await?;
        // NOTE: an EHR nobody was recorded for legitimately has no address here.
        let Some(sealed) = Self::sealed_of_row(row, ehr)? else {
            return Ok(None);
        };
        let person = self.opened(&sealed, ehr, &Self::subject_context(ehr))?;
        Ok(Some(person.id().to_owned()))
    }

    /// Forgets the App State and the launch `Task`s of the patient whose address here is
    /// `Patient/<id>`. A `Task` for a patient of another server stays. The health links
    /// ended before ([`Forgets::end_links`]).
    async fn addressed(&self, connection: &mut PgConnection, id: &str) -> Result<(), StoreError> {
        let own = format!("Patient/{id}");
        let absolute = self.base.as_ref().map(|base| format!("{base}/{own}"));
        sqlx::query(
            "DELETE FROM owned_resource WHERE body #>> '{subject,reference}' IN ($1, $2) \
               OR body #>> '{for,reference}' IN ($1, $2)",
        )
        .bind(&own)
        .bind(absolute)
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    /// Forgets whose EHR `ehr` is and what is known by it: the vaccinations, the
    /// allergies, the messages that began to commit there, and what a person was asked
    /// about it.
    ///
    /// What is known of a death stays: a patient has more than one EHR after a merge, and
    /// a number goes to another patient, so only the patient index says when it goes
    /// ([`Forgets::forget_patient`]).
    async fn record_of(
        &self,
        connection: &mut PgConnection,
        ehr: &str,
        gone: &mut Gone,
    ) -> Result<(), StoreError> {
        gone.entries.push(format!("{ehr}/"));
        for table in [
            "UPDATE composition_number SET joined = NULL WHERE joined && ARRAY( \
               SELECT id_hmac FROM person_ehr WHERE ehr_id = $1)",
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

    /// Returns what a person still has to settle before what the bridge keeps of
    /// `erased` can go, each by its name in the failures queue or by the composition
    /// that is being moved.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    pub async fn unsettled_in(&self, erased: Erased<'_>) -> Result<Vec<String>, StoreError> {
        let (statement, id) = match erased {
            Erased::Composition(container) => (
                "SELECT 'patient-record ' || record_key FROM failure \
                 WHERE lane = 'patient-record' AND composition = $1 \
                   AND state NOT IN ('resolved', 'dismissed') \
                 UNION SELECT 'move of ' || versioned_object_uid FROM composition_move \
                 WHERE versioned_object_uid = $1 ORDER BY 1",
                container,
            ),
            Erased::Ehr(ehr) => (
                "SELECT 'patient-record ' || record_key FROM failure \
                 WHERE lane = 'patient-record' AND starts_with(record_key, $1 || '/') \
                   AND state NOT IN ('resolved', 'dismissed') \
                 UNION SELECT 'move of ' || versioned_object_uid FROM composition_move \
                 WHERE from_ehr_id = $1 OR to_ehr_id = $1 ORDER BY 1",
                ehr,
            ),
            Erased::Party(_) => return Ok(Vec::new()),
        };
        Ok(sqlx::query_scalar(statement)
            .bind(id)
            .fetch_all(&self.pool)
            .await?)
    }

    /// Returns some of the EHRs the map keeps, `but` one: enough to find out whether a CDR
    /// is the one they stand in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or holds an id that is none.
    pub async fn some_ehrs(&self, but: Option<&EhrId>) -> Result<Vec<EhrId>, StoreError> {
        let found: Vec<String> = sqlx::query_scalar(
            "(SELECT ehr_id FROM person_ehr WHERE ehr_id IS DISTINCT FROM $1::text \
               ORDER BY ehr_id LIMIT 10) \
             UNION (SELECT ehr_id FROM ehr_subject WHERE ehr_id IS DISTINCT FROM $1::text \
               ORDER BY ehr_id LIMIT 10) \
             UNION (SELECT binding ->> 'ehr_id' FROM composition_binding \
               WHERE binding ->> 'ehr_id' <> COALESCE($1::text, '') \
               ORDER BY binding ->> 'ehr_id' LIMIT 10) \
             ORDER BY 1",
        )
        .bind(but.map(EhrId::as_str))
        .fetch_all(&self.pool)
        .await?;
        found
            .into_iter()
            .map(|ehr| checked("some_ehrs", "ehr_id", ehr, EhrId::new))
            .collect()
    }

    /// Returns the EHRs the map holds something of the composition `container` in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or holds an id that is none.
    pub async fn ehrs_holding(&self, container: &str) -> Result<Vec<EhrId>, StoreError> {
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT binding ->> 'ehr_id' FROM composition_binding \
               WHERE binding ->> 'versioned_object_uid' = $1 \
             UNION SELECT ehr_id FROM consumed_source WHERE versioned_object_uid = $1 \
             UNION SELECT ehr_id FROM composition_number WHERE versioned_object_uid = $1 \
             ORDER BY 1",
        )
        .bind(container)
        .fetch_all(&self.pool)
        .await?;
        found
            .into_iter()
            .map(|ehr| checked(container, "ehr_id", ehr, EhrId::new))
            .collect()
    }
}
