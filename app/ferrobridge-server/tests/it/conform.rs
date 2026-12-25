// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The check a CDR makes at a commit, for every stub CDR the cases run over.
//!
//! A stub that takes every body lets a case pass for a write no CDR takes.
//! [`checked`] puts the check of a commit in front of whatever a case mounts: the
//! reference model, the openEHR terminology and the operational template, by the
//! validator of `openehr-sdt`, which `FerroEHR` runs too. ITS-REST 1.1.0 answers
//! content that fails it with `422` (`responses/422.yaml`).
//!
//! The templates are the ones the mapping set under test was compiled against, so
//! nothing is compiled twice.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON is what a CDR checks"
)]

use std::io::Write as _;
use std::sync::Arc;

use ferrobridge_server::facade::programs::Programs;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_sdt::flat::validation;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance;
use serde_json::Value;
use wiremock::matchers;
use wiremock::{Match, Mock, MockServer, Request, Respond, ResponseTemplate};

/// The code of `VERSION.lifecycle_state` "incomplete", whose content may lack
/// what is mandatory (RM 1.1.0 Common, §Incomplete Content).
const INCOMPLETE: &str = "553";

/// Before every mock a case mounts itself, whose priority is 5.
const FIRST: u8 = 1;

/// Has `cdr` check each composition it is sent against the templates `programs`
/// write under, as a CDR does at a commit.
///
/// A composition that does not conform is answered `422` with the reasons, and
/// whatever the case mounts answers any other. A composition of a template
/// `programs` do not know fails the case when `cdr` is dropped.
pub(crate) async fn checked(cdr: &MockServer, programs: &Programs) {
    let templates: Templates = programs
        .loaded()
        .iter()
        .map(|loaded| Arc::clone(loaded.index()))
        .collect();
    for (method, path) in [
        ("POST", "/ehr/[^/]+/composition$"),
        ("PUT", "/ehr/[^/]+/composition/[^/]+$"),
        ("POST", "/ehr/[^/]+/contribution$"),
    ] {
        Mock::given(matchers::method(method))
            .and(matchers::path_regex(path))
            .and(Unknown(Arc::clone(&templates)))
            .respond_with(ResponseTemplate::new(500))
            .with_priority(FIRST)
            .expect(0)
            .named("a composition of a template the stub CDR does not know")
            .mount(cdr)
            .await;
        Mock::given(matchers::method(method))
            .and(matchers::path_regex(path))
            .and(Refused(Arc::clone(&templates)))
            .respond_with(Refused(Arc::clone(&templates)))
            .with_priority(FIRST)
            .mount(cdr)
            .await;
    }
}

/// The compiled templates a stub CDR knows.
type Templates = Arc<[Arc<WebTemplateIndex>]>;

/// Matches a commit of a composition whose template is not among these.
struct Unknown(Templates);

impl Match for Unknown {
    fn matches(&self, request: &Request) -> bool {
        let unknown = sent(request)
            .iter()
            .filter(|(composition, _)| template_of(&self.0, composition).is_none())
            .inspect(|(composition, _)| {
                say(&format!(
                    "the stub CDR does not know the template {}",
                    named(composition)
                ));
            })
            .count();
        unknown > 0
    }
}

/// Matches a commit of a composition its template refuses, and answers it.
struct Refused(Templates);

impl Match for Refused {
    fn matches(&self, request: &Request) -> bool {
        !self.violations(request).is_empty()
    }
}

impl Respond for Refused {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let violations = self.violations(request);
        for (path, message) in &violations {
            say(&format!("the stub CDR refuses {path}: {message}"));
        }
        let violations: Vec<(&str, &str)> = violations
            .iter()
            .map(|(path, message)| (path.as_str(), message.as_str()))
            .collect();
        ferrobridge_testkit::stubs::its_rest::unprocessable_problem(
            "the composition does not conform to its template",
            &violations,
        )
    }
}

impl Refused {
    /// Returns what a CDR refuses in the compositions of `request`, each by its
    /// path.
    fn violations(&self, request: &Request) -> Vec<(String, String)> {
        sent(request)
            .iter()
            .filter_map(|(composition, incomplete)| {
                let template = template_of(&self.0, composition)?;
                Some(violations(composition, template, *incomplete))
            })
            .flatten()
            .collect()
    }
}

/// Returns what a CDR refuses in `composition` under `template`.
fn violations(
    composition: &Value,
    template: &WebTemplate,
    incomplete: bool,
) -> Vec<(String, String)> {
    let messages = if incomplete {
        let mut messages =
            rm_instance::validate_rm_and_terminology_incomplete_as(composition, "COMPOSITION");
        messages.extend(validation::validate_archetype_conformance_incomplete(
            composition,
            template,
        ));
        messages
    } else {
        match openehr_its::json::from_canonical_value::<Composition>(composition) {
            Ok(typed) => rm_instance::validate_composition_typed(&typed, template),
            Err(error) => return vec![(String::from("/"), error.to_string())],
        }
    };
    let template = &template.template_id;
    messages
        .into_iter()
        .map(|message| (format!("{template} {}", message.path), message.message))
        .collect()
}

/// Returns the compositions `request` commits, each with whether its version is
/// incomplete.
///
/// A version of another class, such as an `EHR_STATUS`, and one without data are
/// not a composition's.
fn sent(request: &Request) -> Vec<(Value, bool)> {
    let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
        return Vec::new();
    };
    if !request.url.path().ends_with("/contribution") {
        return vec![(body, false)];
    }
    body["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|version| version["data"]["_type"] == "COMPOSITION")
        .map(|version| {
            let state = &version["lifecycle_state"]["defining_code"]["code_string"];
            (version["data"].clone(), state == INCOMPLETE)
        })
        .collect()
}

/// Returns the template of `templates` that `composition` names.
fn template_of<'a>(templates: &'a Templates, composition: &Value) -> Option<&'a WebTemplate> {
    templates
        .iter()
        .map(|index| index.web_template())
        .find(|template| template.template_id == named(composition))
}

/// Returns the id of the template `composition` names, empty when it names none.
fn named(composition: &Value) -> &str {
    composition["archetype_details"]["template_id"]["value"]
        .as_str()
        .unwrap_or_default()
}

/// Writes `line` to the standard error, which the runner prints with a case that
/// fails.
fn say(line: &str) {
    let _written = writeln!(std::io::stderr(), "{line}");
}

/// Posts a composition of `template` that holds nothing else to `cdr`.
async fn posted(cdr: &MockServer, template: &str) -> Result<reqwest::Response, reqwest::Error> {
    let composition = serde_json::json!({
        "_type": "COMPOSITION",
        "archetype_details": {"template_id": {"value": template}},
    });
    reqwest::Client::new()
        .post(format!("{}/ehr/any/composition", cdr.uri()))
        .header("Content-Type", "application/json")
        .body(composition.to_string())
        .send()
        .await
}

#[tokio::test]
async fn a_composition_its_template_refuses_is_answered_with_the_reason()
-> Result<(), Box<dyn std::error::Error>> {
    let (cdr, _facade) = crate::ingest::facade().await?;
    let answer = posted(&cdr, "ferrobridge.diagnose.v1").await?;
    assert_eq!(422, answer.status().as_u16());
    let body: Value = serde_json::from_str(&answer.text().await?)?;
    assert!(
        body["errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty()),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_composition_of_an_unknown_template_fails_its_case()
-> Result<(), Box<dyn std::error::Error>> {
    let (cdr, _facade) = crate::ingest::facade().await?;
    posted(&cdr, "ferrobridge.unknown.v1").await?;
    let verified = tokio::spawn(async move { cdr.verify().await }).await;
    assert!(verified.is_err_and(|error| error.is_panic()));
    Ok(())
}
