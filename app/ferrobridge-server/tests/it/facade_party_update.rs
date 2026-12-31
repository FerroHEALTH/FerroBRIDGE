// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a person whose record holds more than FHIR shows of it (#3267).
//!
//! A client reads a `Patient`, changes it and sends it back. It cannot know that
//! the `PERSON` also names the health record it is about, a contact person or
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
use crate::facade_party_meaning::facade_over;

/// The version the CDR holds.
pub(crate) const STANDS: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::1";

/// The version an update makes.
const WRITTEN: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::2";

/// A name of the definition's own `code`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn coded(code: &str, text: &str) -> serde_json::Value {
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

/// Returns the source of the definition `archetype` of a person.
fn definition(archetype: &str) -> Option<&'static str> {
    use ferrobridge_testkit::fixtures;
    let known = [
        (
            fixtures::FERROEHR_PATIENT_PERSON_ID,
            fixtures::FERROEHR_PATIENT_PERSON_ADL2,
        ),
        (FIRST, fixtures::FERROEHR_FIRST_PATIENT_PERSON_ADL2),
        (
            fixtures::FERROEHR_PROFESSIONAL_PERSON_ID,
            fixtures::FERROEHR_PROFESSIONAL_PERSON_ADL2,
        ),
        (
            fixtures::FERROBRIDGE_RELATED_PERSON_ID,
            fixtures::FERROBRIDGE_RELATED_PERSON_ADL2,
        ),
    ];
    let found = known.into_iter().find(|(id, _)| *id == archetype);
    found.map(|(_, source)| source)
}

/// Returns `person` with each node that [`node`] names by its id named by the term of
/// its definition, as an application names it that builds a person from the definition
/// (openEHR RM 1.1.0, Common IM, `LOCATABLE.name`). An update tells a node with a name
/// of its own from a new one.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn by_terms(mut person: serde_json::Value) -> serde_json::Value {
    let archetype = person["archetype_node_id"].as_str().map(str::to_owned);
    if let Some(source) = archetype.as_deref().and_then(definition) {
        name_by(&mut person, source);
    }
    person
}

/// Names each node in `value` that is named by its id by its term in `source`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn name_by(value: &mut serde_json::Value, source: &str) {
    match value {
        serde_json::Value::Object(members) => {
            let id = members.get("archetype_node_id").and_then(|id| id.as_str());
            let id = id.filter(|id| members.get("name").is_some_and(|name| name["value"] == *id));
            // The root is named by the first term of its archetype.
            let code = id.map(|id| {
                if id.starts_with("openEHR-") {
                    "id1"
                } else {
                    id
                }
            });
            let term = code.and_then(|code| {
                let (_, rest) = source.split_once(&format!("[\"{code}\"] = <text = <\""))?;
                rest.split_once('"').map(|(term, _)| term)
            });
            if let Some(term) = term {
                members.insert(
                    String::from("name"),
                    json!({"_type": "DV_TEXT", "value": term}),
                );
            }
            for member in members.values_mut() {
                name_by(member, source);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                name_by(item, source);
            }
        }
        _ => {}
    }
}

/// A node `id` of `class`, `more` being the rest of it.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn node(class: &str, id: &str, more: serde_json::Value) -> serde_json::Value {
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
pub(crate) fn text(id: &str, text: &str) -> serde_json::Value {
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

/// Every kind of relationship the present definition holds, and FHIR shows none of
/// them: a contact person, a payer and a provider.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn relationships() -> serde_json::Value {
    let party = |kind: &str, id: &str| {
        json!({
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": kind,
            "id": {"_type": "HIER_OBJECT_ID", "value": id}
        })
    };
    let to = |id: &str, tree: &str, items: serde_json::Value| {
        node(
            "PARTY_RELATIONSHIP",
            id,
            json!({
                "source": party("PERSON", PARTY),
                "target": party("ORGANISATION", "0d2f5c1e-7a55-4a0b-9a0e-3c1f6f2f9d11"),
                "details": node("ITEM_TREE", tree, items)
            }),
        )
    };
    let number = |id: &str| {
        let value = json!({"_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.40", "id": "n-1"});
        json!({"items": [node("ELEMENT", id, json!({"value": value}))]})
    };
    json!([
        to("id23", "id24", json!({"items": [text("id25", "daughter")]})),
        to("id26", "id27", number("id28")),
        to("id29", "id30", number("id31")),
    ])
}

/// The person as the CDR holds it: what FHIR shows, and in the same nodes and
/// beside them what it does not.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn standing() -> serde_json::Value {
    standing_under(ferrobridge_testkit::fixtures::FERROEHR_PATIENT_PERSON_ID)
}

/// [`standing`] under the definition `archetype`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn standing_under(archetype: &str) -> serde_json::Value {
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
            "relationships": relationships()
        }),
    )
}

/// The facade over a CDR that holds `person` and takes an update of it.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) async fn holding(
    person: &serde_json::Value,
) -> Result<(Arc<Facade>, MockServer), Box<dyn Error>> {
    let (facade, cdr) = facade().await?;
    let path = format!("/demographic/person/{PARTY}");
    Mock::given(matchers::method("GET"))
        .and(matchers::path(path.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("\"{STANDS}\""))
                .set_body_json(by_terms(person.clone())),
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
pub(crate) async fn updated(
    person: &serde_json::Value,
    change: impl FnOnce(&mut serde_json::Value) -> Option<()>,
) -> Result<(StatusCode, serde_json::Value, Option<serde_json::Value>), Box<dyn Error>> {
    updated_as("Patient", person, change).await
}

/// [`updated`] for a client that asks what became of the update.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
pub(crate) async fn updated_and_told(
    person: &serde_json::Value,
    change: impl FnOnce(&mut serde_json::Value) -> Option<()>,
) -> Result<(StatusCode, serde_json::Value, Option<serde_json::Value>), Box<dyn Error>> {
    updated_preferring("return=OperationOutcome", "Patient", person, change).await
}

/// [`updated`] for the `resource_type` the person is served as.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
async fn updated_as(
    resource_type: &str,
    person: &serde_json::Value,
    change: impl FnOnce(&mut serde_json::Value) -> Option<()>,
) -> Result<(StatusCode, serde_json::Value, Option<serde_json::Value>), Box<dyn Error>> {
    updated_preferring("return=representation", resource_type, person, change).await
}

/// [`updated_as`] with the return preference `prefer`.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
async fn updated_preferring(
    prefer: &'static str,
    resource_type: &str,
    person: &serde_json::Value,
    change: impl FnOnce(&mut serde_json::Value) -> Option<()>,
) -> Result<(StatusCode, serde_json::Value, Option<serde_json::Value>), Box<dyn Error>> {
    let (facade, cdr) = holding(person).await?;
    let at = format!("/fhir/{resource_type}/{PARTY}");
    let read = http::Request::get(at.as_str()).body(axum::body::Body::empty())?;
    let (status, mut resource) = call(app(&facade), read).await?;
    assert_eq!(StatusCode::OK, status, "{resource}");
    change(&mut resource).ok_or("the resource reads with what the case changes")?;
    let mut request = with_body(Method::PUT, &at, &resource, None)?;
    let prefer = http::HeaderValue::from_static(prefer);
    request.headers_mut().insert("prefer", prefer);
    let (status, answer) = call(app(&facade), request).await?;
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

/// [`standing`] as a write repeats it.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn kept() -> serde_json::Value {
    unversioned(standing())
}

/// `kept` as [`holding`] holds it, without the uid of its version, which a write does
/// not repeat.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
pub(crate) fn unversioned(kept: serde_json::Value) -> serde_json::Value {
    let mut kept = by_terms(kept);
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
        "the record subject, the relationships, the use of each number and the kind of name stay"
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
    // Both are of one type: RM Demographic IM, `ADDRESS`, has the name say the type, so it
    // would tell a telephone from a mobile.
    let mut person = standing();
    person["contacts"][1]["addresses"][0]["name"] = coded("at40", "Telephone");
    let (status, answer, sent) = updated(&person, |resource| {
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

/// [`standing`] with an element `id5`, the sex of the person, for each of `more`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn person_with_sex(more: &[serde_json::Value]) -> Option<serde_json::Value> {
    let mut person = standing();
    let items = person["details"]["items"].as_array_mut()?;
    items.extend(more.iter().map(|more| node("ELEMENT", "id5", more.clone())));
    Some(person)
}

/// A sex that stands as not known shows no `gender`, and a client that knows it
/// writes it in that place: the definition holds one.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_sex_that_stood_as_unknown_is_filled_in() -> Result<(), Box<dyn Error>> {
    let unknown = json!({"null_flavour": {
        "_type": "DV_CODED_TEXT",
        "value": "unknown",
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
            "code_string": "253"
        }
    }});
    let person = person_with_sex(&[unknown]).ok_or("the details have items")?;
    let (status, answer, sent) = updated(&person, |resource| {
        resource["gender"]
            .is_null()
            .then(|| resource["gender"] = json!("female"))
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let sent = sent.ok_or("the CDR was sent a version")?;
    let sexes: Vec<_> = sent["details"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "id5")
        .collect();
    assert_eq!(1, sexes.len(), "{sexes:?}");
    assert_eq!("at11", sexes[0]["value"]["defining_code"]["code_string"]);
    assert!(sexes[0].get("null_flavour").is_none(), "{sexes:?}");
    Ok(())
}

/// The party an update leads to is held to its definition before it is written:
/// one with two of what may stand once is refused here, and not by the CDR.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_party_with_two_of_what_may_stand_once_is_no_party() -> Result<(), Box<dyn Error>> {
    let sex = |code: &str, text: &str| json!({"value": coded(code, text)});
    let person = person_with_sex(&[sex("at10", "Male"), sex("at11", "Female")])
        .ok_or("the details have items")?;
    let (facade, _cdr) = holding(&person).await?;
    let read =
        http::Request::get(format!("/fhir/Patient/{PARTY}")).body(axum::body::Body::empty())?;
    let (status, answer) = call(app(&facade), read).await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{answer}");
    let said = answer["issue"][0]["diagnostics"]
        .as_str()
        .unwrap_or_default();
    assert!(said.contains("too many occurrences"), "{answer}");
    Ok(())
}

/// A person of `archetype` with `more` in the place of what a patient holds.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn person_of(archetype: &str, more: serde_json::Value) -> serde_json::Value {
    let mut person = json!({
        "uid": {"_type": "OBJECT_VERSION_ID", "value": STANDS},
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": {"_type": "ARCHETYPE_ID", "value": archetype},
            "template_id": {"_type": "TEMPLATE_ID", "value": archetype},
            "rm_version": "1.1.0"
        }
    });
    if let (Some(person), serde_json::Value::Object(more)) = (person.as_object_mut(), more) {
        person.extend(more);
    }
    node("PERSON", archetype, person)
}

/// FHIR shows no address of a professional, so a corrected name keeps the
/// electronic address the CDR holds.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_professional_keeps_an_address_fhir_does_not_show() -> Result<(), Box<dyn Error>> {
    let mail = node(
        "ADDRESS",
        "id10",
        json!({"details": node("ITEM_TREE", "id11", json!({
            "items": [text("id12", "sanne@synthetic.example")]
        }))}),
    );
    let named = |family: &str| {
        let name = json!({"items": [text("id7", "Sanne"), text("id8", family)]});
        let name = json!({"details": node("ITEM_TREE", "id5", name)});
        person_of(
            "openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0",
            json!({
                "identities": [node("PARTY_IDENTITY", "id4", name)],
                "contacts": [node("CONTACT", "id9", json!({"addresses": [mail.clone()]}))]
            }),
        )
    };
    let (status, answer, sent) = updated_as("Practitioner", &named("Wolderink"), |resource| {
        resource["name"][0]["family"] = json!("Wolderink-Bos");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(unversioned(named("Wolderink-Bos"))), sent);
    Ok(())
}

/// The relationship to the patient stands with its own source, and an identifier
/// with who assigned it: a corrected name moves neither.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_related_person_keeps_the_relationship_as_it_stands() -> Result<(), Box<dyn Error>> {
    let reference = |kind: &str, id: &str| {
        json!({
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": kind,
            "id": {"_type": "HIER_OBJECT_ID", "value": id}
        })
    };
    let named = |family: &str| {
        let name = json!({"items": [text("id9", family)]});
        let name = json!({"details": node("ITEM_TREE", "id6", name)});
        let kind = json!({"items": [node("ELEMENT", "id12", json!({"value": {
            "_type": "DV_CODED_TEXT",
            "value": "mother",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {
                    "_type": "TERMINOLOGY_ID",
                    "value": "http://terminology.hl7.org/CodeSystem/v3-RoleCode"
                },
                "code_string": "MTH"
            }
        }}))]});
        let relationship = json!({
            "source": reference("PERSON", PARTY),
            "target": reference("PERSON", "5d1f7c0a-2b7e-4f0e-8a55-9f2f4f0f9d22"),
            "details": node("ITEM_TREE", "id11", kind),
            "time_validity": {
                "_type": "DV_INTERVAL",
                "lower": {"_type": "DV_DATE", "value": "2026-01-01"},
                "lower_unbounded": false,
                "lower_included": true,
                "upper_unbounded": true,
                "upper_included": false
            }
        });
        person_of(
            ferrobridge_testkit::fixtures::FERROBRIDGE_RELATED_PERSON_ID,
            json!({
                "identities": [node("PARTY_IDENTITY", "id5", name)],
                "relationships": [node("PARTY_RELATIONSHIP", "id10", relationship)]
            }),
        )
    };
    let (status, answer, sent) = updated_as("RelatedPerson", &named("Relative"), |resource| {
        resource["name"][0]["family"] = json!("Relative-Bos");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(unversioned(named("Relative-Bos"))), sent);
    Ok(())
}

/// Against the reference CDR, behind the `FERROBRIDGE_E2E` gate: a person who
/// names their health record gets a new number over FHIR, and the record the CDR
/// then holds names it still. It holds no relationship, whose source
/// would have to be the uid the CDR gives it.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
async fn the_reference_cdr_keeps_the_record_subject_over_an_update() -> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = ferrobridge_testkit::containers::cdr().await?;
    let identity = MockServer::start().await;
    let facade = facade_over(cdr.base_url(), &identity).await?;
    let mut person = unversioned(standing());
    if let Some(members) = person.as_object_mut() {
        members.remove("relationships");
    }
    let client = reqwest::Client::new();
    let route = format!("{}/demographic/person", cdr.base_url());
    let created = client
        .post(&route)
        .header("Content-Type", "application/json")
        .header("Prefer", "return=representation")
        .body(person.to_string())
        .send()
        .await?;
    let status = created.status();
    let created: serde_json::Value = created.json().await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");
    let id = created["uid"]["value"]
        .as_str()
        .and_then(|uid| uid.split("::").next())
        .ok_or("the CDR names the person")?
        .to_owned();

    let at = format!("/fhir/Patient/{id}");
    let read = http::Request::get(at.as_str()).body(axum::body::Body::empty())?;
    let (status, mut resource) = call(app(&facade), read).await?;
    assert_eq!(StatusCode::OK, status, "{resource}");
    telecom(&mut resource, "555-0111").ok_or("the number reads")?["value"] = json!("555-0199");
    let update = with_body(Method::PUT, &at, &resource, None)?;
    let (status, answer) = call(app(&facade), update).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");

    let held = client.get(format!("{route}/{id}")).send().await?;
    let held: serde_json::Value = held.json().await?;
    let number = "/contacts/1/addresses/0/details/items/1/value/value";
    assert_eq!(Some(&json!("555-0199")), held.pointer(number), "{held}");
    assert_eq!(
        person["details"], held["details"],
        "the record subject stands"
    );
    assert_eq!(person["identities"], held["identities"], "{held}");
    Ok(())
}

/// The definition FerroBRIDGE wrote a patient under up to v0.0.44.
const FIRST: &str = ferrobridge_testkit::fixtures::FERROEHR_FIRST_PATIENT_PERSON_ID;

/// A patient under the first definition is read as it always was, and an update
/// writes them under the present one, with all the record holds.
#[tokio::test]
async fn an_update_brings_a_patient_under_the_present_definition() -> Result<(), Box<dyn Error>> {
    let (status, answer, sent) = updated(&standing_under(FIRST), |resource| {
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
        "every node under the present definition"
    );
    Ok(())
}

/// The first definition held a care relationship inside the person, and the
/// present one does not. An update that would drop it is refused by its path.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_update_that_would_drop_a_care_relationship_is_refused() -> Result<(), Box<dyn Error>> {
    let mut person = standing_under(FIRST);
    let relationships = person["relationships"]
        .as_array_mut()
        .ok_or("the person has relationships")?;
    let mut care = relationships.first().ok_or("a relationship")?.clone();
    care["archetype_node_id"] = json!("id32");
    care["details"] = node(
        "ITEM_TREE",
        "id33",
        json!({"items": [node(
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
        )]}),
    );
    relationships.push(care);
    let (status, answer, sent) = updated(&person, |resource| {
        telecom(resource, "555-0111")?["value"] = json!("555-0199");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    assert!(answer.to_string().contains("id32"), "{answer}");
    assert_eq!(None, sent, "nothing is written");
    Ok(())
}

/// The archetype gives a node a name of its own (openEHR RM 1.1.0, Common IM,
/// `LOCATABLE.name`), and an application may name its instance otherwise. The definition
/// allows one date of birth, so the element is that one whatever its name is (#3538).
#[tokio::test]
async fn a_date_of_birth_under_another_name_is_corrected() -> Result<(), Box<dyn Error>> {
    const PLACE: &str = "/details/items/1";
    let mut person = standing();
    let born = person.pointer_mut(PLACE).ok_or("a date of birth")?;
    born["name"]["value"] = json!("Geboortedatum");
    let (status, answer, sent) = updated(&person, |resource| {
        resource["birthDate"] = json!("1966-05-04");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let mut expected = unversioned(person);
    let born = expected.pointer_mut(PLACE).ok_or("a date of birth")?;
    born["value"]["value"] = json!("1966-05-04");
    assert_eq!(Some(expected), sent, "the element keeps its name");
    Ok(())
}
