// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The state store over a PostgreSQL 19 container: the migrations and the
//! mapping set's baseline at start, the lane lease with its fencing
//! generation, and the `LISTEN` session.
//! The cases run only when `FERROBRIDGE_E2E=1` admits the harness.

mod baseline;
mod erased;
mod forget;
mod identity;
mod lease;
mod listen;
mod migrate;
mod owned;
mod session;
mod shl;

use std::time::Duration;

use ferrobridge_server::store::seal::{KeyId, LookupKey, SealKeys, SealingKey};
use ferrobridge_server::store::{Settings, Store};

/// The settings of a store on the database `url` reaches.
fn settings(url: &str) -> Result<Settings, Box<dyn std::error::Error>> {
    Ok(Settings {
        connection: omop_cdm::connection::CdmConnection::new(url, None)?,
        max_connections: 4,
        acquire_timeout: Duration::from_secs(5),
        identity_copy_entries: 0,
        seal: None,
        numbers: None,
    })
}

/// A store on `url`, migrated.
pub(crate) async fn open(url: &str) -> Result<Store, Box<dyn std::error::Error>> {
    Ok(Store::open(&settings(url)?).await?)
}

/// A migrated store over a PostgreSQL started for the caller, kept alive
/// beside it; `None` unless `FERROBRIDGE_E2E=1` admits the harness.
pub(crate) async fn store()
-> Result<Option<(ferrobridge_testkit::containers::Postgres, Store)>, Box<dyn std::error::Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(None);
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = open(postgres.url()).await?;
    Ok(Some((postgres, store)))
}

/// The base64 of 32 bytes of `A`, made for the tests.
const KEY_A: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

/// The base64 of 32 bytes of `B`, made for the tests.
pub(crate) const KEY_B: &str = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";

/// Sealing keys with `lookup` as the lookup key's base64.
fn sealed(lookup: &str) -> Result<SealKeys, Box<dyn std::error::Error>> {
    Ok(SealKeys::new(
        (KeyId::new("test")?, SealingKey::from_base64(KEY_A)?),
        Vec::new(),
        LookupKey::new(&SealingKey::from_base64(lookup)?),
    ))
}

/// The keys patient numbers are sealed under, digesting under `lookup`.
fn numbered(lookup: &str) -> Result<SealKeys, Box<dyn std::error::Error>> {
    Ok(SealKeys::new(
        (KeyId::new("numbers")?, SealingKey::from_base64(KEY_B)?),
        Vec::new(),
        LookupKey::new(&SealingKey::from_base64(lookup)?),
    ))
}

/// A store on `url` with sealing keys whose lookup key is `lookup`, migrated.
pub(crate) async fn open_sealed(
    url: &str,
    lookup: &str,
) -> Result<Store, Box<dyn std::error::Error>> {
    let mut settings = settings(url)?;
    settings.seal = Some(sealed(lookup)?);
    settings.numbers = Some(numbered(lookup)?);
    Ok(Store::open(&settings).await?)
}

/// As [`open_sealed`], the patient numbers sealed under a newer key with the older
/// one behind it.
async fn open_rotated(url: &str, lookup: &str) -> Result<Store, Box<dyn std::error::Error>> {
    let mut settings = settings(url)?;
    settings.seal = Some(sealed(lookup)?);
    settings.numbers = Some(SealKeys::new(
        (KeyId::new("newer")?, SealingKey::from_base64(KEY_A)?),
        vec![(KeyId::new("numbers")?, SealingKey::from_base64(KEY_B)?)],
        LookupKey::new(&SealingKey::from_base64(lookup)?),
    ));
    Ok(Store::open(&settings).await?)
}

/// As [`open_sealed`], with no keys for the patient numbers.
async fn open_unnumbered(url: &str, lookup: &str) -> Result<Store, Box<dyn std::error::Error>> {
    let mut settings = settings(url)?;
    settings.seal = Some(sealed(lookup)?);
    Ok(Store::open(&settings).await?)
}

/// A migrated store with sealing keys over a PostgreSQL started for the
/// caller, kept alive beside it; `None` unless `FERROBRIDGE_E2E=1` admits the
/// harness.
pub(crate) async fn sealed_store()
-> Result<Option<(ferrobridge_testkit::containers::Postgres, Store)>, Box<dyn std::error::Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(None);
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = open_sealed(postgres.url(), KEY_B).await?;
    Ok(Some((postgres, store)))
}

/// Keeps an allergy whose allergen `bb` came in words from the sender `aa`, in the
/// composition `uid` of the record `ehr`, as release 0.0.47 kept it. It is served as
/// `allergy-<uid>`.
async fn in_words(store: &Store, (uid, ehr): (&str, &str)) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH bound AS ( \
           INSERT INTO composition_binding (resource_type, internal_id, binding) \
           VALUES ('AllergyIntolerance', 'allergy-' || $1::text, \
             jsonb_build_object('versioned_object_uid', $1::text, 'ehr_id', $2::text))) \
         INSERT INTO placed (kind, number_hmac, revision, state) \
         VALUES ('allergies', sha256(convert_to($1, 'UTF8')), 1, jsonb_build_object('allergies', \
           jsonb_build_array(jsonb_build_object('resource', 'allergy-' || $1::text, \
             'version', $1::text || '::cdr::1', 'sender', 'aa', 'number', NULL, 'allergen', 'bb', \
             'content', 'cc', 'shared', '[null, null, null, null]'::jsonb, 'at', NULL, \
             'listed', true, 'by_change', false))))",
    )
    .bind(uid)
    .bind(ehr)
    .execute(store.pool())
    .await?;
    Ok(())
}
