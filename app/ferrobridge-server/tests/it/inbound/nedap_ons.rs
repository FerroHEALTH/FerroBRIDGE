// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Nedap Ons source template against Nedap's published examples
//! (<https://ons-api.nl/english/technical/Webhooks.html>): the Java HMAC
//! sample verifies, the notification model reads, the NOP pair is a probe,
//! and the template's calls read a client and its BSN below the tenant's
//! base, which its map renders as an R4 `Patient`.

use std::error::Error;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use aws_lc_rs::hmac;
use ferrobridge_fhirpath::eval::limits::Limits;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::inbound::apply::{Resolve as _, Resolved};
use ferrobridge_server::inbound::event::{Answered, Change, Reading};
use ferrobridge_server::inbound::resolve::Declared;
use ferrobridge_server::inbound::verify::{Key, Refused, Request};
use ferrobridge_server::sources::document::{Document, Webhook};
use ferrobridge_server::sources::{Source, Sources};
use ferrobridge_server::structuremap::engine::Engine;
use ferrobridge_server::structuremap::engine::translate::Terminology;
use ferrobridge_server::structuremap::model::Known;
use ferrobridge_server::structuremap::parse::parse;
use ferrobridge_server::structuremap::{Running, Set};
use ferrobridge_testkit::stubs::terminology;
use fhir_types::codec::Value;
use http::HeaderMap;
use serde_json::json;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

/// The repository root.
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The body of Nedap's Java sample.
pub(crate) const SAMPLE: &str = r#"{"customerCode":"TE1000","modelType":"client","eventType":"CREATE","id":1,"timestamp":"2024-08-22T10:08:11+02:00","amountOfRetries":0}"#;

/// The connector secret of Nedap's Java sample.
pub(crate) const SAMPLE_SECRET: &str = "SuperSecret";

/// The signature the Java sample prints for [`SAMPLE`] under [`SAMPLE_SECRET`].
pub(crate) const SAMPLE_SIGNATURE: &str = "a89bf4503874ce3069409bc195c003623fc660eefe8aed0106caba59d78fa1f160c006475b015767cd713b4fcd738c219a684155087fa77d5cb55d482a2525b4";

/// The lowercase hex HMAC-SHA-512 of `body` under [`SAMPLE_SECRET`], as
/// Nedap's Java sample computes it.
pub(crate) fn signature(body: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA512, SAMPLE_SECRET.as_bytes());
    hmac::sign(&key, body.as_bytes())
        .as_ref()
        .iter()
        .fold(String::new(), |mut text, byte| {
            write!(text, "{byte:02x}").expect("writing to a string");
            text
        })
}

/// Reads the file `path` below the repository root.
fn read(path: &str) -> Result<String, Box<dyn Error>> {
    Ok(std::fs::read_to_string(format!("{ROOT}/{path}"))?)
}

/// Returns the template as an operator API write.
pub(crate) fn template() -> Result<Write, Box<dyn Error>> {
    Ok(serde_json::from_str(&read(
        "inbound-templates/nedap-ons.json",
    )?)?)
}

/// Returns the template's webhook document with the tenant `TE1000` below
/// the production base.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn webhook() -> Result<Webhook, Box<dyn Error>> {
    let mut write = template()?;
    write.document["tenants"] = json!([{
        "tenant": "TE1000",
        "identifier_system": "urn:oid:2.16.840.1.113883.2.4.3.11.999.1",
        "base": "https://api.ons.io",
        "credentials": {"secret": "nedap-ons-te1000-certificate"}
    }]);
    match Document::read(write.kind, &write.document)? {
        Document::Webhook(webhook) => Ok(*webhook),
        _ => Err("the template is a webhook".into()),
    }
}

/// Returns the headers of a notification signed with `signature`.
fn signed(signature: &str) -> Result<HeaderMap, Box<dyn Error>> {
    let mut headers = HeaderMap::new();
    headers.insert("X-Signature-SHA512", signature.parse()?);
    Ok(headers)
}

#[test]
fn the_template_is_an_inert_webhook_that_declares_its_resolution() -> Result<(), Box<dyn Error>> {
    let write = template()?;
    assert_eq!(Kind::Webhook, write.kind);
    assert!(
        !write.enabled,
        "the template is inert until an operator enables it"
    );
    let webhook = webhook()?;
    let resolve = webhook.resolve.as_ref().ok_or("a resolution")?;
    assert_eq!(Some(404), resolve.removed_on);
    assert_eq!(4, webhook.limits.concurrency);
    let reconcile = webhook
        .recovery
        .reconcile
        .as_ref()
        .ok_or("the xstream polls")?;
    assert_eq!(
        vec![
            "https://api.ons.io/v0/xstream/clients/updates",
            "https://api.ons.io/v0/xstream/clients/deletes"
        ],
        reconcile
            .polls
            .iter()
            .map(|poll| poll.url.as_str())
            .collect::<Vec<_>>()
    );
    let document = Document::Webhook(Box::new(webhook.clone()));
    assert_eq!(
        vec![
            "nedap-ons-connector-secret",
            "nedap-ons-environment-certificate",
            "nedap-ons-te1000-certificate"
        ],
        document.secrets().into_iter().collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn the_java_sample_verifies_and_a_wrong_signature_does_not() -> Result<(), Box<dyn Error>> {
    let webhook = webhook()?;
    let keys = [Key::new(SAMPLE_SECRET.as_bytes().to_vec())];
    let headers = signed(SAMPLE_SIGNATURE)?;
    let request = Request {
        headers: &headers,
        body: SAMPLE.as_bytes(),
        peer: None,
        now: 0,
    };
    webhook.verify.verify(&request, &keys)?;
    assert_eq!(SAMPLE_SIGNATURE, signature(SAMPLE));
    let wrong = signed(&SAMPLE_SIGNATURE.replace('a', "b"))?;
    assert_eq!(
        Err(Refused::Mismatch),
        webhook.verify.verify(
            &Request {
                headers: &wrong,
                ..request
            },
            &keys
        )
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_notification_model_reads_and_the_nop_pair_is_a_probe() -> Result<(), Box<dyn Error>> {
    let webhook = webhook()?;
    let headers = HeaderMap::new();
    let notification = |model: &str, event: &str| {
        json!({
            "customerCode": "TE1002", "modelType": model, "eventType": event,
            "id": 1234, "timestamp": "2024-08-22T10:08:11+02:00", "amountOfRetries": 0
        })
    };
    for (event, change) in [
        ("CREATE", Change::Upsert),
        ("UPDATE", Change::Upsert),
        ("DELETE", Change::Remove),
    ] {
        let Reading::Store(read) = webhook
            .events
            .read(&headers, &notification("client", event))?
        else {
            return Err(format!("a client {event} is stored").into());
        };
        assert_eq!(change, read.change);
        assert_eq!(Some("TE1002"), read.tenant.as_deref());
        assert_eq!("1234", read.entity);
    }
    assert_eq!(
        Reading::Answer(Answered::Probe),
        webhook
            .events
            .read(&headers, &notification("client", "NOP"))?
    );
    for (model, event) in [
        ("client_address", "UPDATE"),
        ("care_tech_order_created", "CUSTOM"),
    ] {
        assert_eq!(
            Reading::Answer(Answered::Ignored),
            webhook.events.read(&headers, &notification(model, event))?
        );
    }
    let update = webhook
        .events
        .read(&headers, &notification("client", "UPDATE"))?;
    let create = webhook
        .events
        .read(&headers, &notification("client", "CREATE"))?;
    let (Reading::Store(update), Reading::Store(create)) = (update, create) else {
        return Err("both are stored".into());
    };
    assert_ne!(
        update.dedupe_key, create.dedupe_key,
        "an UPDATE before its CREATE is a second event of the same work item"
    );
    assert_eq!(update.entity, create.entity);
    Ok(())
}

/// Returns the template's map and logical models.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn set() -> Result<Set, Box<dyn Error>> {
    let mut set = Set::default();
    set.maps.push(parse(&read(
        "inbound-templates/nedap-ons/client-patient.map",
    )?)?);
    for model in ["client", "bsn"] {
        let json: serde_json::Value =
            serde_json::from_str(&read(&format!("inbound-templates/nedap-ons/{model}.json"))?)?;
        set.logical.add(&Value::from_serde_json(json))?;
    }
    Ok(set)
}

/// Mounts on `server` a terminology server translating through the
/// template's gender `ConceptMap`, and returns the translator over it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn gender_translator(server: &MockServer) -> Result<Terminology, Box<dyn Error>> {
    let concept_map: serde_json::Value = serde_json::from_str(&read(
        "terminology/nedap-ons-values/ConceptMap-gender.json",
    )?)?;
    let gender_map = concept_map["url"].as_str().ok_or("a ConceptMap URL")?;
    assert_eq!(
        json!([{"code": "female", "equivalence": "equivalent"}]),
        concept_map["group"][0]["element"][1]["target"],
        "the ConceptMap maps the Ons F to female"
    );
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/ConceptMap/$translate"))
        .and(matchers::body_string_contains(gender_map))
        .respond_with(terminology::translate(
            "equivalent",
            "http://hl7.org/fhir/administrative-gender",
            "female",
            "Female",
        ))
        .mount(server)
        .await;
    let config = ferrobridge_term::config::Config::new(
        format!("{}/r4", server.uri()).parse()?,
        ferrobridge_term::config::WireVersion::R4,
    )
    .with_timeout(Duration::from_secs(5));
    Ok(Terminology::new(
        ferrobridge_term::client::Client::new(config)?,
        tokio::runtime::Handle::current(),
    ))
}

/// The client `4711` as the Ons API answers it under the template's field
/// whitelist.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn client() -> serde_json::Value {
    json!({
        "id": 4711, "firstName": "Testa", "lastName": "Voorbeeld",
        "dateOfBirth": "1950-02-03", "gender": "F"
    })
}

/// The BSN of the client `4711`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bsn() -> serde_json::Value {
    json!({"clientId": 4711, "number": "999990019", "idVerified": true})
}

/// The `Patient` the template's map renders from [`client`] and [`bsn`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn rendered() -> serde_json::Value {
    json!({
        "resourceType": "Patient",
        "identifier": [{"system": "http://fhir.nl/fhir/NamingSystem/bsn", "value": "999990019"}],
        "name": [{"family": "Voorbeeld", "given": ["Testa"]}],
        "birthDate": "1950-02-03",
        "gender": "female"
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_template_map_renders_a_client_and_its_bsn() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    let translator = gender_translator(&server).await?;
    let set = set()?;
    let url = webhook()?.resolve.ok_or("a resolution")?.map;
    let engine = Arc::new(
        Engine::new(
            set.maps,
            Known {
                logical: set.logical,
            },
        )
        .with_translator(Arc::new(translator)),
    );
    let output = engine
        .transform_blocking(
            url,
            vec![
                Value::from_serde_json(client()),
                Value::from_serde_json(bsn()),
            ],
            String::from("Patient"),
        )
        .await?;
    assert_eq!(rendered(), serde_json::to_value(&output.target)?);
    Ok(())
}

/// Returns the template's source with the tenant `TE1002` below `base`,
/// over sources running the template's map and translating on `server`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn resolving(base: &str, server: &MockServer) -> Result<(Source, Declared), Box<dyn Error>> {
    let mut write = template()?;
    write.enabled = true;
    write.document["tenants"] = json!([{
        "tenant": "TE1002",
        "identifier_system": "urn:oid:2.16.840.1.113883.2.4.3.11.999.1",
        "base": base
    }]);
    let source = Source::fixed(&write)?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody:nothing@127.0.0.1:1/none?sslmode=disable")?;
    let running = Arc::new(Running::new(
        Some(Arc::new(gender_translator(server).await?)),
        Limits::default(),
    ));
    running.replace(set()?);
    let sources = Arc::new(Sources::new(pool, None).with_structuremaps(running));
    Ok((source, Declared::new(sources)))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_template_resolution_reads_a_client_and_its_bsn_below_the_tenant_base()
-> Result<(), Box<dyn Error>> {
    let ons = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/v0/administration/clients/4711"))
        .and(matchers::header("Accept", "application/json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(client()))
        .mount(&ons)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/v0/administration/clients/4711/bsn"))
        .respond_with(ResponseTemplate::new(200).set_body_json(bsn()))
        .mount(&ons)
        .await;
    let (source, declared) = resolving(&ons.uri(), &ons).await?;
    let tenant = source.parsed.tenants().first().ok_or("a tenant")?;
    let resolved = declared
        .patient(&source, tenant, "4711")
        .await
        .map_err(|failed| failed.reason)?;
    let Resolved::Patient(patient) = resolved else {
        return Err("the client resolves to a Patient".into());
    };
    assert_eq!(rendered(), serde_json::to_value(&patient)?);
    let calls = ons
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|request| request.url.path().starts_with("/v0/administration/"))
        .map(|request| {
            let header = |name: &str| {
                request
                    .headers
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            (
                request.url.path().to_owned(),
                header("X-Customer-Code"),
                header("X-Field-Whitelist"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        vec![
            (
                String::from("/v0/administration/clients/4711"),
                Some(String::from("TE1002")),
                Some(String::from(
                    "id,firstName,lastName,dateOfBirth,gender,deathDate"
                ))
            ),
            (
                String::from("/v0/administration/clients/4711/bsn"),
                Some(String::from("TE1002")),
                Some(String::from("number,idVerified"))
            )
        ],
        calls,
        "each call names the customer environment and the identity fields"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_the_ons_api_answers_404_for_resolves_as_removed() -> Result<(), Box<dyn Error>> {
    let ons = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/v0/administration/clients/4711"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&ons)
        .await;
    let (source, declared) = resolving(&ons.uri(), &ons).await?;
    let tenant = source.parsed.tenants().first().ok_or("a tenant")?;
    let resolved = declared
        .patient(&source, tenant, "4711")
        .await
        .map_err(|failed| failed.reason)?;
    assert!(matches!(resolved, Resolved::Removed));
    Ok(())
}
