// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections' and the two targets' fixtures, after the canvas: the
//! connections with their checks and calls, the running configuration, the
//! FHIR facade's traffic, security and capability, and the OMOP CDM.

use ferrobridge_operator_api::configuration::{Configuration, Entry, SecretState, Source, Value};
use ferrobridge_operator_api::connections::{
    Check, Connection, ConnectionDetail, Connections, Direction, Kind, OperationCalls, State,
};
use ferrobridge_operator_api::facade::{
    Facade, Refusal, RequestHour, Requests, ScopeUse, Security, ServedType,
};
use ferrobridge_operator_api::omop::{LastRun, LoadedVocabulary, Omop, Table, Tables, Vocabulary};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// One connection of the list: id, kind, address, direction, lanes,
/// configuration section and the state of the last check.
type Fixture = (
    &'static str,
    Kind,
    Option<&'static str>,
    Direction,
    &'static [&'static str],
    &'static str,
    State,
);

/// The connections of the list.
const CONNECTIONS: [Fixture; 6] = [
    (
        "cdr",
        Kind::Cdr,
        Some("https://cdr.acme.example/ehrbase/rest/openehr/v1"),
        Direction::ReadWrite,
        &["facade", "hl7v2", "etl"],
        "cdr",
        State::Up,
    ),
    (
        "omop-incremental",
        Kind::ChangeFeed,
        Some("https://cdr.acme.example/ehrbase/rest/openehr/v1"),
        Direction::In,
        &["etl"],
        "omop_incremental",
        State::Degraded,
    ),
    (
        "hl7v2-listener",
        Kind::Hl7v2Listener,
        Some("mllp://0.0.0.0:2575"),
        Direction::In,
        &["hl7v2"],
        "hl7v2",
        State::Up,
    ),
    (
        "terminology",
        Kind::Terminology,
        Some("https://term.acme.example/fhir"),
        Direction::Lookup,
        &["facade", "etl"],
        "terminology",
        State::Up,
    ),
    (
        "identity-store",
        Kind::IdentityStore,
        None,
        Direction::ReadWrite,
        &["facade"],
        "facade",
        State::Up,
    ),
    (
        "cdm",
        Kind::OmopDatabase,
        Some("postgresql://omop-db.acme.example:5432/research"),
        Direction::Out,
        &["etl"],
        "cdm",
        State::Up,
    ),
];

/// The last six checks, every five minutes, the newest first; the one at
/// 10:20 was slow.
fn checks(newest: State) -> Vec<Check> {
    [
        ("10:40", newest, 58),
        ("10:35", State::Up, 61),
        ("10:30", State::Up, 64),
        ("10:25", State::Up, 70),
        ("10:20", State::Degraded, 910),
        ("10:15", State::Up, 59),
    ]
    .into_iter()
    .map(|(at, state, latency_ms)| Check {
        at: format!("2026-12-19T{at}:00Z"),
        state,
        latency_ms,
        detail: (state != State::Up).then(|| String::from("slow to answer")),
    })
    .collect()
}

/// Today's calls of the CDR and the terminology server by operation.
fn calls(id: &str) -> Vec<OperationCalls> {
    let rows: &[(&str, u64, u64, u64, &[&str])] = match id {
        "cdr" => &[
            ("POST /ehr/{id}/composition", 1940, 140, 2, &["hl7v2"]),
            (
                "GET /ehr/{id}/composition/{id}",
                12402,
                64,
                0,
                &["facade", "etl"],
            ),
            ("POST /query/aql", 3118, 182, 0, &["facade"]),
            (
                "GET /definition/template/adl1.4/{id}",
                9,
                40,
                0,
                &["operations"],
            ),
        ],
        "terminology" => &[
            ("ConceptMap/$translate", 18210, 22, 0, &["etl"]),
            ("CodeSystem/$lookup", 9880, 18, 0, &["facade"]),
            ("ValueSet/$validate-code", 3120, 25, 0, &["facade"]),
            ("ValueSet/$expand", 212, 140, 0, &["operations"]),
        ],
        _ => &[],
    };
    rows.iter()
        .map(
            |(operation, calls, p95_ms, refused, lanes)| OperationCalls {
                operation: (*operation).to_owned(),
                calls: *calls,
                p95_ms: *p95_ms,
                refused: *refused,
                lanes: lanes.iter().map(|lane| (*lane).to_owned()).collect(),
            },
        )
        .collect()
}

fn connection((id, kind, address, direction, lanes, section, state): Fixture) -> Connection {
    Connection {
        id: id.to_owned(),
        kind,
        address: address.map(str::to_owned),
        direction,
        lanes: lanes.iter().map(|lane| (*lane).to_owned()).collect(),
        section: section.to_owned(),
        checked: checks(state).into_iter().next(),
    }
}

/// Every connection with its last check.
fn connections() -> Connections {
    Connections {
        connections: CONNECTIONS.into_iter().map(connection).collect(),
    }
}

/// The connection of `fixture` with its last checks and today's calls.
fn detail(fixture: Fixture) -> ConnectionDetail {
    ConnectionDetail {
        connection: connection(fixture),
        checks: checks(fixture.6),
        calls: calls(fixture.0),
    }
}

/// The running configuration the pages read their keys from.
fn configuration() -> Configuration {
    let text = |value: &str| Value::String(value.to_owned());
    let entries = [
        (
            "auth.issuer.acme.issuer",
            text("https://smart.acme.example"),
            Source::File,
        ),
        (
            "auth.issuer.acme.audience",
            text("https://bridge.acme.example/fhir"),
            Source::Default,
        ),
        ("cdm.schema", text("cdm"), Source::File),
        (
            "cdm.url",
            Value::Secret(SecretState::File {
                path: String::from("/run/secrets/cdm-url"),
            }),
            Source::Environment,
        ),
        (
            "cdr.endpoint.credentials.oauth.client_id",
            text("ferrobridge"),
            Source::File,
        ),
        (
            "cdr.endpoint.credentials.oauth.client_secret",
            Value::Secret(SecretState::File {
                path: String::from("/run/secrets/cdr-client-secret"),
            }),
            Source::File,
        ),
        (
            "cdr.endpoint.retry.attempts",
            Value::Integer(3),
            Source::Default,
        ),
        (
            "cdr.endpoint.timeout_seconds",
            Value::Integer(10),
            Source::File,
        ),
        (
            "cdr.endpoint.url",
            text("https://cdr.acme.example/ehrbase/rest/openehr/v1"),
            Source::File,
        ),
        (
            "facade.base_url",
            text("https://bridge.acme.example/fhir"),
            Source::File,
        ),
        (
            "facade.cors.origins",
            Value::List(vec![text("https://portal.acme.example")]),
            Source::File,
        ),
        ("facade.enabled", Value::Boolean(true), Source::File),
        ("hl7v2.enabled", Value::Boolean(true), Source::File),
        ("hl7v2.max_connections", Value::Integer(64), Source::File),
        ("hl7v2.plain.bind", text("0.0.0.0:2575"), Source::File),
        (
            "server.tls.cert_file",
            text("/run/secrets/bridge.crt"),
            Source::File,
        ),
        ("server.tls.min_version", text("1.3"), Source::Default),
        (
            "terminology.cache.capacity",
            Value::Integer(120_000),
            Source::File,
        ),
        (
            "terminology.cache.ttl_seconds",
            Value::Integer(86_400),
            Source::File,
        ),
        (
            "terminology.endpoint.timeout_seconds",
            Value::Integer(5),
            Source::File,
        ),
        (
            "terminology.endpoint.url",
            text("https://term.acme.example/fhir"),
            Source::File,
        ),
    ];
    Configuration {
        file: Some(String::from("/etc/ferrobridge/ferrobridge.toml")),
        read_at: String::from("2026-12-19T06:00:00Z"),
        entries: entries
            .into_iter()
            .map(|(key, value, source)| Entry {
                key: key.to_owned(),
                value,
                source,
            })
            .collect(),
    }
}

/// The facade's traffic of the day: reads and writes per hour, its
/// refusals and the types its mappings serve.
fn facade() -> Facade {
    let read = [
        900, 700, 500, 400, 400, 700, 1700, 3600, 6100, 7600, 8200, 7700, 7000, 7200, 8000, 8200,
        7500, 6500, 4600, 3200, 2300, 1800, 1400, 1100,
    ];
    let write = [
        100, 100, 0, 0, 0, 100, 300, 600, 900, 1200, 1200, 1100, 1000, 1000, 1200, 1200, 1100, 900,
        600, 400, 300, 200, 200, 100,
    ];
    let hours = read
        .iter()
        .zip(write)
        .enumerate()
        .map(|(hour, (read, write))| RequestHour {
            start: format!(
                "2026-12-{}T{:02}:00:00Z",
                if hour < 13 { 18 } else { 19 },
                (hour + 11) % 24
            ),
            read: *read,
            write,
        })
        .collect();
    let served = |r#type: &str, mappings: &[&str]| ServedType {
        r#type: r#type.to_owned(),
        mappings: mappings.iter().map(|name| (*name).to_owned()).collect(),
    };
    Facade {
        at: String::from("2026-12-19T10:40:00Z"),
        today: Requests {
            requests: 48_120,
            refused: 141,
        },
        hours,
        p95_ms: Some(182),
        refusals: vec![
            Refusal {
                status: 403,
                code: Some(String::from("forbidden")),
                count: 118,
            },
            Refusal {
                status: 409,
                code: Some(String::from("conflict")),
                count: 17,
            },
            Refusal {
                status: 422,
                code: Some(String::from("invalid")),
                count: 6,
            },
        ],
        resources: vec![
            served("Condition", &["problem-list"]),
            served("Encounter", &["encounter"]),
            served("MedicationRequest", &["medication-order"]),
            served(
                "Observation",
                &[
                    "blood-pressure",
                    "body-temperature",
                    "heart-rate",
                    "lab-result",
                ],
            ),
            served("Patient", &["demographics"]),
        ],
    }
}

/// Today's requests by SMART scope.
fn security() -> Security {
    let scope = |scope: &str, clients, requests, refused| ScopeUse {
        scope: scope.to_owned(),
        requests,
        refused,
        clients,
    };
    Security {
        at: String::from("2026-12-19T10:40:00Z"),
        scopes: vec![
            scope("patient/*.rs", 3, 21_402, 12),
            scope("system/*.rs", 1, 14_880, 0),
            scope("user/Observation.rs", 2, 9_110, 0),
            scope("patient/Condition.rs", 2, 2_318, 4),
            scope("launch/patient", 3, 410, 0),
        ],
        uncredited: Requests {
            requests: 126,
            refused: 126,
        },
    }
}

/// The facade's R4 `CapabilityStatement`, as `GET /fhir/metadata` answers it.
const METADATA: &str = r#"{
  "resourceType": "CapabilityStatement",
  "status": "active",
  "date": "2026-12-19",
  "kind": "instance",
  "fhirVersion": "4.0.1",
  "format": ["json", "xml"],
  "rest": [{
    "mode": "server",
    "resource": [
      {"type": "Condition", "supportedProfile": ["http://nictiz.nl/fhir/StructureDefinition/nl-core-Problem"],
       "interaction": [{"code": "read"}, {"code": "search-type"}, {"code": "create"}],
       "searchParam": [{"name": "patient", "type": "reference"}, {"name": "code", "type": "token"}, {"name": "clinical-status", "type": "token"}],
       "operation": [{"name": "validate", "definition": "http://hl7.org/fhir/OperationDefinition/Resource-validate"}]},
      {"type": "Encounter", "supportedProfile": ["http://nictiz.nl/fhir/StructureDefinition/nl-core-Encounter"],
       "interaction": [{"code": "read"}, {"code": "search-type"}],
       "searchParam": [{"name": "patient", "type": "reference"}, {"name": "date", "type": "date"}, {"name": "class", "type": "token"}]},
      {"type": "MedicationRequest", "supportedProfile": ["http://nictiz.nl/fhir/StructureDefinition/nl-core-MedicationAgreement"],
       "interaction": [{"code": "read"}, {"code": "search-type"}, {"code": "create"}],
       "searchParam": [{"name": "patient", "type": "reference"}, {"name": "status", "type": "token"}, {"name": "authoredon", "type": "date"}],
       "operation": [{"name": "validate", "definition": "http://hl7.org/fhir/OperationDefinition/Resource-validate"}]},
      {"type": "Observation", "supportedProfile": ["http://hl7.org/fhir/StructureDefinition/vitalsigns"],
       "interaction": [{"code": "read"}, {"code": "vread"}, {"code": "search-type"}, {"code": "create"}, {"code": "update"}],
       "searchParam": [{"name": "patient", "type": "reference"}, {"name": "code", "type": "token"}, {"name": "date", "type": "date"}, {"name": "category", "type": "token"}],
       "operation": [{"name": "validate", "definition": "http://hl7.org/fhir/OperationDefinition/Resource-validate"}]},
      {"type": "Patient", "supportedProfile": ["http://nictiz.nl/fhir/StructureDefinition/nl-core-Patient"],
       "interaction": [{"code": "read"}, {"code": "search-type"}],
       "searchParam": [{"name": "identifier", "type": "token"}, {"name": "birthdate", "type": "date"}, {"name": "gender", "type": "token"}]}
    ]
  }]
}"#;

/// The CDM's counts.
fn omop() -> Omop {
    Omop {
        at: String::from("2026-12-19T10:40:00Z"),
        schema: String::from("cdm"),
        server_version: String::from("18.1"),
        rows: 2_408_257,
        persons: 18_204,
        concept_zero: 19_130,
        tables_with_rows: 9,
        last_run: Some(LastRun {
            id: String::from("5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11"),
            finished: String::from("2026-12-19T02:14:06Z"),
            rows: 5_526,
        }),
        release: Some(String::from("v5.0 30-AUG-26")),
        concepts: 6_920_310,
    }
}

/// Every table of the CDM schema.
fn tables() -> Tables {
    let table = |name: &str, rows, last_run, column: Option<&str>, zero| Table {
        name: name.to_owned(),
        rows,
        last_run: Some(last_run),
        concept_column: column.map(str::to_owned),
        concept_zero: column.map(|_| zero),
    };
    Tables {
        at: String::from("2026-12-19T10:40:00Z"),
        tables: vec![
            table(
                "condition_occurrence",
                82_115,
                412,
                Some("condition_concept_id"),
                328,
            ),
            table("death", 212, 0, Some("death_type_concept_id"), 0),
            table(
                "drug_exposure",
                311_004,
                1_906,
                Some("drug_concept_id"),
                3_421,
            ),
            table(
                "measurement",
                1_640_220,
                4_198,
                Some("measurement_concept_id"),
                14_762,
            ),
            table(
                "observation",
                201_770,
                152,
                Some("observation_concept_id"),
                403,
            ),
            table(
                "observation_period",
                18_204,
                18,
                Some("period_type_concept_id"),
                0,
            ),
            table("person", 18_204, 18, Some("gender_concept_id"), 0),
            table(
                "procedure_occurrence",
                40_118,
                88,
                Some("procedure_concept_id"),
                120,
            ),
            table(
                "visit_occurrence",
                96_410,
                640,
                Some("visit_concept_id"),
                96,
            ),
        ],
    }
}

/// The loaded vocabulary.
fn vocabulary() -> Vocabulary {
    let loaded = |id: &str, version: Option<&str>, concepts| LoadedVocabulary {
        id: id.to_owned(),
        version: version.map(str::to_owned),
        concepts,
    };
    Vocabulary {
        at: String::from("2026-12-19T10:40:00Z"),
        release: Some(String::from("v5.0 30-AUG-26")),
        concepts: 6_920_310,
        vocabularies: vec![
            loaded("ATC", Some("2026"), 6_812),
            loaded("Gender", None, 2),
            loaded("ICD10", Some("2026"), 16_380),
            loaded("LOINC", Some("2.78"), 244_610),
            loaded("RxNorm", Some("2026-08-04"), 310_882),
            loaded("SNOMED", Some("2026-07-01"), 1_061_204),
            loaded("UCUM", Some("2026-01-01"), 1_140),
        ],
    }
}

/// Mounts every fixture of the connections and the two targets on `bridge`,
/// with Check now and Check all.
pub(super) async fn mount(bridge: &MockServer) {
    let mut answers = vec![
        (
            "GET",
            String::from("/operator/connections"),
            ResponseTemplate::new(200).set_body_json(connections()),
        ),
        (
            "POST",
            String::from("/operator/connections/check"),
            ResponseTemplate::new(200).set_body_json(connections()),
        ),
        (
            "GET",
            String::from("/operator/configuration"),
            ResponseTemplate::new(200).set_body_json(configuration()),
        ),
        (
            "GET",
            String::from("/operator/facade"),
            ResponseTemplate::new(200).set_body_json(facade()),
        ),
        (
            "GET",
            String::from("/operator/facade/security"),
            ResponseTemplate::new(200).set_body_json(security()),
        ),
        (
            "GET",
            String::from("/fhir/metadata"),
            ResponseTemplate::new(200).set_body_raw(METADATA, "application/fhir+json"),
        ),
        (
            "GET",
            String::from("/operator/omop"),
            ResponseTemplate::new(200).set_body_json(omop()),
        ),
        (
            "GET",
            String::from("/operator/omop/tables"),
            ResponseTemplate::new(200).set_body_json(tables()),
        ),
        (
            "GET",
            String::from("/operator/omop/vocabulary"),
            ResponseTemplate::new(200).set_body_json(vocabulary()),
        ),
    ];
    for fixture in CONNECTIONS {
        let id = fixture.0;
        let answer = ResponseTemplate::new(200).set_body_json(detail(fixture));
        answers.push(("GET", format!("/operator/connections/{id}"), answer.clone()));
        answers.push(("POST", format!("/operator/connections/{id}/check"), answer));
    }
    for (verb, at, answer) in answers {
        Mock::given(method(verb))
            .and(path(at.as_str()))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
}
