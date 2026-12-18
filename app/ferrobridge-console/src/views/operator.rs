// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The signed-in operator as every page shows them: a name, never a token
//! or a scope list.

use ferrohealth_session::record::{Credential, Held};
use serde::Serialize;

use crate::bridge::AccessToken;

/// The signed-in operator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operator {
    /// The name the provider gave.
    pub name: Option<String>,
}

impl Operator {
    /// The operator of a live session, `None` for any other.
    #[must_use]
    pub fn of(held: &Held) -> Option<Self> {
        let Held::SignedIn(session) = held else {
            return None;
        };
        Some(Self {
            name: session.operator().map(str::to_owned),
        })
    }
}

/// The access token of a live session; `None` for any other, and for a
/// Basic sign-in, which carries no token for the bridge.
#[must_use]
pub fn token(held: &Held) -> Option<AccessToken> {
    match held {
        Held::SignedIn(session) => match session.credential() {
            Credential::Bearer(token) => Some(AccessToken::new(token.clone())),
            Credential::Basic { .. } => None,
        },
        Held::TokenExpired | Held::Ended | Held::Absent => None,
    }
}
