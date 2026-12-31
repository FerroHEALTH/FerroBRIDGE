// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Shared helpers: a capturing log writer, test settings, a test state and a
//! terminology translator.

use ferrobridge_server::state::AppState;
use ferrobridge_server::terminology::Translator;
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrohealth_health::registry::Registry;
use ferrohealth_server::section::ServerSection;
use ferrohealth_telemetry::section::Rendering;
use std::error::Error;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tracing_subscriber::fmt::MakeWriter;
use wiremock::MockServer;

/// Returns a synthetic secret drawn at random for this run, so no credential
/// literal sits in the tree.
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
pub(crate) fn random_secret() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Returns the `Authorization` value of the Basic credential of `user` and
/// `password`: RFC 7617 §2, `Basic` and the base64 of `user:password`.
pub(crate) fn basic_authorization(user: &str, password: &str) -> String {
    use base64::Engine as _;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    )
}

/// The smallest `[identity_source]` table, which an enabled facade needs.
pub(crate) const IDENTITY_SOURCE: &str = "[identity_source]\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\n\n[identity_source.endpoint]\nurl = \"http://127.0.0.1:9/fhir\"\n\n";

/// The identifier system the test patients' source identifiers are in.
pub(crate) const SOURCE_DOMAIN: &str = "urn:oid:2.999.1";

/// The identifier system of the testkit's synthetic patients.
pub(crate) const PATIENT_SYSTEM: &str = "http://example.org/fhir/sid/ferrobridge-patient";

/// The identifier system the testkit's synthetic resources name their
/// subject in.
pub(crate) const SUBJECT_SYSTEM: &str = "http://example.org/fhir/sid/ferrobridge-subject";

/// Returns the identity source at `base` whose pseudonyms are in `domain`,
/// accepting source identifiers in [`SOURCE_DOMAIN`], [`PATIENT_SYSTEM`],
/// [`SUBJECT_SYSTEM`] and `domain`, in that order.
pub(crate) fn identity_source(
    base: &str,
    domain: &str,
) -> Arc<ferrobridge_server::identity_source::IdentitySource> {
    identity_source_accepting(
        base,
        domain,
        &[SOURCE_DOMAIN, PATIENT_SYSTEM, SUBJECT_SYSTEM, domain],
    )
}

/// Returns the identity source at `base` whose pseudonyms are in `domain`,
/// accepting source identifiers in `accepted`, in that order.
pub(crate) fn identity_source_accepting(
    base: &str,
    domain: &str,
    accepted: &[&str],
) -> Arc<ferrobridge_server::identity_source::IdentitySource> {
    identity_source_with((base, domain), accepted, false)
}

/// As [`identity_source_accepting`], asked whether a patient was merged when
/// `pdqm` says so.
fn identity_source_with(
    (base, domain): (&str, &str),
    accepted: &[&str],
    pdqm: bool,
) -> Arc<ferrobridge_server::identity_source::IdentitySource> {
    let section = ferrobridge_server::config::section::identity_source::IdentitySource {
        cache: None,
        endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
            url: ferrohealth_secret::secret_url::SecretUrl::new(base),
            ..ferrohealth_smart::config::endpoint::EndpointSection::default()
        },
        pseudonym_domain: String::from(domain),
        source_domains: accepted.iter().copied().map(String::from).collect(),
        pdqm,
        offers_patient_search: true,
    };
    Arc::new(
        ferrobridge_server::config::identity_source::resolve(&section)
            .expect("a legal identity source"),
    )
}

/// Returns the subject link whose pseudonyms are in `namespace`, over an
/// identity source no case reaches.
pub(crate) fn subject_link(namespace: &str) -> ferrobridge_server::identity::subject::SubjectLink {
    subject_link_at("http://127.0.0.1:9/fhir", namespace)
}

/// Returns the subject link whose pseudonyms are in `namespace`, over the
/// identity source at `base`.
pub(crate) fn subject_link_at(
    base: &str,
    namespace: &str,
) -> ferrobridge_server::identity::subject::SubjectLink {
    ferrobridge_server::identity::subject::SubjectLink::new(identity_source(base, namespace))
}

/// Returns the subject link whose pseudonyms are in `namespace`, over an
/// identity source that is asked whether a patient was merged.
pub(crate) fn subject_link_naming_merges(
    namespace: &str,
) -> ferrobridge_server::identity::subject::SubjectLink {
    ferrobridge_server::identity::subject::SubjectLink::new(identity_source_with(
        ("http://127.0.0.1:9/fhir", namespace),
        &[SOURCE_DOMAIN, PATIENT_SYSTEM, SUBJECT_SYSTEM, namespace],
        true,
    ))
}

/// The pseudonym the stub identity source answers every patient with.
pub(crate) const PSEUDONYM: &str = "synthetic-pseudonym-1";

/// The path of the stub identity source's `$ihe-pix` operation.
pub(crate) const PIX_PATH: &str = "/pix/Patient/$ihe-pix";

/// Returns the ITI-83 answer naming `pseudonym` in `domain`
/// (`PIXm` 3.1.0 §2:3.83.4.2.2.1).
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn pseudonym_answer(domain: &str, pseudonym: &str) -> wiremock::ResponseTemplate {
    wiremock::ResponseTemplate::new(200)
        .insert_header("Content-Type", "application/fhir+json")
        .set_body_json(serde_json::json!({
            "resourceType": "Parameters",
            "parameter": [
                {
                    "name": "targetIdentifier",
                    "valueIdentifier": {"system": domain, "value": pseudonym}
                },
                {"name": "targetId", "valueReference": {"reference": format!("Patient/{pseudonym}")}}
            ]
        }))
}

/// Returns the identity source's answer after a merge: the person has the
/// pseudonym `current` in `domain`, and had `before` (`PIXm` 3.1.0
/// §2:3.83.4.2.2.1).
pub(crate) fn merged_answer(
    domain: &str,
    (current, before): (&str, &str),
) -> wiremock::ResponseTemplate {
    targets(domain, &[(before, true), (current, false)])
}

/// Returns the identity source's answer that names each pseudonym of `found` in
/// `domain`, with whether it is an old one.
#[expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
fn targets(domain: &str, found: &[(&str, bool)]) -> wiremock::ResponseTemplate {
    let parameters: Vec<serde_json::Value> = found
        .iter()
        .map(|(value, is_old)| {
            let mut identifier = serde_json::json!({"system": domain, "value": value});
            if *is_old {
                identifier["use"] = serde_json::json!("old");
            }
            serde_json::json!({"name": "targetIdentifier", "valueIdentifier": identifier})
        })
        .collect();
    wiremock::ResponseTemplate::new(200)
        .insert_header("Content-Type", "application/fhir+json")
        .set_body_json(serde_json::json!({
            "resourceType": "Parameters",
            "parameter": parameters
        }))
}

/// Returns `settings` asking the identity source served by `server` under
/// `/pix`, which answers every patient with [`PSEUDONYM`].
pub(crate) async fn served_identity(
    server: &MockServer,
    settings: ferrobridge_server::facade::Settings,
) -> ferrobridge_server::facade::Settings {
    let domain = settings.subject.namespace().to_owned();
    served_identity_accepting(
        server,
        settings,
        &[
            SOURCE_DOMAIN,
            PATIENT_SYSTEM,
            SUBJECT_SYSTEM,
            domain.as_str(),
        ],
    )
    .await
}

/// Mounts on `server` at `priority` the identity source's answer to a question
/// about a pseudonym of `domain`: the person has no other one.
async fn mount_no_other(server: &MockServer, domain: &str, priority: u8) {
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PIX_PATH))
        .and(wiremock::matchers::body_string_contains(format!(
            "\"{domain}|"
        )))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_raw(r#"{"resourceType":"Parameters"}"#, "application/fhir+json"),
        )
        .with_priority(priority)
        .mount(server)
        .await;
}

/// Holds `store` to what it says of the earlier deliveries of the entries of one message.
pub(crate) async fn is_told_how_far_entries_came(
    store: &dyn ferrobridge_server::identity::store::Store,
) -> Result<(), Box<dyn Error>> {
    use ferrobridge_server::identity::ExternalResourceId;
    use ferrobridge_server::identity::record::{
        CommittedSource, ConsumedSource, Delivered, SourceVersion,
    };
    let entry = |version: &str| {
        let id = ExternalResourceId::new("sender-1")?;
        Ok::<_, Box<dyn Error>>(SourceVersion::new(
            "message:ORU",
            id,
            Some(version.to_owned()),
        ))
    };
    let of = |is_bound, is_unfinished| Delivered {
        is_bound,
        is_unfinished,
    };
    let (new, sent, bound) = (entry("entry-0")?, entry("entry-1")?, entry("entry-2")?);
    let ehr_id = String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11");
    let committed = CommittedSource {
        ehr_id: ehr_id.clone(),
        contribution_uid: String::from("contribution-1"),
    };
    store.record_committed(&sent, &committed).await?;
    store.record_committed(&bound, &committed).await?;
    let consumed = ConsumedSource {
        ehr_id,
        versioned_object_uid: String::from("uid-1"),
        internal_id: String::from("abc"),
        context: String::from("c"),
    };
    store.record_consumed(&bound, &consumed).await?;
    let entries = [new, sent, bound];
    for (entries, delivered, told) in [
        (&entries[..0], of(false, false), "no entry"),
        (&entries[..1], of(false, false), "one that never came"),
        (&entries[..2], of(false, true), "one that is not finished"),
        (&entries[2..], of(true, false), "one that is bound"),
        (&entries[..], of(true, true), "one of each"),
    ] {
        assert_eq!(delivered, store.delivered(entries).await?, "{told}");
    }
    Ok(())
}

/// The path of the stub identity source's patient search (ITI-78).
pub(crate) const PDQ_PATH: &str = "/pix/Patient/_search";

/// The identity source's answer that nobody has a number.
fn nobody() -> wiremock::ResponseTemplate {
    let nobody = r#"{"resourceType":"Bundle","type":"searchset","total":0,"link":[{"relation":"self","url":"https://pix.example.org/fhir/Patient/_search"}]}"#;
    wiremock::ResponseTemplate::new(200).set_body_raw(nobody, "application/fhir+json")
}

/// Mounts on `server` the identity source's answer to who has a number (ITI-78): nobody, but
/// for what another mock answers first.
pub(crate) async fn mount_nobody(server: &MockServer) {
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PDQ_PATH))
        .respond_with(nobody())
        .with_priority(u8::MAX)
        .mount(server)
        .await;
}

/// Mounts on `server` that the identity source says once, and before every other answer, that
/// nobody has a number (ITI-78).
pub(crate) async fn mount_nobody_once(server: &MockServer) {
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PDQ_PATH))
        .respond_with(nobody())
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
}

/// Whether `request` is one to the patient index, which the cases serve on the stub of the CDR.
pub(crate) fn is_of_the_index(request: &wiremock::Request) -> bool {
    [PIX_PATH, PDQ_PATH].contains(&request.url.path())
}

/// Mounts on `server` at `priority` the identity source's answer to who has a number (ITI-78):
/// one patient with the given name `given`, born on `birth`.
pub(crate) async fn mount_holder(server: &MockServer, named: (&str, &str), priority: u8) {
    mount_holders(server, &[(named, true)], priority).await;
}

/// Mounts on `server` an identity source that answers as that of [`mount_holder`] at the first
/// priority, `late`.
pub(crate) async fn mount_late_holder(
    server: &MockServer,
    named: (&str, &str),
    late: std::time::Duration,
) {
    let patient = holder(0, named, true);
    mount_matches(server, &[patient], (1, late)).await;
}

/// Returns the holder at `place`, with their given name and birth date, each left out when it is
/// empty, and whether they are `active`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn holder(place: usize, (given, birth): (&str, &str), active: bool) -> serde_json::Value {
    let mut patient = serde_json::json!({
        "resourceType": "Patient",
        "id": format!("holder-{place}"),
        "active": active,
        "identifier": [{"system": SOURCE_DOMAIN, "value": "synthetic-number"}]
    });
    if !given.is_empty() {
        patient["name"] = serde_json::json!([{"family": "Synthetic", "given": [given]}]);
    }
    if !birth.is_empty() {
        patient["birthDate"] = serde_json::json!(birth);
    }
    patient
}

/// Mounts on `server` at `priority` the identity source's answer to who has a number (ITI-78):
/// each of `holders`, their given name and birth date, each left out when it is empty, and
/// whether they are active.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) async fn mount_holders(
    server: &MockServer,
    holders: &[((&str, &str), bool)],
    priority: u8,
) {
    let patients: Vec<serde_json::Value> = holders
        .iter()
        .enumerate()
        .map(|(place, (named, active))| holder(place, *named, *active))
        .collect();
    mount_matches(server, &patients, (priority, std::time::Duration::ZERO)).await;
}

/// Mounts on `server` at `priority` the identity source's answer to who has `number` of the domain
/// `system` (ITI-78): a patient named `given`, born on `birth`, who has it from the day `first` on.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) async fn mount_holder_from(
    server: &MockServer,
    (given, birth): (&str, &str),
    ((system, number), first): ((&str, &str), &str),
    priority: u8,
) {
    let patient = serde_json::json!({
        "resourceType": "Patient",
        "id": "holder-0",
        "active": true,
        "identifier": [{"system": system, "value": number, "period": {"start": first}}],
        "name": [{"family": "Synthetic", "given": [given]}],
        "birthDate": birth
    });
    mount_matches(server, &[patient], (priority, std::time::Duration::ZERO)).await;
}

/// Mounts on `server` at `priority` that the identity source names one patient for every number,
/// the resource `id`, and states nothing else of them (ITI-78).
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) async fn mount_unnamed(server: &MockServer, id: &str, priority: u8) {
    let patient = serde_json::json!({
        "resourceType": "Patient",
        "id": id,
        "active": true,
        "identifier": [{"system": SOURCE_DOMAIN, "value": "synthetic-number"}]
    });
    mount_matches(server, &[patient], (priority, std::time::Duration::ZERO)).await;
}

/// Mounts on `server` at `priority` the identity source's answer to who has a number (ITI-78):
/// `patients`, `late`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn mount_matches(
    server: &MockServer,
    patients: &[serde_json::Value],
    (priority, late): (u8, std::time::Duration),
) {
    let entries: Vec<serde_json::Value> = patients
        .iter()
        .map(|patient| {
            let id = patient["id"].as_str().unwrap_or_default();
            serde_json::json!({
                "fullUrl": format!("https://pix.example.org/fhir/Patient/{id}"),
                "resource": patient,
                "search": {"mode": "match"}
            })
        })
        .collect();
    let found = serde_json::json!({
        "resourceType": "Bundle",
        "type": "searchset",
        "total": entries.len(),
        "link": [{"relation": "self", "url": "https://pix.example.org/fhir/Patient/_search"}],
        "entry": entries
    });
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PDQ_PATH))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_raw(found.to_string(), "application/fhir+json")
                .set_delay(late),
        )
        .with_priority(priority)
        .mount(server)
        .await;
}

/// Mounts on `server` an identity source under `/pix` that answers every
/// patient with [`PSEUDONYM`] in `domain`, and knows of no merge.
pub(crate) async fn mount_pseudonym(server: &MockServer, domain: &str) {
    mount_nobody(server).await;
    mount_no_other(server, domain, 9).await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PIX_PATH))
        .respond_with(pseudonym_answer(domain, PSEUDONYM))
        .with_priority(10)
        .mount(server)
        .await;
}

/// Returns `settings` asking the identity source served by `server` under
/// `/pix`, which answers every patient with [`PSEUDONYM`] and accepts source
/// identifiers in `accepted`.
pub(crate) async fn served_identity_accepting(
    server: &MockServer,
    settings: ferrobridge_server::facade::Settings,
    accepted: &[&str],
) -> ferrobridge_server::facade::Settings {
    let domain = settings.subject.namespace().to_owned();
    mount_pseudonym(server, &domain).await;
    let pdqm = settings.subject.identity().asks_about_merges();
    let base = format!("{}/pix", server.uri());
    ferrobridge_server::facade::Settings {
        subject: ferrobridge_server::identity::subject::SubjectLink::new(identity_source_with(
            (&base, &domain),
            accepted,
            pdqm,
        )),
        ..settings
    }
}

/// Returns `settings` as they are when the configuration says that the identity source offers no
/// patient search (`offers_patient_search = false`).
pub(crate) fn without_patient_search(
    settings: ferrobridge_server::facade::Settings,
) -> ferrobridge_server::facade::Settings {
    let identity = settings.subject.identity().clone();
    let identity = identity.offering_patient_search(false);
    ferrobridge_server::facade::Settings {
        subject: ferrobridge_server::identity::subject::SubjectLink::new(Arc::new(identity)),
        ..settings
    }
}

/// Has the identity source of `server` answer from now on, before every other answer but those of
/// a `place` below, who has a number (ITI-78) with `status` and, when there is one, an issue `code`.
pub(crate) async fn mount_no_search(
    server: &MockServer,
    (status, code): (u16, Option<&str>),
    place: u8,
) {
    let answer = wiremock::ResponseTemplate::new(status);
    let answer = match code {
        Some(code) => answer.set_body_raw(
            format!(
                r#"{{"resourceType":"OperationOutcome","issue":[{{"severity":"error","code":"{code}"}}]}}"#
            ),
            "application/fhir+json",
        ),
        None => answer,
    };
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PDQ_PATH))
        .respond_with(answer)
        .with_priority(u8::MAX.saturating_sub(place))
        .mount(server)
        .await;
}

/// The domain the per-identifier stub identity source mints pseudonyms in.
pub(crate) const PSEUDONYM_DOMAIN: &str = "urn:oid:2.999.9";

/// Returns the pseudonym the per-identifier stub identity source answers the
/// source identifier `system` and `value` with, for a value no FHIR search
/// escape changes.
pub(crate) fn pseudonym_of(system: &str, value: &str) -> String {
    token_pseudonym(&format!("{system}|{value}"))
}

/// Returns the pseudonym of the `sourceIdentifier` token `token`: distinct
/// tokens get distinct pseudonyms.
fn token_pseudonym(token: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(token.as_bytes());
    let mut head = [0_u8; 16];
    head.copy_from_slice(&digest[..16]);
    format!("pseudonym-{:032x}", u128::from_be_bytes(head))
}

/// A stub `$ihe-pix` that answers each `sourceIdentifier` of an ITI-83 `POST`
/// with its own pseudonym in `domain`.
struct PerIdentifier {
    /// The pseudonym domain.
    domain: String,
}

impl wiremock::Respond for PerIdentifier {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
        let token = serde_json::from_slice::<serde_json::Value>(&request.body)
            .ok()
            .and_then(|parameters| {
                parameters["parameter"]
                    .as_array()?
                    .iter()
                    .find(|parameter| parameter["name"] == "sourceIdentifier")?["valueString"]
                    .as_str()
                    .map(str::to_owned)
            });
        match token {
            Some(token) => pseudonym_answer(&self.domain, &token_pseudonym(&token)),
            None => wiremock::ResponseTemplate::new(400),
        }
    }
}

/// Returns a stub identity source and the subject link over it, minting in
/// [`PSEUDONYM_DOMAIN`] and accepting [`SOURCE_DOMAIN`], [`PATIENT_SYSTEM`]
/// and [`SUBJECT_SYSTEM`] then `more`: each source identifier gets its own
/// pseudonym ([`pseudonym_of`]), so each subject keeps its own EHR.
pub(crate) async fn per_identifier(
    more: &[&str],
) -> (
    MockServer,
    ferrobridge_server::identity::subject::SubjectLink,
) {
    let server = MockServer::start().await;
    mount_nobody(&server).await;
    mount_no_other(&server, PSEUDONYM_DOMAIN, 4).await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(PIX_PATH))
        .respond_with(PerIdentifier {
            domain: String::from(PSEUDONYM_DOMAIN),
        })
        .mount(&server)
        .await;
    let mut accepted = vec![SOURCE_DOMAIN, PATIENT_SYSTEM, SUBJECT_SYSTEM];
    accepted.extend_from_slice(more);
    let link = ferrobridge_server::identity::subject::SubjectLink::new(identity_source_accepting(
        &format!("{}/pix", server.uri()),
        PSEUDONYM_DOMAIN,
        &accepted,
    ));
    (server, link)
}

/// A merge in the stub identity source, undone when it is dropped.
///
/// A scoped mock of wiremock 0.6.5 cannot undo it: the server sorts its mocks by
/// priority, and the guard then takes another mock away.
#[derive(Debug)]
pub(crate) struct Merge(Arc<AtomicBool>);

impl Drop for Merge {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Merges the patient with the number `old` into the one with the number `now`
/// in the identity source [`per_identifier`] serves, until what this returns is
/// dropped.
pub(crate) async fn merged(server: &MockServer, (now, old): (&str, &str)) -> Merge {
    let stands = Arc::new(AtomicBool::new(true));
    let merge = Merge(Arc::clone(&stands));
    let pseudonym = |number: &str| pseudonym_of(SOURCE_DOMAIN, number);
    let (now, old) = ((now, pseudonym(now)), (old, pseudonym(old)));
    let both = merged_answer(PSEUDONYM_DOMAIN, (now.1.as_str(), old.1.as_str()));
    // The index is asked by a number, and by the pseudonym of either person, which it then
    // leaves out: the source identifier "shall not be included in the returned Response"
    // (PIXm 3.1.0 §2:3.83.4.2.2.1).
    let answers = [
        (
            format!("|{}", now.1),
            targets(PSEUDONYM_DOMAIN, &[(old.1.as_str(), true)]),
        ),
        (
            format!("|{}", old.1),
            targets(PSEUDONYM_DOMAIN, &[(now.1.as_str(), false)]),
        ),
        (format!("|{}", now.0), both.clone()),
        (format!("|{}", old.0), both),
    ];
    for (asked, answer) in answers {
        let stands = Arc::clone(&stands);
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path(PIX_PATH))
            .and(move |request: &wiremock::Request| {
                let body = String::from_utf8_lossy(&request.body);
                stands.load(Ordering::SeqCst) && body.contains(&asked)
            })
            .respond_with(answer)
            .with_priority(1)
            .mount(server)
            .await;
    }
    merge
}

/// A `tracing` writer that keeps every line in memory.
#[derive(Debug, Clone, Default)]
pub(crate) struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    /// Returns everything written so far.
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// The writer [`Logs`] hands out.
#[derive(Debug)]
pub(crate) struct LogsWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogsWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Logs {
    type Writer = LogsWriter;

    fn make_writer(&'a self) -> Self::Writer {
        LogsWriter(Arc::clone(&self.0))
    }
}

/// Returns server settings a test drives the middleware with: a request limit no
/// stalled machine reaches, a 5 s drain, a 1024-byte ceiling and no compression.
///
/// A test of the limit sets its own over a handler that never answers.
pub(crate) fn settings() -> ServerSection {
    ServerSection {
        listen: "127.0.0.1:0".parse().expect("a socket address"),
        request_timeout: ferrohealth_config::units::Duration::from_millis(600_000),
        shutdown_timeout: ferrohealth_config::units::Duration::from_millis(5_000),
        body_limit: ferrohealth_config::units::ByteSize::from_bytes(1024),
        compression: false,
        ..ServerSection::default()
    }
}

/// A second subscriber beside the one of a case. While there is one alone, `tracing` asks the
/// thread that reaches a line first whether anybody reads it, and a thread of another case, which
/// has no subscriber, switches that line off for all.
static SECOND: LazyLock<tracing::Dispatch> =
    LazyLock::new(|| tracing::Dispatch::new(tracing_subscriber::registry()));

/// Returns a subscriber that writes the console of `rendering`, filtered by
/// `filter`, to `writer`, as the family's console renders it.
pub(crate) fn subscriber<W>(
    rendering: Rendering,
    filter: &str,
    ansi: bool,
    writer: W,
) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    use tracing_subscriber::layer::SubscriberExt as _;
    LazyLock::force(&SECOND);
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(filter))
        .with(ferrohealth_telemetry::console::layer(
            rendering, ansi, writer,
        ))
}

/// Returns a state with no indicator and no logged query parameter.
pub(crate) fn state() -> Arc<AppState> {
    Arc::new(AppState::with_health(Registry::default()))
}

/// Returns a translator over the R4 terminology server `server` mocks.
pub(crate) fn translator(server: &MockServer) -> Result<Translator, Box<dyn Error>> {
    let config = Config::new(format!("{}/r4", server.uri()).parse()?, WireVersion::R4)
        .with_timeout(Duration::from_secs(5))
        .with_retry(RetryPolicy {
            max_attempts: 1,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(1),
        });
    Ok(Translator::new(Some(Client::new(config)?)))
}

/// Returns the count `counts` holds under the counter `name`, 0 when none.
pub(crate) fn counter(counts: &ferrohealth_usage_report::window::Counts, name: &str) -> u64 {
    counts
        .counters
        .iter()
        .find(|(key, _)| key.as_str() == name)
        .map_or(0, |(_, count)| *count)
}

/// Returns what `traffic` counted today for `lane`, as mapped, refused and
/// delivered.
pub(crate) fn lane_today(
    traffic: &ferrobridge_server::traffic::Traffic,
    lane: ferrobridge_operator_api::overview::TrafficLane,
) -> (u64, u64, u64) {
    traffic
        .read(&jiff::Timestamp::now(), &[])
        .lanes
        .into_iter()
        .find(|(counted, _)| *counted == lane)
        .map_or((0, 0, 0), |(_, counts)| {
            (counts.mapped, counts.refused, counts.delivered)
        })
}

/// Makes `entry` one about the mother of the patient: a `PARTY_RELATED` of
/// code 10 of the openEHR group "subject relationship".
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn about_mother(entry: &mut serde_json::Value) {
    entry["subject"] = serde_json::json!({
        "_type": "PARTY_RELATED",
        "name": "Synthetic mother",
        "relationship": {
            "_type": "DV_CODED_TEXT",
            "value": "mother",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "10"
            }
        }
    });
}
