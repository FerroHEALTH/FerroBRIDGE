// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR R4 examples package through the facade, one case per context and
//! example of a resource type the context maps.
//!
//! Each example is created with the context's profile claimed and read back
//! from a `wiremock` CDR that keeps the composition it was sent. A case
//! passes when the read is an instance the R4 model admits, no element the
//! example carries comes back with another value (`PutGet`, over the leaves
//! [`ferrobridge_testkit::laws::declared`] compares), and a second create and
//! read of that answer gives it back unchanged. What a mapping does not reach
//! is lost, and is counted beside the verdict. An example of a type no
//! context maps is set aside by type, never failed. An example the claimed
//! profile requires the facade to refuse is an expected refusal below, each
//! with its citation, and passes only on that refusal. The identity, the
//! version and the subject are the facade's own and leave every comparison.
//! No specification governs the instrument: our own design.

mod e2e;

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::programs::Loaded;
use ferrobridge_server::facade::programs::Programs;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::state::AppState;
use ferrobridge_testkit::conformance::Case;
use ferrobridge_testkit::conformance::Corpus;
use ferrobridge_testkit::conformance::record_set_aside;
use ferrobridge_testkit::examples::Package;
use ferrobridge_testkit::fixtures;
use ferrohealth_health::registry::Registry;
use fhir_types::codec::Json;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::EHR_ID;
use super::VERSION_ONE;
use super::call;
use super::client;
use super::diagnostics_of;
use super::handle;
use super::server_settings;
use super::stub::COMMITTED;
use super::stub::COMPLETE;
use super::stub::mount_ehr;
use super::stub::mount_history;

/// A case whose create the profile it claims requires the facade to refuse.
#[derive(Debug, Clone, Copy)]
struct Refusal {
    /// The case id.
    id: &'static str,
    /// What one diagnostic of the refusal names.
    names: &'static str,
}

/// Every template a corpus context names, by id, with its operational template.
const TEMPLATES: [(&str, &str); 3] = [
    (fixtures::DIAGNOSE_TEMPLATE_ID, fixtures::DIAGNOSE_OPT),
    (fixtures::DIAGNOSES_TEMPLATE_ID, fixtures::DIAGNOSES_OPT),
    (
        fixtures::KDS_DIAGNOSE_TEMPLATE_ID,
        fixtures::KDS_DIAGNOSE_OPT,
    ),
];

/// The expected refusals: each passes when its create answers `422` with a
/// diagnostic naming what is refused, and fails on any other answer.
const REFUSALS: [Refusal; 3] = [
    // NOTE: FHIRconnect v1.0.0 DV_CODED_TEXT.adoc §CodeableConcept, the code is
    // KDS_Diagnose's DV_CODED_TEXT, whose defining_code is 1..1 from coding.
    Refusal {
        id: "kds_diagnose/Condition-example2.json",
        names: "defining_code",
    },
    // NOTE: FHIR R4 Security Labels: the example has a label in meta.security, and the record has no
    // place for one, so a create would lose who may read it (#3355).
    Refusal {
        id: "ferrobridge_facade/Condition-f202.json",
        names: "Condition.meta.security",
    },
    Refusal {
        id: "kds_diagnose/Condition-f202.json",
        names: "Condition.meta.security",
    },
];

/// The examples that state in words when the illness ended, which
/// `EVALUATION.problem_diagnosis.v1` holds as a date alone (at0030): the
/// diagnosis is stored, and the answer names the element (#3157).
const NAMED: [(&str, &str); 4] = [
    (
        "ferrobridge_facade/Condition-f201.json",
        "Condition.abatement",
    ),
    (
        "ferrobridge_facade/Condition-f204.json",
        "Condition.abatement",
    ),
    ("kds_diagnose/Condition-f201.json", "Condition.abatement"),
    ("kds_diagnose/Condition-f204.json", "Condition.abatement"),
];

/// The rows that give the two statuses of a `Condition` a place in the suite's
/// own mapping, which the examples state and the other cases do not.
const STATUS_ROWS: &str = r#"
  - name: "clinicalStatus"
    with:
      fhir: "$resource.clinicalStatus"
      openehr: "$archetype/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0003]"
      type: "CODEABLECONCEPT"

  - name: "verificationStatus"
    with:
      fhir: "$resource.verificationStatus"
      openehr: "$archetype/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0004]"
      type: "CODEABLECONCEPT"
"#;

/// Writes the suite's own mapping into `directory`, with [`STATUS_ROWS`].
fn write_suite(directory: &Path) -> Result<(), Box<dyn Error>> {
    for entry in std::fs::read_dir(super::FIXTURES)? {
        let entry = entry?;
        let mut text = std::fs::read_to_string(entry.path())?;
        if entry.file_name() == "ferrobridge_facade.yml" {
            text.push_str(STATUS_ROWS);
        }
        std::fs::write(directory.join(entry.file_name()), text)?;
    }
    Ok(())
}

/// Why a round trip stopped.
#[derive(Debug)]
enum Stopped {
    /// The create answered another status than `201`.
    Create {
        /// The status the create answered.
        status: StatusCode,
        /// The diagnostics of the answer.
        diagnostics: Vec<String>,
    },
    /// Anything else, described.
    Other(String),
}

impl fmt::Display for Stopped {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create {
                status,
                diagnostics,
            } => write!(
                formatter,
                "the create answered {status}: {}",
                diagnostics.join("; ")
            ),
            Self::Other(reason) => formatter.write_str(reason),
        }
    }
}

impl From<String> for Stopped {
    fn from(reason: String) -> Self {
        Self::Other(reason)
    }
}

impl From<&str> for Stopped {
    fn from(reason: &str) -> Self {
        Self::Other(reason.to_owned())
    }
}

/// A context the examples are run through.
#[derive(Debug, Clone, Copy)]
enum Context {
    /// The suite's own context over the synthetic diagnosis template.
    Suite,
    /// The KDS diagnosis context over the published `KDS_Diagnose` template.
    Kds,
}

impl Context {
    /// Every context, in the order the cases are reported.
    const ALL: [Self; 2] = [Self::Suite, Self::Kds];

    /// Returns the name that opens the context's case ids.
    const fn id(self) -> &'static str {
        match self {
            Self::Suite => "ferrobridge_facade",
            Self::Kds => "kds_diagnose",
        }
    }

    /// Returns the profile the context claims.
    const fn profile(self) -> &'static str {
        match self {
            Self::Suite => super::PROFILE,
            Self::Kds => crate::kds::PROFILE,
        }
    }

    /// Returns the facade settings the context runs with.
    fn settings(self) -> Settings {
        match self {
            Self::Suite => super::settings(),
            Self::Kds => Settings {
                language: String::from("de"),
                territory: String::from("DE"),
                ..super::settings()
            },
        }
    }
}

/// One context compiled once, with the settings every case of it runs with.
struct Compiled {
    /// The context.
    context: Context,
    /// The compiled program and its template index.
    loaded: Vec<Loaded>,
}

impl Compiled {
    /// Returns the resource types the context maps.
    fn serves(&self, resource_type: &str) -> bool {
        self.loaded
            .iter()
            .any(|entry| entry.program().resource().as_str() == resource_type)
    }
}

/// Compiles `context` against a stub CDR that serves its template.
async fn compile(context: Context) -> Result<Compiled, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    for (id, opt) in TEMPLATES {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(&cdr)
            .await;
    }
    let directory = tempfile::tempdir()?;
    match context {
        Context::Suite => write_suite(directory.path())?,
        Context::Kds => crate::kds::write_mappings(directory.path())?,
    }
    let set = programs::read_set(directory.path())?;
    let templates =
        programs::fetch_templates(std::slice::from_ref(&set), &client(&cdr), None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    Ok(Compiled {
        context,
        loaded: compiled.loaded().to_vec(),
    })
}

/// The stub CDR half that keeps the composition a create sends and echoes it.
struct Keep {
    /// The composition last sent.
    kept: Arc<Mutex<Option<String>>>,
}

impl wiremock::Respond for Keep {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        let Ok(mut kept) = self.kept.lock() else {
            return ResponseTemplate::new(500);
        };
        *kept = Some(body.clone());
        ResponseTemplate::new(201)
            .insert_header("ETag", format!("W/\"{VERSION_ONE}\""))
            .insert_header("Content-Type", "application/json")
            .set_body_string(body)
    }
}

/// The stub CDR half that answers every composition read with the kept one.
struct Serve {
    /// The composition the create kept.
    kept: Arc<Mutex<Option<String>>>,
}

impl wiremock::Respond for Serve {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        let Ok(kept) = self.kept.lock() else {
            return ResponseTemplate::new(500);
        };
        match kept.as_ref() {
            Some(body) => {
                let Ok(composition) = serde_json::from_str(body) else {
                    return ResponseTemplate::new(500);
                };
                ferrobridge_testkit::stubs::its_rest::retrieved(
                    &ferrobridge_testkit::stubs::its_rest::version_body(
                        VERSION_ONE,
                        COMPLETE,
                        COMMITTED,
                        Some(&composition),
                    ),
                )
            }
            None => ResponseTemplate::new(404),
        }
    }
}

/// Returns `resource` with `profile` as the one profile it claims.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn claiming(resource: &serde_json::Value, profile: &str) -> serde_json::Value {
    let mut claimed = resource.clone();
    claimed["meta"]["profile"] = serde_json::json!([profile]);
    claimed
}

/// Returns the application over a fresh facade that runs `compiled` over `cdr`, which
/// answers for the identity source too.
async fn app_of(compiled: &Compiled, cdr: &MockServer) -> axum::Router {
    let settings = crate::support::served_identity(cdr, compiled.context.settings()).await;
    let facade = Arc::new(Facade::new(
        Programs::new(compiled.loaded.clone()),
        handle(&Arc::new(MemoryStore::default())),
        client(cdr),
        settings,
    ));
    let state = AppState::with_health(Registry::default()).with_facade(facade);
    ferrobridge_server::router(Arc::new(state), &server_settings())
}

/// Returns why the answer to `resource` does not name `path`, or a part of it, as
/// what the record is stored without, if it does not.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn unnamed(
    compiled: &Compiled,
    resource: &serde_json::Value,
    path: &str,
) -> Result<Option<String>, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    let resource_type = resource["resourceType"].as_str().unwrap_or_default();
    let request = Request::post(format!("/fhir/{resource_type}/$validate"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(
            claiming(resource, compiled.context.profile()).to_string(),
        ))?;
    let (status, body) = call(app_of(compiled, &cdr).await, request).await?;
    let named = body["issue"].as_array().into_iter().flatten().any(|issue| {
        issue["severity"] == "warning"
            && issue["expression"][0]
                .as_str()
                .is_some_and(|named| named == path || named.starts_with(&format!("{path}.")))
    });
    Ok((status != StatusCode::OK || !named)
        .then(|| format!("the answer {status} does not name {path}: {body}")))
}

/// Creates `resource` through a fresh facade over a fresh stub CDR and reads
/// it back, or answers why the trip stopped.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn trip(
    compiled: &Compiled,
    resource: &serde_json::Value,
) -> Result<serde_json::Value, Stopped> {
    let cdr = MockServer::start().await;
    crate::conform::checked(&cdr, &Programs::new(compiled.loaded.clone())).await;
    mount_ehr(&cdr).await;
    let kept = Arc::new(Mutex::new(None));
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/composition")))
        .respond_with(Keep {
            kept: Arc::clone(&kept),
        })
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/versioned_composition/[^/]+/version(/.+)?$"
        )))
        .respond_with(Serve { kept })
        .mount(&cdr)
        .await;
    mount_history(&cdr, &[VERSION_ONE], COMMITTED).await;
    let app = app_of(compiled, &cdr).await;
    // NOTE: #3398, https://github.com/LukeMathWalker/wiremock-rs/issues/180: a stub
    // server dropped on a spent cooperative budget blocks its test for good.
    tokio::task::yield_now().await;
    let resource_type = resource["resourceType"].as_str().unwrap_or_default();
    let claimed = claiming(resource, compiled.context.profile());
    let create = Request::post(format!("/fhir/{resource_type}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(claimed.to_string()))
        .map_err(|error| format!("the create request does not build: {error}"))?;
    let (status, created) = call(app.clone(), create)
        .await
        .map_err(|error| format!("the create did not answer: {error}"))?;
    if status != StatusCode::CREATED {
        return Err(Stopped::Create {
            status,
            diagnostics: diagnostics_of(&created)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        });
    }
    let id = created["id"]
        .as_str()
        .ok_or("the created resource carries no id")?;
    let read = Request::get(format!("/fhir/{resource_type}/{id}"))
        .body(Body::empty())
        .map_err(|error| format!("the read request does not build: {error}"))?;
    let (status, body) = call(app, read)
        .await
        .map_err(|error| format!("the read did not answer: {error}"))?;
    if status != StatusCode::OK {
        return Err(format!(
            "the read answered {status}: {}",
            diagnostics_of(&body).join("; ")
        )
        .into());
    }
    Ok(body)
}

/// Returns `document` without what the facade writes of its own.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn compared(document: &serde_json::Value) -> serde_json::Value {
    // NOTE: no specification governs this: our own design, the identity, the
    // version and the subject are the facade's, so they leave the comparison.
    let mut stripped = document.clone();
    if let Some(object) = stripped.as_object_mut() {
        object.remove("id");
        object.remove("meta");
        object.remove("subject");
    }
    stripped
}

/// Returns why `read` is no instance the R4 model admits, if it is not.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn invalid(read: &serde_json::Value) -> Option<String> {
    let document = fhir_types::codec::Value::from_serde_json(read.clone());
    let mut path = fhir_types::codec::Path::root("Resource");
    fhir_types::codec::expect_object(&document, &path)
        .and_then(|object| fhir_types::r4::resource::Resource::from_json(object, &mut path))
        .err()
        .map(|error| format!("the read is no R4 instance: {error}"))
}

/// Returns the first entry of `list` in a declared set, if it has one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn first(set: &serde_json::Value, list: &str) -> Option<String> {
    set[list]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Runs an expected refusal and returns its verdict.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn refused(
    compiled: &Compiled,
    id: String,
    resource: &serde_json::Value,
    refusal: Refusal,
) -> Case {
    match trip(compiled, resource).await {
        Err(Stopped::Create {
            status,
            diagnostics,
        }) if status == StatusCode::UNPROCESSABLE_ENTITY => {
            if diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains(refusal.names))
            {
                Case::pass(id)
            } else {
                Case::fail(
                    id,
                    format!(
                        "the expected refusal names no {}: {}",
                        refusal.names,
                        diagnostics.join("; ")
                    ),
                )
            }
        }
        Err(stopped) => Case::fail(
            id,
            format!("an expected refusal stopped otherwise: {stopped}"),
        ),
        Ok(_) => Case::fail(id, "an expected refusal was created and read back"),
    }
}

/// Runs one example through one context and returns its verdict.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn case(compiled: &Compiled, id: String, resource: &serde_json::Value) -> Case {
    if let Some(refusal) = REFUSALS.iter().find(|refusal| refusal.id == id) {
        return refused(compiled, id, resource, *refusal).await;
    }
    let read = match trip(compiled, resource).await {
        Ok(read) => read,
        Err(reason) => return Case::fail(id, reason.to_string()),
    };
    if let Some(reason) = invalid(&read) {
        return Case::fail(id, reason);
    }
    if let Some((_, path)) = NAMED.iter().find(|(named, _)| *named == id) {
        match unnamed(compiled, resource, path).await {
            Ok(None) => {}
            Ok(Some(reason)) => return Case::fail(id, reason),
            Err(error) => return Case::fail(id, format!("the dry run did not answer: {error}")),
        }
    }
    let putget =
        ferrobridge_testkit::laws::declared(&[], &[], &compared(resource), &compared(&read));
    let outcomes: BTreeMap<String, usize> = ["lost", "added"]
        .into_iter()
        .map(|list| {
            let count = putget[list].as_array().map_or(0, Vec::len);
            (String::from(list), count)
        })
        .collect();
    if let Some(changed) = first(&putget, "changed") {
        return Case::fail(id, format!("PutGet changes {changed}")).with_outcomes(outcomes);
    }
    let again = match trip(compiled, &read).await {
        Ok(again) => again,
        Err(reason) => {
            return Case::fail(id, format!("the second round trip: {reason}"))
                .with_outcomes(outcomes);
        }
    };
    let moved = ferrobridge_testkit::laws::declared(&[], &[], &compared(&read), &compared(&again));
    let difference = ["lost", "added", "changed"]
        .into_iter()
        .find_map(|list| first(&moved, list).map(|row| format!("{list} {row}")));
    match difference {
        Some(row) => {
            Case::fail(id, format!("the second round trip moved: {row}")).with_outcomes(outcomes)
        }
        None => Case::pass(id).with_outcomes(outcomes),
    }
}

/// Whether the R4 examples are on disk, or why the corpus skips.
#[expect(
    clippy::print_stderr,
    reason = "a corpus whose build-time package is absent says it skipped"
)]
fn fetched() -> bool {
    let present = Package::R4.fetched();
    if !present {
        eprintln!(
            "skipped: {} is fetched at build time; run scripts/vendor/fhir-packages.sh --build-time",
            Package::R4
        );
    }
    present
}

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn conformance_the_fhir_r4_examples_hold_their_facade_pass_list() -> Result<(), Box<dyn Error>>
{
    if !fetched() {
        return Ok(());
    }
    let mut contexts = Vec::new();
    for context in Context::ALL {
        contexts.push(compile(context).await?);
    }
    let mut cases = Vec::new();
    let mut set_aside: BTreeMap<String, usize> = BTreeMap::new();
    for file in Package::R4.resources()? {
        let name = file
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or("an example file has a UTF-8 name")?
            .to_owned();
        let resource: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        let resource_type = resource["resourceType"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let serving: Vec<&Compiled> = contexts
            .iter()
            .filter(|c| c.serves(&resource_type))
            .collect();
        if serving.is_empty() {
            *set_aside.entry(resource_type).or_default() += 1;
            continue;
        }
        for compiled in serving {
            cases.push(
                case(
                    compiled,
                    format!("{}/{name}", compiled.context.id()),
                    &resource,
                )
                .await,
            );
        }
    }
    assert!(
        !cases.is_empty(),
        "no R4 example is of a type a context maps"
    );
    for refusal in REFUSALS {
        assert!(
            cases.iter().any(|case| case.id() == refusal.id),
            "the expected refusal {} is no case of the corpus",
            refusal.id
        );
    }
    for (named, _) in NAMED {
        assert!(
            cases.iter().any(|case| case.id() == named),
            "the example {named} is no case of the corpus"
        );
    }
    let outcome = record_set_aside(Corpus::FhirR4Facade, &cases, &set_aside)?;
    assert!(
        outcome.regressed.is_empty(),
        "cases the {} pass list records no longer pass: {:?}",
        Corpus::FhirR4Facade,
        outcome.regressed
    );
    Ok(())
}
