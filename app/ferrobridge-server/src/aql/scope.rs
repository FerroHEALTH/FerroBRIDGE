// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A checked query narrowed to some EHRs, for the incremental load that reads
//! again only the visits of the EHRs a pass touched.
//!
//! The query's `WHERE` gains `<path> MATCHES {$keyset_ehr_0, ...}`, the path
//! being the column the query aliases `ehr_id`, each EHR id bound as a
//! parameter: `matches` takes a value list in braces (QUERY AQL 1.1.0
//! §3.8.1.2) whose items may be parameters (§6, `valueListItem`; §3.5). No
//! specification governs the narrowing: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use std::collections::BTreeMap;

use openehr_query::ast::{
    ColumnExpr, IdentifiedExpr, IdentifiedPath, MatchesOperand, SelectQuery, Span, ValueListItem,
    WhereExpr,
};
use openehr_query::parser;

use crate::aql::{AqlError, CheckedQuery, KEYSET_PARAMETER_PREFIX, keyset};

/// A query narrowed to some EHRs or some versions, with the parameters that
/// bind them.
#[derive(Debug, Clone)]
pub struct Narrowed {
    /// The narrowed query.
    pub query: CheckedQuery,
    /// The ids, by the parameter each binds.
    pub parameters: BTreeMap<String, serde_json::Value>,
}

/// The name a narrowed query is refused under.
const QUERY: &str = "visit query narrowed to EHRs";

impl CheckedQuery {
    /// Returns this query narrowed to `ehr_ids`, with the parameters that
    /// bind them, or `None` when `ehr_ids` is empty, which narrows to nothing
    /// and is never sent.
    ///
    /// # Errors
    ///
    /// Returns [`AqlError::Parse`] when the text no longer parses, and
    /// [`AqlError::UnselectedKey`] when the column aliased `ehr_id` is no
    /// path the `WHERE` can compare.
    pub fn narrowed(&self, ehr_ids: &[&str]) -> Result<Option<Narrowed>, AqlError> {
        if ehr_ids.is_empty() {
            return Ok(None);
        }
        let parsed = parser::parse_str(&self.text).map_err(|source| AqlError::Parse {
            query: QUERY,
            source,
        })?;
        let path = parsed
            .select
            .columns
            .iter()
            .find_map(|column| match (&column.column, column.alias.as_deref()) {
                (ColumnExpr::Path(path), Some("ehr_id")) => Some(path.clone()),
                _ => None,
            })
            .ok_or(AqlError::UnselectedKey {
                query: QUERY,
                key: String::from("ehr_id"),
            })?;
        self.within(QUERY, parsed, path, ("ehr", ehr_ids)).map(Some)
    }

    /// Returns `parsed`, a rewriting of this query named `query` in a refusal,
    /// held to the rows whose `path` is one of `values`, each bound as the
    /// parameter `keyset_<name>_<n>`.
    pub(super) fn within(
        &self,
        query: &'static str,
        mut parsed: SelectQuery,
        path: IdentifiedPath,
        (name, values): (&str, &[&str]),
    ) -> Result<Narrowed, AqlError> {
        let mut parameters = BTreeMap::new();
        let mut items = Vec::with_capacity(values.len());
        for (position, value) in values.iter().enumerate() {
            let name = format!("{KEYSET_PARAMETER_PREFIX}{name}_{position}");
            items.push(ValueListItem::Parameter(format!("${name}")));
            parameters.insert(name, serde_json::Value::String((*value).to_owned()));
        }
        let within = WhereExpr::Identified(
            IdentifiedExpr::Matches {
                path,
                operand: MatchesOperand::ValueList(items),
            },
            Span::default(),
        );
        parsed.where_ = Some(match parsed.where_.take() {
            Some(own) => WhereExpr::And(Box::new(own), Box::new(within)),
            None => within,
        });
        let text = openehr_query::printer::to_aql(&parsed, None);
        let keyset = keyset::keyset(query, parsed)?;
        let mut names = self.parameters.clone();
        names.extend(parameters.keys().cloned());
        Ok(Narrowed {
            query: Self {
                text,
                columns: self.columns.clone(),
                parameters: names,
                keyset,
                starts_at_context: self.starts_at_context,
            },
            parameters,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::aql::{CheckedQuery, Query};

    /// A visit query with the four projections and the version uid.
    const VISITS: &str = "SELECT e/ehr_id/value AS ehr_id, c/name/value AS visit_source, \
        c/context/start_time/value AS visit_start, c/context/end_time/value AS visit_end, \
        v/uid/value AS visit_version \
        FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
        WHERE c/name/value != 'x' ORDER BY c/context/start_time/value, v/uid/value";

    #[test]
    fn no_ehr_narrows_to_no_query() {
        let query = CheckedQuery::new(Query::Visits, VISITS).expect("the query checks");
        assert!(query.narrowed(&[]).expect("no refusal").is_none());
    }

    // NOTE: QUERY AQL 1.1.0 §3.8.1.2 (matches) and §6 `valueListItem`: each id is a bound
    // parameter of one value list, ANDed to the query's own WHERE.
    #[test]
    fn the_ehrs_are_bound_into_one_matches_list_beside_the_querys_own_filter() {
        let query = CheckedQuery::new(Query::Visits, VISITS).expect("the query checks");
        let narrowed = query
            .narrowed(&["ehr-a", "ehr-b"])
            .expect("no refusal")
            .expect("two ids narrow");
        let (narrowed, parameters) = (narrowed.query, narrowed.parameters);
        let parsed =
            openehr_query::parser::parse_str(narrowed.text()).expect("the narrowed query parses");
        let expected = openehr_query::parser::parse_str(&VISITS.replace(
            "WHERE c/name/value != 'x'",
            "WHERE c/name/value != 'x' AND e/ehr_id/value MATCHES {$keyset_ehr_0, $keyset_ehr_1}",
        ))
        .expect("the expectation parses");
        assert_eq!(expected.where_, parsed.where_);
        assert_eq!(
            Some(&serde_json::json!("ehr-a")),
            parameters.get("keyset_ehr_0")
        );
        assert_eq!(Some(2), narrowed.column("visit_start"));
        assert!(
            narrowed.keyset().text.contains("MATCHES"),
            "the pages narrow too"
        );
    }
}
