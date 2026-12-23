// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mappings' and the versions' fixtures, after the canvas: the running
//! set's files with the last load, one OMOCL file's text, program and
//! graph, and the revisions of the console files. Every name, code and path
//! is invented.

use std::sync::{Arc, Mutex, PoisonError};

use ferrobridge_operator_api::operator::{
    Counts, EngineState, Language, Listed, LoadReport, MappingState, Omocl, Owner,
};
use ferrobridge_operator_api::programs::{
    Edge, Facts, Field, Graph, Health, Node, NodeKind, Operation, Program, Step,
};
use ferrobridge_operator_api::revisions::{
    FileChange, FileDiff, Origin, Revision, RevisionDiff, Revisions,
};
use openehr_mapping_core::diagnostic::Diagnostic;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The OMOCL file the file pages show.
pub(super) const FILE: &str = "omocl/body_temperature.yml";

/// The text of [`FILE`].
const SOURCE: &str = "grammar: OMOCL/v1.0.0
type: model
metadata:
  name: body_temperature
  version: 1.2.0
spec:
  system: OMOP
  version: 5.4
openEhrConfig:
  archetype: openEHR-EHR-OBSERVATION.body_temperature.v2
mappings:
  - type: \"Measurement\"
    measurement_concept:
      code: 3020891
    value_as_number:
      path: \"/data[at0002]/events[at0003]/data[at0001]/items[at0004]\"
    unit_concept:
      path: \"/data[at0002]/events[at0003]/data[at0001]/items[at0004]/units\"
      map: ucum
    measurement_datetime:
      path: \"/data[at0002]/events[at0003]/time\"
    measurement_type_concept:
      code: 32817
";

/// The console file two people change at once: each save the bridge takes is
/// the text and the digest it serves from then on.
const SHARED: &str = "omocl/lab_result.yml";

/// The text of [`SHARED`] with how many saves it took.
#[derive(Debug, Clone)]
struct Shared(Arc<Mutex<(u32, String)>>);

impl Shared {
    /// The file as it was before any save.
    fn new() -> Self {
        let text = String::from(
            "grammar: OMOCL/v1.0.0\ntype: model\nmetadata:\n  name: lab_result\n  version: 1.0.0\n",
        );
        Self(Arc::new(Mutex::new((0, text))))
    }

    /// The digest of the text after `saves` saves, as a quoted entity tag.
    fn tag(saves: u32) -> String {
        format!("\"{saves:08x}{}\"", "5e".repeat(28))
    }
}

impl Respond for Shared {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if request.method != http::Method::PUT {
            return ResponseTemplate::new(200)
                .insert_header("etag", Self::tag(held.0))
                .set_body_raw(held.1.clone(), "application/yaml");
        }
        let named = request
            .headers
            .get("if-match")
            .and_then(|value| value.to_str().ok());
        if named != Some(Self::tag(held.0).as_str()) {
            return ResponseTemplate::new(412).set_body_raw(
                r#"{"type":"about:blank","title":"Precondition Failed","status":412}"#,
                "application/problem+json",
            );
        }
        *held = (
            held.0 + 1,
            String::from_utf8_lossy(&request.body).into_owned(),
        );
        ResponseTemplate::new(200).set_body_json(clean())
    }
}

/// One diagnostic in its serde form.
#[expect(
    clippy::expect_used,
    reason = "each fixture diagnostic is written in its valid serde form, with a code of lowercase words"
)]
fn diagnostic(file: &str, line: u64, severity: &str, code: &str, message: &str) -> Diagnostic {
    serde_json::from_str(&format!(
        r#"{{"file":"{file}","line":{line},"column":7,"severity":"{severity}","code":"{code}","message":"{message}","mapping":null,"model_path":[]}}"#
    ))
    .expect("the fixture diagnostic should read")
}

/// The diagnostics of the last load.
fn diagnostics() -> Vec<Diagnostic> {
    vec![
        diagnostic(
            FILE,
            17,
            "error",
            "required-column",
            "unit_concept_id is required, and the path can be empty.",
        ),
        diagnostic(
            "omocl/lab_result.yml",
            42,
            "warning",
            "concept-zero",
            "value_as_concept_id maps to concept 0 for some codes of the last run.",
        ),
        diagnostic(
            "omocl/lab_result.yml",
            57,
            "warning",
            "optional-path",
            "range_high is read from a path the template marks optional.",
        ),
    ]
}

/// One listed file: path, language, kind, name, owner, state, template and
/// targets.
type Fixture = (
    &'static str,
    Language,
    Option<&'static str>,
    Option<&'static str>,
    Owner,
    MappingState,
    &'static str,
    &'static [&'static str],
);

/// The files of the running set.
const FILES: [Fixture; 10] = [
    (
        "fhirconnect/vital_signs.context.yml",
        Language::Fhirconnect,
        Some("context"),
        Some("vital_signs"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.vital_signs.v1",
        &["Observation"],
    ),
    (
        FILE,
        Language::Omocl,
        Some("mapping"),
        Some("body_temperature"),
        Owner::Console,
        MappingState::Errors,
        "acme.vital_signs.v1",
        &["measurement"],
    ),
    (
        "omocl/lab_result.yml",
        Language::Omocl,
        Some("mapping"),
        Some("lab_result"),
        Owner::Console,
        MappingState::Warnings,
        "acme.lab_report.v2",
        &["measurement"],
    ),
    (
        "fhirconnect/models/blood_pressure.yml",
        Language::Fhirconnect,
        Some("model"),
        Some("blood_pressure"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.vital_signs.v1",
        &["Observation"],
    ),
    (
        "fhirconnect/problem.context.yml",
        Language::Fhirconnect,
        Some("context"),
        Some("problem_list"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.problem_list.v1",
        &["Condition"],
    ),
    (
        "fhirconnect/medication.context.yml",
        Language::Fhirconnect,
        Some("context"),
        Some("medication_order"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.medication.v1",
        &["MedicationRequest"],
    ),
    (
        "fhirconnect/allergy.context.yml",
        Language::Fhirconnect,
        Some("context"),
        Some("allergy"),
        Owner::Console,
        MappingState::Running,
        "acme.allergies.v1",
        &["AllergyIntolerance"],
    ),
    (
        "omocl/person_data.yml",
        Language::Omocl,
        Some("mapping"),
        Some("person"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.demographics.v1",
        &["person"],
    ),
    (
        "fhirconnect/encounter.search.yml",
        Language::Fhirconnect,
        Some("search"),
        None,
        Owner::Provisioned,
        MappingState::Unused,
        "",
        &[],
    ),
    (
        "fhirconnect/encounter.context.yml",
        Language::Fhirconnect,
        Some("context"),
        Some("encounter"),
        Owner::Provisioned,
        MappingState::Running,
        "acme.encounter.v1",
        &["Encounter"],
    ),
];

/// Every file of the running set as `GET /operator/mappings` lists it.
pub(super) fn listing() -> Vec<Listed> {
    let all = diagnostics();
    FILES
        .iter()
        .enumerate()
        .map(
            |(index, &(path, language, kind, name, owner, state, template, targets))| Listed {
                path: path.to_owned(),
                language,
                kind: kind.map(str::to_owned),
                sha256: format!("{index:02x}{}", "9f2c41a07e".repeat(6) + "ab"),
                owner,
                read_only: owner == Owner::Provisioned,
                diagnostics: all
                    .iter()
                    .filter(|diagnostic| diagnostic.file() == std::path::Path::new(path))
                    .cloned()
                    .collect(),
                name: name.map(str::to_owned),
                state,
                templates: if template.is_empty() {
                    Vec::new()
                } else {
                    vec![template.to_owned()]
                },
                targets: targets.iter().map(|&target| target.to_owned()).collect(),
                used_by: name.map_or_else(Vec::new, |name| vec![name.to_owned()]),
                records_today: (language == Language::Fhirconnect && state != MappingState::Unused)
                    .then_some(1_204 + 37 * u64::try_from(index).unwrap_or(0)),
                rows_last_run: (language == Language::Omocl).then_some(2_104),
            },
        )
        .collect()
}

/// How much the load read.
const fn counts() -> Counts {
    Counts {
        fhirconnect_files: 7,
        contexts: 5,
        programs: 5,
        templates: 6,
        omocl_files: 3,
    }
}

/// The running load.
fn state() -> EngineState {
    EngineState {
        contexts: crate::test_pages::contexts(),
        templates: Vec::new(),
        omocl: Omocl {
            files: vec![FILE.to_owned()],
            valid: false,
        },
        counts: counts(),
        diagnostics: diagnostics(),
    }
}

/// One step of [`program`].
fn step(operation: Operation, source: &str, target: &str, detail: Option<&str>) -> Step {
    Step {
        operation,
        source: (!source.is_empty()).then(|| source.to_owned()),
        target: (!target.is_empty()).then(|| target.to_owned()),
        detail: detail.map(str::to_owned),
        mapping: None,
    }
}

/// The compiled program of [`FILE`].
fn program() -> Program {
    Program {
        path: FILE.to_owned(),
        language: Language::Omocl,
        name: String::from("body_temperature"),
        templates: vec![String::from("acme.vital_signs.v1")],
        targets: vec![String::from("measurement")],
        used_by: vec![String::from("body_temperature")],
        compiled: String::from("2026-12-18T08:02:00Z"),
        steps: vec![
            step(
                Operation::Select,
                "openEHR-EHR-OBSERVATION.body_temperature.v2",
                "",
                Some("each OBSERVATION"),
            ),
            step(
                Operation::Read,
                "/data/events/time",
                "measurement_datetime",
                None,
            ),
            step(
                Operation::Read,
                "/data/events/data/items[at0004]/value/magnitude",
                "value_as_number",
                None,
            ),
            step(
                Operation::LookUp,
                "/data/events/data/items[at0004]/value/units",
                "unit_concept_id",
                Some("UCUM"),
            ),
            step(
                Operation::Set,
                "",
                "measurement_type_concept_id",
                Some("32817"),
            ),
            step(Operation::Check, "", "unit_concept_id", Some("required")),
            step(
                Operation::Write,
                "",
                "measurement",
                Some("one row per event"),
            ),
        ],
        facts: Facts {
            reads: 3,
            writes: 5,
            lookups: 1,
        },
    }
}

/// One source path and the target path it maps to.
fn field(source: &str, target: &str) -> Field {
    Field {
        source: source.to_owned(),
        target: target.to_owned(),
    }
}

/// The graph of [`FILE`], as the bridge derives it from [`program`]: the
/// template it reads, its mapping with two open failures, the units it looks
/// up and the table it writes.
fn graph() -> Graph {
    let edge = |from: &str, to: &str, issues| Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        issues,
    };
    Graph {
        path: FILE.to_owned(),
        nodes: vec![
            Node {
                id: String::from("source:acme.vital_signs.v1"),
                kind: NodeKind::Source,
                title: String::from("acme.vital_signs.v1"),
                fields: Vec::new(),
                count: None,
                issues: 0,
                health: Health::Ok,
            },
            Node {
                id: String::from("mapping:body_temperature"),
                kind: NodeKind::Mapping,
                title: String::from("body_temperature"),
                fields: vec![
                    field("/data/events/time", "measurement_datetime"),
                    field(
                        "/data/events/data/items[at0004]/value/magnitude",
                        "value_as_number",
                    ),
                    field(
                        "/data/events/data/items[at0004]/value/units",
                        "unit_concept_id",
                    ),
                ],
                count: Some(3_584),
                issues: 2,
                health: Health::Warning,
            },
            Node {
                id: String::from("terminology"),
                kind: NodeKind::Terminology,
                title: String::from("UCUM"),
                fields: vec![field(
                    "/data/events/data/items[at0004]/value/units",
                    "unit_concept_id",
                )],
                count: None,
                issues: 0,
                health: Health::Ok,
            },
            Node {
                id: String::from("target:measurement"),
                kind: NodeKind::OmopTarget,
                title: String::from("measurement"),
                fields: Vec::new(),
                count: Some(3_584),
                issues: 2,
                health: Health::Warning,
            },
        ],
        edges: vec![
            edge("source:acme.vital_signs.v1", "mapping:body_temperature", 0),
            edge("mapping:body_temperature", "terminology", 0),
            edge("mapping:body_temperature", "target:measurement", 2),
        ],
    }
}

/// One revision: id, origin, reason, author, time and whether it ran.
type RevisionFixture = (
    &'static str,
    Origin,
    &'static str,
    &'static str,
    &'static str,
    bool,
);

/// The revisions, newest first.
const REVISIONS: [RevisionFixture; 6] = [
    (
        "14",
        Origin::Import,
        "acme-mappings-2026-12.zip",
        "sam.example",
        "2026-12-18T09:14:00Z",
        false,
    ),
    (
        "13",
        Origin::Save,
        "Default unit to Celsius",
        "sam.example",
        "2026-12-16T14:02:00Z",
        true,
    ),
    (
        "12",
        Origin::Save,
        "Add oxygen saturation",
        "rae.sample",
        "2026-12-12T11:40:00Z",
        true,
    ),
    (
        "10",
        Origin::Save,
        "LOINC code for pulse",
        "rae.sample",
        "2026-12-04T16:21:00Z",
        true,
    ),
    (
        "9",
        Origin::Apply,
        "Undo the lab result change",
        "sam.example",
        "2026-12-02T10:05:00Z",
        true,
    ),
    (
        "1",
        Origin::Baseline,
        "The console files before the first change",
        "-",
        "2026-11-03T08:00:00Z",
        true,
    ),
];

/// One revision whole.
fn revision(fixture: &RevisionFixture) -> Revision {
    let &(id, origin, reason, author, time, applied) = fixture;
    Revision {
        id: id.to_owned(),
        parent: id
            .parse::<u64>()
            .ok()
            .and_then(|id| id.checked_sub(1))
            .filter(|parent| *parent > 0)
            .map(|parent| parent.to_string()),
        author: author.to_owned(),
        time: time.to_owned(),
        reason: reason.to_owned(),
        origin,
        applied,
        source: (origin == Origin::Apply).then(|| String::from("7")),
        files: [(FILE.to_owned(), "9f2c41a07e".repeat(6) + "0000")].into(),
    }
}

/// Every revision with the running one.
fn revisions() -> Revisions {
    Revisions {
        running: Some(String::from("13")),
        revisions: REVISIONS
            .iter()
            .map(|one| revision(one).summary())
            .collect(),
    }
}

/// How the newest revision differs from the running one.
fn diff(to: &str) -> RevisionDiff {
    RevisionDiff {
        from: Some(String::from("13")),
        to: to.to_owned(),
        files: vec![
            FileDiff {
                path: String::from("omocl/diagnosis.yml"),
                change: FileChange::Added,
                from_sha256: None,
                to_sha256: Some("ab".repeat(32)),
                unified: "+line\n".repeat(41),
            },
            FileDiff {
                path: String::from("omocl/lab_result.yml"),
                change: FileChange::Changed,
                from_sha256: Some("cd".repeat(32)),
                to_sha256: Some("ef".repeat(32)),
                unified: String::from("@@ -1,2 +1,2 @@\n-a\n-b\n+c\n+d\n+e\n"),
            },
        ],
    }
}

/// A report of a set that compiles.
fn clean() -> LoadReport {
    LoadReport {
        clean: true,
        counts: counts(),
        diagnostics: Vec::new(),
    }
}

/// Mounts every answer of the mappings and the versions on `bridge`.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(path(format!("/operator/mappings/{SHARED}")))
        .respond_with(Shared::new())
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/operator/revisions/[0-9]+/export$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw("PK synthetic archive", "application/zip"),
        )
        .mount(bridge)
        .await;
    for (verb, at, answer) in [
        (
            "GET",
            String::from("/operator/mappings"),
            ResponseTemplate::new(200).set_body_json(listing()),
        ),
        (
            "GET",
            String::from("/operator/state"),
            ResponseTemplate::new(200).set_body_json(state()),
        ),
        (
            "GET",
            format!("/operator/mappings/{FILE}"),
            ResponseTemplate::new(200)
                .insert_header("etag", format!("\"01{}ab\"", "9f2c41a07e".repeat(6)))
                .set_body_raw(SOURCE, "application/yaml"),
        ),
        (
            "GET",
            format!("/operator/programs/{FILE}"),
            ResponseTemplate::new(200).set_body_json(program()),
        ),
        (
            "GET",
            format!("/operator/programs/{FILE}/graph"),
            ResponseTemplate::new(200).set_body_json(graph()),
        ),
        (
            "GET",
            String::from("/operator/revisions"),
            ResponseTemplate::new(200).set_body_json(revisions()),
        ),
        (
            "POST",
            String::from("/operator/mappings/check"),
            ResponseTemplate::new(200).set_body_json(clean()),
        ),
        (
            "POST",
            String::from("/operator/reload"),
            ResponseTemplate::new(200).set_body_json(clean()),
        ),
    ] {
        Mock::given(method(verb))
            .and(path(at.as_str()))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
    for fixture in &REVISIONS {
        let id = fixture.0;
        Mock::given(method("GET"))
            .and(path(format!("/operator/revisions/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(revision(fixture)))
            .mount(bridge)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/operator/revisions/{id}/diff")))
            .respond_with(ResponseTemplate::new(200).set_body_json(diff(id)))
            .mount(bridge)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path_regex(r"^/operator/mappings/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(clean()))
        .mount(bridge)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/operator/revisions/[0-9]+/apply$"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"15\"")
                .set_body_json(clean()),
        )
        .mount(bridge)
        .await;
}
