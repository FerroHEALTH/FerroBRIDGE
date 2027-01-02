// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIRconnect operations on the wire, through the shipped run path.
//!
//! Every case here reads the REST API chapter of the FHIRconnect
//! specification (`engine/rest-api.adoc`, vendored at the pinned
//! specification commit under `docs/specs/fhirconnect/`), so the expectations
//! move with the pin.

mod answers;
mod display;
mod dose_steps;
mod earlier_medication;
pub(crate) mod hl7v2_document;
pub(crate) mod hl7v2_laboratory;
pub(crate) mod hl7v2_laboratory_out;
mod hl7v2_laboratory_time;
mod hl7v2_vaccination;
mod hl7v2_visit;
pub(crate) mod laboratory;
mod laboratory_documents;
mod laboratory_panels;
mod laboratory_read_back;
mod laboratory_times;
mod laboratory_written;
mod lane;
mod measured_names;
mod own_copy;
mod received_documents;
mod refusals;
mod round_trip;
mod several_medicines;
mod shared_sets;
mod shared_template;
mod standing;
mod terminology;
mod vaccination_facts;

use axum::Router;
use axum::body::Body;
use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::mappings;
use ferrobridge_server::operations::lane::OperationsLane;
use ferrobridge_server::state::AppState;
use ferrobridge_server::terminology::Translator;
use ferrohealth_health::registry::Registry;
use fhirconnect::operations::programs::ProgramSet;
use http::{Request, Response, StatusCode, header};
use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower::ServiceExt as _;

use crate::support;

/// The FHIR JSON media type both operations exchange.
const FHIR_JSON: &str = "application/fhir+json";

/// The media type the chapter defines for an unwrapped openEHR payload.
const OPENEHR_JSON: &str = "application/openehr+json";

/// The profile the synthetic context claims.
pub(crate) const PROFILE: &str =
    "http://example.org/fhir/StructureDefinition/ferrobridge-server-diagnose";

/// A synthetic context mapping over the testkit's diagnosis template.
const CONTEXT_FILE: &str = r#"grammar: FHIRConnect/v1.0.0
type: context
metadata:
  name: ferrobridge_server_diagnose.context
  version: 1.0.0
spec:
  system: FHIR
  version: R4
context:
  profile:
    url: "http://example.org/fhir/StructureDefinition/ferrobridge-server-diagnose"
  template:
    id: "ferrobridge.diagnose.v1"
  archetypes:
    - "ferrobridge_server_diagnose"
  start: "ferrobridge_server_diagnose"
"#;

/// A synthetic model mapping: the problem name and the subject.
const MODEL_FILE: &str = r#"grammar: FHIRConnect/v1.0.0
type: model
metadata:
  name: ferrobridge_server_diagnose
  version: 1.0.0
spec:
  system: FHIR
  version: R4
  openEhrConfig:
    archetype: openEHR-EHR-EVALUATION.problem_diagnosis.v1
  fhirConfig:
    structureDefinition: http://hl7.org/fhir/StructureDefinition/Condition

mappings:
  - name: "problemDiagnose"
    with:
      fhir: "$resource.code"
      openehr: "$archetype/data[at0001]/items[at0002]"
      type: "CODEABLECONCEPT"

  - name: "subject"
    unidirectional: "openehr->fhir"
    with:
      fhir: "$resource.subject"
    manual:
      - name: "subjectReference"
        fhir:
          - path: "reference"
            value: "Patient/synthetic-subject-0001"
"#;

/// Writes the synthetic mapping set into a temporary tree.
pub(crate) fn mapping_tree() -> Result<tempfile::TempDir, Box<dyn Error>> {
    mapping_tree_with(MODEL_FILE)
}

/// Writes the synthetic context with `model` as its model mapping into a
/// temporary tree.
fn mapping_tree_with(model: &str) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let mappings = root.path().join("mappings");
    let templates = root.path().join("templates");
    std::fs::create_dir_all(&mappings)?;
    std::fs::create_dir_all(&templates)?;
    std::fs::write(
        mappings.join("ferrobridge_server_diagnose.context.yml"),
        CONTEXT_FILE,
    )?;
    std::fs::write(mappings.join("ferrobridge_server_diagnose.yml"), model)?;
    std::fs::write(
        templates.join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    Ok(root)
}

/// Returns the application with the synthetic mapping set loaded.
fn app(root: &tempfile::TempDir) -> Result<Router, Box<dyn Error>> {
    app_with(root, Translator::default())
}

/// Returns the application with the mapping set under `root` loaded,
/// translating every `conceptmap` code through `translator`.
fn app_with(root: &tempfile::TempDir, translator: Translator) -> Result<Router, Box<dyn Error>> {
    let state = state_with(root, translator)?;
    Ok(ferrobridge_server::router(state, &server_settings()))
}

/// Returns the shipped set in `directory`, compiled against the templates in
/// `templates` as the operations lane loads it.
///
/// A set is loaded once for a process, since the load takes seconds, a case may
/// map many documents and a run changes nothing in the programs it reads.
fn shipped_set(directory: &str, templates: &str) -> Result<Arc<ProgramSet>, Box<dyn Error>> {
    static LOADED: Mutex<BTreeMap<(PathBuf, PathBuf), Arc<ProgramSet>>> =
        Mutex::new(BTreeMap::new());
    let settings = MappingSettings {
        directory: PathBuf::from(directory),
        templates: PathBuf::from(templates),
    };
    let key = (settings.directory.clone(), settings.templates.clone());
    let mut loaded = LOADED.lock().map_err(|_poisoned| "a load panicked")?;
    if let Some(programs) = loaded.get(&key) {
        return Ok(Arc::clone(programs));
    }
    let programs = Arc::new(mappings::load(&settings)?);
    loaded.insert(key, Arc::clone(&programs));
    Ok(programs)
}

/// Returns the state serving the mapping set under `root`, translating every
/// `conceptmap` code through `translator`.
fn state_with(
    root: &tempfile::TempDir,
    translator: Translator,
) -> Result<Arc<AppState>, Box<dyn Error>> {
    let settings = MappingSettings {
        directory: root.path().join("mappings"),
        templates: root.path().join("templates"),
    };
    let programs = mappings::load(&settings)?;
    let lane = OperationsLane::new(programs, "Device/ferrobridge-test")
        .with_composition_defaults(
            "FHIRconnect",
            Some(String::from("en")),
            Some(String::from("NL")),
        )
        .with_translator(translator);
    Ok(Arc::new(
        AppState::with_health(Registry::default()).serving_operations(lane),
    ))
}

/// Returns the application serving `lane`.
fn served_by(lane: OperationsLane) -> Router {
    let state = Arc::new(AppState::with_health(Registry::default()).serving_operations(lane));
    ferrobridge_server::router(state, &server_settings())
}

/// Returns server settings whose body ceiling admits a composition.
///
/// A clinical document is larger than the shared test ceiling, so the
/// operations run under the default one the server ships.
fn server_settings() -> ferrohealth_server::section::ServerSection {
    ferrohealth_server::section::ServerSection {
        body_limit: ferrohealth_config::units::ByteSize::from_bytes(1024 * 1024),
        ..support::settings()
    }
}

/// Sends `request` through `app` and reads the status, the content type and
/// the body.
async fn call(
    app: Router,
    request: Request<Body>,
) -> Result<(StatusCode, String, String), Box<dyn Error>> {
    let response: Response<Body> = app.oneshot(request).await?;
    let status = response.status();
    let media = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((status, media, String::from_utf8(bytes.to_vec())?))
}

/// Returns the synthetic `Condition` of the testkit inside a `collection`
/// Bundle claiming the synthetic profile.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bundle() -> Result<String, Box<dyn Error>> {
    let mut condition: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    if let Some(object) = condition.as_object_mut() {
        object.insert(
            String::from("meta"),
            serde_json::json!({ "profile": [PROFILE] }),
        );
    }
    Ok(serde_json::json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": [{ "resource": condition }],
    })
    .to_string())
}

/// Returns the composition string the first answered parameter carries.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn composition_text(answer: &serde_json::Value) -> Result<&str, Box<dyn Error>> {
    answer
        .get("parameter")
        .and_then(|parameter| parameter.get(0))
        .and_then(|first| first.get("valueString"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Box::<dyn Error>::from("the answer carries the composition"))
}

/// Maps the synthetic Bundle into a composition through `$toopenehr`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn composition(app: Router) -> Result<serde_json::Value, Box<dyn Error>> {
    let (status, _, body) = call(
        app,
        Request::post("/fhir/$toopenehr")
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(bundle()?))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let answer: serde_json::Value = serde_json::from_str(&body)?;
    let text = composition_text(&answer)?;
    let mut built: serde_json::Value = serde_json::from_str(text)?;
    if let Some(object) = built.as_object_mut() {
        object.insert(
            String::from("uid"),
            serde_json::json!({
                "_type": "OBJECT_VERSION_ID",
                "value": "d2b3c1a0-0000-4000-8000-000000000001::ferrobridge.example::1",
            }),
        );
    }
    Ok(built)
}
