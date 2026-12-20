// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's props: one page of the bridge's operator action
//! record, the filters it was read with and the values its facets offer.
//!
//! An action names its actor by the subject of their token and its object
//! by ids and digests alone, never a clinical value or a token. No
//! specification governs the shape: our own design.

use ferrobridge_operator_api::audit::Entry;
use serde::Serialize;

use crate::views::failures::Assignee;

/// The page sizes the trail offers.
pub const SIZES: [u32; 3] = [25, 50, 100];

/// A range of days, both ISO days and included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Days {
    /// The first day.
    pub from: String,
    /// The last day.
    pub to: String,
}

/// The filters the page draws back into its controls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Filters {
    /// The days the trail keeps, every day when `None`.
    pub days: Option<Days>,
    /// The actor, by the subject of their token.
    pub actor: Option<String>,
    /// The action.
    pub action: Option<String>,
    /// The page, from 1.
    pub page: u32,
    /// The actions one page holds, one of [`SIZES`].
    pub size: u32,
}

/// One page of the trail as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditPage {
    /// The actions of the page, newest first.
    pub rows: Vec<Entry>,
    /// How many actions the filters select over every page.
    pub total: u64,
    /// The filters.
    pub filters: Filters,
    /// The actors the Actor facet offers, each with the name their token
    /// carried when the bridge keeps it.
    pub actors: Vec<Assignee>,
    /// The actions the Action facet offers.
    pub actions: Vec<String>,
}

/// The actors `subjects` with the names `known` holds for them.
#[must_use]
pub fn actors(subjects: Vec<String>, known: &[Assignee]) -> Vec<Assignee> {
    subjects
        .into_iter()
        .map(|subject| Assignee {
            name: known
                .iter()
                .find(|operator| operator.subject == subject)
                .and_then(|operator| operator.name.clone()),
            subject,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_actor_takes_the_name_the_bridge_keeps_and_an_unknown_one_none() {
        let known = vec![Assignee {
            subject: String::from("operator-1"),
            name: Some(String::from("Sam Example")),
        }];
        let named = actors(
            vec![String::from("operator-1"), String::from("operator-2")],
            &known,
        );
        assert_eq!(Some("Sam Example"), named[0].name.as_deref());
        assert_eq!(None, named[1].name, "{named:?}");
    }
}
