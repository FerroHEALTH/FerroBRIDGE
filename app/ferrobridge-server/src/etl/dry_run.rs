// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP dry run: one composition mapped by the running OMOCL set, the
//! rows it would write answered and nothing written.
//!
//! The dry run maps as `etl run` maps a composition ([`crate::etl::mapper`]),
//! its concepts resolved over the `[cdm]` vocabulary, through a pool opened
//! on the first dry run and kept. The composition stands for a synthetic
//! version in a synthetic EHR, ties to no visit, and reaches no writer, so
//! no row, no side-table entry and no run record is kept. No specification
//! governs the dry run: our own design.

use std::collections::BTreeMap;

use ferrobridge_operator_api::samples::{
    Cell, DryRun as Document, Referenced, Refusal, Row, Table,
};
use omocl::model::load::MappingSet;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::key::Source;
use omop_cdm::graph::row::{Cell as GraphCell, Reference, Value};
use omop_cdm::vocabulary::ConceptResolver;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::index::WebTemplateIndex;
use tokio::sync::OnceCell;

use crate::config::{CdmSettings, EtlSettings};
use crate::etl::job::JobError;
use crate::etl::mapper::{CdmVocabulary, OmoclMapper};
use crate::etl::{Mapper as _, MappingContext, SourceComposition};

/// The EHR every dry run's composition stands in.
const EHR: &str = "00000000-0000-4000-8000-000000000000";

/// The version every dry run's composition stands for.
const VERSION: &str = "00000000-0000-4000-8000-000000000001::ferrobridge.dry-run::1";

/// The dry run over the `[cdm]` vocabulary and the `[etl]` mapping context.
#[derive(Debug)]
pub struct DryRun {
    /// The `[etl]` section: the aliases and the type concept.
    etl: EtlSettings,
    /// The `[cdm]` section the vocabulary is read from.
    cdm: CdmSettings,
    /// The vocabulary, connected on the first dry run.
    vocabulary: OnceCell<CdmVocabulary>,
}

impl DryRun {
    /// Returns the dry run over `etl` and the vocabulary of `cdm`; nothing
    /// is opened until the first run.
    #[must_use]
    pub fn new(etl: EtlSettings, cdm: CdmSettings) -> Self {
        Self {
            etl,
            cdm,
            vocabulary: OnceCell::new(),
        }
    }

    /// Maps `value`, a canonical composition, with `set`, the template
    /// indexes the running load holds in `indexes`.
    ///
    /// A composition the set refuses whole, or one that names no template of
    /// `indexes` or breaks its template, is one refusal of the document.
    ///
    /// # Errors
    ///
    /// Returns the [`JobError`] of a vocabulary that could not be reached.
    #[expect(
        clippy::disallowed_types,
        reason = "the dry run's input is the canonical JSON composition the operator posted"
    )]
    pub async fn run(
        &self,
        set: &MappingSet,
        indexes: &BTreeMap<String, std::sync::Arc<WebTemplateIndex>>,
        value: serde_json::Value,
    ) -> Result<Document, JobError> {
        let template = value
            .pointer("/archetype_details/template_id/value")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let Some(index) = indexes.get(&template) else {
            return Ok(refused(
                template,
                "the composition names no template of the running set in archetype_details.template_id",
            ));
        };
        let canonical = match index.accept(value) {
            Ok(canonical) => canonical,
            Err(error) => return Ok(refused(template, &ferrohealth_server::run::chain(&error))),
        };
        let vocabulary = self
            .vocabulary
            .get_or_try_init(|| async {
                crate::etl::job::vocabulary(&self.cdm)
                    .await
                    .map(|pool| CdmVocabulary::new(ConceptResolver::new(pool)))
            })
            .await?
            .clone();
        let Some(source) = source() else {
            return Ok(refused(
                template,
                "the dry run's synthetic version does not read",
            ));
        };
        let mapper = OmoclMapper::new(set.clone(), vocabulary, self.etl.aliases.clone());
        let graph = mapper
            .map(&SourceComposition {
                source,
                composition: &canonical,
                template: index,
                visit: None,
                context: MappingContext {
                    type_concept_id: self.etl.type_concept_id,
                    zone: self.etl.time_zone.clone(),
                },
            })
            .await;
        Ok(match graph {
            Ok(graph) => document(template, &graph),
            Err(refusal) => refused(template, refusal.reason()),
        })
    }
}

/// Returns the synthetic version every dry run maps, `None` when its
/// identifiers do not read.
fn source() -> Option<Source> {
    // NOTE: no specification governs this: our own design; both identifiers are
    // constants, so a failed read is a defect the dry run reports as a refusal.
    let ehr = HierObjectId::new(EHR).ok()?;
    let version = ObjectVersionId::new(VERSION).ok()?;
    Some(Source::new(ehr, version))
}

/// Returns the document of a composition refused whole for `reason`.
fn refused(template: String, reason: &str) -> Document {
    Document {
        template,
        tables: Vec::new(),
        refusals: vec![Refusal {
            mapping: None,
            table: None,
            column: None,
            element: None,
            reason: reason.to_owned(),
        }],
    }
}

/// Returns the document of `graph`: its rows by table, in the order the set
/// wrote them, and the refusals its report records.
#[must_use]
pub fn document(template: String, graph: &RecordGraph) -> Document {
    let mut tables: BTreeMap<&'static str, Vec<Row>> = BTreeMap::new();
    for row in graph.rows() {
        tables.entry(row.table().name).or_default().push(Row {
            mapping: row.mapping().to_string(),
            cells: row
                .cells()
                .iter()
                .map(|(column, cell)| ((*column).to_owned(), shown(cell)))
                .collect(),
        });
    }
    Document {
        template,
        tables: tables
            .into_iter()
            .map(|(table, rows)| Table {
                table: table.to_owned(),
                rows,
            })
            .collect(),
        refusals: graph
            .report()
            .refusals()
            .iter()
            .map(|refusal| Refusal {
                mapping: refusal.mapping().map(ToString::to_string),
                table: refusal.table().map(str::to_owned),
                column: refusal.column().map(str::to_owned),
                element: refusal.element().map(str::to_owned),
                reason: refusal.reason().to_owned(),
            })
            .collect(),
    }
}

/// Returns `cell` as the document shows it.
fn shown(cell: &GraphCell) -> Cell {
    match cell {
        GraphCell::Value(Value::Integer(value)) => Cell::Value(value.to_string()),
        GraphCell::Value(Value::Float(value)) => Cell::Value(value.to_string()),
        GraphCell::Value(Value::Text(value)) => Cell::Value(value.clone()),
        GraphCell::Value(Value::Date(value)) => Cell::Value(value.to_string()),
        GraphCell::Value(Value::Datetime(value)) => Cell::Value(value.to_string()),
        GraphCell::Reference(reference) => Cell::Reference(match reference {
            Reference::Person(_) => Referenced::Person,
            Reference::Visit(_) => Referenced::Visit,
            Reference::VisitDetail(_) => Referenced::VisitDetail,
            Reference::Provider(_) => Referenced::Provider,
            Reference::Row(_) | Reference::Event(..) => Referenced::Row,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{EHR, VERSION, source};

    #[test]
    fn the_synthetic_version_reads() {
        let source = source().expect("the synthetic version reads");
        assert_eq!(EHR, source.ehr_id().value());
        assert!(VERSION.starts_with(source.versioned_object_uid().value()));
    }
}
