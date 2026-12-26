// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Shared helpers: the corpus, a parse shortcut, the test face behind the
//! MLLP listener, and the terminology stub.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ferrobridge_hl7v2::ack::{self, Code, Stamp};
use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::terminology::Terminology;
use ferrobridge_hl7v2::mllp::Malformed;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler};
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{self, Parsed};
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrobridge_testkit::stubs::terminology;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::tables::{PackageTables, ReverseShape};

/// The acknowledgment stamp every test answer carries.
pub(crate) const STAMP: Stamp<'static> = Stamp {
    control_id: "ACK00001",
    timestamp: "20260925143001+0200",
};

/// Decodes, lexes and groups a fixture, with ASCII as the agreed default.
pub(crate) fn parsed(bytes: &[u8]) -> Parsed {
    let decoded = decode::decode(bytes, Charset::Ascii).expect("the fixture decodes");
    let lexed = parse::lex::lex(&decoded.text, decoded.charset).expect("the fixture lexes");
    let structure = structure_for(&lexed.message).expect("the fixture names a structure");
    parse::grouping::group(lexed, structure, &parse::profile::Profile::BASE)
}

/// The vendored v2-to-FHIR package, the generator's input.
pub(crate) fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/fhir-codegen/vendor/hl7.fhir.uv.v2mappings/package")
}

/// FerroBRIDGE's value package, loaded into the terminology server beside
/// the guide.
pub(crate) fn values() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../terminology/hl7v2-values")
}

/// The guide's table maps FerroBRIDGE corrected, which `FerroTERM` serves.
pub(crate) fn corrected_tables() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/fhir-codegen/overrides/tables")
}

/// The guide's maps alone.
pub(crate) fn corpus() -> &'static Maps {
    Maps::guide()
}

/// The guide's maps with FerroBRIDGE's corrections over them, as the face
/// runs them.
pub(crate) fn shipped() -> &'static Maps {
    Maps::corrected()
}

/// A terminology stub loaded with the table maps of the guide, the corrected
/// ones and those of the value package, and a client of it.
pub(crate) async fn terminology() -> (MockServer, Terminology) {
    terminology_reversing(ReverseShape::Outcome).await
}

/// The stub of [`terminology`], reporting each `reverse` match in `shape`.
pub(crate) async fn terminology_reversing(shape: ReverseShape) -> (MockServer, Terminology) {
    let tables = PackageTables::load(&[&package(), &corrected_tables(), &values()])
        .expect("the table maps load")
        .with_reverse_shape(shape);
    tables.serve().await.expect("the stub serves")
}

/// The face the wire tests put behind the listener: it receives each message
/// and answers `AA` for one that parses with no refusal.
#[derive(Debug, Default)]
pub(crate) struct Face;

impl Handler for Face {
    fn handle(
        &self,
        message: Vec<u8>,
        _connection: &Connection,
    ) -> impl Future<Output = Option<Vec<u8>>> + Send {
        let reply = match inbound::receive(&message, Charset::Ascii, structure_for, STAMP) {
            Received::Parsed(inbound) => inbound.answer(Code::Accept, &[], STAMP).ok(),
            Received::Answered { reply, .. } => Some(reply),
            Received::Unanswerable => None,
        };
        std::future::ready(reply)
    }

    fn malformed(&self, kind: Malformed, partial: &[u8]) -> Option<Vec<u8>> {
        ack::reject_frame(partial, &kind.to_string(), STAMP)
    }
}

/// A terminology server loaded with a few of the guide's table maps: it
/// answers `$translate` for the `(concept map, code)` pairs it knows and
/// states no match for any other.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tables {
    answers: BTreeMap<(String, String), (String, String, String)>,
    asked: Arc<Mutex<Vec<(String, String)>>>,
}

impl Tables {
    /// Adds the answer to `code` through the guide's table map `id`.
    pub(crate) fn answer(
        self,
        id: &str,
        code: &str,
        system: &str,
        target: &str,
        display: &str,
    ) -> Self {
        self.answer_at(
            &format!("http://hl7.org/fhir/uv/v2mappings/ConceptMap/{id}"),
            code,
            system,
            target,
            display,
        )
    }

    /// Adds the answer to `code` through the table map at `url`, a map the
    /// crate's supplements add under FerroBRIDGE's own base among them.
    pub(crate) fn answer_at(
        mut self,
        url: &str,
        code: &str,
        system: &str,
        target: &str,
        display: &str,
    ) -> Self {
        self.answers.insert(
            (String::from(url), String::from(code)),
            (
                String::from(system),
                String::from(target),
                String::from(display),
            ),
        );
        self
    }

    /// Returns every `(concept map, code)` asked, in order.
    pub(crate) fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().expect("the lock is not poisoned").clone()
    }

    /// Mounts the stub on a new server and returns a client of it.
    pub(crate) async fn serve(&self) -> (MockServer, Terminology) {
        let server = MockServer::start().await;
        mount_translate(&server, self.clone()).await;
        let base = format!("{}/r4", server.uri()).parse().expect("a base url");
        let config = Config::new(base, WireVersion::R4)
            .with_timeout(Duration::from_secs(5))
            .with_retry(RetryPolicy {
                max_attempts: 1,
                initial_backoff: Duration::from_millis(1),
                max_backoff: Duration::from_millis(1),
            });
        let client = Client::new(config).expect("a client");
        (server, Terminology::new(client))
    }
}

impl Respond for Tables {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        answer_each(request, |body| self.reply(body))
    }
}

impl Tables {
    /// Returns the `Parameters` answering the `$translate` `Parameters` `body`,
    /// and records the question.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(crate) fn reply(&self, body: &serde_json::Value) -> serde_json::Value {
        let parameter = |name: &str, kind: &str| {
            body["parameter"]
                .as_array()
                .and_then(|parameters| {
                    parameters
                        .iter()
                        .find(|parameter| parameter["name"] == name)
                        .and_then(|parameter| parameter[kind].as_str())
                })
                .map_or_default(String::from)
        };
        let key = (parameter("url", "valueUri"), parameter("code", "valueCode"));
        self.asked
            .lock()
            .expect("the lock is not poisoned")
            .push(key.clone());
        match self.answers.get(&key) {
            Some((system, code, display)) => {
                terminology::parameters_resource(&terminology::translate_body(&[(
                    "equivalent",
                    system.as_str(),
                    code.as_str(),
                    display.as_str(),
                )]))
            }
            None => no_match("no mapping for the code"),
        }
    }
}

/// The code systems every stub registers: the short name of HL7 table 0396,
/// and the URI HL7 Terminology registers for the system.
const CODE_SYSTEMS: [(&str, &str); 3] = [
    ("CVX", "http://hl7.org/fhir/sid/cvx"),
    ("LN", "http://loinc.org"),
    ("UCUM", "http://unitsofmeasure.org"),
];

/// Mounts the registry: the `NamingSystem` search answers one identifier
/// `NamingSystem` per `(assigning authority, uri)` in `registered`, one code
/// system `NamingSystem` per entry of [`CODE_SYSTEMS`], and none for any
/// other name.
pub(crate) async fn mount_registry(server: &MockServer, registered: &[(&str, &str)]) {
    for (authority, uri) in registered {
        Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/r4/NamingSystem"))
            .and(wiremock::matchers::query_param("value", *authority))
            .respond_with(terminology::naming_systems(&[(authority, uri)]))
            .with_priority(1)
            .mount(server)
            .await;
    }
    for (name, uri) in CODE_SYSTEMS {
        Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/r4/NamingSystem"))
            .and(wiremock::matchers::query_param("kind", "codesystem"))
            .and(wiremock::matchers::query_param("value", name))
            .respond_with(terminology::code_system_names(&[(name, uri)]))
            .with_priority(1)
            .mount(server)
            .await;
    }
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/r4/NamingSystem"))
        .respond_with(terminology::naming_systems(&[]))
        .with_priority(2)
        .mount(server)
        .await;
}

/// Mounts `stub` on `server` for `ConceptMap/$translate` and for a `batch`
/// at the R4 base, beside an identifier registry that registers no
/// assigning authority.
pub(crate) async fn mount_translate<R: Respond + Clone + 'static>(server: &MockServer, stub: R) {
    mount_registry(server, &[]).await;
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/r4/ConceptMap/$translate"))
        .respond_with(stub.clone())
        .mount(server)
        .await;
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/r4"))
        .respond_with(stub)
        .mount(server)
        .await;
}

/// Answers `request`, a `$translate` or a `batch` of them, with `answer`
/// for each `Parameters`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn answer_each(
    request: &Request,
    answer: impl Fn(&serde_json::Value) -> serde_json::Value,
) -> ResponseTemplate {
    terminology::each_parameters(request, |body| (200, answer(body)))
}

/// The `$translate` `Parameters` of no match, with `message`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn no_match(message: &str) -> serde_json::Value {
    terminology::parameters_resource(&[
        serde_json::json!({"name": "result", "valueBoolean": false}),
        serde_json::json!({"name": "message", "valueString": message}),
    ])
}

/// A connection limit the tests never reach.
pub(crate) fn unbounded() -> Arc<tokio::sync::Semaphore> {
    Arc::new(tokio::sync::Semaphore::new(
        tokio::sync::Semaphore::MAX_PERMITS,
    ))
}
