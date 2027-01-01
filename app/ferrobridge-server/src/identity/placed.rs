// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What HL7 v2 messages told of before, found again by the number their
//! sender gave it.
//!
//! A visit has a visit number, for one, and every message about it names it. A
//! row relates that number to what the bridge knows of it, whose record names
//! the resource it was stored as; the binding of that resource names the
//! composition. One table holds every kind, and each kind is a [`Record`] of
//! its own. The vaccinations of a patient stand in one row, found by the EHR,
//! since a message can bring one without a number.
//!
//! The number is stored as its digest, framed with its kind and who issued
//! it. Each write names the revision it read, so two replicas cannot
//! overwrite each other. No specification governs how a receiver finds
//! something again: our own design.

use std::time::Duration;

use ferrobridge_hl7v2::parse::authority::Authority;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::cdr::ids::EhrId;
use crate::identity::store::{Store, StoreError};

/// How long after its start a commit the CDR does not hold is given up.
///
/// A commit is one call, sent again once at most for a renewed credential, so it is
/// over by then: [`crate::config`] takes no `[cdr.endpoint] timeout` above
/// [`LONGEST_CALL`](crate::cdr::config::LONGEST_CALL).
pub(crate) const GIVEN_UP: Duration = Duration::from_mins(5);

/// How long one that waits for a row another holds waits before it looks again.
pub(crate) const LOOK: Duration = Duration::from_millis(200);

/// One kind of thing a number names.
pub trait Record: Serialize + DeserializeOwned {
    /// The name of the kind, which its rows and their digests carry.
    const KIND: &'static str;
}

/// A digest of a part of a message, in hexadecimal, as a record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(String);

impl Digest {
    /// Returns the digest `bytes` spell.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let mut spelled = String::with_capacity(bytes.len().saturating_mul(2));
        for byte in bytes {
            for digit in [byte >> 4, byte & 0x0f] {
                spelled.extend(char::from_digit(u32::from(digit), 16));
            }
        }
        Self(spelled)
    }

    /// Returns the digest that is `spelled` so already.
    #[must_use]
    pub fn spelled(spelled: &str) -> Self {
        Self(spelled.to_owned())
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who gave a number, the scope it is unique in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issuer<'a> {
    /// An assigning authority with a universal id, unique wherever the number
    /// is sent from.
    Universal {
        /// The universal id.
        id: &'a str,
        /// Its type.
        kind: &'a str,
    },
    /// An assigning authority with a namespace id alone, "a locally defined
    /// coded value" (HL7 v2.5.1 chapter 2A, `HD`), so it is read within the
    /// sending facility.
    Namespace {
        /// The namespace id.
        id: &'a str,
        /// The sending facility (MSH-4).
        facility: &'a str,
    },
    /// No assigning authority: the number is the sender's own.
    Sender {
        /// The sending application (MSH-3).
        application: &'a str,
        /// The sending facility (MSH-4).
        facility: &'a str,
    },
}

impl<'a> Issuer<'a> {
    /// Returns who gave a number of `authority`, or without one the sender, its
    /// application and its facility.
    #[must_use]
    pub const fn of(
        authority: Option<Authority<'a>>,
        (application, facility): (&'a str, &'a str),
    ) -> Self {
        match authority {
            Some(Authority::Universal { id, kind }) => Self::Universal { id, kind },
            Some(Authority::Namespace(id)) => Self::Namespace { id, facility },
            None => Self::Sender {
                application,
                facility,
            },
        }
    }
}

/// What a row is found by: its kind and the digest of its number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    /// The kind.
    kind: &'static str,
    /// The digest.
    digest: Vec<u8>,
}

impl Key {
    /// Returns the key of what `R` calls `number`, which `issuer` gave it,
    /// digested by `store`.
    ///
    /// Each part is framed by its length, so no two numbers spell one key.
    #[must_use]
    pub fn of<R: Record>(store: &dyn Store, issuer: Issuer<'_>, number: &str) -> Self {
        let parts = match issuer {
            Issuer::Universal { id, kind } => ["universal", id, kind, number],
            Issuer::Namespace { id, facility } => ["namespace", id, facility, number],
            Issuer::Sender {
                application,
                facility,
            } => ["sender", application, facility, number],
        };
        Self::framed::<R>(store, &parts)
    }

    /// Returns the key of what `R` holds of the EHR `ehr_id`, digested by
    /// `store`.
    #[must_use]
    pub fn of_ehr<R: Record>(store: &dyn Store, ehr_id: &EhrId) -> Self {
        Self::framed::<R>(store, &["ehr", ehr_id.as_str()])
    }

    /// Returns the key of what `R` holds under `name`, digested by `store`.
    #[must_use]
    pub fn of_name<R: Record>(store: &dyn Store, name: &str) -> Self {
        Self::framed::<R>(store, &["name", name])
    }

    /// Returns the key `parts` name among the rows of `R`.
    fn framed<R: Record>(store: &dyn Store, parts: &[&str]) -> Self {
        let mut framed = String::new();
        for part in parts {
            framed.push_str(&part.len().to_string());
            framed.push(':');
            framed.push_str(part);
        }
        Self {
            kind: R::KIND,
            digest: store.digest(&format!("placed.{}", R::KIND), &framed),
        }
    }

    /// Returns the kind.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        self.kind
    }

    /// Returns the digest.
    #[must_use]
    pub fn digest(&self) -> &[u8] {
        &self.digest
    }

    /// Returns what a message that changes the row claims it by
    /// ([`Claims`](crate::identity::claims::Claims)).
    #[must_use]
    pub fn claim(&self) -> String {
        format!("placed.{}/{}", self.kind, Digest::of(&self.digest))
    }

    /// Returns the key of the row of `R` whose [`Key::claim`] begins `text`, `None` for a text
    /// of anything else.
    #[must_use]
    pub fn claimed<R: Record>(text: &str) -> Option<Self> {
        let text = text.strip_prefix("placed.")?.strip_prefix(R::KIND)?;
        let spelled = text.strip_prefix('/')?.split('/').next()?;
        let byte = |pair: &[u8]| {
            // NOTE: no specification governs this: our own design; a text that spells no digest
            // legitimately names no row.
            let pair = std::str::from_utf8(pair)
                .ok()
                .filter(|pair| pair.len() == 2)?;
            u8::from_str_radix(pair, 16).ok()
        };
        let digest: Option<Vec<u8>> = spelled.as_bytes().chunks(2).map(byte).collect();
        Some(Self {
            kind: R::KIND,
            digest: digest.filter(|digest| !digest.is_empty())?,
        })
    }
}

/// A row as the table holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The revision, which the next write names.
    pub revision: i64,
    /// The record, as JSON.
    pub state: String,
    /// How long ago the row was written, by the clock of the store.
    pub age: Duration,
}

/// The rows of the identity map.
#[async_trait::async_trait]
pub trait Rows: Send + Sync {
    /// Returns the row `key` names.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read.
    async fn row(&self, key: &Key) -> Result<Option<Row>, StoreError>;

    /// Writes `state` for `key`, in place of the row read at the revision
    /// `after`, or as its first when nothing was read.
    ///
    /// Answers `false`, and writes nothing, when another writer was first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    async fn write_row(
        &self,
        key: &Key,
        state: &str,
        after: Option<i64>,
    ) -> Result<bool, StoreError>;
}

/// A record at the revision it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed<R> {
    /// The revision, which the next write names.
    pub revision: i64,
    /// How long ago the row was written, by the clock of the store.
    pub age: Duration,
    /// The record.
    pub record: R,
}

/// Returns what `store` knows of what `key` names.
///
/// # Errors
///
/// Returns [`StoreError`] when the store cannot be read or holds a record this
/// version cannot read.
pub async fn read<R: Record>(
    store: &dyn Store,
    key: &Key,
) -> Result<Option<Placed<R>>, StoreError> {
    let Some(row) = store.row(key).await? else {
        return Ok(None);
    };
    Ok(Some(Placed {
        revision: row.revision,
        age: row.age,
        record: serde_json::from_str(&row.state).map_err(|source| unreadable(key, source))?,
    }))
}

/// Records `record` for what `key` names, in place of the one read at the
/// revision `after`, or as its first when nothing was read.
///
/// Answers `false`, and writes nothing, when another writer was first.
///
/// # Errors
///
/// Returns [`StoreError`] when the store cannot be written.
pub async fn write<R: Record>(
    store: &dyn Store,
    key: &Key,
    record: &R,
    after: Option<i64>,
) -> Result<bool, StoreError> {
    let state = serde_json::to_string(record).map_err(|source| unreadable(key, source))?;
    store.write_row(key, &state, after).await
}

/// Returns the refusal of a record this version cannot write or read, which
/// names its kind and says nothing of the number.
fn unreadable(key: &Key, source: serde_json::Error) -> StoreError {
    StoreError::Record {
        key: format!("placed {}", key.kind),
        source: Box::new(source),
    }
}

#[cfg(test)]
mod tests {
    use super::{Digest, Issuer, Key, Record, read, write};
    use crate::cdr::ids::EhrId;
    use crate::identity::result::ResultRecord;
    use crate::identity::store::MemoryStore;
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeSet;

    /// A record of a test.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Note(String);

    impl Record for Note {
        const KIND: &'static str = "note";
    }

    /// Another kind with the same content.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Letter(String);

    impl Record for Letter {
        const KIND: &'static str = "letter";
    }

    /// The sender's own number space at `facility`.
    fn sender(facility: &str) -> Issuer<'_> {
        Issuer::Sender {
            application: "ADT",
            facility,
        }
    }

    #[test]
    fn one_number_of_two_issuers_or_two_kinds_is_two_keys() {
        let store = MemoryStore::default();
        let issuers = [
            Issuer::Universal {
                id: "2.999.1",
                kind: "ISO",
            },
            Issuer::Universal {
                id: "2.999.2",
                kind: "ISO",
            },
            Issuer::Namespace {
                id: "ADT",
                facility: "NORTH",
            },
            Issuer::Namespace {
                id: "ADT",
                facility: "SOUTH",
            },
            sender("NORTH"),
        ];
        let digests: BTreeSet<Vec<u8>> = issuers
            .into_iter()
            .flat_map(|issuer| {
                [
                    Key::of::<Note>(&store, issuer, "N-1"),
                    Key::of::<Letter>(&store, issuer, "N-1"),
                ]
            })
            .map(|key| key.digest().to_vec())
            .collect();
        assert_eq!(issuers.len() * 2, digests.len());
    }

    #[test]
    fn each_record_has_a_row_of_its_own() {
        let store = MemoryStore::default();
        let of = |ehr: &str| {
            let ehr = EhrId::new(ehr).expect("an EHR id");
            Key::of_ehr::<Note>(&store, &ehr)
        };
        assert_eq!(of("ehr-1"), of("ehr-1"));
        assert_ne!(of("ehr-1"), of("ehr-2"));
    }

    #[test]
    fn a_digest_is_spelled_with_every_nibble() {
        assert_eq!("000fa0ff", Digest::of(&[0, 0x0f, 0xa0, 0xff]).to_string());
    }

    #[test]
    fn a_claim_names_its_row_again() {
        let store = MemoryStore::default();
        let key = Key::of_name::<ResultRecord>(&store, "one");
        let text = format!("{}/rest", key.claim());
        assert_eq!(Some(key), Key::claimed::<ResultRecord>(&text));
        for other in [
            "placed.result/",
            "placed.result/abc",
            "placed.result/zz",
            "text/ab",
        ] {
            assert_eq!(None, Key::claimed::<ResultRecord>(other), "{other}");
        }
    }

    #[test]
    fn one_number_of_two_kinds_is_two_claims() {
        let store = MemoryStore::default();
        assert_ne!(
            Key::of::<Note>(&store, sender("NORTH"), "N-1").claim(),
            Key::of::<Letter>(&store, sender("NORTH"), "N-1").claim()
        );
    }

    #[test]
    fn the_parts_of_a_key_never_run_into_each_other() {
        let store = MemoryStore::default();
        assert_ne!(
            Key::of::<Note>(&store, sender("NORTH1"), "2"),
            Key::of::<Note>(&store, sender("NORTH"), "12")
        );
    }

    #[tokio::test]
    async fn a_write_at_an_older_revision_changes_nothing() {
        let store = MemoryStore::default();
        let key = Key::of::<Note>(&store, sender("NORTH"), "N-1");
        let (first, second) = (Note(String::from("one")), Note(String::from("two")));
        assert!(write(&store, &key, &first, None).await.expect("writes"));
        assert!(
            !write(&store, &key, &second, None).await.expect("answers"),
            "the number is known already"
        );
        let held = read::<Note>(&store, &key)
            .await
            .expect("reads")
            .expect("a note");
        assert_eq!(first, held.record);
        let after = Some(held.revision);
        assert!(write(&store, &key, &second, after).await.expect("writes"));
        assert!(
            !write(&store, &key, &first, after).await.expect("answers"),
            "another write moved the revision on"
        );
        let held = read::<Note>(&store, &key)
            .await
            .expect("reads")
            .expect("a note");
        assert_eq!(second, held.record);
    }
}
