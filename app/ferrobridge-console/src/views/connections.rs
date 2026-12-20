// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The props of the connections and the two targets: each connection with
//! today's calls, and the keys of the running configuration a page shows
//! beside a connection or a target.
//!
//! A connection carries its address with no userinfo, query or secret, and
//! a configuration key carries a secret by reference alone
//! (`GET /operator/configuration`), so no prop holds a credential.

use ferrobridge_operator_api::configuration::{Configuration, Entry};
use ferrobridge_operator_api::connections::{Connection, ConnectionDetail};
use serde::Serialize;

/// One connection as the list draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionRow {
    /// The connection with its last check.
    #[serde(flatten)]
    pub connection: Connection,
    /// Today's calls to it, every operation together; `None` for a
    /// connection whose calls the bridge does not count.
    pub today: Option<u64>,
}

impl From<ConnectionDetail> for ConnectionRow {
    fn from(detail: ConnectionDetail) -> Self {
        let detail = without_details(detail);
        let today =
            (!detail.calls.is_empty()).then(|| detail.calls.iter().map(|calls| calls.calls).sum());
        Self {
            connection: detail.connection,
            today,
        }
    }
}

/// The keys of the running configuration a page shows, with where each
/// value came from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Facts {
    /// The configuration file the bridge read, when it read one.
    pub file: Option<String>,
    /// Every key under one of the page's prefixes, in key order.
    pub entries: Vec<Entry>,
}

impl Facts {
    /// The keys of `configuration` under the dotted `sections`, such as
    /// `cdr` for every `cdr.` key.
    #[must_use]
    pub fn of(configuration: Configuration, sections: &[&str]) -> Self {
        let entries = configuration
            .entries
            .into_iter()
            .filter(|entry| {
                sections.iter().any(|section| {
                    entry
                        .key
                        .strip_prefix(section)
                        .is_some_and(|rest| rest.starts_with('.'))
                })
            })
            .collect();
        Self {
            file: configuration.file,
            entries,
        }
    }
}

/// `detail` with no check carrying its indicator's reason: an indicator's
/// detail never reaches a page.
#[must_use]
pub fn without_details(mut detail: ConnectionDetail) -> ConnectionDetail {
    for check in detail
        .checks
        .iter_mut()
        .chain(detail.connection.checked.iter_mut())
    {
        check.detail = None;
    }
    detail
}

/// Whether `id` can name a connection: the bridge names each by its
/// readiness indicator, in lowercase letters, digits and hyphens.
#[must_use]
pub fn is_connection_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::configuration::{Source, Value};
    use ferrobridge_operator_api::connections::{Direction, Kind, OperationCalls};

    use super::*;

    fn entry(key: &str) -> Entry {
        Entry {
            key: key.to_owned(),
            value: Value::Integer(1),
            source: Source::File,
        }
    }

    #[test]
    fn the_facts_keep_the_keys_under_a_section_and_no_key_that_only_starts_alike() {
        let configuration = Configuration {
            file: Some(String::from("/etc/ferrobridge/ferrobridge.toml")),
            read_at: String::from("2026-12-19T10:00:00Z"),
            entries: vec![
                entry("cdm.schema"),
                entry("cdr.endpoint.url"),
                entry("cdr_extra.key"),
                entry("terminology.endpoint.url"),
            ],
        };
        let facts = Facts::of(configuration, &["cdr"]);
        assert_eq!(
            vec!["cdr.endpoint.url"],
            facts
                .entries
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_row_counts_today_only_for_a_connection_whose_calls_are_counted() {
        let connection = Connection {
            id: String::from("cdr"),
            kind: Kind::Cdr,
            address: None,
            direction: Direction::ReadWrite,
            lanes: Vec::new(),
            section: String::from("cdr"),
            checked: None,
        };
        let calls = |calls| OperationCalls {
            operation: String::from("POST /query/aql"),
            calls,
            p95_ms: 10,
            refused: 0,
            lanes: Vec::new(),
        };
        let counted = ConnectionRow::from(ConnectionDetail {
            connection: connection.clone(),
            checks: Vec::new(),
            calls: vec![calls(3), calls(4)],
        });
        assert_eq!(Some(7), counted.today);
        let uncounted = ConnectionRow::from(ConnectionDetail {
            connection,
            checks: Vec::new(),
            calls: Vec::new(),
        });
        assert_eq!(None, uncounted.today);
    }

    #[test]
    fn a_connection_id_is_an_indicator_name() {
        assert!(is_connection_id("hl7v2-listener"));
        assert!(!is_connection_id(""));
        assert!(!is_connection_id("../health"));
        assert!(!is_connection_id("CDR"));
    }
}
