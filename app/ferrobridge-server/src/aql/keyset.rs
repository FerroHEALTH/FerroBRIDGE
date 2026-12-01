// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The keyset a checked query is paged by: the query a page after the first
//! is read with, and where each `ORDER BY` key sits in a row.

use openehr_query::ast::{
    ColumnExpr, CompareOperand, IdentifiedExpr, IdentifiedPath, SelectQuery, SortOrder, Span,
    Terminal, WhereExpr,
};
use openehr_query::lexer::CompOp;
use openehr_query::printer;

use crate::aql::{AqlError, KEYSET_PARAMETER_PREFIX};
use crate::cdr::query::{Keyset, PageKey};

/// Returns the keyset of `parsed`: each `ORDER BY` key found by its aliased
/// column, and the query a page after the first is read with.
///
/// The boundary predicate is the lexicographic comparison of the key tuple
/// with the last row's values: a row follows the boundary when it ties on
/// every key before some key `i` and lies past the boundary on key `i`, past
/// being `>` for an ascending key and `<` for a descending one (QUERY AQL
/// 1.1.0 §3.8.1, §3.13.5.1). The predicate joins the query's own `WHERE`
/// under `AND`, so the filter the query states still holds.
pub(super) fn keyset(query: &'static str, mut parsed: SelectQuery) -> Result<Keyset, AqlError> {
    let mut keys = Vec::with_capacity(parsed.order_by.len());
    let mut terms: Vec<(IdentifiedPath, CompOp, String)> = Vec::new();
    for (index, order) in parsed.order_by.iter().enumerate() {
        let selected =
            parsed
                .select
                .columns
                .iter()
                .enumerate()
                .find_map(|(position, column)| match (&column.column, &column.alias) {
                    (ColumnExpr::Path(path), Some(alias)) if *path == order.path => {
                        Some((position, alias.clone()))
                    }
                    _ => None,
                });
        let Some((column, alias)) = selected else {
            return Err(AqlError::UnselectedKey {
                query,
                key: written(&order.path),
            });
        };
        let parameter = format!("{KEYSET_PARAMETER_PREFIX}{index}");
        let past = match order.order {
            Some(SortOrder::Descending) => CompOp::Lt,
            Some(SortOrder::Ascending) | None => CompOp::Gt,
        };
        terms.push((order.path.clone(), past, format!("${parameter}")));
        keys.push(PageKey {
            alias,
            column,
            parameter,
        });
    }
    let mut boundary: Option<WhereExpr> = None;
    for (index, (path, past, parameter)) in terms.iter().enumerate() {
        let mut tied: Option<WhereExpr> = None;
        for (before, _, before_parameter) in terms.iter().take(index) {
            let equal = compare(before, CompOp::Eq, before_parameter);
            tied = Some(match tied {
                None => equal,
                Some(tied) => WhereExpr::And(Box::new(tied), Box::new(equal)),
            });
        }
        let past = compare(path, *past, parameter);
        let term = match tied {
            None => past,
            Some(tied) => WhereExpr::And(Box::new(tied), Box::new(past)),
        };
        boundary = Some(match boundary {
            None => term,
            Some(before) => WhereExpr::Or(Box::new(before), Box::new(term)),
        });
    }
    parsed.where_ = match (parsed.where_.take(), boundary) {
        (Some(own), Some(boundary)) => Some(WhereExpr::And(Box::new(own), Box::new(boundary))),
        (own, boundary) => own.or(boundary),
    };
    Ok(Keyset {
        text: printer::to_aql(&parsed, None),
        keys,
    })
}

/// Returns the condition `path op parameter`.
fn compare(path: &IdentifiedPath, op: CompOp, parameter: &str) -> WhereExpr {
    WhereExpr::Identified(
        IdentifiedExpr::Compare {
            lhs: CompareOperand::Path(path.clone()),
            op,
            rhs: Terminal::Parameter(parameter.to_owned()),
        },
        Span::default(),
    )
}

/// Returns `path` as AQL text, for a refusal that names it.
fn written(path: &IdentifiedPath) -> String {
    let predicate = path
        .predicate
        .as_ref()
        .map(|predicate| format!("[{predicate}]"))
        .unwrap_or_default();
    let object = path
        .path
        .as_ref()
        .map(|object| format!("/{object}"))
        .unwrap_or_default();
    format!("{}{predicate}{object}", path.root)
}

#[cfg(test)]
mod tests {
    use openehr_query::ast::WhereExpr;
    use openehr_query::parser;

    use crate::aql::{AqlError, CheckedQuery, Query};

    /// The composition query `FROM` and its projections, ordered by `order`
    /// and filtered by `filter`.
    fn query(filter: &str, order: &str) -> String {
        format!(
            "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c AS composition, \
             v/commit_audit/time_committed/value AS committed \
             FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
             {filter} ORDER BY {order}"
        )
    }

    /// Returns the `WHERE` of the keyset query `text` reads a later page with.
    fn boundary(text: &str) -> Option<WhereExpr> {
        let checked = CheckedQuery::new(Query::Compositions, text).expect("the query checks");
        parser::parse_str(&checked.keyset().text)
            .expect("the keyset query parses")
            .where_
    }

    /// Returns the `WHERE` of `filter` over the same query.
    fn expected(filter: &str) -> Option<WhereExpr> {
        parser::parse_str(&query(filter, "v/uid/value"))
            .expect("the expectation parses")
            .where_
    }

    // NOTE: QUERY AQL 1.1.0 §3.8.1 (Comparison operators) and §3.5 (Parameters).
    #[test]
    fn one_ascending_key_reads_past_the_last_uid() {
        assert_eq!(
            expected("WHERE v/uid/value > $keyset_0"),
            boundary(&query("", "v/uid/value"))
        );
    }

    #[test]
    fn a_descending_key_reads_below_its_boundary_and_a_tie_reads_past_the_next_key() {
        assert_eq!(
            expected(
                "WHERE v/commit_audit/time_committed/value < $keyset_0 \
                 OR (v/commit_audit/time_committed/value = $keyset_0 AND v/uid/value > $keyset_1)"
            ),
            boundary(&query(
                "",
                "v/commit_audit/time_committed/value DESC, v/uid/value"
            ))
        );
    }

    #[test]
    fn three_keys_compare_as_a_tuple() {
        assert_eq!(
            expected(
                "WHERE e/ehr_id/value > $keyset_0 \
                 OR (e/ehr_id/value = $keyset_0 AND v/commit_audit/time_committed/value > $keyset_1) \
                 OR (e/ehr_id/value = $keyset_0 AND v/commit_audit/time_committed/value = $keyset_1 \
                 AND v/uid/value < $keyset_2)"
            ),
            boundary(&query(
                "",
                "e/ehr_id/value ASC, v/commit_audit/time_committed/value, v/uid/value DESC"
            ))
        );
    }

    #[test]
    fn the_querys_own_filter_still_holds_beside_the_boundary() {
        assert_eq!(
            expected(
                "WHERE (v/commit_audit/time_committed/value > $since OR e/ehr_id/value = 'x') \
                 AND v/uid/value > $keyset_0"
            ),
            boundary(&query(
                "WHERE v/commit_audit/time_committed/value > $since OR e/ehr_id/value = 'x'",
                "v/uid/value"
            ))
        );
    }

    #[test]
    fn each_key_is_read_from_its_aliased_column() {
        let checked = CheckedQuery::new(
            Query::Compositions,
            &query("", "v/commit_audit/time_committed/value, v/uid/value"),
        )
        .expect("the query checks");
        let keys: Vec<(&str, usize, &str)> = checked
            .keyset()
            .keys
            .iter()
            .map(|key| (key.alias.as_str(), key.column, key.parameter.as_str()))
            .collect();
        assert_eq!(
            vec![("committed", 3, "keyset_0"), ("version_uid", 1, "keyset_1")],
            keys
        );
    }

    #[test]
    fn an_order_key_the_query_does_not_select_is_refused_by_name() {
        let text = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c AS composition \
             FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
             ORDER BY c/context/start_time/value, v/uid/value";
        let error =
            CheckedQuery::new(Query::Compositions, text).expect_err("start_time is unselected");
        assert!(
            matches!(&error, AqlError::UnselectedKey { key, .. } if key == "c/context/start_time/value"),
            "{error:?}"
        );
    }

    #[test]
    fn an_order_key_selected_without_an_alias_is_refused() {
        let text = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c AS composition, \
             c/context/start_time/value \
             FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
             ORDER BY c/context/start_time/value, v/uid/value";
        let error = CheckedQuery::new(Query::Compositions, text).expect_err("no alias");
        assert!(matches!(error, AqlError::UnselectedKey { .. }), "{error:?}");
    }

    #[test]
    fn a_query_naming_a_keyset_parameter_is_refused() {
        let error = CheckedQuery::new(
            Query::Compositions,
            &query("WHERE e/ehr_id/value = $keyset_0", "v/uid/value"),
        )
        .expect_err("keyset_0 is the runner's");
        assert!(
            matches!(&error, AqlError::ReservedParameter { name, .. } if name == "keyset_0"),
            "{error:?}"
        );
    }
}
