// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity map: the seam, and the in-memory implementation tests use;
//! [`crate::identity::state`] holds it in the state store.
//!
//! No specification governs the identity map: our own design. Four tables
//! relate a patient identifier to an `ehr_id`, an external resource id to the
//! internal one, an internal
//! resource id to the composition it lives in, and a source resource `id` with
//! its `meta.versionId` to the mapping that consumed them. A fifth table keys
//! the same source to the CONTRIBUTION that committed it, written before the
//! binding so a re-sent Bundle is recognised when its first binding failed. A
//! sixth keys each `Resource.identifier` a committed resource carries to its
//! logical id, which is what the conditional create's `identifier` search
//! reads. A seventh keys each `ehr_id` back to the person it was recorded
//! for, which is what a read writes a resource's subject from. Beside them
//! stands what HL7 v2 messages told of before ([`Rows`]).
//!
//! Every write but those rows' is record-once. "Once assigned, this value never changes"
//! (<https://hl7.org/fhir/R4/resource.html>), so a `record_*` call answers with
//! the binding that now stands: the stored one when the table already held it,
//! the offered one otherwise. A caller cannot overwrite an identity by
//! mistake, because no method offers to.

use core::fmt;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use ihe_iti::pixm::identifier::SourceIdentifier;
use tokio::time::Instant;

use crate::cdr::ids::EhrId;

use crate::identity::ExternalResourceId;
use crate::identity::FhirResourceId;
use crate::identity::PersonId;
use crate::identity::placed::{Key, Row, Rows};
use crate::identity::record::CommittedSource;
use crate::identity::record::CompositionBinding;
use crate::identity::record::ConsumedSource;
use crate::identity::record::Identifier;
use crate::identity::record::IdentifierQuery;
use crate::identity::record::SourceVersion;
use crate::identity::record::external_key;
use crate::identity::record::internal_key;
use secrecy::ExposeSecret as _;

/// Why the identity store could not answer.
///
/// Every variant carries its cause, so a `502` from the facade names the layer
/// that refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// The state store refused or failed a statement.
    #[error("the identity map's statement failed")]
    Database {
        /// What the database reported.
        #[source]
        source: Box<sqlx::Error>,
    },
    /// The identity map runs without `[state.seal]`, so it can neither seal
    /// a person nor digest an identifier.
    #[error("the identity map needs [state.seal]: it seals persons and digests identifiers")]
    Unsealed,
    /// The identity map runs without `[state.numbers]`, so it cannot keep
    /// under which patient number a composition came in.
    #[error(
        "the identity map needs a key in [[state.numbers.keys]], with an id and a key_file: it seals the patient number each composition came in under. Make one with `openssl rand -base64 32`"
    )]
    Unnumbered,
    /// The store was written by another identity derivation.
    #[error(
        "the identity map was written by identity derivation {found}, and this build derives {expected}; a map of another derivation is reset by emptying its tables"
    )]
    Derivation {
        /// The derivation the store records.
        found: i64,
        /// The derivation this build writes.
        expected: u32,
    },
    /// The store was written under another lookup key.
    #[error(
        "the identity map was written under another [state.seal] lookup_key; the key never changes once a map is written"
    )]
    LookupKey,
    /// A sealed person could not be sealed or opened.
    #[error("a person in the identity map could not be sealed or opened")]
    Seal {
        /// What the cipher reported.
        #[source]
        source: crate::store::seal::SealError,
    },
    /// A stored record is not the shape this version writes.
    #[error("the identity store holds a record under {key} that this version cannot read")]
    Record {
        /// The key the record sits under.
        key: String,
        /// What the decoder reported.
        #[source]
        source: Box<serde_json::Error>,
    },
    /// A stored identifier no longer passes its own grammar.
    #[error("the identity store holds {value} under {key}, which is no legal {kind}")]
    Identifier {
        /// The key the record sits under.
        key: String,
        /// What kind of identifier was expected.
        kind: &'static str,
        /// The value that was read.
        value: String,
        /// What the identifier's own constructor reported.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A write committed and the key it wrote read back empty.
    #[error("the identity store did not hold {key} after writing it")]
    Missing {
        /// The key that was written.
        key: String,
    },
    /// The person is recorded for another Patient party.
    #[error("the person of {key} is recorded for another Patient party")]
    Taken {
        /// The party that was to be recorded.
        key: String,
    },
    /// The in-memory store's lock was poisoned by a panicking writer.
    #[error("the in-memory identity store is poisoned")]
    Poisoned,
}

/// The identity of one committed entry, recorded together by
/// [`Store::record_entry`].
#[derive(Debug, Clone, Copy)]
pub struct EntryWrite<'a> {
    /// The resource type the entry is served as.
    pub resource_type: &'a str,
    /// The key the entry's internal id is recorded under.
    pub key: &'a ExternalResourceId,
    /// The internal id derived for the entry.
    pub derived: &'a FhirResourceId,
    /// Where the entry lives.
    pub binding: &'a CompositionBinding,
    /// Every `Resource.identifier` the written resource carries.
    pub identifiers: &'a [Identifier],
    /// The source version the write consumed, when it names one.
    pub source: Option<&'a SourceVersion>,
    /// The patient number the composition came in under: the identifier the
    /// identity source was asked with, `None` for a subject named by its
    /// pseudonym.
    pub number: Option<&'a SourceIdentifier>,
}

/// What the patient numbers to forget are kept for.
#[derive(Debug, Clone, Copy)]
pub enum NumbersOf<'a> {
    /// The composition of this `versioned_object_uid`.
    Composition(&'a str),
    /// Every composition of this EHR.
    Ehr(&'a str),
    /// Every composition that came in under this number.
    Number(&'a SourceIdentifier),
}

/// The identity map the facade resolves every request through.
#[async_trait::async_trait]
pub trait Store: fmt::Debug + Send + Sync + Rows {
    /// Returns the EHR recorded for `patient`, when one is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn ehr_of(&self, patient: &PersonId) -> Result<Option<EhrId>, StoreError>;

    /// Records `ehr` as the EHR of `patient`, and returns the one that stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_ehr(&self, patient: &PersonId, ehr: &EhrId) -> Result<EhrId, StoreError>;

    /// Returns the person `ehr` was first recorded for, when the map knows.
    ///
    /// [`Store::record_ehr`] writes the reverse row in the same step, record
    /// once like the forward one, so the first person recorded for an EHR
    /// stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or holds a person
    /// key this version cannot read.
    async fn person_of(&self, ehr: &EhrId) -> Result<Option<PersonId>, StoreError>;

    /// Returns the person the Patient party `party` was recorded as, when the
    /// map knows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn person_of_party(&self, party: &str) -> Result<Option<PersonId>, StoreError>;

    /// Returns the Patient party `person` was recorded for, when the map
    /// knows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn party_of(&self, person: &PersonId) -> Result<Option<String>, StoreError>;

    /// Records `person` as the person of the Patient party `party`, in place
    /// of any it was recorded as before.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written, or `person` is
    /// recorded for another party.
    async fn record_party(&self, party: &str, person: &PersonId) -> Result<(), StoreError>;

    /// Returns the internal id recorded for a sender's id, when one is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn internal_of(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
    ) -> Result<Option<FhirResourceId>, StoreError>;

    /// Records `internal` as the id of `external`, and returns the one that
    /// stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_internal(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
        internal: &FhirResourceId,
    ) -> Result<FhirResourceId, StoreError>;

    /// Returns where `internal` lives in the CDR, when the map knows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn binding_of(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
    ) -> Result<Option<CompositionBinding>, StoreError>;

    /// Records where `internal` lives, and returns the binding that stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_binding(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
        binding: &CompositionBinding,
    ) -> Result<CompositionBinding, StoreError>;

    /// Returns what consumed `source`, when the map knows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn consumed(&self, source: &SourceVersion) -> Result<Option<ConsumedSource>, StoreError>;

    /// Returns what consumed every version of the `id` `source` names, with
    /// a `meta.versionId` or without one, in storage-key order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn consumed_versions(
        &self,
        source: &SourceVersion,
    ) -> Result<Vec<ConsumedSource>, StoreError>;

    /// Records what consumed `source`, and returns the record that stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_consumed(
        &self,
        source: &SourceVersion,
        consumed: &ConsumedSource,
    ) -> Result<ConsumedSource, StoreError>;

    /// Returns the contribution `source` was committed in, when the map
    /// knows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn committed(
        &self,
        source: &SourceVersion,
    ) -> Result<Option<CommittedSource>, StoreError>;

    /// Records the contribution `source` was committed in, and returns the
    /// record that stands.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_committed(
        &self,
        source: &SourceVersion,
        committed: &CommittedSource,
    ) -> Result<CommittedSource, StoreError>;

    /// Returns the logical id of every resource of `resource_type` that
    /// carries an identifier `query` matches, in storage-key order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or holds an id
    /// this version cannot read.
    async fn identified(
        &self,
        resource_type: &str,
        query: &IdentifierQuery,
    ) -> Result<Vec<FhirResourceId>, StoreError>;

    /// Records that the resource `internal` carries `identifier`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    async fn record_identifier(
        &self,
        resource_type: &str,
        identifier: &Identifier,
        internal: &FhirResourceId,
    ) -> Result<(), StoreError>;

    /// Returns the patient numbers the composition `versioned_object_uid` came
    /// in under, in the order of their systems; none for one recorded before
    /// the map kept them, or whose subject was named by its pseudonym.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or a number does
    /// not open.
    async fn numbers_of(
        &self,
        versioned_object_uid: &str,
    ) -> Result<Vec<SourceIdentifier>, StoreError>;

    /// Records that the composition `binding` names came in under `number`,
    /// beside any number it came in under before.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    async fn record_number(
        &self,
        binding: &CompositionBinding,
        number: &SourceIdentifier,
    ) -> Result<(), StoreError>;

    /// Returns at most `limit` compositions a number is kept for, each as its
    /// EHR and its versioned object, ordered by versioned object after `after`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn numbered(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<(String, String)>, StoreError>;

    /// Forgets under which numbers the compositions `of` names came in, and
    /// each number no other composition came in under.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    async fn forget_numbers(&self, of: NumbersOf<'_>) -> Result<(), StoreError>;

    /// Returns whether a person still has to decide in whose record the
    /// composition `versioned_object_uid` belongs, so nothing may change it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn awaits_decision(&self, versioned_object_uid: &str) -> Result<bool, StoreError>;

    /// Returns each composition that came in under one of `numbers` and that no
    /// person left where it stands, with its EHR and its version container.
    ///
    /// After an undone merge one of them can stand in the record of another
    /// person.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn came_under(
        &self,
        numbers: &[SourceIdentifier],
    ) -> Result<Vec<(String, String)>, StoreError>;

    /// Returns the digest of `value` for what `purpose` names, under the
    /// key the store digests identifiers with, so a stored digest cannot be
    /// matched by guessing the value.
    fn digest(&self, purpose: &str, value: &str) -> Vec<u8>;

    /// Returns the listener state of the copy the map reads through, which
    /// the replica's `LISTEN` session carries; `None` for a map that keeps
    /// none.
    fn listened(&self) -> Option<std::sync::Arc<crate::store::listen::Listened>> {
        None
    }

    /// Records the internal id, the binding, the identifiers, the consumed
    /// source and the patient number of one committed entry, and returns the id and the binding
    /// that stand.
    ///
    /// The state store records them in one transaction; this default records
    /// them one after another.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn record_entry(
        &self,
        write: &EntryWrite<'_>,
    ) -> Result<(FhirResourceId, CompositionBinding), StoreError> {
        let id = self
            .record_internal(write.resource_type, write.key, write.derived)
            .await?;
        let stood = self
            .record_binding(write.resource_type, &id, write.binding)
            .await?;
        for identifier in write.identifiers {
            self.record_identifier(write.resource_type, identifier, &id)
                .await?;
        }
        if let Some(source) = write.source {
            self.record_consumed(source, &ConsumedSource::of(&stood, &id))
                .await?;
        }
        if let Some(number) = write.number {
            self.record_number(&stood, number).await?;
        }
        Ok((id, stood))
    }
}

/// Returns the logical id one identifier row holds.
pub(crate) fn identified_id(key: &str, value: &str) -> Result<FhirResourceId, StoreError> {
    FhirResourceId::new(value).map_err(|source| StoreError::Identifier {
        key: key.to_owned(),
        kind: "FHIR id",
        value: value.to_owned(),
        source: Box::new(source),
    })
}

/// The tables, as one map each.
#[derive(Debug, Default)]
struct Tables {
    /// Patient identifier to `ehr_id`.
    patients: BTreeMap<String, String>,
    /// `ehr_id` to the person it was first recorded for.
    subjects: BTreeMap<String, PersonId>,
    /// External resource id to internal resource id.
    external: BTreeMap<String, String>,
    /// Internal resource id to its composition binding.
    bindings: BTreeMap<String, CompositionBinding>,
    /// Source resource `id` and `meta.versionId` to what consumed them.
    sources: BTreeMap<String, ConsumedSource>,
    /// Source resource `id` and `meta.versionId` to the contribution that
    /// committed them.
    contributions: BTreeMap<String, CommittedSource>,
    /// Resource type, identifier and logical id to that logical id.
    identifiers: BTreeMap<String, String>,
    /// Patient party uid to its person.
    parties: BTreeMap<String, PersonId>,
    /// Composition container to its EHR and the numbers it came in under.
    numbers: BTreeMap<String, (String, Vec<SourceIdentifier>)>,
    /// The kind and number digest of what a message told of to what is known of it.
    placed: BTreeMap<Key, Written>,
}

/// A row of what a message told of, as it was written.
#[derive(Debug)]
struct Written {
    /// Its revision.
    revision: i64,
    /// The record, as JSON.
    state: String,
    /// When it was written.
    at: Instant,
    /// What a test made it older by.
    older: Duration,
}

/// The identity map a test drives, held in memory and lost with the process.
#[derive(Debug, Default)]
pub struct MemoryStore {
    /// The tables behind one lock, so a write is atomic across them.
    tables: Mutex<Tables>,
}

/// Whether `one` and `other` are the same number in the same domain.
fn same_number(one: &SourceIdentifier, other: &SourceIdentifier) -> bool {
    one.system() == other.system() && one.value().expose_secret() == other.value().expose_secret()
}

impl MemoryStore {
    /// Runs `f` over the tables.
    fn with<T>(&self, f: impl FnOnce(&mut Tables) -> T) -> Result<T, StoreError> {
        let mut guard = self
            .tables
            .lock()
            .map_err(|_poisoned| StoreError::Poisoned)?;
        Ok(f(&mut guard))
    }

    /// Makes each row written so far of what a message told of older by `older`, as time
    /// that passes would.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a writer panicked before.
    pub fn grow_older(&self, older: Duration) -> Result<(), StoreError> {
        self.with(|tables| {
            for written in tables.placed.values_mut() {
                written.older = written.older.saturating_add(older);
            }
        })
    }
}

#[async_trait::async_trait]
impl Rows for MemoryStore {
    async fn row(&self, key: &Key) -> Result<Option<Row>, StoreError> {
        self.with(|tables| {
            tables.placed.get(key).map(|written| Row {
                revision: written.revision,
                state: written.state.clone(),
                age: written.at.elapsed().saturating_add(written.older),
            })
        })
    }

    async fn write_row(
        &self,
        key: &Key,
        state: &str,
        after: Option<i64>,
    ) -> Result<bool, StoreError> {
        self.with(|tables| {
            if tables.placed.get(key).map(|row| row.revision) != after {
                return false;
            }
            let written = Written {
                revision: after.unwrap_or_default().saturating_add(1),
                state: state.to_owned(),
                at: Instant::now(),
                older: Duration::ZERO,
            };
            tables.placed.insert(key.clone(), written);
            true
        })
    }
}

#[async_trait::async_trait]
impl Store for MemoryStore {
    fn digest(&self, purpose: &str, value: &str) -> Vec<u8> {
        use sha2::Digest as _;
        sha2::Sha256::digest(format!("{purpose}\u{1f}{value}")).to_vec()
    }

    async fn numbers_of(
        &self,
        versioned_object_uid: &str,
    ) -> Result<Vec<SourceIdentifier>, StoreError> {
        self.with(|tables| {
            tables
                .numbers
                .get(versioned_object_uid)
                .map_or_default(|(_, numbers)| numbers.clone())
        })
    }

    async fn record_number(
        &self,
        binding: &CompositionBinding,
        number: &SourceIdentifier,
    ) -> Result<(), StoreError> {
        self.with(|tables| {
            let (_, numbers) = tables
                .numbers
                .entry(binding.versioned_object_uid.clone())
                .or_insert_with(|| (binding.ehr_id.clone(), Vec::new()));
            if !numbers.iter().any(|held| same_number(held, number)) {
                numbers.push(number.clone());
                numbers.sort_by(|one, other| one.system().cmp(other.system()));
            }
        })
    }

    async fn numbered(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.with(|tables| {
            let mut rows: Vec<(String, String)> = tables
                .numbers
                .iter()
                .filter(|(container, _)| after.is_none_or(|after| container.as_str() > after))
                .map(|(container, (ehr, _))| (ehr.clone(), container.clone()))
                .collect();
            rows.sort_by(|one, other| one.1.cmp(&other.1));
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            rows
        })
    }

    async fn forget_numbers(&self, of: NumbersOf<'_>) -> Result<(), StoreError> {
        self.with(|tables| match of {
            NumbersOf::Composition(container) => {
                tables.numbers.remove(container);
            }
            NumbersOf::Ehr(ehr) => tables.numbers.retain(|_, (held, _)| held != ehr),
            NumbersOf::Number(number) => {
                for (_, numbers) in tables.numbers.values_mut() {
                    numbers.retain(|held| !same_number(held, number));
                }
                tables.numbers.retain(|_, (_, numbers)| !numbers.is_empty());
            }
        })
    }

    async fn came_under(
        &self,
        numbers: &[SourceIdentifier],
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.with(|tables| {
            let under = |held: &SourceIdentifier| numbers.iter().any(|one| same_number(held, one));
            tables
                .numbers
                .iter()
                .filter(|(_, (_, held))| held.iter().any(under))
                .map(|(container, (ehr, _))| (ehr.clone(), container.clone()))
                .collect()
        })
    }

    async fn awaits_decision(&self, _versioned_object_uid: &str) -> Result<bool, StoreError> {
        // NOTE: the memory store keeps no failures queue, so nobody is asked for a decision.
        Ok(false)
    }

    async fn ehr_of(&self, patient: &PersonId) -> Result<Option<EhrId>, StoreError> {
        let key = patient.to_string();
        let found = self.with(|tables| tables.patients.get(&key).cloned())?;
        found
            .map(|value| {
                EhrId::new(&value).map_err(|source| StoreError::Identifier {
                    key: key.clone(),
                    kind: "ehr_id",
                    value,
                    source: Box::new(source),
                })
            })
            .transpose()
    }

    async fn record_ehr(&self, patient: &PersonId, ehr: &EhrId) -> Result<EhrId, StoreError> {
        if let Some(stored) = self.ehr_of(patient).await? {
            return Ok(stored);
        }
        let key = patient.to_string();
        let value = ehr.as_str().to_owned();
        self.with(|tables| {
            tables
                .subjects
                .entry(value.clone())
                .or_insert_with(|| patient.clone());
            tables.patients.insert(key, value)
        })?;
        Ok(ehr.clone())
    }

    async fn person_of(&self, ehr: &EhrId) -> Result<Option<PersonId>, StoreError> {
        self.with(|tables| tables.subjects.get(ehr.as_str()).cloned())
    }

    async fn person_of_party(&self, party: &str) -> Result<Option<PersonId>, StoreError> {
        self.with(|tables| tables.parties.get(party).cloned())
    }

    async fn party_of(&self, person: &PersonId) -> Result<Option<String>, StoreError> {
        self.with(|tables| {
            tables
                .parties
                .iter()
                .find(|(_, held)| *held == person)
                .map(|(party, _)| party.clone())
        })
    }

    async fn record_party(&self, party: &str, person: &PersonId) -> Result<(), StoreError> {
        self.with(|tables| {
            if tables
                .parties
                .iter()
                .any(|(other, held)| held == person && other != party)
            {
                return Err(StoreError::Taken {
                    key: party.to_owned(),
                });
            }
            tables.parties.insert(party.to_owned(), person.clone());
            Ok(())
        })?
    }

    async fn internal_of(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
    ) -> Result<Option<FhirResourceId>, StoreError> {
        let key = external_key(resource_type, external);
        let found = self.with(|tables| tables.external.get(&key).cloned())?;
        found
            .map(|value| {
                FhirResourceId::new(&value).map_err(|source| StoreError::Identifier {
                    key: key.clone(),
                    kind: "FHIR id",
                    value,
                    source: Box::new(source),
                })
            })
            .transpose()
    }

    async fn record_internal(
        &self,
        resource_type: &str,
        external: &ExternalResourceId,
        internal: &FhirResourceId,
    ) -> Result<FhirResourceId, StoreError> {
        if let Some(stored) = self.internal_of(resource_type, external).await? {
            return Ok(stored);
        }
        let key = external_key(resource_type, external);
        let value = internal.as_str().to_owned();
        self.with(|tables| tables.external.insert(key, value))?;
        Ok(internal.clone())
    }

    async fn binding_of(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
    ) -> Result<Option<CompositionBinding>, StoreError> {
        let key = internal_key(resource_type, internal);
        self.with(|tables| tables.bindings.get(&key).cloned())
    }

    async fn record_binding(
        &self,
        resource_type: &str,
        internal: &FhirResourceId,
        binding: &CompositionBinding,
    ) -> Result<CompositionBinding, StoreError> {
        let key = internal_key(resource_type, internal);
        self.with(|tables| {
            tables
                .bindings
                .entry(key)
                .or_insert_with(|| binding.clone())
                .clone()
        })
    }

    async fn consumed(&self, source: &SourceVersion) -> Result<Option<ConsumedSource>, StoreError> {
        let key = source.storage_key();
        self.with(|tables| tables.sources.get(&key).cloned())
    }

    async fn consumed_versions(
        &self,
        source: &SourceVersion,
    ) -> Result<Vec<ConsumedSource>, StoreError> {
        let range = source.every_version();
        self.with(|tables| {
            tables
                .sources
                .range(range)
                .map(|(_, held)| held.clone())
                .collect()
        })
    }

    async fn record_consumed(
        &self,
        source: &SourceVersion,
        consumed: &ConsumedSource,
    ) -> Result<ConsumedSource, StoreError> {
        let key = source.storage_key();
        self.with(|tables| {
            tables
                .sources
                .entry(key)
                .or_insert_with(|| consumed.clone())
                .clone()
        })
    }

    async fn committed(
        &self,
        source: &SourceVersion,
    ) -> Result<Option<CommittedSource>, StoreError> {
        let key = source.storage_key();
        self.with(|tables| tables.contributions.get(&key).cloned())
    }

    async fn record_committed(
        &self,
        source: &SourceVersion,
        committed: &CommittedSource,
    ) -> Result<CommittedSource, StoreError> {
        let key = source.storage_key();
        self.with(|tables| {
            tables
                .contributions
                .entry(key)
                .or_insert_with(|| committed.clone())
                .clone()
        })
    }

    async fn identified(
        &self,
        resource_type: &str,
        query: &IdentifierQuery,
    ) -> Result<Vec<FhirResourceId>, StoreError> {
        let range = query.range(resource_type);
        let rows: Vec<(String, String)> = self.with(|tables| {
            tables
                .identifiers
                .range(range)
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })?;
        rows.iter()
            .map(|(key, value)| identified_id(key, value))
            .collect()
    }

    async fn record_identifier(
        &self,
        resource_type: &str,
        identifier: &Identifier,
        internal: &FhirResourceId,
    ) -> Result<(), StoreError> {
        let key = identifier.storage_key(resource_type, internal);
        let value = String::from(internal.as_str());
        self.with(|tables| {
            tables.identifiers.entry(key).or_insert(value);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryStore, Store};
    use crate::cdr::ids::EhrId;
    use crate::identity::record::{CompositionBinding, ConsumedSource, SourceVersion};
    use crate::identity::{ExternalResourceId, FhirResourceId, PersonId};

    /// Returns a binding naming `uid` as its version container.
    fn binding(uid: &str) -> CompositionBinding {
        CompositionBinding {
            ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
            versioned_object_uid: String::from(uid),
            template_id: String::from("ferrobridge.diagnose.v1"),
            resource_type: String::from("Condition"),
            entry_path: String::from("/content[1]"),
            split: 0,
            context: String::from("ferrobridge_diagnosis.context"),
            derivation: Some(crate::identity::derive::DERIVATION),
            created: None,
        }
    }

    #[tokio::test]
    async fn an_empty_store_knows_nothing() {
        let store = MemoryStore::default();
        let patient = PersonId::new("http://example.org/ns", "p-1").expect("a legal person id");
        assert!(
            store
                .ehr_of(&patient)
                .await
                .expect("a read of an empty store")
                .is_none()
        );
    }

    #[tokio::test]
    async fn the_map_wins_once_written() {
        let store = MemoryStore::default();
        let internal = FhirResourceId::new("abc").expect("a legal FHIR id");
        let first = store
            .record_binding("Condition", &internal, &binding("uid-1"))
            .await
            .expect("the first write");
        let second = store
            .record_binding("Condition", &internal, &binding("uid-2"))
            .await
            .expect("the second write");
        assert_eq!(first, second, "a second write does not move the binding");
        assert_eq!("uid-1", second.versioned_object_uid);
    }

    #[tokio::test]
    async fn a_recorded_ehr_and_internal_id_read_back() {
        let store = MemoryStore::default();
        let patient = PersonId::new("http://example.org/ns", "p-1").expect("a legal person id");
        let ehr = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11").expect("a legal ehr_id");
        assert_eq!(
            ehr,
            store.record_ehr(&patient, &ehr).await.expect("the write")
        );
        assert_eq!(
            Some(ehr.clone()),
            store.ehr_of(&patient).await.expect("the read")
        );
        assert_eq!(
            Some(patient),
            store.person_of(&ehr).await.expect("the reverse read")
        );
        let unknown = EhrId::new("0f4b3a0c-9f11-4a4a-9e0b-bd6b1e5a3b9b").expect("a legal ehr_id");
        assert_eq!(
            None,
            store.person_of(&unknown).await.expect("the reverse read")
        );

        let external = ExternalResourceId::new("sender-1").expect("a legal external id");
        let internal = FhirResourceId::new("abc").expect("a legal FHIR id");
        assert_eq!(
            internal,
            store
                .record_internal("Condition", &external, &internal)
                .await
                .expect("the write")
        );
        assert_eq!(
            Some(internal),
            store
                .internal_of("Condition", &external)
                .await
                .expect("the read")
        );
    }

    #[tokio::test]
    async fn a_consumed_source_resolves_a_re_sent_resource() {
        let store = MemoryStore::default();
        let external = ExternalResourceId::new("sender-1").expect("a legal external id");
        let source = SourceVersion::new("Condition", external, Some(String::from("1")));
        let consumed = ConsumedSource {
            ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
            versioned_object_uid: String::from("uid-1"),
            internal_id: String::from("abc"),
            context: String::from("ferrobridge_diagnosis.context"),
        };
        assert!(
            store
                .consumed(&source)
                .await
                .expect("an empty read")
                .is_none()
        );
        store
            .record_consumed(&source, &consumed)
            .await
            .expect("the write");
        assert_eq!(
            Some(consumed),
            store.consumed(&source).await.expect("the read back")
        );
    }

    #[tokio::test]
    async fn every_consumed_version_of_one_id_reads_back_and_no_other_id() {
        let store = MemoryStore::default();
        let source = |id: &str, version: Option<&str>| {
            SourceVersion::new(
                "Condition",
                ExternalResourceId::new(id).expect("a legal external id"),
                version.map(String::from),
            )
        };
        let consumed = |uid: &str| ConsumedSource {
            ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
            versioned_object_uid: String::from(uid),
            internal_id: String::from("abc"),
            context: String::from("ferrobridge_diagnosis.context"),
        };
        for (id, version, uid) in [
            ("c-1", Some("1"), "uid-1"),
            ("c-1", None, "uid-2"),
            ("c-10", Some("1"), "uid-3"),
        ] {
            store
                .record_consumed(&source(id, version), &consumed(uid))
                .await
                .expect("the write");
        }
        assert_eq!(
            vec![consumed("uid-2"), consumed("uid-1")],
            store
                .consumed_versions(&source("c-1", Some("9")))
                .await
                .expect("the read")
        );
    }
}
