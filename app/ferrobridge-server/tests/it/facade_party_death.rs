// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The death of a patient, held by the present definition as a flag and a date and
//! by R4 as one of the two (#3250).
//!
//! The set is the shipped `annex-x` and the CDR a stub; every person is invented.

use std::error::Error;

use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::PARTY;
use crate::facade_party_meaning::facade;
use crate::facade_party_update::coded;
use crate::facade_party_update::holding;
use crate::facade_party_update::node;
use crate::facade_party_update::standing;
use crate::facade_party_update::updated;
use crate::facade_party_update::updated_and_told;

/// The person of [`standing`] with a death that holds `items`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn died(items: &serde_json::Value) -> Option<serde_json::Value> {
    let mut person = standing();
    person["details"]["items"].as_array_mut()?.push(node(
        "CLUSTER",
        "id67",
        json!({"items": items}),
    ));
    Some(person)
}

/// The element that says whether the person has died.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn flag(value: bool) -> serde_json::Value {
    let value = json!({"_type": "DV_BOOLEAN", "value": value});
    node("ELEMENT", "id68", json!({"value": value}))
}

/// The element that says when the person died.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn date(class: &str, value: &str) -> serde_json::Value {
    let value = json!({"_type": class, "value": value});
    node("ELEMENT", "id69", json!({"value": value}))
}

/// The person of [`standing`] with a number whose time is no date.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
pub(crate) fn invalid() -> Option<serde_json::Value> {
    let mut person = standing();
    person["contacts"].as_array_mut()?.first_mut()?["time_validity"] = json!({
        "_type": "DV_INTERVAL",
        "upper": {"_type": "DV_DATE", "value": "last summer"},
        "lower_unbounded": true,
        "upper_unbounded": false,
        "lower_included": false,
        "upper_included": true
    });
    Some(person)
}

/// The status and the body of `GET Patient/{id}` for `person`.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
async fn read(
    person: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let (facade, _cdr) = holding(person).await?;
    let read =
        http::Request::get(format!("/fhir/Patient/{PARTY}")).body(axum::body::Body::empty())?;
    call(app(&facade), read).await
}

/// The value of each element of the death `person` holds, by its node.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn death_of(person: &serde_json::Value) -> Vec<(String, serde_json::Value)> {
    person["details"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "id67")
        .filter_map(|death| death["items"].as_array())
        .flatten()
        .map(|item| {
            let id = item["archetype_node_id"].as_str().unwrap_or_default();
            (id.to_owned(), item["value"].clone())
        })
        .collect()
}

#[tokio::test]
async fn a_patient_who_died_never_reads_as_living() -> Result<(), Box<dyn Error>> {
    let mut near = date("DV_DATE", "2026-12-01");
    near["value"]["magnitude_status"] = json!("~");
    for (items, flagged, at) in [
        (
            json!([flag(true), date("DV_DATE", "2026-12-01")]),
            None,
            Some("2026-12-01"),
        ),
        (
            json!([flag(true), date("DV_DATE", "2026-12")]),
            None,
            Some("2026-12"),
        ),
        (
            json!([
                flag(true),
                date("DV_DATE_TIME", "2026-12-01T10:30:00+01:00")
            ]),
            None,
            Some("2026-12-01T10:30:00+01:00"),
        ),
        // A FHIR time has its seconds and an offset, so the day alone is given.
        (
            json!([flag(true), date("DV_DATE_TIME", "2026-12-01T10:30")]),
            None,
            Some("2026-12-01"),
        ),
        // A date that is about right would read as an exact one.
        (json!([flag(true), near]), Some(true), None),
        // ISO 8601 basic, which openEHR admits and FHIR has no form of.
        (
            json!([flag(true), date("DV_DATE", "20261201")]),
            Some(true),
            None,
        ),
        (json!([flag(true)]), Some(true), None),
        (json!([flag(false)]), Some(false), None),
    ] {
        let person = died(&items).ok_or("the details have items")?;
        let (status, resource) = read(&person).await?;
        assert_eq!(StatusCode::OK, status, "{resource}");
        assert_eq!(
            (flagged, at),
            (
                resource["deceasedBoolean"].as_bool(),
                resource["deceasedDateTime"].as_str()
            ),
            "{items}"
        );
    }
    let (_, living) = read(&standing()).await?;
    assert!(living.get("deceasedBoolean").is_none(), "{living}");
    assert!(living.get("deceasedDateTime").is_none(), "{living}");
    Ok(())
}

/// A record that gives a date of death and says that the person lives is not
/// settled by the bridge.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_death_that_contradicts_itself_is_refused() -> Result<(), Box<dyn Error>> {
    let items = json!([flag(false), date("DV_DATE", "2026-12-01")]);
    let person = died(&items).ok_or("the details have items")?;
    let (facade, cdr) = holding(&person).await?;
    let at = format!("/fhir/Patient/{PARTY}");
    let read = http::Request::get(at.as_str()).body(axum::body::Body::empty())?;
    // A `PERSON` has a name (RM Demographic IM, `PARTY.identities` 1..*), and the index is asked
    // for the patient by a number.
    let body = json!({
        "resourceType": "Patient",
        "id": PARTY,
        "identifier": [{"system": crate::support::PATIENT_SYSTEM, "value": "SYN-0001"}],
        "name": [{"family": "Wolderink", "given": ["Sanne"]}],
        "deceasedBoolean": false
    });
    for request in [read, with_body(http::Method::PUT, &at, &body, None)?] {
        let (status, answer) = call(app(&facade), request).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
        let answer = answer.to_string();
        assert!(
            answer.contains("has not died. Read and correct the record in the CDR"),
            "{answer}"
        );
        assert!(!answer.contains("2026-12-01"), "no value is told: {answer}");
    }
    let asked = cdr.received_requests().await.unwrap_or_default();
    assert!(
        asked
            .iter()
            .all(|request| request.method != http::Method::PUT),
        "nothing is written"
    );
    Ok(())
}

/// A version that cannot be given is named in the history, whether its death
/// contradicts itself or it does not read as a person; one that deletes the person is
/// a `DELETE`; and the version before them is given.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_history_gives_the_versions_beside_the_ones_it_cannot_give() -> Result<(), Box<dyn Error>>
{
    let unclear =
        died(&json!([flag(false), date("DV_DATE", "2026-12-01")])).ok_or("the details")?;
    let (facade, cdr) = facade().await?;
    let version = |tree: u8| format!("{PARTY}::ferrobridge.test::{tree}");
    let unreadable = invalid().ok_or("the person has contacts")?;
    for (tree, person) in [(1, standing()), (2, unclear), (3, unreadable)] {
        let mut person = person;
        person["uid"]["value"] = json!(version(tree));
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!(
                "/demographic/person/{}",
                version(tree)
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", format!("\"{}\"", version(tree)))
                    .set_body_json(person),
            )
            .mount(&cdr)
            .await;
    }
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/demographic/person/{}",
            version(4)
        )))
        .respond_with(ResponseTemplate::new(204))
        .mount(&cdr)
        .await;
    let audit = json!({
        "_type": "AUDIT_DETAILS",
        "system_id": "ferrobridge.test",
        "time_committed": {"_type": "DV_DATE_TIME", "value": "2026-10-19T08:00:00Z"},
        "change_type": {
            "_type": "DV_CODED_TEXT",
            "value": "creation",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
                "code_string": "249"
            }
        },
        "committer": {"_type": "PARTY_SELF"}
    });
    let item = |tree: u8| {
        json!({
            "_type": "REVISION_HISTORY_ITEM",
            "version_id": {"_type": "OBJECT_VERSION_ID", "value": version(tree)},
            "audits": [audit]
        })
    };
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/demographic/versioned_party/{PARTY}/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"_type": "REVISION_HISTORY", "items": [item(1), item(2), item(3), item(4)]}),
        ))
        .mount(&cdr)
        .await;
    let history = http::Request::get(format!("/fhir/Patient/{PARTY}/_history"))
        .body(axum::body::Body::empty())?;
    let (status, history) = call(app(&facade), history).await?;
    assert_eq!(StatusCode::OK, status, "{history}");
    let [deleted, unreadable, unclear, first] = [0, 1, 2, 3].map(|place| &history["entry"][place]);
    assert_eq!("DELETE", deleted["request"]["method"], "{deleted}");
    assert!(deleted.get("resource").is_none(), "{deleted}");
    assert!(unreadable.get("resource").is_none(), "{unreadable}");
    let said = unreadable["response"]["outcome"].to_string();
    let named = format!("Patient/{PARTY}/_history/3 is not given");
    assert!(said.contains(&named), "{unreadable}");
    assert!(unclear.get("resource").is_none(), "{unclear}");
    let said = unclear["response"]["outcome"].to_string();
    assert!(said.contains("has not died"), "{unclear}");
    assert_eq!("1966-04-05", first["resource"]["birthDate"], "{first}");
    Ok(())
}

#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_death_is_stored_with_its_precision() -> Result<(), Box<dyn Error>> {
    let boolean = |value: bool| json!({"_type": "DV_BOOLEAN", "value": value});
    let held = |class: &str, value: &str| json!({"_type": class, "value": value});
    for (element, sent_as, expected) in [
        (
            "deceasedDateTime",
            json!("2026-12-01T10:30:00+01:00"),
            vec![
                ("id68", boolean(true)),
                ("id69", held("DV_DATE_TIME", "2026-12-01T10:30:00+01:00")),
            ],
        ),
        (
            "deceasedDateTime",
            json!("2026-12"),
            vec![
                ("id68", boolean(true)),
                ("id69", held("DV_DATE", "2026-12")),
            ],
        ),
        (
            "deceasedBoolean",
            json!(true),
            vec![("id68", boolean(true))],
        ),
        (
            "deceasedBoolean",
            json!(false),
            vec![("id68", boolean(false))],
        ),
    ] {
        let (status, answer, sent) = updated(&standing(), |resource| {
            resource[element] = sent_as.clone();
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::OK, status, "{element} {sent_as}: {answer}");
        let sent = sent.ok_or("the CDR was sent a version")?;
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(id, value)| (id.to_owned(), value))
            .collect();
        assert_eq!(expected, death_of(&sent), "{element} {sent_as}");
    }
    Ok(())
}

/// Who told of the death is not shown, so another change of the patient keeps it.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_new_birth_date_keeps_the_death_and_who_told_of_it() -> Result<(), Box<dyn Error>> {
    let source = json!({"value": coded("at54", "Registry")});
    let items = json!([
        flag(true),
        date("DV_DATE", "2026-12-01"),
        node("ELEMENT", "id70", source)
    ]);
    let person = died(&items).ok_or("the details have items")?;
    let (status, answer, sent) = updated(&person, |resource| {
        resource["birthDate"] = json!("1966-04-06");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let sent = sent.ok_or("the CDR was sent a version")?;
    assert_eq!(death_of(&person), death_of(&sent));
    Ok(())
}

/// A death that turns out to be a mistake, or gets its exact day, is one update (#3500).
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_corrected_death_takes_one_update_and_leaves_nothing_of_the_old_one()
-> Result<(), Box<dyn Error>> {
    let mut near = date("DV_DATE", "2026-12-01");
    near["value"]["magnitude_status"] = json!("~");
    let source = || {
        node(
            "ELEMENT",
            "id70",
            json!({"value": coded("at54", "Registry")}),
        )
    };
    for (items, element, value, expected, gone) in [
        (
            json!([flag(true), source()]),
            "deceasedBoolean",
            json!(false),
            json!([flag(false)]),
            1,
        ),
        (
            json!([flag(true), near.clone()]),
            "deceasedBoolean",
            json!(false),
            json!([flag(false)]),
            1,
        ),
        (
            json!([flag(true), near.clone(), source()]),
            "deceasedBoolean",
            json!(false),
            json!([flag(false)]),
            2,
        ),
        (
            json!([flag(true), date("DV_DATE", "2026-12-01")]),
            "deceasedDateTime",
            json!("2026-12-02"),
            json!([flag(true), date("DV_DATE", "2026-12-02")]),
            0,
        ),
        (
            json!([flag(true), near.clone(), source()]),
            "deceasedDateTime",
            json!("2026-12-02"),
            json!([flag(true), date("DV_DATE", "2026-12-02"), source()]),
            1,
        ),
    ] {
        let person = died(&items).ok_or("the details have items")?;
        let (status, answer, sent) = updated_and_told(&person, |resource| {
            let members = resource.as_object_mut()?;
            members.retain(|name, _| !name.starts_with("deceased"));
            resource[element] = value.clone();
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::OK, status, "{items}: {answer}");
        let told = answer["issue"].as_array().into_iter().flatten();
        let told = told.filter(|issue| issue.to_string().contains("no longer in the record"));
        assert_eq!(gone, told.count(), "{items}: {answer}");
        assert!(
            !answer.to_string().contains("2026-12-01"),
            "no value is told: {answer}"
        );
        let sent = sent.ok_or("the CDR was sent a version")?;
        let expected = died(&expected).ok_or("the details have items")?;
        assert_eq!(death_of(&expected), death_of(&sent), "{items}");
    }
    Ok(())
}
