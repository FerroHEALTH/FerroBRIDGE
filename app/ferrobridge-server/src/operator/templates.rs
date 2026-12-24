// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates of the running set.
//!
//! `GET /operator/templates` lists each template the running set compiled
//! against or a context names, with where it came from, its archetypes, the
//! contexts and OMOCL files that map it, and how the load took it. Fetching
//! the templates from the CDR again is a reload (`POST /operator/reload`),
//! which reads every template a context names afresh.
//!
//! `GET /operator/templates/{id}/example` answers a synthetic example
//! composition of a template the running set compiled against, in canonical
//! JSON, for the playground to offer as input.
//!
//! The composition is generated from the template's Web Template
//! (`WebTemplateIndex::example_composition`) and validated against it, so
//! `$tofhir` reads it as it reads a composition from the CDR. Every value
//! is synthetic. No specification governs the operator surface: our own
//! design.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::Path;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::Response;
use ferrobridge_operator_api::templates::{
    Held, HeldReason, OperationalTemplate, TemplateSource, TemplateState,
};
use openehr_mapping_core::diagnostic::Severity;
use openehr_mapping_core::header::archetype::ArchetypeId;
use openehr_mapping_core::template::PathError;

use super::refused::Refused;
use crate::mappings::compile::TemplateOrigin;
use crate::mappings::shipped::holds;
use crate::operator::Operator;
use crate::problem::Kind;

/// `GET /operator/templates/{id}/example`: the example composition of the
/// template `id`; `404` for a template the running set does not hold, and
/// `422` for one that has no example.
pub async fn example(State(operator): State<Arc<Operator>>, Path(id): Path<String>) -> Response {
    let snapshot = operator.snapshot();
    let Some(index) = snapshot.report().indexes().get(&id).cloned() else {
        return Refused::Problem(
            Kind::NotFound,
            "the running set holds no template of this id",
        )
        .into_response();
    };
    match tokio::task::spawn_blocking(move || index.example_composition()).await {
        Ok(Ok(composition)) => axum::Json(composition.into_value()).into_response(),
        Ok(Err(error)) => {
            if !matches!(error, PathError::NotComposition { .. }) {
                tracing::warn!(
                    error = ferrohealth_server::run::chain(&error),
                    "a template's example composition did not build"
                );
            }
            Refused::Problem(Kind::NoExample, "the template has no example composition")
                .into_response()
        }
        Err(error) => {
            tracing::error!(%error, "an example composition did not finish");
            Refused::Problem(Kind::NoExample, "the template has no example composition")
                .into_response()
        }
    }
}

/// `GET /operator/templates`: every template of the running set, in id
/// order.
pub async fn list(State(operator): State<Arc<Operator>>) -> Response {
    let snapshot = operator.snapshot();
    let report = snapshot.report();
    let mut ids: BTreeSet<String> = report
        .templates()
        .iter()
        .map(|template| template.id().to_owned())
        .collect();
    let contexts: Vec<(String, String, &std::path::Path)> = report
        .fhirconnect_sets()
        .iter()
        .flat_map(crate::mappings::compile::roots)
        .filter_map(|context| {
            crate::mappings::compile::template_of(context).map(|template| {
                (
                    template,
                    context.header().name().value().as_str().to_owned(),
                    context.file(),
                )
            })
        })
        .collect();
    ids.extend(contexts.iter().map(|(template, _, _)| template.clone()));
    let templates: Vec<OperationalTemplate> = ids
        .into_iter()
        .map(|id| {
            let naming: Vec<&(String, String, &std::path::Path)> = contexts
                .iter()
                .filter(|(template, _, _)| *template == id)
                .collect();
            let loaded = report
                .templates()
                .iter()
                .find(|template| template.id() == id);
            let archetypes = archetypes_of(report, &id);
            let mappings = mappings_of(report, &archetypes);
            let held = operator.holds.of(&id).map(held);
            let state = match loaded {
                None => TemplateState::Unavailable,
                Some(_) if held.is_some() => TemplateState::Waiting,
                Some(_) => state_of(report, naming.iter().map(|(_, _, file)| *file)),
            };
            let (source, file) = match loaded.map(crate::mappings::compile::TemplateEntry::origin) {
                Some(TemplateOrigin::Cdr) => (Some(TemplateSource::Cdr), None),
                Some(TemplateOrigin::Shipped) => (Some(TemplateSource::Shipped), None),
                Some(TemplateOrigin::File(path)) => (
                    Some(TemplateSource::Directory),
                    Some(super::snapshot::shown(operator.roots(), path)),
                ),
                None => (None, None),
            };
            OperationalTemplate {
                id,
                source,
                file,
                archetypes,
                contexts: naming.iter().map(|(_, name, _)| name.clone()).collect(),
                mappings,
                state,
                held,
            }
        })
        .collect();
    axum::Json(templates).into_response()
}

/// Returns `held` as the document names it.
fn held(held: holds::Held) -> Held {
    Held {
        reason: match held.fault {
            holds::Fault::Missing => HeldReason::Missing,
            holds::Fault::Differs => HeldReason::Differs,
            holds::Fault::Refused => HeldReason::Refused,
        },
        detail: held.detail,
        since: held.since.to_string(),
    }
}

/// Returns the archetypes the template `id` of `report` holds, sorted.
fn archetypes_of(report: &crate::check::Report, id: &str) -> Vec<String> {
    let Some(index) = report.indexes().get(id) else {
        return Vec::new();
    };
    // NOTE: no specification governs this: our own design; a node id that
    // is not an archetype id is an at-code, never an archetype the template holds.
    let found: BTreeSet<String> = index
        .nodes()
        .filter_map(|node| node.node_id())
        .filter(|node_id| node_id.parse::<ArchetypeId>().is_ok())
        .map(str::to_owned)
        .collect();
    found.into_iter().collect()
}

/// Returns the OMOCL files of `report` whose archetype is one of
/// `archetypes`, by `metadata.name`, sorted.
fn mappings_of(report: &crate::check::Report, archetypes: &[String]) -> Vec<String> {
    let mut names: Vec<String> = report
        .omocl_set()
        .into_iter()
        .flat_map(omocl::model::load::MappingSet::files)
        .filter(|file| archetypes.contains(&file.archetype.value().to_string()))
        .map(|file| file.header.name().value().as_str().to_owned())
        .collect();
    names.sort();
    names
}

/// Returns how the load took a template that loaded, from the diagnostics
/// about the context `files` that name it.
fn state_of<'a>(
    report: &crate::check::Report,
    files: impl Iterator<Item = &'a std::path::Path>,
) -> TemplateState {
    let files: Vec<&std::path::Path> = files.collect();
    let mut state = TemplateState::Compiled;
    for diagnostic in report.diagnostics() {
        if !files.contains(&diagnostic.file()) {
            continue;
        }
        if diagnostic.severity() == Severity::Error {
            return TemplateState::Errors;
        }
        state = TemplateState::Warnings;
    }
    state
}
