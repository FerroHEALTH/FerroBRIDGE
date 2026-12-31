// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity map in the state store, which every replica shares.
//!
//! Every write is record-once: one statement inserts with `ON CONFLICT DO
//! NOTHING` and answers the row that stands (`rows`), so two replicas
//! recording one binding agree on the winner, and one committed entry's
//! writes share one transaction. A person's identifier and every
//! `Resource.identifier` value are stored as their HMAC under the lookup key,
//! and the person an EHR was recorded for is sealed, so no identifier value
//! is stored in clear (GDPR Art 5(1)(c) and Art 32,
//! <https://eur-lex.europa.eu/eli/reg/2016/679/oj>). The `identity_meta` row
//! pins the derivation and the lookup key, so a build of another derivation
//! or a changed key refuses the start. The rows that only a move
//! ([`misfiled`]) and an erasure change are read through the replica's copy
//! ([`crate::identity::cache`]). No specification governs the storage: our own
//! design.

mod erased;
pub mod misfiled;
mod numbers;
mod placed;
mod rows;

use std::sync::Arc;

use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::ExposeSecret as _;
use sqlx::Row as _;
use sqlx::postgres::PgPool;

use crate::cdr::ids::EhrId;
use crate::hl7v2::wait::Standing;
use crate::identity::ExternalResourceId;
use crate::identity::FhirResourceId;
use crate::identity::PersonId;
use crate::identity::cache::{Bounded, IdentityCopy, Rows, SealedPerson};
use crate::identity::came::{CameUnder, RecordOf};
use crate::identity::derive::DERIVATION;
use crate::identity::record::CommittedSource;
use crate::identity::record::CompositionBinding;
use crate::identity::record::ConsumedSource;
use crate::identity::record::Delivered;
use crate::identity::record::EhrSubject;
use crate::identity::record::Identifier;
use crate::identity::record::IdentifierQuery;
use crate::identity::record::SourceVersion;
use crate::identity::record::SystemMatch;
use crate::identity::store::Asked;
use crate::identity::store::EntryWrite;
use crate::identity::store::NumbersOf;
use crate::identity::store::Store;
use crate::identity::store::StoreError;
use crate::identity::store::identified_id;
use crate::inbound::store::InboxStore;
use crate::store::listen::Listened;
use crate::store::seal::{KeyId, SealKeys};
use rows::checked;

/// The digest purpose of a person identifier.
const PERSON: &str = "person_ehr.id";

/// The digest purpose of an identifier value.
const IDENTIFIER: &str = "resource_identifier.value";

/// The identity map over the state store's pool.
#[derive(Debug, Clone)]
pub struct StateStore {
    /// The pool.
    pool: PgPool,
    /// The keys persons are sealed and identifiers digested under.
    keys: SealKeys,
    /// The keys the patient numbers are sealed under.
    numbers: SealKeys,
    /// The replica's copy of the record-once rows, when it keeps one.
    copy: Option<IdentityCopy>,
    /// The base URL the facade serves a `Patient` under, when it is known.
    base: Option<String>,
}

impl StateStore {
    /// Returns the map over `store`, after checking the derivation and the
    /// lookup key the store recorded against this build's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Unsealed`] when `[state.seal]` is absent,
    /// [`StoreError::Unnumbered`] when `[state.numbers]` is,
    /// [`StoreError::Derivation`] or [`StoreError::LookupKey`] when the store
    /// was written by another derivation or under another lookup key, and
    /// [`StoreError::Database`] when a statement fails.
    pub async fn open(store: &crate::store::Store) -> Result<Self, StoreError> {
        let keys = store.seal().cloned().ok_or(StoreError::Unsealed)?;
        let numbers = store.numbers().cloned().ok_or(StoreError::Unnumbered)?;
        let pool = store.pool().clone();
        let fingerprint = keys.lookup().fingerprint();
        let expected = i32::try_from(DERIVATION).map_err(|_overflow| StoreError::Derivation {
            found: i64::from(DERIVATION),
            expected: DERIVATION,
        })?;
        sqlx::query(
            "INSERT INTO identity_meta (derivation, lookup_key) VALUES ($1, $2) \
             ON CONFLICT (singleton) DO NOTHING",
        )
        .bind(expected)
        .bind(&fingerprint)
        .execute(&pool)
        .await?;
        let row = sqlx::query("SELECT derivation, lookup_key FROM identity_meta")
            .fetch_one(&pool)
            .await?;
        let found: i32 = row.try_get("derivation")?;
        if found != expected {
            return Err(StoreError::Derivation {
                found: i64::from(found),
                expected: DERIVATION,
            });
        }
        let pinned: Vec<u8> = row.try_get("lookup_key")?;
        if pinned != fingerprint {
            return Err(StoreError::LookupKey);
        }
        Ok(Self {
            pool,
            keys,
            numbers,
            copy: None,
            base: None,
        })
    }

    /// Returns this map knowing the base URL the facade is served at, which an erasure
    /// finds what the facade keeps of a patient by.
    #[must_use]
    pub fn served_at(self, base: &str) -> Self {
        Self {
            base: Some(base.trim_end_matches('/').to_owned()),
            ..self
        }
    }

    /// Returns this map reading the record-once rows through a copy of at
    /// most `entries` entries per table; `0` keeps none.
    #[must_use]
    pub fn with_copy(self, entries: usize) -> Self {
        Self {
            copy: IdentityCopy::new(entries),
            ..self
        }
    }

    /// Returns the copied rows while the copy may serve.
    fn serving(&self) -> Option<&Rows> {
        self.copy.as_ref().and_then(IdentityCopy::serving)
    }

    /// Returns the row under `key`: the replica's copy of it, or what `read` asks the
    /// store for, which `map` then keeps a copy of.
    ///
    /// `read` runs after the drops are counted, so a row that a move or an erasure
    /// changed meanwhile is answered and not copied.
    async fn copied<K: Ord + Clone, V: Clone>(
        &self,
        map: fn(&Rows) -> &Bounded<K, V>,
        key: &K,
        read: impl Future<Output = Result<Option<V>, StoreError>> + Send,
    ) -> Result<Option<V>, StoreError> {
        let copy = self.serving().map(|rows| (rows, rows.drops()));
        if let Some(found) = copy.and_then(|(rows, _)| map(rows).get(key)) {
            return Ok(Some(found));
        }
        let found = read.await?;
        if let (Some((rows, drops)), Some(value)) = (copy, &found) {
            rows.copy(drops, map(rows), key.clone(), value.clone());
        }
        Ok(found)
    }

    /// Returns the associated data a Patient party's sealed person is bound
    /// to.
    fn party_context(party: &str) -> Vec<u8> {
        format!("party_person\u{1f}{party}").into_bytes()
    }

    /// Returns the associated data an EHR's sealed person is bound to.
    fn subject_context(ehr: &str) -> Vec<u8> {
        format!("ehr_subject\u{1f}{ehr}").into_bytes()
    }

    /// Returns the sealed person `row` holds in its `key_id` and
    /// `person_sealed` columns, read for `key`; `None` without a row.
    fn sealed_of_row(
        row: Option<sqlx::postgres::PgRow>,
        key: &str,
    ) -> Result<Option<SealedPerson>, StoreError> {
        let Some(row) = row else {
            return Ok(None);
        };
        let key_id: String = row.try_get("key_id")?;
        let sealed: Vec<u8> = row.try_get("person_sealed")?;
        let key_id = checked(key, "sealing key id", key_id, KeyId::new)?;
        Ok(Some(SealedPerson { key_id, sealed }))
    }

    /// Returns the person `person` seals under `context`, read for `key`.
    fn opened(
        &self,
        person: &SealedPerson,
        key: &str,
        context: &[u8],
    ) -> Result<PersonId, StoreError> {
        let plain = self
            .keys
            .open(&person.key_id, context, &person.sealed)
            .map_err(|source| StoreError::Seal { source })?;
        let subject: EhrSubject =
            serde_json::from_slice(&plain).map_err(|source| StoreError::Record {
                key: key.to_owned(),
                source: Box::new(source),
            })?;
        PersonId::new(&subject.namespace, &subject.id).map_err(|source| StoreError::Identifier {
            key: key.to_owned(),
            kind: "person id",
            value: subject.namespace,
            source: Box::new(source),
        })
    }

    /// Returns the key a person's EHR is copied under.
    fn person_key(&self, person: &PersonId) -> (String, Vec<u8>) {
        (
            person.namespace().to_owned(),
            self.keys.lookup().digest(PERSON, person.id()),
        )
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(source: sqlx::Error) -> Self {
        Self::Database {
            source: Box::new(source),
        }
    }
}

/// Returns the key a resource type and an id are copied under.
fn typed(resource_type: &str, id: &str) -> (String, String) {
    (resource_type.to_owned(), id.to_owned())
}

#[async_trait::async_trait]
impl Store for StateStore {
    fn digest(&self, purpose: &str, value: &str) -> Vec<u8> {
        self.keys.lookup().digest(purpose, value)
    }

    fn listened(&self) -> Option<Arc<Listened>> {
        self.copy.as_ref().map(IdentityCopy::listened)
    }

    async fn asked_whose(&self, number: &SourceIdentifier) -> Result<Option<Asked>, StoreError> {
        let named = (number.system(), number.value().expose_secret());
        let database = |source| StoreError::Database {
            source: Box::new(source),
        };
        // First, since what the index keeps is on its way each time it is sent again.
        let asked = crate::failures::same_patient::asked_whose(&self.pool, named).await;
        let asked = asked.map_err(database)?;
        if matches!(asked, Some(Asked::Nobody | Asked::InTheIndex)) {
            return Ok(asked);
        }
        let standing = InboxStore::new(self.pool.clone()).standing(&[named]).await;
        Ok(match standing.map_err(database)? {
            Standing::None | Standing::Applied => asked,
            Standing::Coming => Some(Asked::Coming),
            Standing::Parked(_) => Some(Asked::Here),
        })
    }

    async fn numbers_of(
        &self,
        versioned_object_uid: &str,
    ) -> Result<Vec<SourceIdentifier>, StoreError> {
        numbers::of(&self.pool, &self.numbers, versioned_object_uid).await
    }

    async fn record_number(
        &self,
        binding: &CompositionBinding,
        number: &CameUnder,
    ) -> Result<(), StoreError> {
        let sealed = numbers::Sealed::new(&self.numbers, number)?;
        let mut connection = self.pool.acquire().await?;
        numbers::record(&mut connection, binding, &sealed).await
    }

    async fn whose(
        &self,
        versioned_object_uid: &str,
        person: &PersonId,
    ) -> Result<RecordOf, StoreError> {
        let (namespace, digest) = self.person_key(person);
        let (is_own, was_joined): (bool, bool) = sqlx::query_as(
            "SELECT EXISTS (SELECT FROM composition_number c JOIN person_ehr p USING (ehr_id) \
               WHERE c.versioned_object_uid = $1 AND p.namespace = $2 AND p.id_hmac = $3), \
             EXISTS (SELECT FROM composition_number \
               WHERE versioned_object_uid = $1 AND $3 = ANY(joined))",
        )
        .bind(versioned_object_uid)
        .bind(&namespace)
        .bind(&digest)
        .fetch_one(&self.pool)
        .await?;
        Ok(match (is_own, was_joined) {
            (true, _) => RecordOf::Own,
            (false, true) => RecordOf::Joined,
            (false, false) => RecordOf::Another,
        })
    }

    async fn numbered(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<(String, String)>, StoreError> {
        Ok(sqlx::query_as(
            "SELECT min(ehr_id), uid FROM ( \
               (SELECT ehr_id, versioned_object_uid AS uid FROM composition_number \
                 WHERE $1::text IS NULL OR versioned_object_uid > $1 \
                 GROUP BY 1, 2 ORDER BY 2 LIMIT $2) \
               UNION ALL (SELECT binding ->> 'ehr_id', binding ->> 'versioned_object_uid' \
                 FROM composition_binding \
                 WHERE $1::text IS NULL OR binding ->> 'versioned_object_uid' > $1 \
                 GROUP BY 1, 2 ORDER BY 2 LIMIT $2)) AS held \
             GROUP BY uid ORDER BY uid LIMIT $2",
        )
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?)
    }

    async fn forget_numbers(&self, of: NumbersOf<'_>) -> Result<(), StoreError> {
        numbers::forget(&self.pool, &self.numbers, of).await
    }

    async fn came_under(
        &self,
        numbers: &[SourceIdentifier],
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.not_left_under(numbers).await
    }

    async fn awaits_decision(&self, versioned_object_uid: &str) -> Result<bool, StoreError> {
        self.undecided(versioned_object_uid).await
    }

    async fn is_of_two_persons(&self, versioned_object_uid: &str) -> Result<bool, StoreError> {
        self.mixed(versioned_object_uid).await
    }

    async fn ehr_of(&self, patient: &PersonId) -> Result<Option<EhrId>, StoreError> {
        let key = self.person_key(patient);
        self.copied(|rows| &rows.ehrs, &key, async {
            let found: Option<String> = sqlx::query_scalar(
                "SELECT ehr_id FROM person_ehr WHERE namespace = $1 AND id_hmac = $2",
            )
            .bind(&key.0)
            .bind(&key.1)
            .fetch_optional(&self.pool)
            .await?;
            found
                .map(|value| checked(patient.namespace(), "ehr_id", value, EhrId::new))
                .transpose()
        })
        .await
    }

    async fn record_ehr(&self, patient: &PersonId, ehr: &EhrId) -> Result<EhrId, StoreError> {
        let key = self.person_key(patient);
        self.copied(|rows| &rows.ehrs, &key, async {
            let subject = EhrSubject {
                namespace: patient.namespace().to_owned(),
                id: patient.id().to_owned(),
            };
            let plain = serde_json::to_vec(&subject).map_err(|source| StoreError::Record {
                key: ehr.as_str().to_owned(),
                source: Box::new(source),
            })?;
            let (key_id, sealed) = self
                .keys
                .seal(&Self::subject_context(ehr.as_str()), &plain)
                .map_err(|source| StoreError::Seal { source })?;
            let stood: Option<String> = sqlx::query_scalar(
                "WITH won AS (INSERT INTO person_ehr (namespace, id_hmac, ehr_id) VALUES ($1, $2, $3) \
                   ON CONFLICT (namespace, id_hmac) DO NOTHING RETURNING ehr_id), \
                 subject AS (INSERT INTO ehr_subject (ehr_id, key_id, person_sealed) \
                   SELECT ehr_id, $4, $5 FROM won ON CONFLICT (ehr_id) DO NOTHING) \
                 SELECT ehr_id FROM won UNION ALL \
                 SELECT ehr_id FROM person_ehr WHERE namespace = $1 AND id_hmac = $2 LIMIT 1",
            )
            .bind(&key.0)
            .bind(&key.1)
            .bind(ehr.as_str())
            .bind(key_id.as_str())
            .bind(&sealed)
            .fetch_optional(&self.pool)
            .await?;
            match stood {
                Some(value) => checked(patient.namespace(), "ehr_id", value, EhrId::new).map(Some),
                None => self.ehr_of(patient).await,
            }
        })
        .await?
        .ok_or_else(|| StoreError::Missing {
            key: patient.namespace().to_owned(),
        })
    }

    async fn person_of(&self, ehr: &EhrId) -> Result<Option<PersonId>, StoreError> {
        let context = Self::subject_context(ehr.as_str());
        let key = ehr.as_str().to_owned();
        self.copied(|rows| &rows.subjects, &key, async {
            let row =
                sqlx::query("SELECT key_id, person_sealed FROM ehr_subject WHERE ehr_id = $1")
                    .bind(ehr.as_str())
                    .fetch_optional(&self.pool)
                    .await?;
            Self::sealed_of_row(row, ehr.as_str())
        })
        .await?
        .map(|sealed| self.opened(&sealed, ehr.as_str(), &context))
        .transpose()
    }

    async fn person_of_party(&self, party: &str) -> Result<Option<PersonId>, StoreError> {
        let row =
            sqlx::query("SELECT key_id, person_sealed FROM party_person WHERE party_uid = $1")
                .bind(party)
                .fetch_optional(&self.pool)
                .await?;
        Self::sealed_of_row(row, party)?
            .map(|sealed| self.opened(&sealed, party, &Self::party_context(party)))
            .transpose()
    }

    async fn party_of(&self, person: &PersonId) -> Result<Option<String>, StoreError> {
        let digest = self.keys.lookup().digest(PERSON, person.id());
        sqlx::query_scalar(
            "SELECT party_uid FROM party_person WHERE namespace = $1 AND id_hmac = $2",
        )
        .bind(person.namespace())
        .bind(&digest)
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::from)
    }

    async fn record_party(&self, party: &str, person: &PersonId) -> Result<(), StoreError> {
        let digest = self.keys.lookup().digest(PERSON, person.id());
        let plain = serde_json::to_vec(&EhrSubject {
            namespace: person.namespace().to_owned(),
            id: person.id().to_owned(),
        })
        .map_err(|source| StoreError::Record {
            key: party.to_owned(),
            source: Box::new(source),
        })?;
        let (key_id, sealed) = self
            .keys
            .seal(&Self::party_context(party), &plain)
            .map_err(|source| StoreError::Seal { source })?;
        sqlx::query(
            "INSERT INTO party_person (party_uid, namespace, id_hmac, key_id, person_sealed) \
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT (party_uid) DO UPDATE SET \
             namespace = EXCLUDED.namespace, id_hmac = EXCLUDED.id_hmac, \
             key_id = EXCLUDED.key_id, person_sealed = EXCLUDED.person_sealed",
        )
        .bind(party)
        .bind(person.namespace())
        .bind(&digest)
        .bind(key_id.as_str())
        .bind(&sealed)
        .execute(&self.pool)
        .await
        .map_err(|error| {
            let taken = error
                .as_database_error()
                .and_then(|database| database.constraint())
                == Some("party_person_person");
            if taken {
                StoreError::Taken {
                    key: party.to_owned(),
                }
            } else {
                StoreError::from(error)
            }
        })?;
        Ok(())
    }

    async fn forget_party(&self, party: &str) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM party_person WHERE party_uid = $1")
            .bind(party)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn internal_of(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
    ) -> Result<Option<FhirResourceId>, StoreError> {
        let key = typed(resource_type, external.as_str());
        self.copied(|rows| &rows.internals, &key, async {
            let mut connection = self.pool.acquire().await?;
            rows::internal(&mut connection, resource_type, external).await
        })
        .await
    }

    async fn record_internal(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
        internal: &FhirResourceId,
    ) -> Result<FhirResourceId, StoreError> {
        let key = typed(resource_type, external.as_str());
        self.copied(|rows| &rows.internals, &key, async {
            let mut connection = self.pool.acquire().await?;
            rows::record_internal(&mut connection, resource_type, external, internal)
                .await
                .map(Some)
        })
        .await?
        .ok_or_else(|| StoreError::Missing {
            key: external.as_str().to_owned(),
        })
    }

    async fn binding_of(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
    ) -> Result<Option<CompositionBinding>, StoreError> {
        let key = typed(resource_type, internal.as_str());
        self.copied(|rows| &rows.bindings, &key, async {
            let mut connection = self.pool.acquire().await?;
            rows::binding(&mut connection, resource_type, internal).await
        })
        .await
    }

    async fn record_binding(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
        binding: &CompositionBinding,
    ) -> Result<CompositionBinding, StoreError> {
        let key = typed(resource_type, internal.as_str());
        self.copied(|rows| &rows.bindings, &key, async {
            let mut connection = self.pool.acquire().await?;
            rows::record_binding(&mut connection, resource_type, internal, binding)
                .await
                .map(Some)
        })
        .await?
        .ok_or_else(|| StoreError::Missing {
            key: internal.as_str().to_owned(),
        })
    }

    async fn consumed(&self, source: &SourceVersion) -> Result<Option<ConsumedSource>, StoreError> {
        let mut connection = self.pool.acquire().await?;
        rows::consumed(&mut connection, source).await
    }

    async fn consumed_versions(
        &self,
        source: &SourceVersion,
    ) -> Result<Vec<ConsumedSource>, StoreError> {
        let found = sqlx::query(
            "SELECT ehr_id, versioned_object_uid, internal_id, context FROM consumed_source \
             WHERE resource_type = $1 AND source_id = $2 ORDER BY version_id COLLATE \"C\"",
        )
        .bind(source.resource_type())
        .bind(source.id().as_str())
        .fetch_all(&self.pool)
        .await?;
        found.iter().map(rows::consumed_of_row).collect()
    }

    async fn record_consumed(
        &self,
        source: &SourceVersion,
        consumed: &ConsumedSource,
    ) -> Result<ConsumedSource, StoreError> {
        let mut connection = self.pool.acquire().await?;
        rows::record_consumed(&mut connection, source, consumed).await
    }

    async fn committed(
        &self,
        source: &SourceVersion,
    ) -> Result<Option<CommittedSource>, StoreError> {
        let row = rows::keyed(
            "SELECT ehr_id, contribution_uid FROM committed_source \
             WHERE resource_type = $1 AND source_id = $2 AND version_id = $3",
            source,
        )
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| rows::committed_of_row(&row)).transpose()
    }

    async fn delivered(&self, entries: &[SourceVersion]) -> Result<Delivered, StoreError> {
        let of = |part: fn(&SourceVersion) -> &str| entries.iter().map(part).collect::<Vec<_>>();
        let (is_bound, is_unfinished) = sqlx::query_as(
            "SELECT coalesce(bool_or(bound), false), coalesce(bool_or(sent AND NOT bound), false) \
             FROM (SELECT EXISTS (SELECT 1 FROM consumed_source AS c WHERE c.resource_type = a.kind \
                 AND c.source_id = a.id AND c.version_id = a.version) AS bound, \
               EXISTS (SELECT 1 FROM committed_source AS c WHERE c.resource_type = a.kind \
                 AND c.source_id = a.id AND c.version_id = a.version) AS sent \
               FROM unnest($1::text[], $2::text[], $3::text[]) AS a (kind, id, version)) AS found",
        )
        .bind(of(SourceVersion::resource_type))
        .bind(of(|entry| entry.id().as_str()))
        .bind(of(rows::version_slot))
        .fetch_one(&self.pool)
        .await?;
        Ok(Delivered {
            is_bound,
            is_unfinished,
        })
    }

    async fn record_committed(
        &self,
        source: &SourceVersion,
        committed: &CommittedSource,
    ) -> Result<CommittedSource, StoreError> {
        let stood = rows::keyed(
            "WITH won AS (INSERT INTO committed_source (resource_type, source_id, version_id, \
               ehr_id, contribution_uid) VALUES ($1, $2, $3, $4, $5) \
               ON CONFLICT (resource_type, source_id, version_id) DO NOTHING \
               RETURNING ehr_id, contribution_uid) \
             SELECT ehr_id, contribution_uid FROM won UNION ALL \
             SELECT ehr_id, contribution_uid FROM committed_source \
             WHERE resource_type = $1 AND source_id = $2 AND version_id = $3 LIMIT 1",
            source,
        )
        .bind(&committed.ehr_id)
        .bind(&committed.contribution_uid)
        .fetch_optional(&self.pool)
        .await?;
        let stood = match stood {
            Some(row) => Some(rows::committed_of_row(&row)?),
            None => self.committed(source).await?,
        };
        stood.ok_or_else(|| StoreError::Missing {
            key: source.storage_key(),
        })
    }

    async fn identified(
        &self,
        resource_type: &str,
        query: &IdentifierQuery,
    ) -> Result<Vec<FhirResourceId>, StoreError> {
        let digest = self.keys.lookup().digest(IDENTIFIER, query.value());
        // NOTE: no specification governs this: our own design; the order is
        // the system framed by its length, then the logical id, as stored before.
        let (filter, system) = match query.system() {
            SystemMatch::Any => ("", None),
            SystemMatch::Absent => (" AND system = ''", None),
            SystemMatch::Is(system) => (" AND system = $3", Some(system.as_str())),
        };
        let statement = format!(
            "SELECT internal_id FROM resource_identifier WHERE resource_type = $1 \
             AND value_hmac = $2{filter} ORDER BY (octet_length(system)::text || ':' || system) \
             COLLATE \"C\", internal_id COLLATE \"C\""
        );
        let mut select = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(statement))
            .bind(resource_type)
            .bind(&digest);
        if let Some(system) = system {
            select = select.bind(system);
        }
        let found = select.fetch_all(&self.pool).await?;
        found
            .iter()
            .map(|value| identified_id(resource_type, value))
            .collect()
    }

    async fn record_identifier(
        &self,
        resource_type: &str,
        identifier: &Identifier,
        internal: &FhirResourceId,
    ) -> Result<(), StoreError> {
        let digest = self.keys.lookup().digest(IDENTIFIER, identifier.value());
        let mut connection = self.pool.acquire().await?;
        rows::record_identifier(
            &mut connection,
            resource_type,
            (identifier.system().unwrap_or_default(), &digest),
            internal,
        )
        .await
    }

    async fn record_entry(
        &self,
        write: &EntryWrite<'_>,
    ) -> Result<(FhirResourceId, CompositionBinding), StoreError> {
        let internal_key = typed(write.resource_type, write.key.as_str());
        let copied_id = self
            .serving()
            .and_then(|rows| rows.internals.get(&internal_key));
        let copied_binding = copied_id.as_ref().and_then(|id| {
            self.serving()
                .and_then(|rows| rows.bindings.get(&typed(write.resource_type, id.as_str())))
        });
        if let (Some(id), Some(stood)) = (&copied_id, &copied_binding)
            && write.identifiers.is_empty()
            && write.source.is_none()
            && write.number.is_none()
        {
            return Ok((id.clone(), stood.clone()));
        }
        let systems: Vec<&str> = write
            .identifiers
            .iter()
            .map(|identifier| identifier.system().unwrap_or_default())
            .collect();
        let digests: Vec<Vec<u8>> = write
            .identifiers
            .iter()
            .map(|identifier| self.keys.lookup().digest(IDENTIFIER, identifier.value()))
            .collect();
        let number = write
            .number
            .map(|number| numbers::Sealed::new(&self.numbers, number))
            .transpose()?;
        let drops = self.serving().map(Rows::drops);
        let mut connection = self.pool.acquire().await?;
        let recorded = rows::record_entry(
            &mut connection,
            write,
            (&systems, &digests),
            number.as_ref(),
        )
        .await?;
        let (id, stood) = match recorded {
            Some(recorded) => recorded,
            None => {
                rows::record_entry_stepwise(&mut connection, write, &digests, number.as_ref())
                    .await?
            }
        };
        if let (Some(rows), Some(drops)) = (self.serving(), drops) {
            rows.copy(drops, &rows.internals, internal_key, id.clone());
            let key = typed(write.resource_type, id.as_str());
            rows.copy(drops, &rows.bindings, key, stood.clone());
        }
        Ok((id, stood))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::StateStore;
    use super::rows::version_slot;
    use crate::cdr::ids::EhrId;
    use crate::identity::record::{
        CommittedSource, CompositionBinding, ConsumedSource, Identifier, IdentifierQuery,
        SourceVersion, SystemMatch,
    };
    use crate::identity::store::{NumbersOf, Store as _, StoreError};
    use crate::identity::{ExternalResourceId, FhirResourceId, PersonId};
    use crate::store::seal::{KeyId, LookupKey, SealKeys, SealingKey};
    use ihe_iti::pixm::identifier::SourceIdentifier;

    /// The base64 of 32 bytes of `A`, made for the tests.
    const KEY: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

    /// A map over a database no server answers.
    fn unreachable() -> StateStore {
        let key = SealingKey::from_base64(KEY).expect("a 32-byte key");
        StateStore {
            pool: sqlx::postgres::PgPoolOptions::new()
                .acquire_timeout(Duration::from_millis(300))
                .connect_lazy("postgres://bridge@127.0.0.1:1/state?sslmode=disable")
                .expect("a lazy pool"),
            keys: SealKeys::new(
                (KeyId::new("k").expect("an id"), key.clone()),
                Vec::new(),
                LookupKey::new(&key),
            ),
            numbers: SealKeys::new(
                (KeyId::new("n").expect("an id"), key.clone()),
                Vec::new(),
                LookupKey::new(&key),
            ),
            copy: None,
            base: None,
        }
    }

    /// Whether `outcome` is the database's refusal.
    fn refused<T: std::fmt::Debug>(outcome: &Result<T, StoreError>) -> bool {
        matches!(outcome, Err(StoreError::Database { .. }))
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn an_unreachable_store_refuses_every_call_and_answers_nothing_empty() {
        let map = unreachable();
        let person = PersonId::new("http://example.org/ns", "p-1").expect("a person");
        let ehr = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11").expect("an ehr_id");
        let external = ExternalResourceId::new("sender-1").expect("an external id");
        let id = FhirResourceId::new("abc").expect("a FHIR id");
        let source = SourceVersion::new("Condition", external.clone(), None);
        let binding: CompositionBinding = serde_json::from_value(serde_json::json!({
            "ehr_id": "e", "versioned_object_uid": "u", "template_id": "t",
            "resource_type": "Condition", "entry_path": "/p", "split": 0,
            "context": "c", "derivation": null, "created": null
        }))
        .expect("a binding");
        let consumed = ConsumedSource {
            ehr_id: String::from("e"),
            versioned_object_uid: String::from("u"),
            internal_id: String::from("abc"),
            context: String::from("c"),
        };
        let committed = CommittedSource {
            ehr_id: String::from("e"),
            contribution_uid: String::from("c"),
        };
        assert!(refused(&map.ehr_of(&person).await));
        assert!(refused(&map.record_ehr(&person, &ehr).await));
        assert!(refused(&map.person_of(&ehr).await));
        assert!(refused(&map.internal_of("Condition", &external).await));
        assert!(refused(
            &map.record_internal("Condition", &external, &id).await
        ));
        assert!(refused(&map.binding_of("Condition", &id).await));
        assert!(refused(
            &map.record_binding("Condition", &id, &binding).await
        ));
        assert!(refused(&map.consumed(&source).await));
        assert!(refused(&map.consumed_versions(&source).await));
        assert!(refused(&map.record_consumed(&source, &consumed).await));
        assert!(refused(&map.committed(&source).await));
        let number = SourceIdentifier::new("urn:oid:2.999.1", "n-1".into()).expect("a number");
        assert!(refused(&map.numbers_of("u").await));
        assert!(refused(&map.whose("u", &person).await));
        assert!(refused(&map.asked_whose(&number).await));
        assert!(refused(
            &map.record_number(&binding, &number.clone().into()).await
        ));
        for of in [
            NumbersOf::Composition("u"),
            NumbersOf::Ehr("e"),
            NumbersOf::Number(&number),
        ] {
            assert!(refused(&map.forget_numbers(of).await));
        }
        assert!(refused(&map.record_committed(&source, &committed).await));
        for system in [
            SystemMatch::Any,
            SystemMatch::Absent,
            SystemMatch::Is(String::from("urn:s")),
        ] {
            let query = IdentifierQuery::new(system, "v");
            assert!(refused(&map.identified("Patient", &query).await));
        }
        let identifier = Identifier::new(Some("urn:s"), "v");
        assert!(refused(
            &map.record_identifier("Patient", &identifier, &id).await
        ));
    }

    #[test]
    fn a_source_without_a_version_takes_the_empty_slot() {
        let external = ExternalResourceId::new("s").expect("an external id");
        assert_eq!(
            "",
            version_slot(&SourceVersion::new("Condition", external.clone(), None))
        );
        assert_eq!(
            "2",
            version_slot(&SourceVersion::new(
                "Condition",
                external,
                Some(String::from("2"))
            ))
        );
    }
}
