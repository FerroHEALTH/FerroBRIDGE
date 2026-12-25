// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue's props: one page of a tab of the queue with its
//! filters, one failure whole, and the operators a failure is assigned to.
//!
//! A failure names its record by id and says why in its lane's words
//! (`GET /operator/failures`); no clinical value is a prop. The bridge pages
//! and filters the queue itself, so a page holds what it answered.

use ferrobridge_operator_api::etl::RunSummary;
use ferrobridge_operator_api::failures::{Counts, FailureSummary, Lane, State};
use ferrobridge_operator_api::operators::Operators;
use serde::{Deserialize, Serialize};

/// The tab of the queue a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tab {
    /// Needs a mapping change or a decision, waiting to retry or parked.
    Open,
    /// Resolved by a later run of its lane.
    Resolved,
    /// Settled by an operator without a run.
    Dismissed,
}

impl Tab {
    /// The `state` the bridge's listing reads for this tab, narrowed to
    /// `state` on the open tab.
    #[must_use]
    pub const fn state(self, state: Option<State>) -> &'static str {
        match (self, state) {
            (Self::Open, Some(State::NeedsMappingChange)) => "needs-mapping-change",
            (Self::Open, Some(State::WaitingToRetry)) => "waiting-to-retry",
            (Self::Open, Some(State::Parked)) => "parked",
            (Self::Open, Some(State::NeedsDecision)) => "needs-decision",
            (Self::Open, _) => "open",
            (Self::Resolved, _) => "resolved",
            (Self::Dismissed, _) => "dismissed",
        }
    }
}

/// The page sizes the list offers.
pub const SIZES: [u32; 3] = [25, 50, 100];

/// The filters the page draws back into its controls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Filters {
    /// The lane the list keeps, every lane when `None`.
    pub lane: Option<Lane>,
    /// The open state the list keeps, every open state when `None`; only
    /// the open tab filters by state.
    pub state: Option<State>,
    /// The mapping the list keeps, every mapping when `None`.
    pub mapping: Option<String>,
    /// The page, from 1.
    pub page: u32,
    /// The failures one page holds, one of [`SIZES`].
    pub size: u32,
}

impl Filters {
    /// The query of the bridge's listing for this page of `tab`, but for
    /// the lane, which the handler passes on as the address spelled it.
    #[must_use]
    pub fn query(&self, tab: Tab) -> Vec<(&'static str, String)> {
        let mut query = vec![
            ("state", String::from(tab.state(self.state))),
            (
                "offset",
                self.page
                    .saturating_sub(1)
                    .saturating_mul(self.size)
                    .to_string(),
            ),
            ("limit", self.size.to_string()),
        ];
        if let Some(mapping) = &self.mapping {
            query.push(("mapping", mapping.clone()));
        }
        query
    }
}

/// An operator a failure may be assigned to: the subject the bridge keeps
/// and the name their token carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Assignee {
    /// The subject of the operator's token.
    pub subject: String,
    /// The name their token carried, when it carried one.
    pub name: Option<String>,
}

/// The operators of `operators`, as the assignment names them; none for a
/// bridge that keeps no list of operators.
#[must_use]
pub fn assignees(operators: Option<Operators>) -> Vec<Assignee> {
    operators
        .map_or_else(Vec::new, |operators| operators.operators)
        .into_iter()
        .map(|operator| Assignee {
            subject: operator.subject,
            name: operator.name,
        })
        .collect()
}

/// What a tab of the failures list draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailuresPage {
    /// The tab.
    pub tab: Tab,
    /// The failures of the page, newest seen first.
    pub rows: Vec<FailureSummary>,
    /// The failures the filters select over every page.
    pub total: u64,
    /// How many failures each tab holds.
    pub counts: Counts,
    /// The filters.
    pub filters: Filters,
    /// The mappings that hold a failure in the states and lane of the tab,
    /// which the Mapping facet offers.
    pub mappings: Vec<String>,
    /// The operators a selection may be assigned to.
    pub assignees: Vec<Assignee>,
    /// The newest ETL run, which the page names when no failure is open; `None`
    /// for a bridge that holds none.
    pub last_run: Option<RunSummary>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_tab_narrows_to_one_state_and_the_others_read_their_own() {
        assert_eq!("open", Tab::Open.state(None));
        assert_eq!("parked", Tab::Open.state(Some(State::Parked)));
        assert_eq!(
            "resolved",
            Tab::Resolved.state(Some(State::Parked)),
            "only the open tab filters by state"
        );
        assert_eq!("dismissed", Tab::Dismissed.state(None));
    }

    #[test]
    fn a_page_reads_its_window_and_leaves_the_lane_to_the_handler() {
        let filters = Filters {
            lane: Some(Lane::ChangeFeed),
            state: None,
            mapping: None,
            page: 3,
            size: 25,
        };
        assert_eq!(
            vec![
                ("state", String::from("open")),
                ("offset", String::from("50")),
                ("limit", String::from("25")),
            ],
            filters.query(Tab::Open)
        );
    }

    #[test]
    fn a_page_of_one_mapping_names_it_to_the_bridge() {
        let filters = Filters {
            lane: None,
            state: None,
            mapping: Some(String::from("body_temperature")),
            page: 1,
            size: 25,
        };
        assert_eq!(
            Some(&("mapping", String::from("body_temperature"))),
            filters.query(Tab::Open).last()
        );
    }
}
