// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir`: FHIR R4 resources into the OMOP CDM through an in-memory
//! openEHR composition, with no CDR (`docs/architecture.md` §5.6).
//!
//! Each resource goes through the FHIRconnect `$toopenehr` run of the
//! configured mapping set, which selects the program its type and profiles
//! answer. A resource read from a Bundle is mapped as the focus of that whole
//! Bundle, so its references resolve to the other entries by the R4 rules
//! (<https://hl7.org/fhir/R4/bundle.html#references>); a resource read alone
//! is mapped as a Bundle of one entry. A document Bundle is one document
//! whose Composition "sets the context of the document"
//! (<https://hl7.org/fhir/R4/documents.html>): when its Composition is
//! written, every entry the Composition's run read is carried in that
//! composition and mapped no further. The composition each run answers is
//! mapped by the OMOCL engine and committed through the CDM writer as a
//! composition the CDR served would be, and is never stored anywhere else.
//!
//! A composition built in memory has no identifiers a CDR issued, so they are
//! derived: the versioned composition is a name-based UUID of the resource's
//! type and id, the version tree id is `meta.versionId` when it is a positive
//! integer and `1` otherwise, and the EHR is a name-based UUID of the
//! reference the resource names its subject by (a Patient names itself). A
//! re-run over the same input therefore commits the same compositions, and
//! each resource keeps its rows across runs. No specification governs the
//! chaining or the identifiers: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use fhir_types::codec::Json;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::language_code;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::resolve::program::binding::TemplateId;
use omop_cdm::graph::key::Source;
use omop_cdm::graph::report::Refusal;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::RunId;
use omop_cdm::writer::origin::ResourceOrigin;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::config::EtlSettings;
use crate::etl::Mapper;
use crate::etl::MappingContext;
use crate::etl::RunError;
use crate::etl::SourceComposition;
use crate::etl::ledger::{self, Fate, ResourceLedger};
use crate::etl::report::RunReport;

/// The `creating_system_id` of every composition version the run derives.
pub const SYSTEM_ID: &str = "ferrobridge.fhir";

/// The namespace of the name-based UUIDs the run derives (RFC 9562 §5.5).
///
/// A fixed random value of the bridge's own, so the derived identifiers are
/// stable across runs and installations.
const NAMESPACE: Uuid = Uuid::from_u128(0x6f2b_9c4e_1a73_4d58_b0e2_8c91_7d3a_5f16);

/// The resources a run read, and what each came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Resources {
    /// The resources read from the input.
    pub read: u64,
    /// The resources a FHIRconnect program mapped into a composition.
    pub mapped: u64,
    /// The resources no FHIRconnect program maps.
    pub unmapped: u64,
    /// The resources the FHIRconnect run refused, or that carry no id or no
    /// subject.
    pub refused: u64,
    /// The entries of a document Bundle its Composition's composition
    /// carried, each mapped no further.
    pub carried: u64,
    /// The losses the FHIRconnect run declared over every mapped resource.
    pub losses: u64,
}

impl std::fmt::Display for Resources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "resources: {} read, {} mapped, {} unmapped, {} refused, {} carried in a document, \
             {} FHIRconnect losses",
            self.read, self.mapped, self.unmapped, self.refused, self.carried, self.losses
        )
    }
}

/// An input the run cannot read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InputError {
    /// The file could not be read.
    #[error("{path} could not be read")]
    Read {
        /// The file.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A line of an NDJSON file is no JSON.
    #[error("line {line} of {path} is no JSON")]
    Json {
        /// The file.
        path: PathBuf,
        /// The line, counted from 1.
        line: usize,
        /// What the parser reported.
        #[source]
        source: serde_json::Error,
    },
    /// A document of the input is no FHIR resource.
    #[error("item {item} of {path} is no FHIR resource: it carries no `resourceType`")]
    NotAResource {
        /// The file.
        path: PathBuf,
        /// The resource, counted from 1.
        item: usize,
    },
}

/// One resource of the input, with the Bundle it came in.
#[derive(Debug, Clone, PartialEq)]
pub struct InputResource {
    /// The resource.
    pub resource: Value,
    /// The Bundle the resource is an entry of, when the input is one.
    pub bundle: Option<InBundle>,
}

/// The Bundle an input resource came in, and where in it.
#[derive(Debug, Clone, PartialEq)]
pub struct InBundle {
    /// The whole input Bundle, shared by every resource read from it.
    pub bundle: Arc<Value>,
    /// The position of the resource among the entries that carry one.
    pub entry: usize,
}

impl InputResource {
    /// Returns the `Composition.language` of the document Bundle the resource
    /// came in (see [`document_language`]).
    #[must_use]
    pub fn document_language(&self) -> Option<String> {
        self.bundle
            .as_ref()
            .and_then(|within| document_language(&within.bundle))
    }

    /// Returns whether the resource is the Composition of the document Bundle
    /// it came in.
    fn is_document_root(&self) -> bool {
        self.bundle.as_ref().is_some_and(|within| {
            within.entry == 0 && document_composition(&within.bundle).is_some()
        })
    }
}

impl From<Value> for InputResource {
    fn from(resource: Value) -> Self {
        Self {
            resource,
            bundle: None,
        }
    }
}

/// Reads the resources of a FHIR R4 Bundle, of one resource, or of an NDJSON
/// file of resources at `path`, in input order.
///
/// A document that parses whole is a Bundle, whose entries' resources are
/// read, or one resource; anything else is read as NDJSON, one resource per
/// non-blank line (the FHIR Bulk Data format, <https://hl7.org/fhir/uv/bulkdata/>).
/// Every resource read from a Bundle keeps the whole Bundle (see
/// [`InBundle`]).
///
/// # Errors
///
/// Returns [`InputError`] naming the file and the item that does not read.
pub fn read_input(path: &Path) -> Result<Vec<InputResource>, InputError> {
    let text = std::fs::read_to_string(path).map_err(|source| InputError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let resources: Vec<InputResource> = match serde_json::from_str::<Value>(&text) {
        Ok(document) if resource_type(&document) == Some("Bundle") => {
            let bundle = Arc::new(document);
            bundle
                .get("entry")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|entry| entry.get("resource").cloned())
                        .enumerate()
                        .map(|(entry, resource)| InputResource {
                            resource,
                            bundle: Some(InBundle {
                                bundle: Arc::clone(&bundle),
                                entry,
                            }),
                        })
                        .collect()
                })
                .unwrap_or_default()
        }
        Ok(document) => vec![InputResource::from(document)],
        Err(_whole) => {
            let mut resources = Vec::new();
            for (index, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let resource: Value =
                    serde_json::from_str(line).map_err(|source| InputError::Json {
                        path: path.to_path_buf(),
                        line: index.saturating_add(1),
                        source,
                    })?;
                resources.push(InputResource::from(resource));
            }
            resources
        }
    };
    for (index, input) in resources.iter().enumerate() {
        if resource_type(&input.resource).is_none() {
            return Err(InputError::NotAResource {
                path: path.to_path_buf(),
                item: index.saturating_add(1),
            });
        }
    }
    Ok(resources)
}

/// Returns the language the Composition of the document Bundle `bundle`
/// states, `None` when `bundle` is no document or its Composition states
/// none.
///
/// A document Bundle "has a Composition resource as the first resource in the
/// bundle", and the Composition "sets the context of the document"
/// (<https://hl7.org/fhir/R4/documents.html>), so the language it states is the
/// context of use a resource of the document infers its language from
/// (<https://hl7.org/fhir/R4/resource.html#language>).
#[must_use]
pub fn document_language(bundle: &Value) -> Option<String> {
    document_composition(bundle)?
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Returns the Composition of the document Bundle `bundle`, `None` when
/// `bundle` is no document.
fn document_composition(bundle: &Value) -> Option<&Value> {
    if bundle.get("type").and_then(Value::as_str) != Some("document") {
        return None;
    }
    let composition = bundle.pointer("/entry/0/resource")?;
    (resource_type(composition) == Some("Composition")).then_some(composition)
}

/// Returns the `resourceType` of `resource`.
fn resource_type(resource: &Value) -> Option<&str> {
    resource.get("resourceType").and_then(Value::as_str)
}

/// The FHIRconnect half of a run: the mapping set and the composition
/// defaults the operations lane fills in.
#[derive(Debug)]
pub struct FhirSide<'a> {
    /// The compiled FHIRconnect mapping set.
    pub programs: &'a ProgramSet,
    /// The engine's own `Device` reference.
    pub device: &'a str,
    /// The composer a run fills in when no mapping does.
    pub composer: &'a str,
    /// The composition language, when configured: the language of a resource
    /// that states none and came in no document stating one.
    pub language: Option<&'a str>,
    /// The composition territory, when configured.
    pub territory: Option<&'a str>,
    /// The time a resource without `meta.lastUpdated` is mapped at.
    pub now: &'a str,
}

impl FhirSide<'_> {
    /// Returns the run settings for `input`, stamped with its
    /// `meta.lastUpdated` when it carries one, so a re-run maps it alike.
    ///
    /// The composition language defaults to the language of the document the
    /// resource came in, and to the configured language when the input names
    /// none; a language the resource states itself wins over both in the
    /// FHIRconnect run.
    ///
    /// # Errors
    ///
    /// Returns the reason when the document's language names no code of the
    /// openEHR `languages` code set.
    fn settings(
        &self,
        input: &InputResource,
    ) -> Result<fhirconnect::operations::run::Settings, String> {
        let now = input
            .resource
            .pointer("/meta/lastUpdated")
            .and_then(Value::as_str)
            .unwrap_or(self.now);
        let document = input
            .document_language()
            .as_deref()
            .map(language_code)
            .transpose()
            .map_err(|error| {
                format!(
                    "the document's Composition states a language the composition cannot carry: {error}"
                )
            })?;
        Ok(crate::operations::lane::run_settings(
            self.device,
            self.composer,
            document.as_deref().or(self.language),
            self.territory,
            now,
        ))
    }
}

/// Returns the FHIR resource `resource` names, of type `kind`, as its rows'
/// lineage records it, or `None` when it carries no id.
fn origin_of(resource: &Value, kind: &str) -> Option<ResourceOrigin> {
    let text = |pointer: &str| {
        resource
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Some(ResourceOrigin {
        resource_type: kind.to_owned(),
        id: text("/id")?,
        version: text("/meta/versionId"),
    })
}

/// Returns the composition version `resource` becomes, or why it cannot be
/// named.
fn source_of(resource: &Value, kind: &str) -> Result<Source, String> {
    let id = resource
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("the {kind} resource carries no id"))?;
    let subject = if kind == "Patient" {
        format!("Patient/{id}")
    } else {
        ["subject", "patient"]
            .into_iter()
            .find_map(|name| resource.pointer(&format!("/{name}/reference")))
            .and_then(Value::as_str)
            .filter(|reference| !reference.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("the {kind} resource {kind}/{id} names no subject"))?
    };
    let ehr = Uuid::new_v5(&NAMESPACE, subject.as_bytes()).to_string();
    let composition = Uuid::new_v5(&NAMESPACE, format!("{kind}/{id}").as_bytes()).to_string();
    let version = resource
        .pointer("/meta/versionId")
        .and_then(Value::as_str)
        .and_then(|version| version.parse::<u32>().ok())
        .filter(|version| *version > 0)
        .unwrap_or(1);
    let ehr_id = HierObjectId::new(ehr.as_str()).map_err(|error| error.to_string())?;
    let version_uid = ObjectVersionId::new(format!("{composition}::{SYSTEM_ID}::{version}"))
        .map_err(|error| error.to_string())?;
    Ok(Source::new(ehr_id, version_uid))
}

/// Returns the Bundle `input` is mapped in and the entry it is: the Bundle
/// it came in, or a Bundle of its one entry.
fn bundle_of(input: &InputResource) -> Result<(fhir_types::r4::bundle::Bundle, usize), String> {
    let (document, entry) = match input.bundle {
        Some(ref within) => (Value::clone(&within.bundle), within.entry),
        None => (
            serde_json::json!({
                "resourceType": "Bundle",
                "type": "collection",
                "entry": [{ "resource": input.resource }]
            }),
            0,
        ),
    };
    let fhir_types::codec::Value::Object(object) =
        fhir_types::codec::Value::from_serde_json(document)
    else {
        return Err(String::from("the Bundle is no JSON object"));
    };
    fhir_types::r4::bundle::Bundle::from_json(&object, &mut fhir_types::codec::Path::root("Bundle"))
        .map(|bundle| (bundle, entry))
        .map_err(|error| {
            format!(
                "the Bundle the resource came in does not read as FHIR R4: {}",
                ferrohealth_server::run::chain(&error)
            )
        })
}

/// What the FHIRconnect half made of one resource.
#[derive(Debug)]
pub enum Outcome {
    /// A composition, its version and its template.
    Mapped {
        /// The canonical composition.
        composition: Value,
        /// The template it was built against.
        template: TemplateId,
        /// The losses the run declared.
        warnings: Vec<Warning>,
        /// The input elements the run read.
        reads: Vec<Location>,
    },
    /// No program maps the resource.
    Unmapped(String),
    /// The run refused it.
    Refused(String),
}

/// Runs the FHIRconnect half over one resource: the program its profile
/// selects maps it into a canonical composition, held in memory.
#[must_use]
pub fn composition_of(side: &FhirSide<'_>, input: &InputResource) -> Outcome {
    let settings = match side.settings(input) {
        Ok(settings) => settings,
        Err(reason) => return Outcome::Refused(reason),
    };
    let (bundle, entry) = match bundle_of(input) {
        Ok(found) => found,
        Err(reason) => return Outcome::Refused(reason),
    };
    let request = ToOpenehrRequest::new(bundle).with_focus(entry);
    let seams = Seams::default().with_functions(&Library);
    let transformed = match fhirconnect::operations::run::to_openehr_with_warnings(
        side.programs,
        &SCHEMAS,
        &seams,
        &settings,
        &request,
    ) {
        Ok(transformed) => transformed,
        Err(error @ OperationError::Select { .. }) => {
            return Outcome::Unmapped(ferrohealth_server::run::chain(&error));
        }
        Err(error) => {
            let reason = ferrohealth_server::run::chain(&error);
            return Outcome::Refused(match unset_attribute(&error) {
                Some(attribute) => format!(
                    "{reason}; set [operations] composition_{attribute} to give it a default"
                ),
                None => reason,
            });
        }
    };
    let warnings = transformed.warnings().to_vec();
    let reads = transformed.reads().to_vec();
    let response = transformed.into_response();
    let composition: Value = match serde_json::from_str(response.composition()) {
        Ok(composition) => composition,
        Err(error) => {
            return Outcome::Refused(format!("the composition is no JSON: {error}"));
        }
    };
    let template = composition
        .pointer("/archetype_details/template_id/value")
        .and_then(Value::as_str)
        .map(TemplateId::new);
    match template {
        Some(template) => Outcome::Mapped {
            composition,
            template,
            warnings,
            reads,
        },
        None => Outcome::Refused(String::from("the composition names no template")),
    }
}

/// Returns the `COMPOSITION` attribute `error` refuses as unset, which the
/// operator gives a default under `[operations]`.
fn unset_attribute(error: &OperationError) -> Option<&'static str> {
    let OperationError::Mapping { source } = error else {
        return None;
    };
    if let EngineError::UnsetCompositionAttribute { attribute } = **source {
        return Some(attribute);
    }
    None
}

/// Loads `resources` into the CDM through `side`, `mapper` and `writer`,
/// rebuilds the derived tables, and returns the run's report.
///
/// A resource no program maps, one the FHIRconnect run refuses, and a
/// composition OMOCL refuses are each counted in the report and the run goes
/// on; the visit derivation needs a CDR, so the run derives no visit.
///
/// # Errors
///
/// Returns [`RunError::Database`] when the CDM database stops the run.
pub async fn run<M: Mapper>(
    resources: &[InputResource],
    side: &FhirSide<'_>,
    settings: &EtlSettings,
    writer: &mut CdmWriter,
    mapper: &M,
    run_id: &RunId,
) -> Result<RunReport, RunError> {
    let mut report = RunReport::new(run_id.as_str());
    let mut counts = Resources::default();
    let context = MappingContext {
        type_concept_id: settings.type_concept_id,
    };
    let mut ledgers = Vec::new();
    let mut carrier: Option<Carrier> = None;
    for input in resources {
        counts.read = counts.read.saturating_add(1);
        if let Some(ledger) = carrier.as_ref().and_then(|carrier| carrier.carries(input)) {
            counts.carried = counts.carried.saturating_add(1);
            ledgers.push(ledger);
            continue;
        }
        let (ledger, written) = load_one(
            input,
            side,
            writer,
            mapper,
            run_id,
            context,
            &mut report,
            &mut counts,
        )
        .await?;
        if input.is_document_root() {
            carrier = written.and_then(|written| Carrier::of(input, written));
        }
        ledgers.push(ledger);
    }
    report.ledger = ledgers;
    report.resources = Some(counts);
    crate::etl::derive(settings, writer, &mut report, None).await?;
    Ok(report)
}

/// What a written composition read: the FHIRconnect reads and losses and the
/// OMOCL columns.
#[derive(Debug)]
struct Written {
    /// The elements the FHIRconnect run read, in the mapped resource and in
    /// every resource it reached by reference.
    reads: Vec<Location>,
    /// The losses the FHIRconnect run declared.
    warnings: Vec<Warning>,
    /// The nodes the OMOCL columns read.
    columns: Vec<omocl::resolve::program::ColumnRead>,
}

impl Written {
    /// Returns the ledger of `resource`, whose elements the run read at
    /// `reads`.
    fn ledger(&self, resource: &Value, reads: &[Location]) -> ResourceLedger {
        ledger::of(
            resource,
            Fate::Written {
                reads,
                warnings: &self.warnings,
                columns: &self.columns,
            },
        )
    }
}

/// The written Composition of a document Bundle and the entries its run read.
#[derive(Debug)]
struct Carrier {
    /// The document Bundle.
    bundle: Arc<Value>,
    /// What the Composition's composition read.
    written: Written,
}

impl Carrier {
    /// Returns the carrier of the document whose Composition `input` is, now
    /// that its composition is `written`.
    fn of(input: &InputResource, written: Written) -> Option<Self> {
        let bundle = Arc::clone(&input.bundle.as_ref()?.bundle);
        Some(Self { bundle, written })
    }

    /// Returns the ledger of `input` when it is an entry of this document that
    /// the Composition's run read, so it is carried in that composition.
    ///
    /// The run locates each element it read in a referenced resource by that
    /// resource's `<type>/<id>`; no specification governs counting such an
    /// entry as carried: our own design.
    fn carries(&self, input: &InputResource) -> Option<ResourceLedger> {
        let within = input.bundle.as_ref()?;
        if !Arc::ptr_eq(&within.bundle, &self.bundle) {
            return None;
        }
        let kind = resource_type(&input.resource)?;
        let id = input.resource.get("id").and_then(Value::as_str)?;
        let reference = format!("{kind}/{id}");
        let reads: Vec<Location> = self
            .written
            .reads
            .iter()
            .filter(|read| read.resource() == Some(reference.as_str()))
            .cloned()
            .collect();
        if reads.is_empty() {
            return None;
        }
        Some(self.written.ledger(&input.resource, &reads))
    }
}

/// Loads one resource, recording its outcome in `report` and `counts`, and
/// returns its element ledger, with what its composition read when it was
/// written.
///
/// # Errors
///
/// Returns [`RunError::Database`] when the CDM database stops the run.
#[expect(
    clippy::too_many_arguments,
    reason = "one resource meets every seam of the run, each a separate borrow of it"
)]
async fn load_one<M: Mapper>(
    input: &InputResource,
    side: &FhirSide<'_>,
    writer: &mut CdmWriter,
    mapper: &M,
    run_id: &RunId,
    context: MappingContext,
    report: &mut RunReport,
    counts: &mut Resources,
) -> Result<(ResourceLedger, Option<Written>), RunError> {
    let resource = &input.resource;
    let kind = resource_type(resource).unwrap_or_default();
    let refused = |report: &mut RunReport, source: Option<&Source>, reason: &str| {
        report.composition_refused(source, &Refusal::new(reason));
        ledger::of(resource, Fate::Refused(reason))
    };
    let source = match source_of(resource, kind) {
        Ok(source) => source,
        Err(reason) => {
            counts.refused = counts.refused.saturating_add(1);
            return Ok((refused(report, None, &reason), None));
        }
    };
    let (composition, template, warnings, reads) = match composition_of(side, input) {
        Outcome::Mapped {
            composition,
            template,
            warnings,
            reads,
        } => (composition, template, warnings, reads),
        Outcome::Unmapped(reason) => {
            counts.unmapped = counts.unmapped.saturating_add(1);
            report.composition_refused(Some(&source), &Refusal::new(reason.clone()));
            return Ok((ledger::of(resource, Fate::Unmapped(&reason)), None));
        }
        Outcome::Refused(reason) => {
            counts.refused = counts.refused.saturating_add(1);
            return Ok((refused(report, Some(&source), &reason), None));
        }
    };
    counts.mapped = counts.mapped.saturating_add(1);
    counts.losses = counts
        .losses
        .saturating_add(u64::try_from(warnings.len()).unwrap_or(u64::MAX));
    report.compositions.read = report.compositions.read.saturating_add(1);
    let Some(index) = side.programs.template(&template) else {
        let reason = format!("no template {} is loaded", template.as_str());
        return Ok((refused(report, Some(&source), &reason), None));
    };
    let canonical = match index.accept(composition) {
        Ok(canonical) => canonical,
        Err(error) => {
            let reason = ferrohealth_server::run::chain(&error);
            return Ok((refused(report, Some(&source), &reason), None));
        }
    };
    let graph = match mapper
        .map(&SourceComposition {
            source: source.clone(),
            composition: &canonical,
            template: index,
            visit: None,
            context,
        })
        .await
    {
        Ok(graph) => graph,
        Err(refusal) => {
            report.composition_refused(Some(&source), &refusal);
            return Ok((ledger::of(resource, Fate::Refused(refusal.reason())), None));
        }
    };
    let columns = match mapper.column_reads(index) {
        Ok(columns) => columns,
        Err(refusal) => {
            report.composition_refused(Some(&source), &refusal);
            return Ok((ledger::of(resource, Fate::Refused(refusal.reason())), None));
        }
    };
    let Some(origin) = origin_of(resource, kind) else {
        let reason = "the resource carries no id";
        return Ok((refused(report, Some(&source), reason), None));
    };
    match writer.commit(&graph, run_id, Some(&origin)).await {
        Ok(written) => {
            report.committed(&source, &written);
            let written = Written {
                reads,
                warnings,
                columns,
            };
            Ok((written.ledger(resource, &written.reads), Some(written)))
        }
        Err(error) if writer.is_closed() => Err(RunError::Database(error)),
        Err(error) => {
            report.engine_outcomes(Some(&source), graph.report());
            let ledger = refused(
                report,
                Some(&source),
                &ferrohealth_server::run::chain(&error),
            );
            Ok((ledger, None))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fhirconnect::engine::outcome::Location;
    use serde_json::{Value, json};

    use super::{Carrier, InBundle, InputResource, Written, source_of};

    /// Returns entry `entry` of `bundle` as the input reader hands it on.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn entry_of(bundle: &Arc<Value>, entry: usize) -> InputResource {
        InputResource {
            resource: bundle["entry"][entry]["resource"].clone(),
            bundle: Some(InBundle {
                bundle: Arc::clone(bundle),
                entry,
            }),
        }
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_document_carries_only_the_entries_its_composition_read() {
        let bundle = Arc::new(
            json!({"resourceType": "Bundle", "type": "document", "entry": [
                {"resource": {"resourceType": "Composition", "id": "doc-1"}},
                {"resource": {"resourceType": "Observation", "id": "o-1",
                              "valueString": "synthetic"}},
                {"resource": {"resourceType": "Patient", "id": "p-1"}}
            ]}),
        );
        let root = entry_of(&bundle, 0);
        assert!(root.is_document_root());
        assert!(!entry_of(&bundle, 1).is_document_root());
        let carrier = Carrier::of(
            &root,
            Written {
                reads: vec![
                    Location::default()
                        .with_fhir("Observation.valueString")
                        .with_openehr("/content/value")
                        .with_resource("Observation/o-1"),
                ],
                warnings: Vec::new(),
                columns: Vec::new(),
            },
        )
        .expect("the root came in a Bundle");
        let ledger = carrier
            .carries(&entry_of(&bundle, 1))
            .expect("the Composition read the Observation");
        assert_eq!("Observation/o-1", ledger.resource);
        assert!(
            carrier.carries(&entry_of(&bundle, 2)).is_none(),
            "the Patient was not read"
        );
        let other = Arc::new(Value::clone(&bundle));
        assert!(
            carrier.carries(&entry_of(&other, 1)).is_none(),
            "an entry of another Bundle is not carried"
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_resource_and_its_patient_share_the_derived_ehr() {
        let patient = source_of(&json!({"resourceType": "Patient", "id": "p-1"}), "Patient")
            .expect("a patient names itself");
        let condition = source_of(
            &json!({"resourceType": "Condition", "id": "c-1",
                    "subject": {"reference": "Patient/p-1"},
                    "meta": {"versionId": "3"}}),
            "Condition",
        )
        .expect("a condition names its subject");
        assert_eq!(patient.ehr_id(), condition.ehr_id());
        assert_ne!(
            patient.versioned_object_uid(),
            condition.versioned_object_uid()
        );
        assert!(
            condition
                .version_uid()
                .value()
                .ends_with("::ferrobridge.fhir::3")
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn the_derived_identifiers_are_stable_and_a_text_version_is_one() {
        let resource = json!({"resourceType": "Procedure", "id": "x",
                              "subject": {"reference": "Patient/p-1"},
                              "meta": {"versionId": "W/\"abc\""}});
        let first = source_of(&resource, "Procedure").expect("the procedure is named");
        let second = source_of(&resource, "Procedure").expect("the procedure is named");
        assert_eq!(first, second);
        assert!(
            first
                .version_uid()
                .value()
                .ends_with("::ferrobridge.fhir::1")
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_resource_without_an_id_or_a_subject_is_refused() {
        assert!(source_of(&json!({"resourceType": "Patient"}), "Patient").is_err());
        assert!(
            source_of(
                &json!({"resourceType": "Condition", "id": "c"}),
                "Condition"
            )
            .is_err()
        );
    }
}
