// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lifecycle state of the version each row of a checked query comes from,
//! and the query of the versions a load names itself.
//!
//! The runner adds the state as the last column of a configured query, so no
//! configuration has to select it and none can leave it out. A row of a draft
//! is replaced by the same query over the finished version below it
//! ([`crate::cdr::drafts`]). No specification governs either: our own design.

use openehr_query::ast::{
    ClassExprOperand, ColumnExpr, ContainsExpr, IdentifiedPath, ObjectPath, PathPart, SelectExpr,
    SelectQuery, VersionPredicate,
};
use openehr_query::parser;

use crate::aql::scope::Narrowed;
use crate::aql::{AqlError, CheckedQuery};
use crate::cdr::drafts::STATE_PATH;

/// The alias of the column the runner adds.
pub const STATE_COLUMN: &str = "ferrobridge_lifecycle_state";

/// The name a query over named versions is refused under.
const QUERY: &str = "query of the finished versions below the drafts";

/// Adds the lifecycle state of the version `variable` names to the columns of
/// `parsed`.
pub(super) fn select_state(parsed: &mut SelectQuery, variable: &str) {
    parsed.select.columns.push(SelectExpr {
        column: ColumnExpr::Path(below(variable, &STATE_PATH)),
        alias: Some(STATE_COLUMN.to_owned()),
    });
}

/// Returns the path that steps from `variable` through `attributes`.
fn below(variable: &str, attributes: &[&str]) -> IdentifiedPath {
    let parts = attributes
        .iter()
        .map(|name| PathPart {
            name: (*name).to_owned(),
            predicate: None,
        })
        .collect();
    IdentifiedPath::new(variable.to_owned(), None, Some(ObjectPath { parts }))
}

impl CheckedQuery {
    /// Returns this query over the versions `uids` alone, whether or not each
    /// is the latest, with the parameters that bind them.
    ///
    /// # Errors
    ///
    /// Returns [`AqlError::Parse`] when the text no longer parses, and
    /// [`AqlError::Unkeyed`] when it orders by no version.
    pub fn over_versions(&self, uids: &[&str]) -> Result<Narrowed, AqlError> {
        let mut parsed = parser::parse_str(self.text()).map_err(|source| AqlError::Parse {
            query: QUERY,
            source,
        })?;
        let uid = parsed
            .order_by
            .last()
            .map(|last| last.path.clone())
            .ok_or(AqlError::Unkeyed { query: QUERY })?;
        every_version(&mut parsed.from, &uid.root);
        self.within(QUERY, parsed, uid, ("version", uids))
    }
}

/// Reads every version, and not the latest alone, where `expr` binds
/// `variable`.
fn every_version(expr: &mut ContainsExpr, variable: &str) {
    match expr {
        ContainsExpr::Contained { operand, contains } => {
            if let ClassExprOperand::Version {
                variable: Some(own),
                predicate,
            } = operand
                && own == variable
            {
                *predicate = Some(VersionPredicate::All);
            }
            if let Some(constraint) = contains {
                every_version(&mut constraint.expr, variable);
            }
        }
        ContainsExpr::And(left, right) | ContainsExpr::Or(left, right) => {
            every_version(left, variable);
            every_version(right, variable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::STATE_COLUMN;
    use crate::aql::{CheckedQuery, Query};

    /// A composition query with a filter and a window of its own.
    const COMPOSITIONS: &str = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, \
        c AS composition FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
        WHERE c/name/value != 'x' ORDER BY v/uid/value";

    #[test]
    fn a_configured_query_answers_the_state_of_each_version() {
        let query = CheckedQuery::new(Query::Compositions, COMPOSITIONS).expect("the query checks");
        assert_eq!(Some(3), query.column(STATE_COLUMN));
        assert!(
            query.text().contains(&format!(
                "v/lifecycle_state/defining_code/code_string AS {STATE_COLUMN}"
            )),
            "{}",
            query.text()
        );
    }

    // NOTE: QUERY AQL 1.1.0 §6 `versionPredicate` and §3.8.1.2 (matches): the named versions are
    // read among all of them, beside the query's own filter.
    #[test]
    fn the_finished_versions_are_read_by_the_same_query() {
        let query = CheckedQuery::new(Query::Compositions, COMPOSITIONS).expect("the query checks");
        let named = query.over_versions(&["one", "two"]).expect("no refusal");
        let text = named.query.text();
        let parsed = openehr_query::parser::parse_str(text).expect("the query parses");
        let expected = openehr_query::parser::parse_str(
            &COMPOSITIONS
                .replace("LATEST_VERSION", "ALL_VERSIONS")
                .replace(
                    "WHERE c/name/value != 'x'",
                    "WHERE c/name/value != 'x' AND v/uid/value MATCHES {$keyset_version_0, $keyset_version_1}",
                ),
        )
        .expect("the expectation parses");
        assert_eq!(expected.where_, parsed.where_);
        assert_eq!(expected.from, parsed.from);
        assert_eq!(query.column(STATE_COLUMN), named.query.column(STATE_COLUMN));
        assert_eq!(
            Some(&serde_json::json!("two")),
            named.parameters.get("keyset_version_1")
        );
    }
}
