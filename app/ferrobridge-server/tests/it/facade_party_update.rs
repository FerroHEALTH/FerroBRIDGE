// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a person whose record holds more than FHIR shows of it (#3267).
//!
//! A client reads a `Patient`, changes it and sends it back. It cannot know that
//! the `PERSON` also names the health record it is about, a care relationship or
//! what an address is for, so the version it leads to keeps them. No
//! specification governs this: our own design. The set is the shipped `annex-x`
//! and every person is invented.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::Facade;
use http::Method;
use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::PARTY;
use crate::facade_party_meaning::facade;

/// The version the CDR holds.
const STANDS: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::1";

/// The version an update makes.
const WRITTEN: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::2";

/// A name of the definition's own `code`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn coded(code: &str, text: &str) -> serde_json::Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": text,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
            "code_string": code
        }
    })
}

/// A node `id` of `class`, `more` being the rest of it.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn node(class: &str, id: &str, more: serde_json::Value) -> serde_json::Value {
    let mut node = json!({
        "_type": class,
        "archetype_node_id": id,
        "name": {"_type": "DV_TEXT", "value": id}
    });
    if let (Some(node), serde_json::Value::Object(more)) = (node.as_object_mut(), more) {
        node.extend(more);
    }
    node
}

/// An element `id` of `text`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn text(id: &str, text: &str) -> serde_json::Value {
    node(
        "ELEMENT",
        id,
        json!({"value": {"_type": "DV_TEXT", "value": text}}),
    )
}

/// An electronic address of the type `kind`, for the use `usage`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn number(kind: &serde_json::Value, usage: &serde_json::Value, value: &str) -> serde_json::Value {
    let usage = node("ELEMENT", "id21", json!({"value": usage}));
    let items = json!({"items": [usage, text("id22", value)]});
    let details = node("ITEM_TREE", "id20", items);
    node("ADDRESS", "id19", json!({"name": kind, "details": details}))
}

/// The person as the CDR holds it: what FHIR shows, and in the same nodes and
/// beside them what it does not.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn standing() -> serde_json::Value {
    let identifier = |id: &str, issuer: &str, value: &str| {
        let value = json!({"_type": "DV_IDENTIFIER", "issuer": issuer, "id": value});
        node("ELEMENT", id, json!({"value": value}))
    };
    let mut subject = identifier("id36", "urn:oid:2.999.30", "p-1");
    subject["name"] = json!({
        "_type": "DV_CODED_TEXT",
        "value": "record_subject",
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_access"},
            "code_string": "record_subject"
        }
    });
    let details = json!({"items": [
        identifier("id3", crate::support::PATIENT_SYSTEM, "SYN-0001"),
        node("ELEMENT", "id4", json!({"value": {"_type": "DV_DATE", "value": "1966-04-05"}})),
        subject,
    ]});
    let full = json!({"items": [text("id9", "Sanne"), text("id10", "Wolderink")]});
    let phone = number(
        &coded("at40", "Telephone"),
        &coded("at50", "Personal"),
        "555-0100",
    );
    let mobile = number(
        &coded("at42", "Mobile"),
        &coded("at51", "Business"),
        "555-0111",
    );
    let cared = json!({"items": [node(
        "ELEMENT",
        "id34",
        json!({"value": {
            "_type": "DV_CODED_TEXT",
            "value": "in care of",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_access"},
                "code_string": "care"
            }
        }}),
    )]});
    let party = |kind: &str, id: &str| {
        json!({
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": kind,
            "id": {"_type": "HIER_OBJECT_ID", "value": id}
        })
    };
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0";
    node(
        "PERSON",
        archetype,
        json!({
            "uid": {"_type": "OBJECT_VERSION_ID", "value": STANDS},
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": {"_type": "ARCHETYPE_ID", "value": archetype},
                "template_id": {"_type": "TEMPLATE_ID", "value": archetype},
                "rm_version": "1.1.0"
            },
            "details": node("ITEM_TREE", "id2", details),
            "identities": [node(
                "PARTY_IDENTITY",
                "id6",
                json!({
                    "name": coded("at24", "Legal name"),
                    "details": node("ITEM_TREE", "id7", full)
                }),
            )],
            "contacts": [
                node("CONTACT", "id11", json!({"addresses": [phone]})),
                node("CONTACT", "id11", json!({"addresses": [mobile]}))
            ],
            "relationships": [node(
                "PARTY_RELATIONSHIP",
                "id32",
                json!({
                    "source": party("PERSON", PARTY),
                    "target": party("ORGANISATION", "0d2f5c1e-7a55-4a0b-9a0e-3c1f6f2f9d11"),
                    "details": node("ITEM_TREE", "id33", cared)
                }),
            )]
        }),
    )
}

/// The facade over a CDR that holds `person` and takes an update of it.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn holding(person: &serde_json::Value) -> Result<(Arc<Facade>, MockServer), Box<dyn Error>> {
    let (facade, cdr) = facade().await?;
    let path = format!("/demographic/person/{PARTY}");
    Mock::given(matchers::method("GET"))
        .and(matchers::path(path.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("\"{STANDS}\""))
                .set_body_json(person),
        )
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(path.as_str()))
        .respond_with(ResponseTemplate::new(204).insert_header("ETag", format!("\"{WRITTEN}\"")))
        .mount(&cdr)
        .await;
    Ok((facade, cdr))
}

/// Reads the patient over FHIR, lets `change` change it and sends it back;
/// returns the answer and the version the CDR was sent, if any.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
async fn updated(
    person: &serde_json::Value,
    change: impl FnOnce(&mut serde_json::Value) -> Option<()>,
) -> Result<(StatusCode, serde_json::Value, Option<serde_json::Value>), Box<dyn Error>> {
    let (facade, cdr) = holding(person).await?;
    let at = format!("/fhir/Patient/{PARTY}");
    let read = http::Request::get(at.as_str()).body(axum::body::Body::empty())?;
    let (status, mut resource) = call(app(&facade), read).await?;
    assert_eq!(StatusCode::OK, status, "{resource}");
    change(&mut resource).ok_or("the patient reads with what the case changes")?;
    let (status, answer) =
        call(app(&facade), with_body(Method::PUT, &at, &resource, None)?).await?;
    let asked = cdr.received_requests().await.unwrap_or_default();
    let sent = asked.iter().find(|request| request.method == Method::PUT);
    let mut sent: Option<serde_json::Value> = sent
        .map(|request| serde_json::from_slice(&request.body))
        .transpose()?;
    if let Some(sent) = sent.as_mut().and_then(serde_json::Value::as_object_mut) {
        sent.remove("uid");
    }
    Ok((status, answer, sent))
}

/// [`standing`] without the uid of its version, which a write does not repeat.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn kept() -> serde_json::Value {
    let mut kept = standing();
    if let Some(members) = kept.as_object_mut() {
        members.remove("uid");
    }
    kept
}

/// The telephone number that reads as `value`.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn telecom<'r>(
    resource: &'r mut serde_json::Value,
    value: &str,
) -> Option<&'r mut serde_json::Value> {
    let numbers = resource["telecom"].as_array_mut()?;
    numbers.iter_mut().find(|number| number["value"] == value)
}

#[tokio::test]
async fn a_resource_sent_back_as_it_was_read_changes_nothing() -> Result<(), Box<dyn Error>> {
    let (status, answer, sent) = updated(&standing(), |_unchanged| Some(())).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(kept()), sent);
    Ok(())
}

#[tokio::test]
async fn a_new_number_changes_the_number_and_nothing_else() -> Result<(), Box<dyn Error>> {
    let (status, answer, sent) = updated(&standing(), |resource| {
        telecom(resource, "555-0111")?["value"] = json!("555-0199");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let mut expected = kept();
    let items = &mut expected["contacts"][1]["addresses"][0]["details"]["items"];
    items[1]["value"]["value"] = json!("555-0199");
    assert_eq!(
        Some(expected),
        sent,
        "the record subject, the care relationship, the use of each number and the kind of name stay"
    );
    Ok(())
}

#[tokio::test]
async fn what_the_client_takes_out_goes() -> Result<(), Box<dyn Error>> {
    let (status, answer, sent) = updated(&standing(), |resource| {
        resource.as_object_mut()?.remove("birthDate")?;
        let numbers = resource["telecom"].as_array_mut()?;
        numbers.retain(|number| number["value"] != "555-0100");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let mut expected = kept();
    expected["details"]["items"]
        .as_array_mut()
        .ok_or("the details have items")?
        .remove(1);
    expected["contacts"]
        .as_array_mut()
        .ok_or("the person has contacts")?
        .remove(0);
    assert_eq!(Some(expected), sent);
    Ok(())
}

#[tokio::test]
async fn two_numbers_changed_at_once_are_refused_by_name() -> Result<(), Box<dyn Error>> {
    let (status, answer, sent) = updated(&standing(), |resource| {
        telecom(resource, "555-0100")?["value"] = json!("555-0198");
        telecom(resource, "555-0111")?["value"] = json!("555-0199");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    let said = answer["issue"][0]["diagnostics"]
        .as_str()
        .unwrap_or_default();
    assert!(said.contains("/contacts/addresses[id19]"), "{answer}");
    assert_eq!(None, sent, "nothing is written");
    Ok(())
}
