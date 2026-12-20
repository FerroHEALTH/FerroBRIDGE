// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `GET /operator/audit` answers: the operator action record, every
//! change an operator made through the operator API and every console
//! sign-in, newest first.
//!
//! An action names what it acted on by the fields of its audit line, ids
//! and digests alone, and never carries a clinical value or a token. No
//! specification governs this document: our own design.

use serde::{Deserialize, Serialize};

/// What `GET /operator/audit` answers with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The actions of the page, newest first.
    pub actions: Vec<Entry>,
    /// How many actions the filters select over every page.
    pub total: u64,
    /// The actors of the actions in the date range and the action filter,
    /// in name order.
    pub actors: Vec<String>,
    /// The actions taken in the date range by the actor filter, in name
    /// order.
    pub action_names: Vec<String>,
}

/// One operator action in the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The action's number in the record.
    pub id: u64,
    /// The instant it was taken, RFC 3339 in UTC.
    pub at: String,
    /// The subject of the operator's token.
    pub actor: String,
    /// The action, such as `save`, `apply` or `sign-in`.
    pub action: String,
    /// What it acted on, as the `name=value` fields of its audit line.
    pub object: String,
    /// The reason the operator gave, when the action takes one.
    pub reason: Option<String>,
    /// The HTTP status the action was answered with.
    pub status: u16,
}

#[cfg(test)]
mod tests {
    use super::{Entry, Page};

    #[test]
    fn the_page_reads_back_as_written() {
        let page = Page {
            actions: vec![Entry {
                id: 3,
                at: String::from("2026-12-19T10:00:00.000000Z"),
                actor: String::from("operator-1"),
                action: String::from("apply"),
                object: String::from("revision=r-2"),
                reason: Some(String::from("roll the unit fix out")),
                status: 200,
            }],
            total: 7,
            actors: vec![String::from("operator-1")],
            action_names: vec![String::from("apply")],
        };
        let written = serde_json::to_string(&page).expect("the page writes");
        assert_eq!(
            page,
            serde_json::from_str(&written).expect("the page reads")
        );
    }
}
