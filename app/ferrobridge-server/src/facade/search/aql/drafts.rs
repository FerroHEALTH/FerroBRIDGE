// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The queries of a search that tell the drafts from the finished versions
//! ([`crate::cdr::drafts`]).
//!
//! A query that binds no node takes the drafts in beside its matches, whatever
//! they hold, and its rows say which is which ([`latest_request`]). A query
//! that binds one cannot: a draft that lost the node is no row of its `FROM`,
//! so [`drafts_request`] asks for the drafts by themselves. No specification
//! governs this: our own design.

use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_query::ast::ColumnExpr;
use openehr_query::ast::CompareOperand;
use openehr_query::ast::IdentifiedExpr;
use openehr_query::ast::MatchesOperand;
use openehr_query::ast::OrderByExpr;
use openehr_query::ast::Primitive;
use openehr_query::ast::SelectClause;
use openehr_query::ast::SelectQuery;
use openehr_query::ast::SortOrder;
use openehr_query::ast::Terminal;
use openehr_query::ast::ValueListItem;
use openehr_query::ast::VersionPredicate;
use openehr_query::ast::WhereExpr;
use openehr_query::lexer::CompOp;
use openehr_query::printer;

use super::Conditions;
use super::OrderKey;
use super::all;
use super::any;
use super::attribute_path;
use super::column;
use super::rows_query;
use crate::cdr::drafts::STATE_PATH;
use crate::cdr::drafts::WITHHELD;

/// The position of the lifecycle state in a row of [`latest_request`], after
/// the composition, since such a query binds no node.
pub const STATE: usize = column::FIRST_NODE;

impl Conditions {
    /// Returns these conditions over every latest version that is no draft and not inactive
    /// ([`crate::cdr::drafts`]).
    #[must_use]
    pub fn finished(mut self) -> Self {
        for state in WITHHELD {
            self.push(state_is(CompOp::Ne, state.code()));
        }
        self
    }

    /// Returns these conditions over the versions `uids` name, whether or not
    /// each is the latest.
    #[must_use]
    pub fn reading(mut self, uids: &[String]) -> Self {
        let mut named = Vec::with_capacity(uids.len());
        for (position, uid) in uids.iter().enumerate() {
            let name = format!("version_{position}");
            named.push(ValueListItem::Parameter(format!("${name}")));
            self.parameters
                .insert(name, serde_json::Value::String(uid.clone()));
        }
        self.push(WhereExpr::identified(IdentifiedExpr::Matches {
            path: attribute_path("v", &["uid", "value"]),
            operand: MatchesOperand::ValueList(named),
        }));
        self.versions = VersionPredicate::All;
        self
    }

    /// Whether these conditions name more than a template: the records or the
    /// compositions they read.
    #[must_use]
    pub fn is_narrowed(&self) -> bool {
        self.clauses.len() > 1
    }
}

/// Returns the condition that the state of the version compares to `code` by
/// `op`.
fn state_is(op: CompOp, code: &str) -> WhereExpr {
    WhereExpr::identified(IdentifiedExpr::Compare {
        lhs: CompareOperand::Path(attribute_path("v", &STATE_PATH)),
        op,
        rhs: Terminal::Primitive(Primitive::String(code.to_owned())),
    })
}

/// Returns the request of one page of the latest versions `every` describes,
/// drafts or not, and of every draft within `scope`, each row with its state
/// in the column [`STATE`].
///
/// `every` opens with the conditions of `scope`, and a draft answers those
/// alone: its author may have taken out what the criteria read.
#[must_use]
pub fn latest_request(
    scope: &Conditions,
    every: &Conditions,
    order: &[OrderKey],
    offset: i64,
    fetch: i64,
) -> AdhocQueryExecute {
    let mut query = rows_query(every, order);
    query.select.columns.push(column(
        ColumnExpr::Path(attribute_path("v", &STATE_PATH)),
        "version_state",
    ));
    let mut clauses = scope.clauses.clone();
    if let Some(criteria) = all(every.clauses.iter().skip(scope.clauses.len()).cloned()) {
        let finished = all(std::iter::once(criteria)
            .chain(WITHHELD.map(|state| state_is(CompOp::Ne, state.code()))));
        clauses.extend(any(finished
            .into_iter()
            .chain(WITHHELD.map(|state| state_is(CompOp::Eq, state.code())))));
    }
    query.where_ = all(clauses);
    page_of(&query, every, offset, fetch)
}

/// Returns the request of the drafts among the latest versions `scope`
/// describes, at most `fetch`, each by its version uid and its state.
#[must_use]
pub fn drafts_request(scope: &Conditions, fetch: i64) -> AdhocQueryExecute {
    let uid = attribute_path("v", &["uid", "value"]);
    let mut clauses = scope.clauses.clone();
    clauses.extend(any(WITHHELD.map(|state| state_is(CompOp::Eq, state.code()))));
    let query = SelectQuery {
        select: SelectClause {
            distinct: false,
            top: None,
            columns: vec![
                column(ColumnExpr::Path(uid.clone()), "draft_uid"),
                column(
                    ColumnExpr::Path(attribute_path("v", &STATE_PATH)),
                    "lifecycle_state",
                ),
            ],
        },
        from: scope.from(),
        where_: all(clauses),
        order_by: vec![OrderByExpr {
            path: uid,
            order: Some(SortOrder::Ascending),
        }],
        limit: None,
    };
    page_of(&query, scope, 0, fetch)
}

/// Returns the request of `fetch` rows of `query` from `offset`, with what
/// `conditions` bind.
fn page_of(
    query: &SelectQuery,
    conditions: &Conditions,
    offset: i64,
    fetch: i64,
) -> AdhocQueryExecute {
    AdhocQueryExecute {
        q: printer::to_aql(query, None),
        offset: Some(offset),
        fetch: Some(fetch),
        query_parameters: Some(conditions.parameters.clone()),
        additional_properties: std::collections::BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{drafts_request, latest_request};
    use crate::facade::search::aql::{
        Conditions, DEFAULT_ORDER, OrderKey, check_path, compare, count_text, parses, rows_text,
    };
    use openehr_query::lexer::CompOp;

    fn default_order() -> Vec<OrderKey> {
        DEFAULT_ORDER
            .iter()
            .map(|path| OrderKey {
                path: check_path(path).expect("a default order path checks"),
                descending: false,
            })
            .collect()
    }

    /// Returns the conditions of one record, which name the EHR `one`.
    fn one_record() -> Conditions {
        let mut scope = Conditions::new("t");
        let ehr = scope.bind("one");
        scope.push(compare(
            check_path("e/ehr_id/value").expect("the path checks"),
            CompOp::Eq,
            &ehr,
        ));
        scope
    }

    /// Returns the `WHERE` of `text`.
    fn condition(text: &str) -> &str {
        text.split_once(" WHERE ")
            .and_then(|(_, rest)| rest.split_once(" ORDER BY "))
            .map(|(condition, _)| condition)
            .expect("the query has a condition and an order")
    }

    #[test]
    fn a_search_leaves_the_drafts_out_and_asks_for_them_by_name() {
        let scope = Conditions::new("t");
        let rows = rows_text(&scope.clone().finished(), &default_order());
        parses(&rows).expect("the row query parses");
        assert!(rows.contains("VERSION v[LATEST_VERSION]"), "{rows}");
        for code in ["553", "801", "800"] {
            assert!(
                rows.contains(&format!(
                    "v/lifecycle_state/defining_code/code_string != '{code}'"
                )),
                "{rows}"
            );
        }
        let drafts = drafts_request(&scope, 7);
        parses(&drafts.q).expect("the query of the drafts parses");
        assert!(
            drafts.q.contains("VERSION v[LATEST_VERSION]"),
            "{}",
            drafts.q
        );
        assert_eq!(Some(7), drafts.fetch);
        let named = scope.reading(&[String::from("one"), String::from("two")]);
        let rows = rows_text(&named, &default_order());
        parses(&rows).expect("the query of the named versions parses");
        assert!(rows.contains("VERSION v[ALL_VERSIONS]"), "{rows}");
        assert_eq!(
            Some(&serde_json::json!("two")),
            named.parameters.get("version_1")
        );
        let counted = count_text(&named, None);
        assert!(counted.contains("VERSION v[ALL_VERSIONS]"), "{counted}");
    }

    #[test]
    fn a_search_with_no_criterion_reads_every_latest_version_with_its_state() {
        let scope = one_record();
        assert!(scope.is_narrowed());
        assert!(!Conditions::new("t").is_narrowed());
        let request = latest_request(&scope, &scope, &default_order(), 3, 7);
        parses(&request.q).expect("the query parses");
        assert!(
            request.q.contains(
                "c AS composition, v/lifecycle_state/defining_code/code_string AS version_state FROM"
            ),
            "{}",
            request.q
        );
        assert_eq!(
            "c/archetype_details/template_id/value = $template AND e/ehr_id/value = $p0",
            condition(&request.q)
        );
        assert_eq!((Some(3), Some(7)), (request.offset, request.fetch));
    }

    #[test]
    fn a_draft_answers_the_scope_and_no_criterion() {
        let scope = one_record();
        let mut every = scope.clone();
        let start = every.bind("2026-01-01");
        every.push(compare(
            check_path("c/context/start_time/value").expect("the path checks"),
            CompOp::Ge,
            &start,
        ));
        let request = latest_request(&scope, &every, &default_order(), 0, 7);
        parses(&request.q).expect("the query parses");
        let state = "v/lifecycle_state/defining_code/code_string";
        assert_eq!(
            format!(
                "c/archetype_details/template_id/value = $template AND e/ehr_id/value = $p0 \
                 AND (c/context/start_time/value >= $p1 AND {state} != '553' AND {state} != '801' AND {state} != '800' \
                 OR {state} = '553' OR {state} = '801' OR {state} = '800')"
            ),
            condition(&request.q)
        );
        let bound = request
            .query_parameters
            .expect("the query binds its values");
        assert_eq!(Some(&serde_json::json!("2026-01-01")), bound.get("p1"));
    }
}
