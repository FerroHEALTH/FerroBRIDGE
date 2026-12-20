// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's handlers, one module per resource.

pub mod audit;
pub mod auth;
pub mod change_feed;
pub mod connections;
pub mod errors;
pub mod failures;
pub mod fhir;
pub mod help;
pub mod hl7v2;

pub mod mappings;
pub mod omop;
pub mod overview;
pub mod preferences;
pub mod runs;
pub mod settings;
pub mod templates;
pub mod test_hl7v2;
pub mod test_pages;
pub mod versions;

use serde::de::{DeserializeOwned, IntoDeserializer as _};

use crate::bridge::BridgeError;

/// The error a handler answers for a refused or failed call to the bridge:
/// the bridge's own 4xx, or `503`, rendered as the `Error` page. The
/// refusal's body never reaches the browser or a log line.
pub fn refused(error: &BridgeError) -> laravel::Error {
    tracing::warn!(status = %error.status(), kind = error_kind(error), "a call to the bridge failed");
    laravel::abort(error.status())
}

fn error_kind(error: &BridgeError) -> &'static str {
    match error {
        BridgeError::Refused { .. } => "refused",
        BridgeError::Unreachable { timeout: true, .. } => "timeout",
        BridgeError::Unreachable { .. } => "unreachable",
        BridgeError::Decode(_)
        | BridgeError::Metadata(_)
        | BridgeError::Statement(_)
        | BridgeError::NotAnObject => "decode",
    }
}

/// The filter value `word` of an address, read as the operator API spells
/// it; no value, or an empty one, filters nothing.
///
/// # Errors
/// Fails with `422` for a word the filter does not know.
pub fn filter_word<T: DeserializeOwned>(word: Option<&str>) -> laravel::Result<Option<T>> {
    match word.filter(|word| !word.is_empty()) {
        None => Ok(None),
        Some(word) => T::deserialize(word.into_deserializer())
            .map(Some)
            .map_err(|_unknown: serde::de::value::Error| laravel::abort(422)),
    }
}

/// The empty body a call that starts something on the bridge posts.
#[derive(Debug, serde::Serialize)]
pub struct Empty {}
