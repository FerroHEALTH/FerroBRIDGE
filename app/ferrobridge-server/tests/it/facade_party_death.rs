// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The death of a patient, held by the present definition as a flag and a date and
//! by R4 as one of the two (#3250).
//!
//! The set is the shipped `annex-x` and the CDR a stub; every person is invented.

use std::error::Error;

use http::StatusCode;
use serde_json::json;

use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::PARTY;
use crate::facade_party_update::coded;
use crate::facade_party_update::holding;
use crate::facade_party_update::node;
use crate::facade_party_update::standing;
use crate::facade_party_update::updated;

/// The person of [`standing`] with a death that holds `items`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn died(items: &serde_json::Value) -> Option<serde_json::Value> {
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
fn flag(value: bool) -> serde_json::Value {
    let value = json!({"_type": "DV_BOOLEAN", "value": value});
    node("ELEMENT", "id68", json!({"value": value}))
}

/// The element that says when the person died.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn date(class: &str, value: &str) -> serde_json::Value {
    let value = json!({"_type": class, "value": value});
    node("ELEMENT", "id69", json!({"value": value}))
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
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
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
    let (status, answer) = read(&person).await?;
    assert!(!status.is_success(), "{answer}");
    let answer = answer.to_string();
    assert!(answer.contains("has not died"), "{answer}");
    assert!(!answer.contains("2026-12-01"), "no value is told: {answer}");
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
