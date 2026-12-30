// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face over MLLP: a framed message in, the acknowledgment and
//! the CDR calls out.
//!
//! Every case starts the listener on an ephemeral port over a `wiremock` CDR
//! and a `wiremock` terminology server, sends a synthetic ORU^R01 over TLS with the
//! sender's client certificate, and asserts the answer (HL7 v2.5.1 chapter 2 §2.9.2.2 for the
//! codes) and what the CDR received. The mapping set is one synthetic
//! Observation context under `hl7v2_fixtures/`, which the face's configured
//! profile points the message's Observation at. Behind `FERROBRIDGE_E2E` the
//! same message goes into the reference CDR.

use self::tls_files::TLS;
use self::tls_files::tls_of;
use self::translated::TRANSLATED;
use crate::facade::EHR_ID;
use crate::facade::client;
use crate::facade::ehr_body;
use crate::facade::handle;
use crate::facade::settings;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use ferrobridge_hl7v2::mllp::listener::Timeouts;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::audit::AccessLog;
use ferrobridge_server::config::Hl7v2Settings;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::programs;
use ferrobridge_server::hl7v2::Face;
use ferrobridge_server::hl7v2::Listener;
use ferrobridge_server::hl7v2::Listening;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings::shipped::holds::{Fault, Holds};
use ferrobridge_server::sources::{Fixed, Routes, Source};
use ferrobridge_testkit::mllp_tls::{ClientIdentity, Keys, Pki};
use ferrobridge_testkit::post_quantum::Peer;
use ferrobridge_testkit::stubs::terminology;
use ferrohealth_usage_report::window::{Counts, Window};
use std::error::Error;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::Request;
use wiremock::Respond;
use wiremock::ResponseTemplate;
use wiremock::matchers;

/// The mapping set the face writes through: one Observation context.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/hl7v2_fixtures");

/// The profile the Observation context claims.
const PROFILE: &str = "http://example.org/fhir/StructureDefinition/ferrobridge-hl7v2-observation";

/// The containers the stub CDR hands out, in commit order.
const CONTAINERS: &[&str] = &[
    "3c9d6a70-0000-4000-8000-00000000001e",
    "3c9d6a70-0000-4000-8000-00000000001f",
    "3c9d6a70-0000-4000-8000-000000000020",
    "3c9d6a70-0000-4000-8000-000000000021",
    "3c9d6a70-0000-4000-8000-000000000022",
    "3c9d6a70-0000-4000-8000-000000000023",
];

/// The control id of the synthetic message.
const CONTROL_ID: &str = "MSG-V2-0001";

/// A laboratory result, ORU^R01 from a 2.5.1 sender with an empty MSH-18: one
/// patient, one order with its ordering provider and one numeric result, every value invented for the
/// test.
pub(crate) fn oru_r01(control_id: &str) -> Vec<u8> {
    let segments = [
        format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|{control_id}|P|2.5.1"
        ),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
        String::from("ORC|RE|PLC-1|FIL-1"),
        String::from(
            "OBR|1|PLC-1|FIL-1|2345-7^Glucose^LN|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB",
        ),
        String::from(
            "OBX|1|NM|2345-7^Glucose^LN^^^^^^Synthetic glucose||5.4|mmol/L^mmol/L^UCUM|3.9-5.8|N|||F|||20260925130000+0200",
        ),
    ];
    let mut bytes = Vec::new();
    for segment in segments {
        bytes.extend_from_slice(segment.as_bytes());
        bytes.push(b'\r');
    }
    bytes
}

/// An admission, ADT^A01 from a 2.5.1 sender: one patient, one inpatient
/// visit and one observation made at admission, every value invented for the
/// test.
fn adt_a01(control_id: &str) -> Vec<u8> {
    let segments = [
        format!(
            "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ADT^A01^ADT_A01|{control_id}|P|2.5.1"
        ),
        String::from("EVN||20260925143000+0200|||OP-1^Operator^Olive^^^^^^NORTHLAB"),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
        String::from("PV1|1|I|WARD-1^ROOM-1^BED-1"),
        String::from(
            "OBX|1|NM|2345-7^Glucose^LN^^^^^^Synthetic glucose||5.4|mmol/L^mmol/L^UCUM|3.9-5.8|N|||F|||20260925130000+0200",
        ),
    ];
    let mut bytes = Vec::new();
    for segment in segments {
        bytes.extend_from_slice(segment.as_bytes());
        bytes.push(b'\r');
    }
    bytes
}

/// Wraps a message in the MLLP envelope.
fn frame(message: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x0B];
    bytes.extend_from_slice(message);
    bytes.extend_from_slice(&[0x1C, 0x0D]);
    bytes
}

/// Reads one framed acknowledgment and returns its text.
async fn read_ack(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, Box<dyn Error>> {
    let mut buffer = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut byte)).await??;
        if read == 0 {
            return Err("the connection closed before the acknowledgment ended".into());
        }
        buffer.extend_from_slice(&byte);
        if buffer.ends_with(&[0x1C, 0x0D]) {
            break;
        }
    }
    let inner = buffer
        .get(1..buffer.len().saturating_sub(2))
        .ok_or("a framed answer")?;
    Ok(String::from_utf8(inner.to_vec())?)
}

/// The segments of an acknowledgment that open with `id`.
fn segments<'a>(ack: &'a str, id: &str) -> Vec<&'a str> {
    ack.split('\r')
        .filter(|segment| segment.starts_with(&format!("{id}|")))
        .collect()
}

/// Returns the `ERR`s of `ack` but the one that says that no clinician is named for a
/// vaccination (RXA-10), which a case of `vaccination_record` holds.
fn beside_the_author(ack: &str) -> Vec<&str> {
    let mut errors = segments(ack, "ERR");
    errors.retain(|error| !error.contains("no clinician is named for this vaccination"));
    errors
}

/// The system of a document's completion status (TXA-17), which HL7 v2 sends without a display.
const COMPLETION: &str = "http://terminology.hl7.org/CodeSystem/v2-0271";

/// The codes of [`COMPLETION`] with the displays HL7 Terminology publishes.
const COMPLETIONS: [(&str, &str); 7] = [
    ("DI", "Dictated"),
    ("DO", "Documented"),
    ("IP", "In Progress"),
    ("IN", "Incomplete"),
    ("PA", "Pre-authenticated"),
    ("AU", "Authenticated"),
    ("LA", "Legally authenticated"),
];

/// The system of a document's availability (TXA-19), with the displays of its codes.
const AVAILABILITIES: (&str, [(&str, &str); 4]) = (
    "http://terminology.hl7.org/CodeSystem/v2-0273",
    [
        ("AV", "Available for patient care"),
        ("CA", "Deleted"),
        ("OB", "Obsolete"),
        ("UN", "Unavailable for patient care"),
    ],
);

/// The names of code systems (HL7 table 0396) the registry of the stub settles.
const NAMED_SYSTEMS: [(&str, &str); 3] = [
    ("RXNORM", "http://www.nlm.nih.gov/research/umls/rxnorm"),
    ("SCT", "http://snomed.info/sct"),
    (
        "2.16.840.1.113883.18.311",
        "http://terminology.hl7.org/CodeSystem/v2-0487",
    ),
];

/// The codes of an allergy the stub holds: a medicine of `RxNorm`, two of SNOMED CT, and of
/// HL7's own tables a severity (0128) and clinical statuses (0438).
const OF_ALLERGIES: [[&str; 3]; 6] = [
    [NAMED_SYSTEMS[0].1, "7980", "penicillin G"],
    [NAMED_SYSTEMS[1].1, "91935009", "Allergy to peanut"],
    [NAMED_SYSTEMS[1].1, "716186003", "No known allergy"],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0128",
        "SV",
        "Severe",
    ],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0438",
        "S",
        "suspect",
    ],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0438",
        "I",
        "confirmed but inactive",
    ],
];

/// A concept map the stub does not hold, so it refuses each question about it.
pub(crate) const MAP_NOT_HELD: &str = "https://example.org/fhir/ConceptMap/not-held";

/// A terminology server loaded with [`TRANSLATED`], [`COMPLETIONS`] and
/// [`OF_ALLERGIES`], alone or in a `batch`. Every other translation states no match, and
/// every other code is not found.
#[derive(Debug, Clone, Copy)]
struct Tables;

impl Respond for Tables {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        terminology::each_parameters(request, |body| {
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
            let url = parameter("url", "valueUri");
            let code = parameter("code", "valueCode");
            let system = parameter("system", "valueUri");
            if url.is_empty() {
                let translated = TRANSLATED.iter().map(|(_, _, known)| *known);
                let completions = COMPLETIONS.map(|(code, display)| [COMPLETION, code, display]);
                let known = translated
                    .chain(completions)
                    .chain(
                        (AVAILABILITIES.1).map(|(code, display)| [AVAILABILITIES.0, code, display]),
                    )
                    .chain(OF_ALLERGIES)
                    .find(|[of, name, _]| system == *of && code == *name);
                let Some([of, _, display]) = known else {
                    let absent =
                        terminology::outcome_body("not-found", Some("not-found"), "no such code");
                    return (404, absent);
                };
                let looked_up = terminology::lookup_body(of, display, None, &[], &[]);
                return (200, terminology::parameters_resource(&looked_up));
            }
            if url == MAP_NOT_HELD {
                let absent = terminology::outcome_body("not-found", None, "no such concept map");
                return (404, absent);
            }
            let found = TRANSLATED
                .iter()
                .find(|(map, from, _)| url.ends_with(map) && code == *from);
            let parameters = if let Some((_, _, [system, code, _])) = found {
                vec![
                    serde_json::json!({"name": "result", "valueBoolean": true}),
                    serde_json::json!({"name": "match", "part": [
                        {"name": "equivalence", "valueCode": "equivalent"},
                        {"name": "concept", "valueCoding": {"system": system, "code": code}},
                    ]}),
                ]
            } else {
                vec![
                    serde_json::json!({"name": "result", "valueBoolean": false}),
                    serde_json::json!({"name": "message", "valueString": "no mapping for the code"}),
                ]
            };
            (200, terminology::parameters_resource(&parameters))
        })
    }
}

/// The assigning authority the stub's identifier registry holds.
pub(crate) const REGISTERED: &str = "NORTHHOSP";

/// The name the registry holds for the domain [`PATIENTS`].
const DOMAIN_NAME: &str = "NORTH";

/// Has `server` translate, hold `maps` of each table map and register
/// [`REGISTERED`] under the testkit's patient system and [`DOMAIN_NAME`] under
/// [`PATIENTS`].
async fn mount_terminology(server: &MockServer, maps: u32) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/r4/ConceptMap"))
        .respond_with(terminology::search_count(maps))
        .mount(server)
        .await;
    for route in ["/r4/ConceptMap/$translate", "/r4/CodeSystem/$lookup", "/r4"] {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(route))
            .respond_with(Tables)
            .mount(server)
            .await;
    }
    for named in [
        (REGISTERED, crate::support::PATIENT_SYSTEM),
        (DOMAIN_NAME, PATIENTS),
    ] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/r4/NamingSystem"))
            .and(matchers::query_param("value", named.0))
            .respond_with(terminology::naming_systems(&[named]))
            .with_priority(1)
            .mount(server)
            .await;
    }
    for named in NAMED_SYSTEMS {
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/r4/NamingSystem"))
            .and(matchers::query_param("kind", "codesystem"))
            .and(matchers::query_param("value", named.0))
            .respond_with(terminology::code_system_names(&[named]))
            .with_priority(1)
            .mount(server)
            .await;
    }
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/r4/NamingSystem"))
        .respond_with(terminology::naming_systems(&[]))
        .with_priority(2)
        .mount(server)
        .await;
}

/// Returns a terminology client over a started stub that holds every table
/// map ([`mount_terminology`]).
async fn terminology_stub() -> (MockServer, ferrobridge_term::client::Client) {
    let server = MockServer::start().await;
    mount_terminology(&server, 1).await;
    let base = format!("{}/r4", server.uri()).parse().expect("a base url");
    let config =
        ferrobridge_term::config::Config::new(base, ferrobridge_term::config::WireVersion::R4)
            .with_timeout(Duration::from_secs(5))
            .with_retry(ferrobridge_term::config::RetryPolicy {
                max_attempts: 1,
                initial_backoff: Duration::from_millis(1),
                max_backoff: Duration::from_millis(1),
            });
    let client = ferrobridge_term::client::Client::new(config).expect("a terminology client");
    (server, client)
}

/// The TLS material every case serves and sends with, generated once.
pub(crate) static PKI: LazyLock<Pki> =
    LazyLock::new(|| Pki::generate(Keys::EcdsaP256).expect("the TLS material"));

/// The DNS name the sending facility NORTHLAB's client certificate carries.
const NORTHLAB_SUBJECT: &str = "northlab.example.org";

/// The client certificate of the sending facility NORTHLAB.
static NORTHLAB: LazyLock<ClientIdentity> =
    LazyLock::new(|| PKI.client(NORTHLAB_SUBJECT).expect("a client certificate"));

/// Connects to `address` over TLS as NORTHLAB.
pub(crate) async fn connect(
    address: SocketAddr,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, Box<dyn Error>> {
    let connector = PKI.connector(Some(&NORTHLAB), Peer::Hybrid)?;
    Ok(ferrobridge_testkit::mllp_tls::connect(address, &connector).await?)
}

/// The identifier system the messages number their patient in (PID-3).
pub(crate) const PATIENTS: &str = "urn:oid:2.999.1";

/// The face's listeners and the documents of its MLLP sources, one source
/// each.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) struct Lane {
    /// The listeners.
    pub(crate) listeners: Hl7v2Settings,
    /// The MLLP documents.
    pub(crate) sources: Vec<serde_json::Value>,
    /// The inbound intake an ADT patient trigger is stored in, when one is
    /// given.
    pub(crate) inbox: Option<ferrobridge_server::inbound::store::InboxStore>,
    /// The failures queue each refused message enters, when one is given.
    pub(crate) failures: Option<Arc<ferrobridge_server::failures::queue::Queue>>,
}

impl Lane {
    /// Returns the document of the first source.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(crate) fn source(&mut self) -> &mut serde_json::Value {
        &mut self.sources[0]
    }

    /// Returns the route table of the sources.
    fn routes(&self) -> Result<Arc<dyn Routes>, Box<dyn Error>> {
        let sources = self
            .sources
            .iter()
            .enumerate()
            .map(|(index, document)| {
                Source::fixed(&Write {
                    name: format!("source-{index}"),
                    kind: Kind::Mllp,
                    enabled: true,
                    document: document.clone(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Arc::new(Fixed::new(sources)))
    }
}

/// Returns the route of `application` at `facility`, bound to the client
/// certificate `subject` or to `networks`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn route(
    application: &str,
    facility: &str,
    subject: Option<&str>,
    networks: &[&str],
) -> serde_json::Value {
    serde_json::json!({
        "sending_application": application,
        "sending_facility": facility,
        "certificate_subject": subject,
        "source_cidrs": networks,
    })
}

/// Returns the TLS listener's settings over the test PKI.
pub(crate) fn listeners() -> Hl7v2Settings {
    Hl7v2Settings {
        listen: "127.0.0.1:0".parse().expect("a socket address"),
        timeouts: Timeouts::default(),
        frame_limit: 1024 * 1024,
        max_connections: core::num::NonZeroUsize::new(16).expect("a positive limit"),
        authority_max_age: Duration::from_secs(600),
        registration_wait: Duration::from_secs(5),
        tls: Some(tls_of(TLS.path()).expect("the TLS files read")),
        plain: None,
    }
}

/// Returns the face's listeners and one source routing NORTHLAB's
/// laboratory and admission systems over its client certificate, claiming
/// [`PROFILE`] for an Observation when `claim` is set.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn face_settings(claim: bool) -> Lane {
    let profiles = if claim {
        serde_json::json!({ "Observation": PROFILE })
    } else {
        serde_json::json!({})
    };
    Lane {
        listeners: listeners(),
        sources: vec![serde_json::json!({
            "routes": [
                route("LAB", "NORTHLAB", Some(NORTHLAB_SUBJECT), &[]),
                route("ADT", "NORTHLAB", Some(NORTHLAB_SUBJECT), &[]),
            ],
            "profiles": profiles,
            "patient_domains": [PATIENTS],
            "log_outcomes": true,
        })],
        inbox: None,
        failures: None,
    }
}

/// The listeners a face answers on, the routes it takes its sources from
/// and the inbound intake it stores patient triggers in.
pub(crate) type Wiring = (
    Hl7v2Settings,
    Arc<dyn Routes>,
    Option<ferrobridge_server::inbound::store::InboxStore>,
    Option<Arc<ferrobridge_server::failures::queue::Queue>>,
);

/// A face serving on an ephemeral port, with its terminology stub.
struct Serving {
    /// The stub terminology server, held so it keeps answering.
    terminology: MockServer,
    /// Where the listener accepts.
    address: SocketAddr,
    /// Whether the listener reads up.
    listening: Listening,
    /// The usage report's window the face counts its messages in.
    usage: Arc<Window>,
    /// The traffic record the face counts each acknowledged message in.
    traffic: Arc<ferrobridge_server::traffic::Traffic>,
    /// The message record the face counts each acknowledged message in by
    /// type.
    messages: Arc<ferrobridge_server::hl7v2::messages::Messages>,
    /// The face's `ConceptMap` directory.
    directory: Arc<ferrobridge_server::hl7v2::directory::Directory>,
    /// The face, which a dry run runs a message through.
    face: Arc<Face>,
    /// The switch that stops it.
    stop: Option<oneshot::Sender<()>>,
    /// The listener task.
    task: JoinHandle<std::io::Result<()>>,
}

impl Serving {
    /// Starts the face over `facade` under `lane`, recording each commit
    /// through `log` when one is given.
    async fn start(
        facade: Arc<Facade>,
        lane: Lane,
        log: Option<Arc<AccessLog>>,
    ) -> Result<Self, Box<dyn Error>> {
        let routes = lane.routes()?;
        Self::start_routed(
            facade,
            (lane.listeners, routes, lane.inbox, lane.failures),
            log,
        )
        .await
    }

    /// Starts the face over `facade` on `listeners`, routing each message
    /// through `routes`, recording each commit through `log` when one is
    /// given.
    async fn start_routed(
        facade: Arc<Facade>,
        wiring: Wiring,
        log: Option<Arc<AccessLog>>,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_as(facade, wiring, log, |face| face).await
    }

    /// Starts the same as `made` makes the face.
    async fn start_as(
        facade: Arc<Facade>,
        (listeners, routes, inbox, failures): Wiring,
        log: Option<Arc<AccessLog>>,
        made: impl FnOnce(Face) -> Face,
    ) -> Result<Self, Box<dyn Error>> {
        let (terminology_server, terminology) = terminology_stub().await;
        let usage = Arc::new(ferrobridge_server::usage_report::window());
        let traffic = Arc::new(ferrobridge_server::traffic::Traffic::new(
            jiff::tz::TimeZone::UTC,
        ));
        let messages = Arc::new(ferrobridge_server::hl7v2::messages::Messages::new(
            jiff::tz::TimeZone::UTC,
        ));
        let tables = ferrobridge_server::hl7v2::tables::Tables::new(terminology.clone());
        let face = Face::new(
            facade,
            Some(ferrobridge_hl7v2::map::terminology::Terminology::new(
                terminology,
            )),
            routes,
        )
        .with_tables(tables)
        .with_usage(Arc::clone(&usage))
        .with_traffic(Arc::clone(&traffic))
        .with_messages(Arc::clone(&messages))
        .with_access_log(log, listeners.listen)
        .with_inbox(inbox)
        .with_registration_wait(listeners.registration_wait)
        .with_failures(failures);
        let face = made(face);
        // A configured plain listener is the one the case drives.
        let face = Arc::new(match listeners.plain {
            Some(bind) => face.on_plain(bind),
            None => face,
        });
        let directory = Arc::clone(face.directory());
        let served = Arc::clone(&face);
        let socket = TcpListener::bind("127.0.0.1:0").await?;
        let address = socket.local_addr()?;
        let listening = Listening::default();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(ferrobridge_server::hl7v2::serve_until(
            socket,
            face,
            Listener::of(&listeners, Duration::from_secs(10)),
            listening.clone(),
            async {
                let _signal = stopped.await;
            },
        ));
        Ok(Self {
            terminology: terminology_server,
            address,
            listening,
            usage,
            traffic,
            messages,
            directory,
            face: served,
            stop: Some(stop),
            task,
        })
    }

    /// Sends one framed message on a new connection and reads the answer.
    async fn send(&self, message: &[u8]) -> Result<String, Box<dyn Error>> {
        let mut stream = connect(self.address).await?;
        stream.write_all(&frame(message)).await?;
        read_ack(&mut stream).await
    }

    /// Takes what the face counted for the usage report so far.
    fn usage(&self) -> Counts {
        self.usage.take()
    }

    /// Returns what the face counted today, as mapped, refused and delivered.
    fn traffic(&self) -> (u64, u64, u64) {
        crate::support::lane_today(
            &self.traffic,
            ferrobridge_operator_api::overview::TrafficLane::Hl7v2,
        )
    }

    /// Returns today's accepted and refused messages of `message_type`.
    fn messages(&self, message_type: &str) -> (u64, u64) {
        self.messages
            .document(&jiff::Timestamp::now())
            .types
            .iter()
            .find(|counted| counted.r#type.as_deref() == Some(message_type))
            .map_or((0, 0), |counted| (counted.accepted, counted.refused))
    }

    /// Signals the stop without waiting for the listener to end.
    fn signal(&mut self) -> Result<(), Box<dyn Error>> {
        if let Some(stop) = self.stop.take() {
            stop.send(()).map_err(|()| "the listener is gone")?;
        }
        Ok(())
    }

    /// Signals the stop and waits for the listener to end.
    async fn stop(mut self) -> Result<(), Box<dyn Error>> {
        self.signal()?;
        tokio::time::timeout(Duration::from_secs(10), self.task).await???;
        Ok(())
    }
}

/// A running face over stub upstreams.
pub(crate) struct Running {
    /// The stub CDR.
    cdr: MockServer,
    /// The facade the face writes through.
    facade: Arc<Facade>,
    /// The state store of the facade.
    state: Arc<MemoryStore>,
    /// The face.
    serving: Serving,
}

impl Running {
    /// Starts the face whose settings claim the profile when `claim` is set,
    /// over a CDR whose EHR lookup answers after `delay`.
    async fn start(claim: bool, delay: Duration) -> Result<Self, Box<dyn Error>> {
        let lookup = ResponseTemplate::new(200)
            .set_body_string(ehr_body())
            .set_delay(delay);
        Self::start_with(face_settings(claim), lookup).await
    }

    /// Starts the face under `lane` over a CDR whose EHR lookup answers
    /// `lookup`.
    pub(crate) async fn start_with(
        lane: Lane,
        lookup: ResponseTemplate,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_recorded(lane, lookup, None).await
    }

    /// Starts the face under `lane` over a CDR whose EHR lookup answers
    /// `lookup`, recording each commit through `log` when one is given.
    pub(crate) async fn start_recorded(
        lane: Lane,
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_serving(
            lane,
            lookup,
            log,
            ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
        )
        .await
    }

    /// Starts the face under `lane` over a CDR whose EHR lookup answers
    /// `lookup` and whose `ferrobridge.diagnose.v1` is `opt`.
    pub(crate) async fn start_serving(
        lane: Lane,
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
        opt: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let routes = lane.routes()?;
        Box::pin(Self::start_wired(
            (lane.listeners, routes, lane.inbox, lane.failures),
            lookup,
            log,
            opt,
        ))
        .await
    }

    /// Starts the face on `listeners`, routing through `routes`, over a CDR
    /// whose EHR lookup answers `lookup` and whose
    /// `ferrobridge.diagnose.v1` is `opt`.
    pub(crate) async fn start_over(
        (listeners, routes): (Hl7v2Settings, Arc<dyn Routes>),
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
        opt: &str,
    ) -> Result<Self, Box<dyn Error>> {
        Box::pin(Self::start_wired(
            (listeners, routes, None, None),
            lookup,
            log,
            opt,
        ))
        .await
    }

    /// Starts the face wired by `wiring` over a CDR whose EHR lookup answers
    /// `lookup` and whose `ferrobridge.diagnose.v1` is `opt`.
    async fn start_wired(
        wiring: Wiring,
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
        opt: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let set = (Path::new(FIXTURES), "ferrobridge.diagnose.v1", opt);
        Box::pin(Self::start_set(wiring, lookup, log, set)).await
    }

    /// Starts the face wired by `wiring` over the mappings in `directory`, over a
    /// CDR whose EHR lookup answers `lookup` and whose template `template` is
    /// `opt`.
    async fn start_set(
        wiring: Wiring,
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
        set: (&Path, &str, &str),
    ) -> Result<Self, Box<dyn Error>> {
        Self::start_echoing(wiring, lookup, log, (set, Echo::Sent)).await
    }

    /// Starts the same over a CDR that answers a contribution as `echo` says.
    async fn start_echoing(
        wiring: Wiring,
        lookup: ResponseTemplate,
        log: Option<Arc<AccessLog>>,
        ((directory, template, opt), echo): ((&Path, &str, &str), Echo),
    ) -> Result<Self, Box<dyn Error>> {
        let cdr = MockServer::start().await;
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!(
                "/definition/template/adl1.4/{template}"
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(&cdr)
            .await;
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/ehr"))
            .respond_with(lookup)
            .mount(&cdr)
            .await;
        mount_echo(&cdr, CONTAINERS, echo).await;
        let set = programs::read_set(directory)?;
        let templates =
            programs::fetch_templates(std::slice::from_ref(&set), &client(&cdr), None).await?;
        let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
        crate::conform::checked(&cdr, &compiled).await;
        let store = Arc::new(MemoryStore::default());
        let facade_settings = crate::support::served_identity(&cdr, settings()).await;
        let facade = Arc::new(Facade::new(
            compiled,
            handle(&store),
            client(&cdr),
            facade_settings,
        ));
        let serving = Serving::start_routed(Arc::clone(&facade), wiring, log).await?;
        Ok(Self {
            cdr,
            facade,
            state: store,
            serving,
        })
    }

    /// Starts another replica: a face over the same CDR and state store, with
    /// the mappings of `directory` and claims of its own.
    async fn replica(&self, wiring: Wiring, directory: &Path) -> Result<Serving, Box<dyn Error>> {
        let settings = self.facade.settings().clone();
        self.replica_of((settings, directory), wiring).await
    }

    /// Starts another replica as [`Self::replica`] does, whose facade runs with `settings`.
    async fn replica_of(
        &self,
        (settings, directory): (ferrobridge_server::facade::Settings, &Path),
        wiring: Wiring,
    ) -> Result<Serving, Box<dyn Error>> {
        let set = programs::read_set(directory)?;
        let sets = std::slice::from_ref(&set);
        let templates = programs::fetch_templates(sets, &client(&self.cdr), None).await?;
        let facade = Facade::new(
            programs::compile_sets(sets, &templates)?,
            self.facade.store_handle(),
            self.facade.client().clone(),
            settings,
        );
        Serving::start_routed(Arc::new(facade), wiring, None).await
    }

    /// Has the CDR hold every template of the fixtures in another form than
    /// the server ships it, so each mapping waits for its own.
    pub(crate) async fn hold_templates(&self) -> Result<(), Box<dyn Error>> {
        let set = programs::read_set(Path::new(FIXTURES))?;
        let sets = std::slice::from_ref(&set);
        let templates = programs::fetch_templates(sets, &client(&self.cdr), None).await?;
        let holds = Arc::new(Holds::default());
        for template in templates.keys() {
            holds.hold(template, Fault::Differs, String::from("another form"));
        }
        self.facade.replace(
            programs::compile_sets(sets, &templates)?.with_holds(holds),
            ferrobridge_server::facade::search::Catalog::default(),
        );
        Ok(())
    }

    /// Sends one framed message on a new connection and reads the answer.
    pub(crate) async fn send(&self, message: &[u8]) -> Result<String, Box<dyn Error>> {
        self.serving.send(message).await
    }

    /// Counts the contribution commits the CDR received.
    pub(crate) async fn contributions(&self) -> usize {
        self.requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await
            .len()
    }

    /// Returns the bodies of the requests the CDR received on `path`.
    pub(crate) async fn requests(&self, method: &str, path: &str) -> Vec<Vec<u8>> {
        self.cdr
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|request| request.method.as_str() == method && request.url.path() == path)
            .map(|request| request.body)
            .collect()
    }

    /// Has the identity source know no patient until the returned switch is
    /// on (`PIXm` 3.1.0 §2:3.83.4.2.2.2).
    ///
    /// A switch, since the guard of a scoped `wiremock` 0.6.5 mock ends another
    /// mock once a request has sorted them by priority.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(crate) async fn unknown_patient(&self) -> Arc<AtomicBool> {
        let registered = Arc::new(AtomicBool::new(false));
        let asked = Arc::clone(&registered);
        Mock::given(matchers::method("POST"))
            .and(matchers::path(crate::support::PIX_PATH))
            .and(move |_: &Request| !asked.load(Ordering::SeqCst))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "resourceType": "OperationOutcome",
                "issue": [{
                    "severity": "error",
                    "code": "not-found",
                    "diagnostics": "sourceIdentifier Patient Identifier not found",
                }],
            })))
            .with_priority(1)
            .mount(&self.cdr)
            .await;
        registered
    }

    /// Signals the stop and waits for the listener to end.
    pub(crate) async fn stop(self) -> Result<(), Box<dyn Error>> {
        self.serving.stop().await
    }
}

/// Fails unless `counts` holds one HL7 v2 message, answered `(aa, ae, ar)`,
/// and `mapping_failures` engine refusals.
fn assert_counted(counts: &Counts, (aa, ae, ar): (u64, u64, u64), mapping_failures: u64) {
    let messages = counts
        .groups
        .iter()
        .find(|(key, _)| key.as_str() == ferrobridge_server::usage_report::HL7V2_MESSAGE)
        .map(|(_, group)| group.total());
    assert_eq!(Some(1), messages, "one message is timed");
    assert_eq!(
        (aa, ae, ar, mapping_failures),
        (
            crate::support::counter(counts, "hl7v2_aa"),
            crate::support::counter(counts, "hl7v2_ae"),
            crate::support::counter(counts, "hl7v2_ar"),
            crate::support::counter(counts, "mapping_failures")
        ),
        "the acknowledgment codes and the mapping failures"
    );
}

mod another_person;
mod answers;
mod authors;
mod certificate;
mod clinician;
mod correction_record;
mod disposition;
mod documents;
mod domains;
mod dry_run;
mod facility;
mod feeder_audit;
mod intake;
mod known;
mod laboratory;
mod laboratory_places;
mod line_feed;
mod local_codes;
mod local_values;
mod lost;
mod meanwhile;
mod merged_numbers;
mod number;
mod own_parties;
mod patient_index;
mod plain;
mod processing;
mod proofs;
mod ranges;
mod registry;
mod relay;
mod remarks;
mod repeats;
mod reports;
mod routes;
mod same_order;
mod second_number;
mod senders;
mod tables;
mod times;
mod tls_files;
mod translated;
mod trial;
mod unitless;
mod vaccination;
mod vaccination_record;
mod visit;
mod visit_admitted;
mod visit_death;
mod visit_encounter;
mod visit_orders;
mod visit_places;
mod visit_record;
mod waiting;
