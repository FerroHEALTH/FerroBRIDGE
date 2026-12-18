// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The language a operator reads the console in.

use laravel::http::Request;
use serde::{Deserialize, Serialize};

/// The session key the language is kept under.
pub const KEY: &str = "locale";

/// A language the console has every word of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    /// English.
    #[default]
    En,
    /// Dutch.
    Nl,
}

impl Locale {
    /// The language `tag` names, `None` for one the console does not have.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        match tag {
            "en" => Some(Self::En),
            "nl" => Some(Self::Nl),
            _ => None,
        }
    }

    /// The language the request's session keeps, else English.
    #[must_use]
    pub fn of(request: &Request) -> Self {
        // NOTE: a request with no session (the health route) or no stored choice
        // reads in the default language, which is the answer, not a fault.
        request
            .session()
            .ok()
            .and_then(|session| session.get::<Self>(KEY))
            .unwrap_or_default()
    }
}
