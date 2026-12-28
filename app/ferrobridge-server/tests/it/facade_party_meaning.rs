// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party resource that says something its party has no place for (#3250).
//!
//! FHIR R4 calls an element a modifier when "it cannot be safely ignored" and
//! lets an application reject "instances that contain values outside those they
//! support" (`conformance-rules.html` §2.1.0.4). A create and an update answer
//! `422` with the element's name and write nothing, and `$validate` says the
//! same. The set is the shipped `annex-x`, the CDR a stub that is never written
//! to; every person is invented.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::store::Store;
use ferrobridge_server::mappings::shipped::Library;
use ferrobridge_server::mappings::shipped::Shipped;
use fhirconnect::model::load::MappingSet;
use http::Method;
use http::StatusCode;
use serde_json::json;
use wiremock::MockServer;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_update::standing;
use crate::facade_party_update::updated;

/// The id of a party an update names.
pub(crate) const PARTY: &str = "8849182c-82ad-4088-a07f-48ead4180515";

/// The facade over `annex-x` with its parties, and the CDR it would write to.
pub(crate) async fn facade() -> Result<(Arc<Facade>, MockServer), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    Ok((facade_over(&cdr.uri(), &cdr).await?, cdr))
}

/// The facade over `annex-x` with its parties, writing to the CDR at `cdr` and
/// asking the identity source `identity` serves.
pub(crate) async fn facade_over(
    cdr: &str,
    identity: &MockServer,
) -> Result<Arc<Facade>, Box<dyn Error>> {
    let set = Shipped::named("annex-x").ok_or("the set ships")?;
    facade_of(&programs::read_sets(&[set], None)?, cdr, identity).await
}

/// [`facade_over`] with the mapping sets `sets`, over templates that ship.
pub(crate) async fn facade_of(
    sets: &[MappingSet],
    cdr: &str,
    identity: &MockServer,
) -> Result<Arc<Facade>, Box<dyn Error>> {
    let client = CdrClient::new(&CdrConfig::new(cdr.parse()?).with_demographic(true))?;
    let indexes = Library::of(sets)?
        .iter()
        .map(|template| (template.id().to_owned(), Arc::clone(template.index())))
        .collect();
    let compiled = programs::compile_sets(sets, &indexes)?;
    programs::check_parties(&compiled, true)?;
    let store: Arc<dyn Store> = Arc::new(MemoryStore::default());
    let (_pix, subject) = crate::support::per_identifier(&[]).await;
    let settings = Settings {
        base_url: String::from("http://ferrobridge.invalid/fhir"),
        ehr_policy: Policy::Existing,
        subject,
        system_id: String::from("ferrobridge.test"),
        language: String::from("en"),
        territory: String::from("GB"),
        ehr_status_system: None,
        custodian: crate::facade::custodian(),
    };
    let settings = crate::support::served_identity(identity, settings).await;
    Ok(Arc::new(Facade::new(compiled, store, client, settings)))
}

/// The identifiers of a new person, with the type draft `EEHRxF` Annex X asks of
/// `EHDSPatient.identifier` (1..1).
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn identifiers() -> serde_json::Value {
    json!([{
        "type": {"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0203",
            "code": "NI"
        }]},
        "system": "urn:oid:2.999.1.1",
        "value": "SYN-0001"
    }])
}

/// The body of a `resource_type` with a name, and `more` beside it.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn party(resource_type: &str, more: &serde_json::Value) -> serde_json::Value {
    let mut body = json!({
        "resourceType": resource_type,
        "identifier": identifiers(),
    });
    body["name"] = match resource_type {
        "Organization" => json!("Synthetic Hospital"),
        _ => json!([{"use": "official", "family": "Wolderink", "given": ["Sanne"]}]),
    };
    if let (Some(body), Some(more)) = (body.as_object_mut(), more.as_object()) {
        for (key, value) in more {
            body.insert(key.clone(), value.clone());
        }
    }
    body
}

/// The FHIRPath each error of `outcome` names.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn named(outcome: &serde_json::Value) -> Vec<String> {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| issue["severity"] == "error")
        .filter_map(|issue| issue["expression"][0].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_modifier_a_party_has_no_place_for_refuses_the_write_by_name()
-> Result<(), Box<dyn Error>> {
    let (facade, cdr) = facade().await?;
    let link = |kind: &str| json!({"link": [{"other": {"reference": "Patient/1"}, "type": kind}]});
    let cases = [
        (
            "Patient",
            json!({"active": false}),
            "Patient.active",
            "the patient reads as one in use",
        ),
        (
            "Patient",
            link("replaced-by"),
            "Patient.link[0]",
            "Do not send it again without the link: it would be registered as a patient in use",
        ),
        (
            "Patient",
            link("refer"),
            "Patient.link[0]",
            "nobody reading this patient is sent to the other one",
        ),
        (
            "Patient",
            link("seealso"),
            "Patient.link[0]",
            "nobody reading this patient is sent to the other one",
        ),
        // R4 has this one say that the survivor's record took over another, which the CDR holds
        // no word of, so the survivor is refused with it.
        (
            "Patient",
            link("replaces"),
            "Patient.link[0]",
            "send this patient without the link",
        ),
        (
            "Patient",
            json!({"address": [{"use": "old", "city": "Wisselstede"}]}),
            "Patient.address[0].use",
            "no place for the value `old`",
        ),
        (
            "Patient",
            json!({"telecom": [{"use": "old", "system": "phone", "value": "555-0100"}]}),
            "Patient.telecom[0].use",
            "no place for the value `old`",
        ),
        (
            "Organization",
            json!({"active": false}),
            "Organization.active",
            "no place for `Organization.active`",
        ),
    ];
    for (resource_type, more, path, words) in cases {
        let body = party(resource_type, &more);
        let created = with_body(Method::POST, &format!("/fhir/{resource_type}"), &body, None)?;
        let created = call(app(&facade), created).await?;
        assert_eq!(
            (StatusCode::UNPROCESSABLE_ENTITY, vec![path.to_owned()]),
            (created.0, named(&created.1)),
            "{more}: {}",
            created.1
        );
        let mut body = body;
        body["id"] = json!(PARTY);
        let at = format!("/fhir/{resource_type}/{PARTY}");
        let updated = call(app(&facade), with_body(Method::PUT, &at, &body, None)?).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, updated.0, "{more}");
        assert_eq!(vec![path.to_owned()], named(&updated.1), "{more}");
        let at = format!("/fhir/{resource_type}/$validate");
        let judged = call(app(&facade), with_body(Method::POST, &at, &body, None)?).await?;
        assert_eq!(StatusCode::OK, judged.0, "{more}: {}", judged.1);
        assert_eq!(
            vec![path.to_owned()],
            named(&judged.1),
            "{more}: the dry run says what the write says"
        );
        for said in [&created.1, &updated.1, &judged.1] {
            assert!(said.to_string().contains(words), "{more}: {said}");
            assert!(
                !said.to_string().contains("a later entry"),
                "a party has none: {said}"
            );
        }
    }
    let asked = cdr.received_requests().await.unwrap_or_default();
    assert!(
        asked.iter().all(|request| request.method == Method::GET),
        "nothing is written: {asked:?}"
    );
    Ok(())
}

#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn what_every_client_sends_refuses_nothing() -> Result<(), Box<dyn Error>> {
    let (facade, _cdr) = facade().await?;
    for (resource_type, more) in [
        ("Patient", json!({"active": true, "deceasedBoolean": false})),
        ("Patient", json!({"deceasedBoolean": true})),
        ("Patient", json!({"deceasedDateTime": "2026-12"})),
        (
            "Patient",
            json!({
                "telecom": [{"use": "mobile", "system": "phone", "value": "555-0100"}],
                "address": [{"use": "home", "city": "Wisselstede"}],
            }),
        ),
        ("Organization", json!({"active": true})),
        ("Practitioner", json!({"active": true})),
        (
            "Patient",
            json!({"name": [{"use": "maiden", "family": "Wolderink"}]}),
        ),
        (
            "Practitioner",
            json!({"name": [{"use": "old", "family": "Wolderink"}]}),
        ),
    ] {
        let body = party(resource_type, &more);
        let at = format!("/fhir/{resource_type}/$validate");
        let judged = call(app(&facade), with_body(Method::POST, &at, &body, None)?).await?;
        assert_eq!(StatusCode::OK, judged.0, "{more}: {}", judged.1);
        assert_eq!(
            Vec::<String>::new(),
            named(&judged.1),
            "{more}: {}",
            judged.1
        );
    }
    Ok(())
}

/// The FHIRPath each warning of `outcome` names.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn told(outcome: &serde_json::Value) -> Vec<String> {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| issue["severity"] == "warning")
        .filter_map(|issue| issue["expression"][0].as_str().map(str::to_owned))
        .collect()
}

/// What a professional's definition has no place for is named by the create and by
/// `$validate`, and a professional stored whole gets no such word (#3288).
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_party_write_names_what_it_left_out() -> Result<(), Box<dyn Error>> {
    let (facade, cdr) = facade().await?;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path("/demographic/person"))
        .respond_with(
            wiremock::ResponseTemplate::new(204)
                .insert_header("ETag", format!("\"{PARTY}::ferrobridge.test::1\"")),
        )
        .mount(&cdr)
        .await;
    for (more, left_out) in [
        (json!({"gender": "female"}), vec!["Practitioner.gender"]),
        (json!({}), Vec::new()),
    ] {
        let body = party("Practitioner", &more);
        let mut create = with_body(Method::POST, "/fhir/Practitioner", &body, None)?;
        create.headers_mut().insert(
            "Prefer",
            http::HeaderValue::from_static("return=OperationOutcome"),
        );
        let (status, answer) = call(app(&facade), create).await?;
        assert_eq!(StatusCode::CREATED, status, "{answer}");
        assert_eq!(left_out, told(&answer), "{answer}");
        let at = "/fhir/Practitioner/$validate";
        let (_, judged) = call(app(&facade), with_body(Method::POST, at, &body, None)?).await?;
        assert_eq!(left_out, told(&judged), "{judged}");
    }
    Ok(())
}

/// R4 lets a `Patient` have no name, and the RM holds no `PARTY` without an identity
/// (RM 1.1.0 Demographic IM, `PARTY.identities`), so the sender is told what to send.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_patient_without_a_name_is_refused_by_that_name() -> Result<(), Box<dyn Error>> {
    let (facade, _cdr) = facade().await?;
    let body = json!({"resourceType": "Patient", "identifier": identifiers()});
    let sent = with_body(Method::POST, "/fhir/Patient", &body, None)?;
    let (status, answer) = call(app(&facade), sent).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    assert_eq!(
        vec![String::from("Patient.name")],
        named(&answer),
        "{answer}"
    );
    Ok(())
}

/// R4 `Patient.gender` is one of four codes (`administrative-gender`), and the definition holds a
/// sex for each. A patient with one is stored with the code and its words, reads back
/// with it, and can be changed.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn every_gender_is_stored_reads_back_and_stays() -> Result<(), Box<dyn Error>> {
    let sex = |person: &serde_json::Value| {
        let items = person["details"]["items"].as_array()?;
        items
            .iter()
            .find(|item| item["archetype_node_id"] == "id5")
            .cloned()
    };
    for (gender, code, words) in [
        ("male", "at10", "Male"),
        ("female", "at11", "Female"),
        ("other", "at12", "Intersex or indeterminate"),
        ("unknown", "at13", "Not declared/inadequately described"),
    ] {
        let (facade, _cdr) = facade().await?;
        let body = party("Patient", &json!({"gender": gender}));
        let judged = with_body(Method::POST, "/fhir/Patient/$validate", &body, None)?;
        let (status, judged) = call(app(&facade), judged).await?;
        assert_eq!(StatusCode::OK, status, "{gender}: {judged}");
        assert!(named(&judged).is_empty(), "{gender}: {judged}");
        assert!(
            !told(&judged).contains(&String::from("Patient.gender")),
            "{gender}: {judged}"
        );

        let (status, answer, sent) = updated(&standing(), |resource| {
            resource["gender"] = json!(gender);
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::OK, status, "{gender}: {answer}");
        let mut person = sent.ok_or("the CDR was sent a version")?;
        let held = sex(&person).ok_or("the version holds a sex")?;
        assert_eq!(
            json!([code, words]),
            json!([
                held["value"]["defining_code"]["code_string"],
                held["value"]["value"]
            ]),
            "{gender}: {held}"
        );

        person["uid"] = standing()["uid"].clone();
        let mut shown = json!(null);
        let (status, answer, sent) = updated(&person, |resource| {
            shown = resource["gender"].clone();
            resource["birthDate"] = json!("1966-04-06");
            Some(())
        })
        .await?;
        assert_eq!(json!(gender), shown, "it reads back");
        assert_eq!(StatusCode::OK, status, "{gender}: {answer}");
        assert_eq!(Some(held), sent.as_ref().and_then(sex), "{gender} stays");
    }
    Ok(())
}
