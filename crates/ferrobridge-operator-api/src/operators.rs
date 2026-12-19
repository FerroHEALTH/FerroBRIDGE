// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `GET /operator/operators` answers: each operator who signed in to
//! the console, with the roles their token carried, the most recent sign-in
//! first.
//!
//! The roles are the authorization server's (the FerroSMART groups), never
//! set on the bridge. No specification governs this document: our own
//! design.

use serde::{Deserialize, Serialize};

/// What `GET /operator/operators` answers with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operators {
    /// The operators, the most recent sign-in first.
    pub operators: Vec<Operator>,
}

/// One operator who signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operator {
    /// The subject of the operator's token.
    pub subject: String,
    /// The name the token carried, when it carried one.
    pub name: Option<String>,
    /// The roles the token carried, as its issuer named them.
    pub roles: Vec<String>,
    /// The last sign-in, RFC 3339 in UTC.
    pub last_sign_in: String,
}

#[cfg(test)]
mod tests {
    use super::{Operator, Operators};

    #[test]
    fn the_list_reads_back_as_written() {
        let list = Operators {
            operators: vec![Operator {
                subject: String::from("operator-1"),
                name: Some(String::from("Sam Example")),
                roles: vec![String::from("bridge-operators")],
                last_sign_in: String::from("2026-12-19T10:00:00Z"),
            }],
        };
        let text = serde_json::to_string(&list).expect("serializes");
        assert_eq!(list, serde_json::from_str(&text).expect("reads back"));
    }
}
