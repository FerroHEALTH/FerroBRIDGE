// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview's props: the bridge's own overview document, the lanes
//! this deployment runs, its open failures and its newest OMOP ETL runs.
//!
//! The overview document carries counts, states, names and instants and no
//! clinical value (`GET /operator/overview`); the lanes are each lane's
//! name, switch, listener and page, and the change feed's counts.

use ferrobridge_operator_api::health::Info;
use ferrobridge_operator_api::overview::ChangeFeed;
use serde::Serialize;

/// One lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lane {
    /// The lane's name: `facade`, `etl`, `hl7v2` or `change-feed`.
    pub name: String,
    /// Whether the bridge runs it.
    pub enabled: bool,
    /// The address a face with a listener of its own binds.
    pub listen: Option<String>,
    /// Whether that listener accepts connections now.
    pub up: Option<bool>,
    /// The console page of the lane.
    pub href: &'static str,
    /// The change feed's consumers, on the change feed's lane of a bridge
    /// that runs one.
    pub change_feed: Option<ChangeFeed>,
}

/// The lanes the overview lists, each banner lane by the name `info` gives
/// it, and the page each links to.
const LANES: [(&str, &str); 3] = [
    ("facade", "/connections/fhir"),
    ("etl", "/connections/omop"),
    ("hl7v2", "/connections/hl7v2"),
];

/// The FHIR facade, the OMOP ETL and the HL7 v2 listener as `info` names
/// them, a lane it does not name as off, then the change feed of
/// `change_feed`.
#[must_use]
pub fn lanes(info: &Info, change_feed: Option<ChangeFeed>) -> Vec<Lane> {
    let mut lanes: Vec<Lane> = LANES
        .into_iter()
        .map(|(name, href)| {
            let named = info.lanes.iter().find(|lane| lane.name == name);
            Lane {
                name: name.to_owned(),
                enabled: named.is_some_and(|lane| lane.enabled),
                listen: named.and_then(|lane| lane.listen.clone()),
                up: named.and_then(|lane| lane.up),
                href,
                change_feed: None,
            }
        })
        .collect();
    lanes.push(Lane {
        name: String::from("change-feed"),
        enabled: change_feed.is_some_and(|feed| feed.consumers > 0),
        listen: None,
        up: None,
        href: "/connections/change-feed",
        change_feed,
    });
    lanes
}

/// The failures the bridge's queue holds open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenFailures {
    /// How many are open.
    pub open: u64,
    /// When the newest open failure was last seen, RFC 3339 UTC; `None`
    /// when none is open.
    pub newest: Option<String>,
}

/// The runs the overview's table shows.
pub const RECENT: usize = 5;

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::health::{Build, Info};

    use super::lanes;

    fn info(named: Vec<ferrobridge_operator_api::health::Lane>) -> Info {
        Info {
            product: String::from("ferrobridge"),
            version: String::from("0.0.40"),
            build: Build {
                commit: String::from("unknown"),
                commit_short: String::from("unknown"),
                built_at: String::from("2026-12-18T09:00:00Z"),
                rustc: String::from("rustc"),
            },
            pins: Vec::new(),
            lanes: named,
        }
    }

    #[test]
    fn a_bridge_without_a_change_feed_lists_the_four_lanes_with_the_unnamed_ones_off() {
        let facade = ferrobridge_operator_api::health::Lane {
            name: String::from("facade"),
            enabled: true,
            listen: None,
            up: None,
            plain: None,
            sources_without_domains: Vec::new(),
        };
        let listed = lanes(&info(vec![facade]), None);
        let names: Vec<(&str, bool)> = listed
            .iter()
            .map(|lane| (lane.name.as_str(), lane.enabled))
            .collect();
        assert_eq!(
            vec![
                ("facade", true),
                ("etl", false),
                ("hl7v2", false),
                ("change-feed", false),
            ],
            names
        );
        assert_eq!(None, listed.last().and_then(|lane| lane.change_feed));
    }
}
