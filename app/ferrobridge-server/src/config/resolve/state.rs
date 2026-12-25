// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The resolution of `[state]` into the settings of the state store.

use secrecy::ExposeSecret as _;

use crate::config::Config;
use crate::config::credentials::{ConnectionKeys, secret};
use crate::config::error::Error;
use crate::config::section::state::{SealKey, State, StateNumbers, StateSeal};
use crate::store::Settings;
use crate::store::seal::{KeyId, LookupKey, SealKeys, SealingKey};

/// Returns the store `state` describes, its URL, CA and sealing keys read,
/// with the transport the shared rule judged it.
fn settings(state: &State) -> Result<(Settings, ferrohealth_config::libpq::Transport), Error> {
    let url = secret("state.url", state.url.as_ref(), state.url_file.as_deref())?.ok_or(
        Error::Missing {
            key: String::from("state.url"),
        },
    )?;
    let keys = ConnectionKeys {
        section: "state",
        url_file: state.url_file.is_some(),
        min_version: state.tls_min_version,
        unverified_transport: state.unverified_transport,
    };
    let session = omop_cdm::connection::session::Session {
        statement_timeout: state.statement_timeout.get(),
        lock_timeout: state.lock_timeout.get(),
        idle_in_transaction_session_timeout: state.idle_in_transaction_session_timeout.get(),
        statement_cache_capacity: state.statement_cache_capacity,
        max_lifetime: state.max_lifetime.get(),
        idle_timeout: state.idle_timeout.get(),
    };
    let connection = keys.connection(url.expose_secret(), session, |key, source| {
        Error::StateConnection { key, source }
    })?;
    let transport = keys.transport(url.expose_secret())?;
    if state.max_connections == 0 {
        return Err(Error::Bound {
            key: String::from("state.max_connections"),
            value: 0,
            reason: "the pool holds at least one connection",
        });
    }
    if state.acquire_timeout.is_zero() {
        return Err(Error::Bound {
            key: String::from("state.acquire_timeout"),
            value: 0,
            reason: "a request waits longer than no time for a connection",
        });
    }
    let seal = state.seal.as_ref().map(resolve_seal).transpose()?;
    let numbers = state
        .numbers
        .as_ref()
        .map(|numbers| resolve_numbers(numbers, seal.as_ref()))
        .transpose()?;
    let settings = Settings {
        connection,
        max_connections: state.max_connections,
        acquire_timeout: state.acquire_timeout.get(),
        identity_copy_entries: state.identity_copy_entries,
        seal,
        numbers,
    };
    Ok((settings, transport))
}

/// One sealing key with its id.
type Named = (KeyId, SealingKey);

/// Returns the keys `entries` of the list `list` holds: the first, which
/// seals, and the ones after it, which only open.
fn resolve_keys(list: &str, entries: &[SealKey]) -> Result<(Named, Vec<Named>), Error> {
    let mut keys: Vec<Named> = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = KeyId::new(&entry.id).map_err(|source| Error::SealKey {
            key: format!("{list}.id"),
            source,
        })?;
        if keys.iter().any(|(seen, _)| *seen == id) {
            return Err(Error::Duplicate {
                key: format!("{list}.id"),
                value: entry.id.clone(),
            });
        }
        let text = secret(
            &format!("{list}.key"),
            entry.key.as_ref(),
            entry.key_file.as_deref(),
        )?
        .ok_or(Error::Missing {
            key: format!("{list}.key"),
        })?;
        let key =
            SealingKey::from_base64(text.expose_secret()).map_err(|source| Error::SealKey {
                key: format!("{list}.key"),
                source,
            })?;
        keys.push((id, key));
    }
    let mut keys = keys.into_iter();
    let current = keys.next().ok_or(Error::Missing {
        key: String::from(list),
    })?;
    Ok((current, keys.collect()))
}

/// Returns the keys `numbers` lists, which digest under the lookup key of
/// `seal`.
fn resolve_numbers(numbers: &StateNumbers, seal: Option<&SealKeys>) -> Result<SealKeys, Error> {
    let seal = seal.ok_or(Error::Missing {
        key: String::from("state.seal"),
    })?;
    let (current, previous) = resolve_keys("state.numbers.keys", &numbers.keys)?;
    Ok(SealKeys::new(current, previous, seal.lookup().clone()))
}

/// Returns the sealing keys `seal` lists, the first sealing.
fn resolve_seal(seal: &StateSeal) -> Result<SealKeys, Error> {
    let (current, previous) = resolve_keys("state.seal.keys", &seal.keys)?;
    let lookup = secret(
        "state.seal.lookup_key",
        seal.lookup_key.as_ref(),
        seal.lookup_key_file.as_deref(),
    )?
    .ok_or(Error::Missing {
        key: String::from("state.seal.lookup_key"),
    })?;
    let lookup =
        SealingKey::from_base64(lookup.expose_secret()).map_err(|source| Error::SealKey {
            key: String::from("state.seal.lookup_key"),
            source,
        })?;
    Ok(SealKeys::new(current, previous, LookupKey::new(&lookup)))
}

/// Returns the state store of `[state]`, when it is present, boxed so the
/// settings stay small enough to move through a job's future, with the
/// transport the shared rule judged it.
///
/// # Errors
///
/// Returns the [`Error`] of the section's first fault.
pub(in crate::config) fn resolve(
    config: &Config,
) -> Result<Option<(Box<Settings>, ferrohealth_config::libpq::Transport)>, Error> {
    config
        .state
        .as_ref()
        .map(|state| settings(state).map(|(settings, transport)| (Box::new(settings), transport)))
        .transpose()
}
