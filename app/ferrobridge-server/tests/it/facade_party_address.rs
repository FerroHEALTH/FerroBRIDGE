// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An address a patient has for a time, and an address or a number that has ended
//! (#3252).
//!
//! R4 marks `Address.use` a modifier, so that nobody takes a temporary address for
//! a permanent one (<https://hl7.org/fhir/R4/datatypes.html#Address>), and the
//! `CONTACT` of the record says how long it is valid. The set is the shipped
//! `annex-x` and the CDR a stub; every person is invented.

use std::error::Error;

use http::Method;
use http::StatusCode;
use serde_json::json;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_party_meaning::facade;
use crate::facade_party_meaning::party;
use crate::facade_party_update::coded;
use crate::facade_party_update::node;
use crate::facade_party_update::standing;
use crate::facade_party_update::text;
use crate::facade_party_update::unversioned;
use crate::facade_party_update::updated;

/// A postal address of the type `kind` in `city`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn postal(kind: &serde_json::Value, city: &str) -> serde_json::Value {
    let details = node("ITEM_TREE", "id13", json!({"items": [text("id16", city)]}));
    node("ADDRESS", "id12", json!({"name": kind, "details": details}))
}

/// The time up to `end`, a day that belongs to it when it is `included`.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn until(end: &str, included: bool) -> serde_json::Value {
    json!({
        "_type": "DV_INTERVAL",
        "upper": {"_type": "DV_DATE", "value": end},
        "lower_unbounded": true,
        "upper_unbounded": false,
        "lower_included": false,
        "upper_included": included
    })
}

/// The person of [`standing`] whose first number ended, with an address for a
/// time, one that ended and one that holds.
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
fn moved() -> Option<serde_json::Value> {
    let mut person = standing();
    let contacts = person["contacts"].as_array_mut()?;
    contacts.first_mut()?["time_validity"] = until("2019", true);
    let residential = coded("at33", "Residential");
    let temporary = postal(&coded("at32", "Temporary accommodation"), "Wisselstede");
    let ended = postal(&residential, "Oudstede");
    let current = postal(&residential, "Nieuwstede");
    let open = json!({
        "_type": "DV_INTERVAL",
        "lower_unbounded": true,
        "upper_unbounded": true,
        "lower_included": false,
        "upper_included": false
    });
    contacts.extend([
        node("CONTACT", "id11", json!({"addresses": [temporary]})),
        node(
            "CONTACT",
            "id11",
            json!({"addresses": [ended], "time_validity": until("2019-07-01", false)}),
        ),
        node(
            "CONTACT",
            "id11",
            json!({"addresses": [current], "time_validity": open}),
        ),
    ]);
    Some(person)
}

#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_temporary_and_an_ended_address_say_so_and_come_back_unchanged()
-> Result<(), Box<dyn Error>> {
    let person = moved().ok_or("the person has contacts")?;
    let mut shown = json!(null);
    let (status, answer, sent) = updated(&person, |resource| {
        shown = resource.clone();
        Some(())
    })
    .await?;
    assert_eq!(
        json!([
            {"use": "temp", "city": "Wisselstede"},
            {"city": "Oudstede", "period": {"end": "2019-06-30"}},
            {"city": "Nieuwstede"}
        ]),
        shown["address"],
        "{shown}"
    );
    assert_eq!(
        json!([{"end": "2019"}, null]),
        json!([shown["telecom"][0]["period"], shown["telecom"][1]["period"]]),
        "{shown}"
    );
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(unversioned(person)), sent, "nothing changed");
    Ok(())
}

#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_temporary_address_is_stored_as_one_and_its_period_is_named() -> Result<(), Box<dyn Error>>
{
    let address = json!([{"use": "temp", "city": "Wisselstede", "period": {"end": "2999-12-31"}}]);
    let (status, answer, sent) = updated(&standing(), |resource| {
        resource["address"] = address.clone();
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let sent = sent.ok_or("the CDR was sent a version")?;
    let names: Vec<_> = sent["contacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|contact| contact["addresses"].as_array())
        .flatten()
        .filter(|address| address["archetype_node_id"] == "id12")
        .map(|address| address["name"]["defining_code"]["code_string"].clone())
        .collect();
    assert_eq!(vec![json!("at32")], names, "{sent}");

    let (facade, _cdr) = facade().await?;
    let body = party("Patient", &json!({"address": address}));
    let judged = with_body(Method::POST, "/fhir/Patient/$validate", &body, None)?;
    let (_, judged) = call(app(&facade), judged).await?;
    let said = judged.to_string();
    assert!(said.contains("Patient.address[0].period"), "{judged}");
    assert!(!said.contains("Patient.address[0].use"), "{judged}");
    Ok(())
}

/// What an answer says of an address or a number that has ended.
const LEAVE_OUT: &str = "Leave out an address or a number that has ended";

/// The path of each error of `outcome`.
#[expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]
fn refused(outcome: &serde_json::Value) -> Vec<&str> {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| issue["severity"] == "error")
        .filter_map(|issue| issue["expression"][0].as_str())
        .collect()
}

/// A sender ends the standing address, or the standing number, because the patient
/// has moved.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_update_that_ends_the_current_address_or_number_is_refused() -> Result<(), Box<dyn Error>>
{
    let person = moved().ok_or("the person has contacts")?;
    for (list, place, path) in [
        ("address", 2, "Patient.address[2].period"),
        ("telecom", 1, "Patient.telecom[1].period"),
    ] {
        let (status, answer, sent) = updated(&person, |resource| {
            resource[list][place]["period"] = json!({"end": "2026-12-01"});
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
        assert_eq!(vec![path], refused(&answer), "{answer}");
        assert!(answer.to_string().contains(LEAVE_OUT), "{answer}");
        assert_eq!(None, sent, "nothing is written");
    }
    let (status, answer, sent) = updated(&person, |resource| {
        resource["address"].as_array_mut()?.remove(2);
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let sent = sent.ok_or("the CDR was sent a version")?;
    assert!(
        !sent.to_string().contains("Nieuwstede"),
        "leaving the address out takes it out of the record: {sent}"
    );
    Ok(())
}

/// The city of an address that ended is corrected. The new version would hold an
/// address of which nobody knows whether it ended, so nothing is written.
#[tokio::test]
async fn an_ended_address_that_is_corrected_is_refused() -> Result<(), Box<dyn Error>> {
    let person = moved().ok_or("the person has contacts")?;
    let (status, answer, sent) = updated(&person, |resource| {
        resource["address"][1]["city"] = json!("Oudestede");
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    let said = answer.to_string();
    for words in [
        "cannot be changed over FHIR",
        "leave it out, or correct it in the CDR",
    ] {
        assert!(said.contains(words), "{words}: {answer}");
    }
    assert_eq!(None, sent, "nothing is written");
    Ok(())
}

/// A new patient with a former and a current address: neither the create nor the
/// dry run nor a Bundle takes the former one for a current one.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn a_new_patient_with_an_ended_address_is_refused_on_every_way_in()
-> Result<(), Box<dyn Error>> {
    let (facade, cdr) = facade().await?;
    let more = json!({
        "address": [
            {"city": "Oudstede", "period": {"end": "2019"}},
            {"city": "Nieuwstede", "period": {"start": "2019"}}
        ],
        "telecom": [
            {"system": "phone", "value": "555-0100", "period": {"end": "2019-06-30"}},
            {"system": "phone", "value": "555-0111", "period": {"end": "2999-12-31"}}
        ]
    });
    let body = party("Patient", &more);
    let paths = vec!["Patient.address[0].period", "Patient.telecom[0].period"];
    for (at, answers) in [
        ("/fhir/Patient", StatusCode::UNPROCESSABLE_ENTITY),
        ("/fhir/Patient/$validate", StatusCode::OK),
    ] {
        let sent = with_body(Method::POST, at, &body, None)?;
        let (status, answer) = call(app(&facade), sent).await?;
        assert_eq!(answers, status, "{at}: {answer}");
        assert_eq!(paths, refused(&answer), "{at}: {answer}");
        assert!(answer.to_string().contains(LEAVE_OUT), "{at}: {answer}");
    }
    let bundle = |kind: &str| {
        json!({
            "resourceType": "Bundle",
            "type": kind,
            "entry": [{
                "fullUrl": "urn:uuid:5e0c0f1c-7d55-4a0b-9a0e-3c1f6f2f9d11",
                "request": {"method": "POST", "url": "Patient"},
                "resource": body
            }]
        })
    };
    let batch = with_body(Method::POST, "/fhir", &bundle("batch"), None)?;
    let (status, answer) = call(app(&facade), batch).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let response = &answer["entry"][0]["response"];
    assert!(
        response["status"]
            .as_str()
            .is_some_and(|status| status.starts_with("422")),
        "{answer}"
    );
    assert_eq!(paths, refused(&response["outcome"]), "{answer}");
    // A transaction is one contribution to a health record, so it takes no `Patient` at all.
    let transaction = with_body(Method::POST, "/fhir", &bundle("transaction"), None)?;
    let (status, answer) = call(app(&facade), transaction).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    let asked = cdr.received_requests().await.unwrap_or_default();
    assert!(
        asked
            .iter()
            .all(|request| !request.url.path().starts_with("/demographic/")),
        "no person is written"
    );
    Ok(())
}

/// An application names the type of an address in words, which the definition admits
/// (`ADDRESS.name` a `DV_TEXT`). R4 has `Address.use` a modifier, so the words count as the
/// code does.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_address_that_is_temporary_in_words_has_the_use_temp() -> Result<(), Box<dyn Error>> {
    let mut person = standing();
    let words = json!({"_type": "DV_TEXT", "value": "Temporary accommodation"});
    person["contacts"]
        .as_array_mut()
        .ok_or("the person has contacts")?
        .push(node(
            "CONTACT",
            "id11",
            json!({"addresses": [postal(&words, "Wisselstede")]}),
        ));
    let mut shown = json!(null);
    let (status, answer, sent) = updated(&person, |resource| {
        shown = resource["address"].clone();
        Some(())
    })
    .await?;
    assert_eq!(json!([{"use": "temp", "city": "Wisselstede"}]), shown);
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(unversioned(person)), sent, "nothing changed");
    Ok(())
}

/// A sender takes the `period` of an ended address or number out, because it holds again.
/// The record would keep the end, so the update is refused and not passed over.
#[tokio::test]
async fn an_end_that_is_taken_out_is_refused_by_its_path() -> Result<(), Box<dyn Error>> {
    let person = moved().ok_or("the person has contacts")?;
    for (list, place, path) in [
        ("address", 1, "Patient.address[1].period"),
        ("telecom", 0, "Patient.telecom[0].period"),
    ] {
        let (status, answer, sent) = updated(&person, |resource| {
            let item = resource[list][place].as_object_mut()?;
            item.remove("period").map(|_period| ())
        })
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
        assert_eq!(vec![path], refused(&answer), "{answer}");
        assert!(
            answer
                .to_string()
                .contains("would still read as one that has ended"),
            "{answer}"
        );
        assert_eq!(None, sent, "nothing is written");
    }
    Ok(())
}

/// A row that stores the number of a professional, as a site may add it.
const NUMBER: &str = r#"
  - name: "telecom"
    with:
      fhir: "$resource.telecom"
      openehr: "$archetype/contacts[id9]/addresses[id10]"
      type: "NONE"
    followedBy:
      mappings:
        - name: "value"
          with:
            fhir: "value"
            openehr: "details[id11]/items[id12]"
"#;

/// The site's own mapping of a professional, with [`NUMBER`].
async fn with_numbers() -> Result<std::sync::Arc<ferrobridge_server::facade::Facade>, Box<dyn Error>>
{
    let shipped = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/it/fixtures_professional"
    ));
    let site = tempfile::tempdir()?;
    for (file, more) in [
        ("ferroehr_professional_practitioner.context.yml", ""),
        ("ferroehr_professional_practitioner.yml", NUMBER),
    ] {
        let text = std::fs::read_to_string(shipped.join(file))?;
        std::fs::write(site.path().join(file), format!("{text}{more}"))?;
    }
    let sets = ferrobridge_server::facade::programs::read_sets(&[], Some(site.path()))?;
    let cdr = wiremock::MockServer::start().await;
    crate::facade_party_meaning::facade_of(&sets, &cdr.uri(), &cdr).await
}

/// The number of a professional ended. Where a mapping stores it, the write is refused as
/// that of a `Patient` is, and `$validate` says so.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_ended_number_of_a_professional_is_refused_where_it_is_stored()
-> Result<(), Box<dyn Error>> {
    let facade = with_numbers().await?;
    for (end, paths) in [
        ("2019", vec!["Practitioner.telecom[0].period"]),
        ("2999", Vec::new()),
    ] {
        let telecom = json!([{"system": "phone", "value": "555-0100", "period": {"end": end}}]);
        let name = json!([{"text": "Sanne Wolderink"}]);
        let body = party("Practitioner", &json!({"name": name, "telecom": telecom}));
        let judged = with_body(Method::POST, "/fhir/Practitioner/$validate", &body, None)?;
        let (status, judged) = call(app(&facade), judged).await?;
        assert_eq!(StatusCode::OK, status, "{end}: {judged}");
        assert_eq!(paths, refused(&judged), "{end}: {judged}");
        if paths.is_empty() {
            continue;
        }
        let created = with_body(Method::POST, "/fhir/Practitioner", &body, None)?;
        let (status, answer) = call(app(&facade), created).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
        assert_eq!(paths, refused(&answer), "{answer}");
        assert!(answer.to_string().contains(LEAVE_OUT), "{answer}");
    }
    Ok(())
}

/// The shipped mappings store no number of an organisation, so one that ended shows as
/// current nowhere: the write is not refused for it, and the answer names the number.
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_ended_number_that_is_not_stored_refuses_nothing() -> Result<(), Box<dyn Error>> {
    let (facade, _cdr) = facade().await?;
    let telecom = json!([{"system": "phone", "value": "555-0100", "period": {"end": "2019"}}]);
    let body = party("Organization", &json!({"telecom": telecom}));
    let judged = with_body(Method::POST, "/fhir/Organization/$validate", &body, None)?;
    let (status, judged) = call(app(&facade), judged).await?;
    assert_eq!(StatusCode::OK, status, "{judged}");
    assert!(refused(&judged).is_empty(), "{judged}");
    assert!(
        judged.to_string().contains("Organization.telecom[0].value"),
        "{judged}"
    );
    Ok(())
}

/// A desk program fills in members the record has no place for, and drops the `period` it
/// does not know. The address is the one that ended all the same (#3515).
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_end_that_goes_beside_members_the_record_does_not_keep_is_refused()
-> Result<(), Box<dyn Error>> {
    let person = moved().ok_or("the person has contacts")?;
    for (list, place, filled, path) in [
        (
            "address",
            1,
            json!({"use": "home"}),
            "Patient.address[1].period",
        ),
        (
            "telecom",
            0,
            json!({"use": "home", "rank": 1}),
            "Patient.telecom[0].period",
        ),
    ] {
        let (status, answer, sent) = updated(&person, |resource| {
            let item = resource[list][place].as_object_mut()?;
            item.remove("period")?;
            item.extend(filled.as_object()?.clone());
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
        assert_eq!(vec![path], refused(&answer), "{answer}");
        assert_eq!(None, sent, "nothing is written");
    }
    let (status, answer, sent) = updated(&person, |resource| {
        resource["address"].as_array_mut()?.remove(1);
        resource["address"][1]["use"] = json!("home");
        resource["address"][1]["period"] = json!({"end": "2019-06-30"});
        Some(())
    })
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
    assert_eq!(
        vec!["Patient.address[1].period"],
        refused(&answer),
        "the end of another address is no end the record gave: {answer}"
    );
    assert_eq!(None, sent, "nothing is written");
    Ok(())
}

/// A patient lives at an old address again, so the record holds it twice: once ended and
/// once current. Both sent back change nothing. One of them left out would leave the
/// record to guess which, so it is refused, and both left out go (#3515).
#[tokio::test]
#[expect(clippy::disallowed_types, reason = "the test's fixtures are JSON")]
async fn an_address_that_stands_twice_is_taken_out_whole_or_not_at_all()
-> Result<(), Box<dyn Error>> {
    let residential = coded("at33", "Residential");
    let contact = |validity: Option<serde_json::Value>| {
        let mut contact = json!({"addresses": [postal(&residential, "Oudstede")]});
        if let Some(validity) = validity {
            contact["time_validity"] = validity;
        }
        node("CONTACT", "id11", contact)
    };
    for ended_first in [true, false] {
        let mut twice = [contact(Some(until("2019-07-01", false))), contact(None)];
        if !ended_first {
            twice.reverse();
        }
        let mut person = standing();
        let contacts = person["contacts"].as_array_mut().ok_or("contacts")?;
        contacts.extend(twice);
        let (ended, current) = if ended_first { (0, 1) } else { (1, 0) };

        let (status, answer, sent) = updated(&person, |resource| {
            for address in resource["address"].as_array_mut()? {
                address["use"] = json!("home");
            }
            Some(())
        })
        .await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        assert_eq!(Some(unversioned(person.clone())), sent, "nothing changed");

        for left_out in [ended, current] {
            let (status, answer, sent) = updated(&person, |resource| {
                resource["address"].as_array_mut()?.remove(left_out);
                Some(())
            })
            .await?;
            assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{answer}");
            assert!(
                answer
                    .to_string()
                    .contains("leave all of them out in one update"),
                "{answer}"
            );
            assert_eq!(None, sent, "nothing is written");
        }

        let (status, answer, sent) = updated(&person, |resource| {
            resource
                .as_object_mut()?
                .remove("address")
                .map(|_addresses| ())
        })
        .await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        assert_eq!(Some(unversioned(standing())), sent, "both went");
    }
    Ok(())
}

/// The `use` of a mobile number is the server's own word: the record holds the number and
/// no `use`. One that ended is the same number with it, without it and with another one
/// (#3515).
#[tokio::test]
async fn the_end_of_a_mobile_number_is_not_taken_out_unseen() -> Result<(), Box<dyn Error>> {
    let mut person = standing();
    person["contacts"][1]["time_validity"] = until("2019", true);
    for with_use in [Some("mobile"), Some("home"), None] {
        let (status, answer, sent) = updated(&person, |resource| {
            let mobile = resource["telecom"][1].as_object_mut()?;
            mobile.remove("period")?;
            let given = mobile.remove("use")?;
            assert_eq!("mobile", given, "the server gives it");
            if let Some(code) = with_use {
                mobile.insert(String::from("use"), json!(code));
            }
            Some(())
        })
        .await?;
        assert_eq!(
            StatusCode::UNPROCESSABLE_ENTITY,
            status,
            "{with_use:?}: {answer}"
        );
        assert_eq!(
            vec!["Patient.telecom[1].period"],
            refused(&answer),
            "{with_use:?}: {answer}"
        );
        assert_eq!(None, sent, "nothing is written");
    }
    let (status, answer, sent) = updated(&person, |_resource| Some(())).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(Some(unversioned(person)), sent, "nothing changed");
    Ok(())
}
