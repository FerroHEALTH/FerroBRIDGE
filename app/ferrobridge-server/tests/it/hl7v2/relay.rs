// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two HL7 v2 senders committing under the one bridge client into the
//! reference CDR as a node that checks facilities.
//!
//! The CDR declares the bridge as its relay client, with a provider, two
//! facilities and the face's template. Each composition must name one of
//! those facilities by an identifier with its issuer
//! (`EVENT_CONTEXT.health_care_facility`), and its composer must name the
//! professional by an identifier (RM EHR IM, `COMPOSITION.composer`, "The
//! person primarily responsible for the content of the Composition"), or
//! the CDR refuses the commit with `422`. The bridge reaches it with its own
//! client credentials token (RFC 6749 §4.4), signed by the test issuer the
//! CDR trusts. A client of the `device` origin alone commits a device's result
//! only as a device act, whose composer identifier is its originating system.
//! Every message, identifier and name is synthetic.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::programs;
use ferrobridge_server::hl7v2::visit::stored;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::mappings::shipped::{Library, Shipped};
use ferrobridge_testkit::containers::Cdr;
use ferrobridge_testkit::facility_cdr::{Facility, RelayClient, relay};
use ferrobridge_testkit::mllp_tls::ClientIdentity;
use ferrobridge_testkit::oidc::{Provider, TokenAnswer};
use ferrobridge_testkit::post_quantum::Peer;
use ferrohealth_smart::client::{ClientCredentials, Endpoint};
use secrecy::SecretString;
use tokio::io::AsyncWriteExt;

use super::{
    FIXTURES, NORTHLAB, NORTHLAB_SUBJECT, PKI, Serving, face_settings, frame, read_ack, route,
};
use crate::facade::settings;

/// The issuer of the bridge's client credentials tokens.
const MACHINES: &str = "https://machines.ferrobridge.test";

/// The audience the CDR accepts the bridge's tokens for.
const AUDIENCE: &str = "ferroehr-machines";

/// The bridge's client id.
const CLIENT: &str = "ferrobridge";

/// The issuer of the facility identifiers the CDR checks.
const FACILITIES: &str = "urn:oid:2.999.1";

/// The issuer of the device identifiers a device sender's results name.
const DEVICES: &str = "urn:oid:2.999.9";

/// The issuer of the professionals the messages name.
const PROFESSIONALS: &str = "urn:oid:2.999.8";

/// The profile of the shipped allergy set.
const ALLERGY: &str = "http://hl7.eu/fhir/base/StructureDefinition/allergyIntolerance-eu-core";

/// The scopes the bridge's token carries: every composition, the templates
/// and every query (SMART on openEHR, `system/` resource scopes).
const SCOPES: &str = "system/composition-*.cruds system/template-*.cr system/aql-*.s";

/// The DNS name the sending facility SOUTHLAB's client certificate carries.
const SOUTHLAB_SUBJECT: &str = "southlab.example.org";

/// A result from `sender` for its patient `subject`, identified in the
/// universal id [`FACILITIES`], at the visit location whose facility is
/// `facility`, ordered by `clinician`, whose assigning authority is the
/// sender.
fn result(
    sender: &str,
    control_id: &str,
    subject: &str,
    facility: &str,
    clinician: &str,
) -> Vec<u8> {
    let segments = [
        format!(
            "MSH|^~\\&|LAB|{sender}|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|{control_id}|P|2.5.1"
        ),
        format!("PID|1||{subject}^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M"),
        format!("PV1|1|O|ROOM-1^^^{facility}"),
        String::from("ORC|RE|PLC-1|FIL-1"),
        format!(
            "OBR|1|PLC-1|FIL-1|2345-7^Glucose^LN|||20260925120000+0200|||||||||{clinician}^Doctor^Dana^^^^^^{sender}"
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

/// Returns `message` with a filler order number of its own, since a result
/// that comes again under one number is the same result.
fn under_another_order(message: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = std::str::from_utf8(message)?;
    assert!(text.contains("FIL-1"), "the number of the fixture");
    Ok(text.replace("FIL-1", "FIL-2").into_bytes())
}

/// Sends `message` to `serving` on a new connection as `identity` and reads
/// the answer.
async fn send_as(
    serving: &Serving,
    identity: &ClientIdentity,
    message: &[u8],
) -> Result<String, Box<dyn Error>> {
    let connector = PKI.connector(Some(identity), Peer::Hybrid)?;
    let mut stream = ferrobridge_testkit::mllp_tls::connect(serving.address, &connector).await?;
    stream.write_all(&frame(message)).await?;
    read_ack(&mut stream).await
}

/// The MSA segment of `ack`.
fn msa(ack: &str) -> Option<&str> {
    ack.split('\r').find(|segment| segment.starts_with("MSA|"))
}

/// Signs the bridge's client credentials token: an RFC 9068 access token
/// whose subject is the client, which marks it app-only.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn token(provider: &Provider) -> Result<String, Box<dyn Error>> {
    let now = jiff::Timestamp::now().as_second();
    let mut header = Provider::header();
    header.typ = Some(String::from("at+jwt"));
    Ok(provider.sign(
        &header,
        &serde_json::json!({
            "iss": MACHINES,
            "aud": AUDIENCE,
            "sub": CLIENT,
            "client_id": CLIENT,
            "iat": now,
            "exp": now.saturating_add(3600),
            "jti": "synthetic-bridge-access",
            "scope": SCOPES,
        }),
    )?)
}

/// Returns the facility name of every composition the CDR holds, sorted.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn stored_facilities(base_url: &str, token: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let answer: serde_json::Value = reqwest::Client::new()
        .post(format!("{base_url}/query/aql"))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "q": "SELECT c/context/health_care_facility/name FROM EHR e CONTAINS COMPOSITION c"
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut names: Vec<String> = answer["rows"]
        .as_array()
        .ok_or("the result set carries rows")?
        .iter()
        .filter_map(|row| row[0].as_str().map(str::to_owned))
        .collect();
    names.sort();
    Ok(names)
}

/// Starts the CDR as a node that declares the bridge as its system client of
/// `origins` for the facilities `NORTHWARD` and `SOUTHWARD`, trusting
/// `provider`'s key, with [`DEVICES`] as its device identifier issuer when
/// it is a `device` client.
async fn node(provider: &Provider, origins: &[&str]) -> Result<Cdr, Box<dyn Error>> {
    let facility = |id: &str| Facility {
        issuer: String::from(FACILITIES),
        id: String::from(id),
    };
    Ok(relay(&RelayClient {
        issuer: String::from(MACHINES),
        audience: String::from(AUDIENCE),
        keys: provider.jwks(),
        client_id: String::from(CLIENT),
        provider: Facility {
            issuer: String::from("urn:oid:2.999.7"),
            id: String::from("clinic"),
        },
        facilities: vec![facility("NORTHWARD"), facility("SOUTHWARD")],
        templates: vec![(
            String::from("ferrobridge.diagnose.v1"),
            ferrobridge_testkit::fixtures::DIAGNOSE_OPT
                .as_bytes()
                .to_vec(),
        )],
        origins: origins.iter().map(|origin| (*origin).to_owned()).collect(),
        device_identifier_issuers: origins
            .contains(&"device")
            .then(|| String::from(DEVICES))
            .into_iter()
            .collect(),
        professional_identifier_issuers: origins
            .contains(&"relay")
            .then(|| String::from(PROFESSIONALS))
            .into_iter()
            .collect(),
    })
    .await?)
}

/// Starts the face over `cdr`, reached with the client credentials grant at
/// `provider`, accepting NORTHLAB and SOUTHLAB on their own certificates,
/// each sender of `issuing` with the origin and the namespace of its systems it maps
/// to, with the stub identity source it asks, held while the face runs.
async fn face(
    cdr: &Cdr,
    provider: &Provider,
    issuing: std::collections::BTreeMap<&str, (&str, &str)>,
) -> Result<(Serving, wiremock::MockServer), Box<dyn Error>> {
    let client = client_of(cdr, provider)?;
    let set = programs::read_set(Path::new(FIXTURES))?;
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    served((client, Arc::default()), compiled, issuing).await
}

/// Returns the client that reaches `cdr` with the client credentials grant at `provider`.
fn client_of(cdr: &Cdr, provider: &Provider) -> Result<CdrClient, Box<dyn Error>> {
    let config = CdrConfig::new(cdr.base_url().parse()?).with_oauth(ClientCredentials::new(
        Endpoint::Token(provider.token_endpoint().parse()?),
        String::from(CLIENT),
        SecretString::from("synthetic-secret"),
    ));
    Ok(CdrClient::new(&config)?)
}

/// Starts the face over the mappings `compiled`, the CDR `client` calls and the identity map
/// `state`, as [`face`] does.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn served(
    (client, state): (CdrClient, Arc<MemoryStore>),
    compiled: programs::Programs,
    issuing: std::collections::BTreeMap<&str, (&str, &str)>,
) -> Result<(Serving, wiremock::MockServer), Box<dyn Error>> {
    let pix = wiremock::MockServer::start().await;
    let mut facade_settings = crate::support::served_identity(&pix, settings()).await;
    facade_settings.ehr_policy = Policy::CreateOnFirstWrite;
    let facade = Arc::new(Facade::new(compiled, state, client, facade_settings));
    let mut lane = face_settings(true);
    lane.sources = [
        ("NORTHLAB", NORTHLAB_SUBJECT),
        ("SOUTHLAB", SOUTHLAB_SUBJECT),
    ]
    .into_iter()
    .map(|(sender, subject)| {
        let mut routes = vec![route("LAB", sender, Some(subject), &[])];
        routes.extend(
            ["NORTHWARD", "SOUTHWARD", "EASTWARD"]
                .into_iter()
                .map(|ward| route("LAB", ward, Some(subject), &[])),
        );
        let mut source = serde_json::json!({
            "routes": routes,
            "profiles": {
                "Observation": super::PROFILE,
                "Encounter": stored::PROFILE,
                "AllergyIntolerance": ALLERGY,
            },
            "patient_domains": [super::PATIENTS],
            "facility_identifier_issuer": FACILITIES,
        });
        if let Some((origin, issuer)) = issuing.get(sender) {
            source["origin"] = serde_json::json!(origin);
            source["device_identifier_issuer"] = serde_json::json!(issuer);
        }
        source
    })
    .collect();
    Ok((Serving::start(facade, lane, None).await?, pix))
}

/// Starts the test issuer, answering the bridge's client credentials grant
/// with its token, and returns it with that token.
async fn issuing() -> Result<(Provider, String), Box<dyn Error>> {
    let provider = Provider::start().await?;
    let access = token(&provider)?;
    provider
        .answer_grant(
            "grant_type=client_credentials",
            &TokenAnswer {
                expires_in: Some(3600),
                ..TokenAnswer::bearer(&access)
            },
        )
        .await?;
    Ok((provider, access))
}

#[tokio::test]
async fn two_senders_commit_each_its_facility_under_the_one_bridge_client()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["relay"]).await?;
    let (serving, _pix) = face(&cdr, &provider, std::collections::BTreeMap::new()).await?;
    let southlab = PKI.client(SOUTHLAB_SUBJECT)?;

    let north = send_as(
        &serving,
        &NORTHLAB,
        &result(
            "NORTHLAB",
            "MSG-RELAY-N1",
            "synthetic-north-0001",
            "NORTHWARD",
            "DR-N",
        ),
    )
    .await?;
    assert_eq!(Some("MSA|AA|MSG-RELAY-N1"), msa(&north), "{north}");
    let south = send_as(
        &serving,
        &southlab,
        &result(
            "SOUTHLAB",
            "MSG-RELAY-S1",
            "synthetic-south-0001",
            "SOUTHWARD",
            "DR-S",
        ),
    )
    .await?;
    assert_eq!(Some("MSA|AA|MSG-RELAY-S1"), msa(&south), "{south}");
    assert_eq!(
        vec![String::from("NORTHWARD"), String::from("SOUTHWARD")],
        stored_facilities(cdr.base_url(), &access).await?,
        "each sender's composition names its own facility"
    );

    let east = send_as(
        &serving,
        &NORTHLAB,
        &under_another_order(&result(
            "NORTHLAB",
            "MSG-RELAY-E1",
            "synthetic-north-0001",
            "EASTWARD",
            "DR-N",
        ))?,
    )
    .await?;
    assert_eq!(
        Some("MSA|AE|MSG-RELAY-E1"),
        msa(&east),
        "the CDR refuses a facility its relay client does not commit for, which is about the content: {east}"
    );
    assert!(
        east.contains("422") && east.contains("health_care_facility"),
        "the refusal names the facility check: {east}"
    );
    assert_eq!(
        vec![String::from("NORTHWARD"), String::from("SOUTHWARD")],
        stored_facilities(cdr.base_url(), &access).await?,
        "nothing is committed for the refused facility"
    );
    serving.stop().await
}

/// The right answer is an `AA` with a warning. Every result stands already, and
/// its report names the ward the patient was on when it was made, which a move
/// does not change. The sender is told that the new ward is not taken in.
#[tokio::test]
async fn the_same_report_from_another_ward_stays_as_it_is_and_the_sender_is_told()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["relay"]).await?;
    let (serving, _pix) = face(&cdr, &provider, std::collections::BTreeMap::new()).await?;
    let from = |ward, number| result("NORTHLAB", number, "synthetic-north-0001", ward, "DR-N");
    let first = send_as(&serving, &NORTHLAB, &from("NORTHWARD", "MSG-RELAY-W1")).await?;
    assert_eq!(Some("MSA|AA|MSG-RELAY-W1"), msa(&first), "{first}");
    let moved = send_as(&serving, &NORTHLAB, &from("EASTWARD", "MSG-RELAY-W2")).await?;
    assert_eq!(Some("MSA|AA|MSG-RELAY-W2"), msa(&moved), "{moved}");
    assert!(
        moved.contains("not stored from this one: health_care_facility"),
        "the sender is told what is left out: {moved}"
    );
    assert_eq!(
        vec![String::from("NORTHWARD")],
        stored_facilities(cdr.base_url(), &access).await?,
        "one composition, as it was"
    );
    serving.stop().await
}

/// Returns the composer and the feeder audit of every composition the CDR holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn acts(base_url: &str, token: &str) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let answer: serde_json::Value = reqwest::Client::new()
        .post(format!("{base_url}/query/aql"))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "q": "SELECT c/composer, c/feeder_audit FROM EHR e CONTAINS COMPOSITION c"
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let rows = answer["rows"].as_array();
    Ok(rows.ok_or("the result set carries rows")?.clone())
}

/// Returns the composer's first identifier and the originating system of
/// every composition the CDR holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn device_acts(base_url: &str, token: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    acts(base_url, token)
        .await?
        .iter()
        .map(|row| {
            let identifier = row
                .pointer("/0/identifiers/0/id")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| format!("the composer carries no identifier: {row}"))?;
            let system = row
                .pointer("/1/originating_system_audit/system_id")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| format!("the composition names no originating system: {row}"))?;
            Ok((identifier.to_owned(), system.to_owned()))
        })
        .collect()
}

#[tokio::test]
async fn a_device_sender_s_result_commits_as_a_device_act_named_by_its_system_id()
-> Result<(), Box<dyn Error>> {
    // NOTE: no specification governs a device act: FerroEHR's own design (FerroHEALTH/FerroEHR#5008),
    // a composer identifier of a declared issuer equal to originating_system_audit.system_id.
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["device"]).await?;
    let (serving, _pix) = face(
        &cdr,
        &provider,
        std::collections::BTreeMap::from([("NORTHLAB", ("device", DEVICES))]),
    )
    .await?;
    let message = String::from_utf8(result(
        "NORTHLAB",
        "MSG-DEVICE-N1",
        "synthetic-north-0002",
        "NORTHWARD",
        "DR-N",
    ))?
    .replace(
        "|||20260925130000+0200",
        "|||20260925130000+0200||||ANALYSER-9",
    );
    let ack = send_as(&serving, &NORTHLAB, message.as_bytes()).await?;
    assert_eq!(
        Some("MSA|AA|MSG-DEVICE-N1"),
        msa(&ack),
        "a client of the device origin alone commits only a device act: {ack}"
    );
    assert_eq!(
        vec![(String::from("ANALYSER-9"), String::from("ANALYSER-9"))],
        device_acts(cdr.base_url(), &access).await?,
        "the composer's identifier is the originating system"
    );
    serving.stop().await
}

#[tokio::test]
async fn a_result_that_names_no_clinician_commits_as_an_act_of_the_system_that_sent_it()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["device"]).await?;
    let (serving, _pix) = face(
        &cdr,
        &provider,
        std::collections::BTreeMap::from([("NORTHLAB", ("clinician", DEVICES))]),
    )
    .await?;
    let message = String::from_utf8(result(
        "NORTHLAB",
        "MSG-UNNAMED-N1",
        "synthetic-north-0003",
        "NORTHWARD",
        "DR-N",
    ))?
    .replace("DR-N^Doctor^Dana^^^^^^NORTHLAB", "");
    let ack = send_as(&serving, &NORTHLAB, message.as_bytes()).await?;
    assert_eq!(
        Some("MSA|AA|MSG-UNNAMED-N1"),
        msa(&ack),
        "a CDR that asks for a professional takes it as a device's: {ack}"
    );
    assert_eq!(
        vec![(String::from("LAB"), String::from("LAB"))],
        device_acts(cdr.base_url(), &access).await?,
        "the composer is the system the result came from"
    );
    serving.stop().await
}

#[tokio::test]
async fn a_cdr_whose_grant_lacks_the_system_refuses_it_once_and_the_answer_names_the_grant()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["device"]).await?;
    // The source names no issuer, so the CDR sees no device in the composer.
    let (serving, _pix) = face(&cdr, &provider, std::collections::BTreeMap::new()).await?;
    let message = String::from_utf8(result(
        "NORTHLAB",
        "MSG-UNGRANTED-N1",
        "synthetic-north-0004",
        "NORTHWARD",
        "DR-N",
    ))?
    .replace("DR-N^Doctor^Dana^^^^^^NORTHLAB", "");
    let ack = send_as(&serving, &NORTHLAB, message.as_bytes()).await?;
    assert_eq!(Some("MSA|AE|MSG-UNGRANTED-N1"), msa(&ack), "{ack}");
    for named in ["`commit_composition`", "`device_identifier_issuer`"] {
        assert!(ack.contains(named), "the answer names {named}: {ack}");
    }
    assert!(
        device_acts(cdr.base_url(), &access).await?.is_empty(),
        "nothing is stored"
    );
    serving.stop().await
}

/// Returns the shipped sets of visits and allergies, with their templates in the CDR of
/// `client`.
async fn shipped(client: &CdrClient) -> Result<programs::Programs, Box<dyn Error>> {
    let shipped = (["hl7v2-visit", "hl7v2-allergy"].into_iter())
        .map(|name| Shipped::named(name).ok_or("the set is shipped"))
        .collect::<Result<Vec<_>, _>>()?;
    let sets = programs::read_sets(&shipped, None)?;
    let keeper = Keeper::new(Library::of(&sets)?, client.clone(), true);
    keeper.settle().await?;
    let templates = programs::fetch_templates(&sets, client, Some(keeper.library())).await?;
    Ok(programs::compile_sets(&sets, &templates)?)
}

/// An admission and an allergy that name nobody, over the shipped sets (#3575).
#[tokio::test]
async fn a_visit_and_an_allergy_that_name_no_clinician_commit_as_acts_of_their_system()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["device"]).await?;
    let client = client_of(&cdr, &provider)?;
    let compiled = shipped(&client).await?;
    let issuing = std::collections::BTreeMap::from([("NORTHLAB", ("clinician", DEVICES))]);
    let (serving, _pix) = served((client, Arc::default()), compiled, issuing).await?;
    let visit = format!(
        "PV1|1|I|WARD-1^ROOM-1^BED-1^NORTHWARD{}VISIT-1{}202612040845+0100",
        "|".repeat(16),
        "|".repeat(25)
    );
    let message = [
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261204100000+0100||ADT^A01^ADT_A01|MSG-ALLERGY-N1|P|2.5.1",
        "EVN||20261204100000+0100",
        "PID|1||synthetic-north-0005^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        visit.as_str(),
        "AL1|1|DA|7980^Penicillin^RXNORM|SV|Rash",
    ]
    .join("\r");
    let ack = send_as(&serving, &NORTHLAB, format!("{message}\r").as_bytes()).await?;
    assert_eq!(Some("MSA|AA|MSG-ALLERGY-N1"), msa(&ack), "{ack}");
    let of_the_system = (String::from("LAB"), String::from("LAB"));
    assert_eq!(
        vec![of_the_system.clone(), of_the_system],
        device_acts(cdr.base_url(), &access).await?,
        "the visit and the allergy: {ack}"
    );
    serving.stop().await
}

/// The visit names its doctor and the allergies nobody, so the CDR takes the visit alone.
/// Once the source names the issuer of its systems, the same message stores the allergies
/// (#3857).
#[tokio::test]
async fn the_same_message_stores_the_allergies_the_cdr_refused_once_the_cause_is_put_right()
-> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let (provider, access) = issuing().await?;
    let cdr = node(&provider, &["relay", "device"]).await?;
    let state = Arc::new(MemoryStore::default());
    let visit = format!(
        "PV1|1|I|WARD-1^ROOM-1^BED-1^NORTHWARD||||DR-N^Doctor^Dana^^^^^^&2.999.8&ISO{}VISIT-2{}202612040845+0100",
        "|".repeat(12),
        "|".repeat(25)
    );
    let message = [
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261204100000+0100||ADT^A01^ADT_A01|MSG-ALLERGY-N2|P|2.5.1",
        "EVN||20261204100000+0100",
        "PID|1||synthetic-north-0006^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        visit.as_str(),
        "AL1|1|DA|7980^Penicillin^RXNORM|SV|Rash",
        "AL1|2|FA|91935009^Allergy to peanut^SCT|MO|Hives",
    ]
    .join("\r");
    let message = format!("{message}\r");
    for (issuing, answer, of_the_system) in [
        (None, "MSA|AE|MSG-ALLERGY-N2", 0),
        (
            Some(("NORTHLAB", ("clinician", DEVICES))),
            "MSA|AA|MSG-ALLERGY-N2",
            2,
        ),
    ] {
        let client = client_of(&cdr, &provider)?;
        let compiled = shipped(&client).await?;
        let issuing = issuing.into_iter().collect();
        let (serving, _pix) = served((client, Arc::clone(&state)), compiled, issuing).await?;
        let ack = send_as(&serving, &NORTHLAB, message.as_bytes()).await?;
        assert_eq!(Some(answer), msa(&ack), "{ack}");
        for place in ["AL1^1^3", "AL1^2^3"] {
            let is_missing = ack.contains(&format!("ERR||{place}|207"))
                && ack.contains("this allergy is not stored");
            assert_eq!(of_the_system == 0, is_missing, "{place}: {ack}");
        }
        let mut stored = acts(cdr.base_url(), &access).await?;
        assert_eq!(
            of_the_system + 1,
            stored.len(),
            "the visit beside them: {stored:?}"
        );
        // The composer of the visit carries no identifier.
        stored.retain(|row| row[0]["identifiers"][0]["id"] == "LAB");
        assert_eq!(of_the_system, stored.len(), "{ack}");
        serving.stop().await?;
    }
    Ok(())
}
