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
    let address = json!([{"use": "temp", "city": "Wisselstede", "period": {"end": "2026-12-31"}}]);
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
    let body = json!({
        "resourceType": "Patient",
        "identifier": [{"system": "urn:oid:2.999.1.1", "value": "SYN-0001"}],
        "address": address
    });
    let judged = with_body(Method::POST, "/fhir/Patient/$validate", &body, None)?;
    let (_, judged) = call(app(&facade), judged).await?;
    let said = judged.to_string();
    assert!(said.contains("Patient.address[0].period"), "{judged}");
    assert!(!said.contains("Patient.address[0].use"), "{judged}");
    Ok(())
}
