// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statements over the patient numbers: each number once, sealed under a
//! `[state.numbers]` key, and the compositions that came in under it.
//!
//! No specification governs the storage: our own design.

use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::{ExposeSecret as _, SecretString};
use sqlx::postgres::PgPool;
use sqlx::{PgConnection, Row as _};

use crate::identity::PersonId;
use crate::identity::came::CameUnder;
use crate::identity::record::CompositionBinding;
use crate::identity::store::{NumbersOf, StoreError};
use crate::store::seal::{KeyId, SealError, SealKeys};

use super::PERSON;
use super::rows::checked;

/// The digest purpose of a patient number.
const NUMBER: &str = "patient_number.number";

/// One patient number as its row holds it.
#[derive(Debug)]
pub(super) struct Sealed {
    /// The assigning authority.
    pub(super) system: String,
    /// The digest of the number in that system.
    pub(super) hmac: Vec<u8>,
    /// The key the number is sealed under.
    pub(super) key_id: KeyId,
    /// The number as the cipher left it.
    pub(super) ciphertext: Vec<u8>,
    /// The digest of each pseudonym that was one patient with the one who had the number, `None`
    /// when no merge was told.
    pub(super) joined: Option<Vec<Vec<u8>>>,
}

/// Returns the associated data the number of `system` and `hmac` is sealed
/// with, so a sealed number opens in its own row alone.
fn context(system: &str, hmac: &[u8]) -> Vec<u8> {
    [b"patient_number\x1f", system.as_bytes(), b"\x1f", hmac].concat()
}

/// Returns the digest of `number` under the lookup key of `keys`, its system
/// framed by its length.
pub(super) fn digest(keys: &SealKeys, number: &SourceIdentifier) -> Vec<u8> {
    let system = number.system();
    keys.lookup().digest(
        NUMBER,
        &format!(
            "{}:{system}{}",
            system.len(),
            number.value().expose_secret()
        ),
    )
}

impl Sealed {
    /// Seals the number of `came` under the current key of `keys`.
    ///
    /// # Errors
    /// Returns [`StoreError::Seal`] when the cipher fails.
    pub(super) fn new(keys: &SealKeys, came: &CameUnder) -> Result<Self, StoreError> {
        let number = came.number();
        let hmac = digest(keys, number);
        let (key_id, ciphertext) = keys
            .seal(
                &context(number.system(), &hmac),
                number.value().expose_secret().as_bytes(),
            )
            .map_err(|source| StoreError::Seal { source })?;
        Ok(Self {
            system: number.system().to_owned(),
            hmac,
            key_id,
            ciphertext,
            joined: (!came.joined().is_empty()).then(|| {
                let digest = |one: &PersonId| keys.lookup().digest(PERSON, one.id());
                came.joined().iter().map(digest).collect()
            }),
        })
    }
}

/// Records that the composition `binding` names came in under `number`.
///
/// A number that stands is locked by the update that changes nothing, so a
/// concurrent [`forget`] cannot take it from under the new row.
pub(super) async fn record(
    connection: &mut PgConnection,
    binding: &CompositionBinding,
    number: &Sealed,
) -> Result<(), StoreError> {
    sqlx::query(
        "WITH number AS (INSERT INTO patient_number (system, number_hmac, key_id, number_sealed) \
           VALUES ($1, $2, $3, $4) ON CONFLICT (system, number_hmac) \
           DO UPDATE SET key_id = patient_number.key_id) \
         INSERT INTO composition_number (versioned_object_uid, system, number_hmac, ehr_id, \
           joined) VALUES ($5, $1, $2, $6, $7) ON CONFLICT DO NOTHING",
    )
    .bind(&number.system)
    .bind(&number.hmac)
    .bind(number.key_id.as_str())
    .bind(&number.ciphertext)
    .bind(&binding.versioned_object_uid)
    .bind(&binding.ehr_id)
    .bind(&number.joined)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Returns the numbers the composition `container` came in under, opened with
/// `keys`.
pub(super) async fn of(
    pool: &PgPool,
    keys: &SealKeys,
    container: &str,
) -> Result<Vec<SourceIdentifier>, StoreError> {
    let rows = sqlx::query(
        "SELECT n.system, n.number_hmac, n.key_id, n.number_sealed FROM composition_number c \
         JOIN patient_number n USING (system, number_hmac) WHERE c.versioned_object_uid = $1 \
         ORDER BY n.system COLLATE \"C\", n.number_hmac",
    )
    .bind(container)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| opened(keys, container, row))
        .collect()
}

/// Returns the number `row` holds in its `system`, `number_hmac`, `key_id` and
/// `number_sealed` columns, opened with `keys`, read for `container`.
pub(super) fn opened(
    keys: &SealKeys,
    container: &str,
    row: &sqlx::postgres::PgRow,
) -> Result<SourceIdentifier, StoreError> {
    let system: String = row.try_get("system")?;
    let hmac: Vec<u8> = row.try_get("number_hmac")?;
    let key_id: String = row.try_get("key_id")?;
    let sealed: Vec<u8> = row.try_get("number_sealed")?;
    let key_id = checked(container, "sealing key id", key_id, KeyId::new)?;
    let number = keys
        .open(&key_id, &context(&system, &hmac), &sealed)
        .and_then(|plain| String::from_utf8(plain).map_err(|_bytes| SealError::Cipher))
        .map_err(|source| StoreError::Seal { source })?;
    SourceIdentifier::new(system.as_str(), SecretString::from(number)).map_err(|source| {
        StoreError::Identifier {
            key: container.to_owned(),
            kind: "patient number",
            value: system,
            source: Box::new(source),
        }
    })
}

/// Forgets the numbers of what `of` names, and each number no composition
/// names any more.
///
/// The numbers are locked before they are looked at a second time. A commit that
/// records one of them locks it too, so it either keeps the number or adds it anew.
pub(super) async fn forget(
    pool: &PgPool,
    keys: &SealKeys,
    of: NumbersOf<'_>,
) -> Result<(), StoreError> {
    let mut transaction = pool.begin().await?;
    let rows =
        match of {
            NumbersOf::Composition(container) => {
                sqlx::query(
                    "DELETE FROM composition_number WHERE versioned_object_uid = $1 \
                 RETURNING system, number_hmac",
                )
                .bind(container)
                .fetch_all(&mut *transaction)
                .await?
            }
            NumbersOf::Ehr(ehr) => sqlx::query(
                "DELETE FROM composition_number WHERE ehr_id = $1 RETURNING system, number_hmac",
            )
            .bind(ehr)
            .fetch_all(&mut *transaction)
            .await?,
            NumbersOf::Number(number) => {
                sqlx::query(
                    "DELETE FROM composition_number WHERE system = $1 AND number_hmac = $2 \
                 RETURNING system, number_hmac",
                )
                .bind(number.system())
                .bind(digest(keys, number))
                .fetch_all(&mut *transaction)
                .await?
            }
        };
    let mut systems: Vec<String> = Vec::with_capacity(rows.len());
    let mut hmacs: Vec<Vec<u8>> = Vec::with_capacity(rows.len());
    for row in &rows {
        systems.push(row.try_get("system")?);
        hmacs.push(row.try_get("number_hmac")?);
    }
    if !rows.is_empty() {
        sqlx::query(
            "SELECT 1 FROM patient_number n JOIN (SELECT DISTINCT * FROM \
               UNNEST($1::text[], $2::bytea[]) AS u(system, number_hmac)) AS gone \
             USING (system, number_hmac) ORDER BY n.system, n.number_hmac FOR UPDATE OF n",
        )
        .bind(&systems)
        .bind(&hmacs)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "DELETE FROM patient_number n USING UNNEST($1::text[], $2::bytea[]) \
               AS gone(system, number_hmac) \
             WHERE n.system = gone.system AND n.number_hmac = gone.number_hmac \
               AND NOT EXISTS (SELECT 1 FROM composition_number c \
                 WHERE c.system = n.system AND c.number_hmac = n.number_hmac)",
        )
        .bind(&systems)
        .bind(&hmacs)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ihe_iti::pixm::identifier::SourceIdentifier;

    use super::{Sealed, context, digest};
    use crate::store::seal::{KeyId, LookupKey, SealKeys, SealingKey};

    /// The base64 of 32 bytes of `A`, made for the tests.
    const KEY: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

    fn keys() -> SealKeys {
        let key = SealingKey::from_base64(KEY).expect("a 32-byte key");
        SealKeys::new(
            (KeyId::new("n").expect("an id"), key.clone()),
            Vec::new(),
            LookupKey::new(&key),
        )
    }

    fn number(system: &str, value: &str) -> SourceIdentifier {
        SourceIdentifier::new(system, value.into()).expect("a number")
    }

    #[test]
    fn a_sealed_number_opens_in_its_own_row_and_never_renders() {
        let keys = keys();
        let sealed =
            Sealed::new(&keys, &number("urn:oid:2.999.1", "DEMO-0001").into()).expect("sealed");
        assert!(!sealed.ciphertext.windows(4).any(|window| window == b"DEMO"));
        assert!(!format!("{sealed:?}").contains("DEMO"));
        assert_eq!(
            b"DEMO-0001".to_vec(),
            keys.open(
                &sealed.key_id,
                &context(&sealed.system, &sealed.hmac),
                &sealed.ciphertext
            )
            .expect("opened")
        );
        assert!(
            keys.open(
                &sealed.key_id,
                &context("urn:oid:2.999.2", &sealed.hmac),
                &sealed.ciphertext
            )
            .is_err()
        );
    }

    #[test]
    fn one_value_in_two_systems_has_two_digests() {
        let keys = keys();
        assert_eq!(
            digest(&keys, &number("urn:oid:2.999.1", "1")),
            digest(&keys, &number("urn:oid:2.999.1", "1"))
        );
        assert_ne!(
            digest(&keys, &number("urn:oid:2.999.1", "1")),
            digest(&keys, &number("urn:oid:2.999.11", "1"))
        );
        assert_ne!(
            digest(&keys, &number("urn:oid:2.999.1", "11")),
            digest(&keys, &number("urn:oid:2.999.11", "1"))
        );
    }
}
