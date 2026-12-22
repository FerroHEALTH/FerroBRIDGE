// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every conformance case through the route's guide (`docs/architecture.md`
//! §5.6): the maps its type runs through, with a vocabulary that knows no
//! code, into the rows the CDM writer would commit, or the reason the case
//! is refused.

use std::error::Error;
use std::fmt::Write as _;

use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::{keys, rows};
use omocl::engine::concept::{ConceptSource, LookupError, Operator};
use omocl::model::ast::ConceptId;
use omop_cdm::value::CdmDate;
use omop_cdm::vocabulary::{Resolution, ResolveError, SourceKey};

use super::read_cases;
use crate::structuremap::omop_guide::patched;

/// A vocabulary that knows no code.
struct Empty;

impl ConceptSource for Empty {
    async fn resolve(&self, key: &SourceKey, _date: &CdmDate) -> Result<Resolution, ResolveError> {
        Ok(Resolution::Unmapped {
            key: key.clone(),
            source: None,
        })
    }

    async fn operator(
        &self,
        _operator: Operator,
        _date: &CdmDate,
    ) -> Result<Option<ConceptId>, LookupError> {
        Ok(None)
    }

    async fn domain_concept(&self, _domain: &str) -> Result<Option<ConceptId>, LookupError> {
        Ok(None)
    }
}

#[tokio::test]
async fn every_case_writes_the_rows_of_its_map_or_is_refused() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let mut outcomes = String::new();
    for ((group, file), case) in read_cases()? {
        let entries: Vec<serde_json::Value> =
            match case.get("entry").and_then(serde_json::Value::as_array) {
                Some(entries)
                    if case.get("resourceType").and_then(serde_json::Value::as_str)
                        == Some("Bundle") =>
                {
                    entries
                        .iter()
                        .filter_map(|entry| entry.get("resource").cloned())
                        .collect()
                }
                _ => vec![case],
            };
        for resource in entries {
            let kind = resource
                .get("resourceType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if guide.routes(kind).is_empty() {
                assert!(
                    group == "unmapped" || group == "RecordSetMapV4",
                    "{group}/{file} reaches no map"
                );
                writeln!(outcomes, "{group}/{file}: no map reads a {kind}")?;
                continue;
            }
            let source = keys::source_of(&resource, kind)?;
            match rows::graph(&guide, &Empty, &resource, kind, &source).await {
                Ok(graph) => {
                    for row in graph.rows() {
                        let columns: Vec<&str> = row.cells().keys().copied().collect();
                        writeln!(
                            outcomes,
                            "{group}/{file}: {} {} [{}]",
                            row.mapping(),
                            row.table().name,
                            columns.join(", ")
                        )?;
                    }
                    if graph.rows().is_empty() {
                        writeln!(outcomes, "{group}/{file}: no row")?;
                    }
                    let foreign = graph
                        .rows()
                        .iter()
                        .find(|row| row.mapping().as_str() != group);
                    assert!(
                        group == "unmapped" || group == "RecordSetMapV4" || foreign.is_none(),
                        "{group}/{file} is written by {:?}",
                        foreign.map(|row| row.mapping().as_str())
                    );
                }
                Err(reason) => writeln!(outcomes, "{group}/{file}: refused: {reason}")?,
            }
        }
    }
    insta::assert_snapshot!(outcomes);
    Ok(())
}
