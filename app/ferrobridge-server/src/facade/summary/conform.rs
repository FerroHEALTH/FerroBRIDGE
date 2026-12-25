// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a patient summary conforms to the profile of its form, and which
//! entries keep it from conforming.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use eehrxf::document::form::Form;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::conform::Finding;
use eehrxf::receive::validation::ValidationError;
use fhir_types::codec::Value;
use http::StatusCode;

use super::PATIENT;
use super::Summary;
use super::internal;
use crate::facade::Facade;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::reply::Refusal;

/// The runs of `gathered` whose resource, or one it refers to, a finding
/// names; none when a finding names anything else, since leaving entries out
/// would then not make the document conform.
pub(super) fn broken_by(
    findings: &[Finding],
    object: &fhir_types::codec::Object,
    gathered: &BTreeMap<String, usize>,
) -> BTreeSet<usize> {
    let entries: Vec<&Value> = object
        .get("entry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let url = |entry: &Value| {
        entry
            .get("fullUrl")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut broken = BTreeSet::new();
    for finding in findings {
        let named = finding
            .location
            .strip_prefix("Bundle.entry[")
            .and_then(|rest| rest.split_once(']'))
            .and_then(|(position, _)| position.parse::<usize>().ok())
            .and_then(|position| entries.get(position))
            .and_then(|entry| url(entry));
        let Some(named) = named else {
            return BTreeSet::new();
        };
        let run = gathered.get(&named).copied().or_else(|| {
            entries
                .iter()
                .filter_map(|entry| Some((gathered.get(&url(entry)?)?, entry)))
                .find(|(_, entry)| refers_to(entry, &named))
                .map(|(run, _)| *run)
        });
        let Some(run) = run else {
            return BTreeSet::new();
        };
        broken.insert(run);
    }
    broken
}

/// Whether `value` holds the text `url`, as a reference to it does.
fn refers_to(value: &Value, url: &str) -> bool {
    value.as_str() == Some(url)
        || value
            .as_array()
            .is_some_and(|items| items.iter().any(|item| refers_to(item, url)))
        || value
            .as_object()
            .is_some_and(|object| object.values().any(|held| refers_to(held, url)))
}

/// The resource types of the document's entries but its `Composition`, its
/// `Patient` and the authors this server wrote, each once.
pub(super) fn entry_kinds(bundle: &fhir_types::codec::Object, authored: &[String]) -> Vec<String> {
    let mut kinds: Vec<String> = bundle
        .get("entry")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|entry| {
            entry
                .get("fullUrl")
                .and_then(Value::as_str)
                .is_none_or(|url| !authored.iter().any(|held| held == url))
        })
        .filter_map(|entry| entry.get("resource").and_then(Value::as_object))
        .filter_map(|resource| resource.get("resourceType").and_then(Value::as_str))
        .filter(|kind| !matches!(*kind, "Composition" | PATIENT))
        .map(str::to_owned)
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// Validates `object`, the document, against the `Bundle` profile of
/// `form` over the summary's packages, asking the `[terminology]` server the
/// bindings the packages cannot decide, and returns every finding that keeps
/// it from being served.
///
/// # Errors
///
/// The refusal of a document that breaks the document rules, and of a
/// terminology server or a package set that gives no answer.
pub(super) async fn findings(
    summary: &Summary,
    facade: &Facade,
    form: &Form,
    object: &fhir_types::codec::Object,
) -> Result<Vec<Finding>, Refusal> {
    let text = serde_json::to_string(object)
        .map_err(|error| internal(format!("the patient summary could not be encoded: {error}")))?;
    let document = ReceivedDocument::read(&text).map_err(|error| {
        tracing::warn!(
            profile = form.bundle,
            "a patient summary broke the document rules and was not served"
        );
        reply::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::Processing).diagnosing(format!(
                "the patient summary breaks the document rules: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })?;
    match document
        .validate(&summary.packages, form.bundle, facade.translator().client())
        .await
    {
        Ok(_) => Ok(Vec::new()),
        Err(ValidationError::NonConformant { findings }) => Ok(findings),
        Err(error @ ValidationError::Terminology { .. }) => Err(reply::refusal(
            StatusCode::BAD_GATEWAY,
            Issue::error(IssueType::Exception).diagnosing(error.to_string()),
        )),
        Err(error) => Err(internal(ferrohealth_server::run::chain(&error))),
    }
}

/// The `422` of a document of `form` that breaks its profile in `findings`.
pub(super) fn nonconformant(form: &Form, findings: &[Finding]) -> Refusal {
    tracing::warn!(
        findings = findings.len(),
        profile = form.bundle,
        "a patient summary broke its profile and was not served"
    );
    let issues: Vec<Issue> = findings
        .iter()
        .map(|finding| {
            Issue::error(IssueType::Processing)
                .diagnosing(format!("{}: {finding}", finding.profile))
                .at(finding.location.clone())
        })
        .collect();
    reply::refusals(StatusCode::UNPROCESSABLE_ENTITY, &issues, &[])
}
