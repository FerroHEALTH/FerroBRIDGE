// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A prescription of several medicines, received as HL7 Europe MPD 1.0.0 publishes it (#3765).
//!
//! Each case starts at Bundle 100A of the guide, three requests of the intent `option` that one
//! `RequestGroup` orders, and changes one thing of it.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::ReceivedResources;
use eehrxf::receive::openehr::ReceivedComposition;
use ferrobridge_testkit::fixtures::CKM_MEDICATION_ARCHETYPES;
use ferrobridge_testkit::fixtures::FERROBRIDGE_MEDICATION_TEMPLATE;
use fhir_types::codec::Path;
use fhir_types::codec::Value as Read;
use serde_json::Value;
use serde_json::json;

use super::mapped::{REQUEST, committed, mapping, read_back, settings};
use crate::conforms::conforms;
use crate::official::examples;
use crate::support::mpd_package;

/// The published prescription of three medicines.
const PUBLISHED: &str = "Bundle-100A";

/// The place of the group in it, and of its first request.
const GROUP: usize = 0;
const FIRST: usize = 1;

/// The published Bundle.
fn published() -> Result<Value, Box<dyn Error>> {
    let all = examples(mpd_package(), PUBLISHED)?;
    let (_, text) = all.first().ok_or("the guide publishes it")?;
    Ok(serde_json::from_str(text)?)
}

/// The published Bundle, the resource at `place` changed by `change`.
fn changed(place: usize, change: impl FnOnce(&mut Value)) -> Result<Value, Box<dyn Error>> {
    let mut sent = published()?;
    change(&mut sent["entry"][place]["resource"]);
    Ok(sent)
}

/// The composition of the Bundle `sent`.
fn received(sent: &Value) -> Result<ReceivedComposition, Box<dyn Error>> {
    let read = ReceivedResources::read(&sent.to_string())?;
    Ok(mapping(REQUEST)?.resources_to_openehr(&read, &settings())?)
}

/// Why the Bundle `sent` is refused, with each cause.
fn refused(sent: &Value) -> Result<String, Box<dyn Error>> {
    let read = ReceivedResources::read(&sent.to_string())?;
    let Err(error) = mapping(REQUEST)?.resources_to_openehr(&read, &settings()) else {
        return Err("the Bundle is stored".into());
    };
    let mut said = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        said = format!("{said}: {error}");
        cause = error.source();
    }
    Ok(said)
}

/// The orders of the one entry of `composition`.
fn orders(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let content = composition["content"].as_array().ok_or("the content")?;
    let [entry] = content.as_slice() else {
        return Err(format!("the template holds one entry: {content:?}").into());
    };
    Ok(entry["activities"].as_array().ok_or("the orders")?.clone())
}

/// The places the answer to `received` names for `path`.
fn told_at(received: &ReceivedComposition, path: &str) -> Vec<String> {
    (received.outcome().into_iter())
        .flat_map(|outcome| &outcome.issue)
        .filter(|issue| (issue.expression.iter()).any(|named| named.value.as_deref() == Some(path)))
        .filter_map(|issue| issue.diagnostics.as_ref()?.value.clone())
        .collect()
}

#[test]
fn a_group_that_says_how_its_medicines_depend_on_each_other_is_refused()
-> Result<(), Box<dyn Error>> {
    let action = |name: &str, value: Value| (format!("action[0].{name}"), name.to_owned(), value);
    for (path, name, value) in [
        action("selectionBehavior", json!("exactly-one")),
        action(
            "relatedAction",
            json!([{"actionId": "b", "relationship": "after-end"}]),
        ),
        action("timingDateTime", json!("2024-10-04")),
        action(
            "condition",
            json!([{"kind": "applicability", "expression": {"language": "text/cql", "expression": "x"}}]),
        ),
        action("type", json!({"coding": [{"code": "remove"}]})),
    ] {
        let sent = changed(GROUP, |group| group["action"][0][&name] = value)?;
        let said = refused(&sent)?;
        assert!(said.contains(&format!("`RequestGroup.{path}`")), "{said}");
        assert!(said.contains("nothing is stored"), "{said}");
    }
    Ok(())
}

#[test]
fn a_group_that_is_no_standing_order_is_refused() -> Result<(), Box<dyn Error>> {
    for (member, code) in [
        ("status", "revoked"),
        ("status", "draft"),
        ("intent", "proposal"),
        ("intent", "plan"),
    ] {
        let said = refused(&changed(GROUP, |group| group[member] = json!(code))?)?;
        let path = format!("`RequestGroup.{member}`");
        assert!(said.contains(&path), "{member} {code}: {said}");
    }
    Ok(())
}

#[test]
fn a_group_whose_request_was_not_sent_is_refused() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.remove(FIRST);
    // The reader of a collection holds a reference to an entry by its address.
    for entry in entries {
        let url = entry["fullUrl"].as_str().unwrap_or_default().to_owned();
        assert!(!url.ends_with("request1"), "{url}");
    }
    let said = refused(&sent)?;
    assert!(said.contains("`RequestGroup.action[0].resource`"), "{said}");
    Ok(())
}

#[test]
fn a_request_that_is_a_part_of_a_group_is_refused_without_it() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.remove(GROUP);
    let several = refused(&sent)?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.drain(1..3);
    let one = refused(&sent)?;
    for said in [several, one] {
        assert!(said.contains("`MedicationRequest.intent`"), "{said}");
        assert!(said.contains("in one bundle with the group"), "{said}");
        assert!(said.contains("not change its intent"), "{said}");
    }
    Ok(())
}

#[test]
fn requests_of_two_prescriptions_are_refused() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.remove(GROUP);
    for (place, entry) in entries.iter_mut().take(3).enumerate() {
        entry["resource"]["intent"] = json!("order");
        entry["resource"]["groupIdentifier"] = json!({"value": place.to_string()});
    }
    let said = refused(&sent)?;
    assert!(said.contains("3 MedicationRequest resources"), "{said}");
    assert!(said.contains("the same `groupIdentifier`"), "{said}");
    Ok(())
}

#[test]
fn a_line_with_another_date_or_another_number_is_refused() -> Result<(), Box<dyn Error>> {
    for (member, value) in [
        ("authoredOn", json!("2024-10-04")),
        ("requester", json!({"display": "Synthetic Prescriber"})),
        ("groupIdentifier", json!({"value": "101"})),
    ] {
        let said = refused(&changed(FIRST, |line| line[member] = value)?)?;
        let path = format!("MedicationRequest.{member}");
        assert!(said.contains(&path), "{member}: {said}");
        assert!(
            said.contains("nothing of the prescription is stored"),
            "{said}"
        );
    }
    Ok(())
}

#[test]
fn a_line_that_is_cancelled_or_forbidden_refuses_the_prescription_by_its_place()
-> Result<(), Box<dyn Error>> {
    for (member, value) in [
        ("status", json!("cancelled")),
        ("doNotPerform", json!(true)),
    ] {
        let said = refused(&changed(FIRST, |line| line[member] = value)?)?;
        assert!(said.contains("Bundle.entry[1]"), "{member}: {said}");
        let path = format!("`MedicationRequest.{member}`");
        assert!(said.contains(&path), "{member}: {said}");
    }
    Ok(())
}

#[test]
fn each_medicine_of_a_prescription_is_an_order_of_its_own() -> Result<(), Box<dyn Error>> {
    let received = received(&published()?)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let orders = orders(&composition)?;
    let medicines = [
        ("376255008", "Thalidomide 50 mg oral capsule"),
        ("326766003", "Melphalan 2 mg oral tablet"),
        ("374072009", "Prednisone 50 mg oral tablet"),
    ];
    assert_eq!(medicines.len(), orders.len(), "{orders:?}");
    for ((code, name), order) in medicines.iter().zip(&orders) {
        let text = order.to_string();
        assert!(text.contains(name) && text.contains(code), "{text}");
        for (_, other) in medicines.iter().filter(|(one, _)| one != code) {
            assert!(!text.contains(other), "{name} holds {other}: {text}");
        }
    }
    // NOTE: FerroHEALTH/FerroEHR#8406: `openehr-sdt` 0.19.0 reads the orders of the archetype, `{0..*}`,
    // as one at most, so each order is held to the template by itself.
    for order in orders {
        let mut alone = composition.clone();
        alone["content"][0]["activities"] = json!([order]);
        conforms(
            &alone,
            FERROBRIDGE_MEDICATION_TEMPLATE,
            &CKM_MEDICATION_ARCHETYPES,
        )?;
    }
    Ok(())
}

#[test]
fn what_belongs_to_the_prescription_and_to_one_line_is_told() -> Result<(), Box<dyn Error>> {
    let sent = changed(FIRST + 1, |line| line["priority"] = json!("urgent"))?;
    let received = received(&sent)?;
    let told = received.not_carried();
    assert!(told.contains(&String::from("Bundle.entry[0]")), "{told:?}");
    for line in 1..4 {
        let place = format!("Bundle.entry[{line}]");
        assert!(!told.contains(&place), "the order is stored: {told:?}");
    }
    // The record has one number for the whole order, so the number of a line is told for each.
    let lines = ["Bundle.entry[1]", "Bundle.entry[2]", "Bundle.entry[3]"];
    assert_eq!(told_at(&received, "MedicationRequest.identifier[0]"), lines);
    // What one line alone states is told of that line.
    assert_eq!(
        told_at(&received, "MedicationRequest.priority"),
        ["Bundle.entry[2]"]
    );
    Ok(())
}

#[test]
fn a_prescription_of_several_goes_out_with_its_number_on_each_medicine()
-> Result<(), Box<dyn Error>> {
    let received = received(&published()?)?;
    let back = read_back(&mapping(REQUEST)?, &committed(received.composition())?)?;
    let mut requests = Vec::new();
    for resource in back {
        let resource = Read::Object(resource).to_serde_json(&mut Path::root("Resource"))?;
        if resource["resourceType"] == "MedicationRequest" {
            requests.push(resource);
        }
    }
    assert_eq!(3, requests.len(), "{requests:?}");
    for request in requests {
        assert_eq!("100", request["groupIdentifier"]["value"], "{request}");
        assert_eq!("order", request["intent"], "{request}");
        assert!(request["identifier"].is_null(), "{request}");
    }
    Ok(())
}

// NOTE: MPD 1.0.0, example 200A: "items on the same prescription are not interdependent. Kept
// together by the same groupIdentifier."
#[test]
fn orders_with_one_number_and_no_group_are_one_prescription() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.remove(GROUP);
    for entry in entries.iter_mut().take(3) {
        entry["resource"]["intent"] = json!("order");
    }
    let composition: Value = serde_json::from_str(received(&sent)?.composition())?;
    assert_eq!(3, orders(&composition)?.len());
    Ok(())
}

#[test]
fn one_request_with_its_group_keeps_its_own_number() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let entries = sent["entry"].as_array_mut().ok_or("the entries")?;
    entries.drain(2..4);
    let group = entries.first_mut().ok_or("the group")?;
    let actions = group["resource"]["action"].as_array_mut();
    actions.ok_or("the actions")?.truncate(1);
    let received = received(&sent)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    assert_eq!(1, orders(&composition)?.len());
    assert!(composition["content"].to_string().contains("100-1/3"));
    Ok(())
}

// NOTE: R4 ext-1: an extension has a value or extensions of its own. The published request states
// its refills and not how many are left.
#[test]
fn an_order_with_refills_and_no_number_left_goes_out_without_one() -> Result<(), Box<dyn Error>> {
    let received = received(&published()?)?;
    let back = read_back(&mapping(REQUEST)?, &committed(received.composition())?)?;
    let mut refills = Vec::new();
    for resource in back {
        let resource = Read::Object(resource).to_serde_json(&mut Path::root("Resource"))?;
        if resource["resourceType"] == "MedicationRequest" {
            assert!(
                resource["dispenseRequest"]["extension"].is_null(),
                "{resource}"
            );
            refills.push(resource["dispenseRequest"]["numberOfRepeatsAllowed"].clone());
        }
    }
    assert_eq!(vec![json!(1), json!(1), json!(1)], refills);
    Ok(())
}

/// The comment of each of `orders`, `None` for one without.
fn comments(orders: &[Value]) -> Vec<Option<String>> {
    (orders.iter())
        .map(|order| {
            let items = order["description"]["items"].as_array()?;
            let comment = items
                .iter()
                .find(|item| item["archetype_node_id"] == "at0167")?;
            comment["value"]["value"].as_str().map(str::to_owned)
        })
        .collect()
}

/// The comment of each order that the Bundle `sent` is stored as.
fn stored_comments(sent: &Value) -> Result<Vec<Option<String>>, Box<dyn Error>> {
    let composition: Value = serde_json::from_str(received(sent)?.composition())?;
    Ok(comments(&orders(&composition)?))
}

/// Each request that `received` is read back as.
fn requests_back(received: &ReceivedComposition) -> Result<Vec<Value>, Box<dyn Error>> {
    let mut requests = Vec::new();
    for resource in read_back(&mapping(REQUEST)?, &committed(received.composition())?)? {
        let resource = Read::Object(resource).to_serde_json(&mut Path::root("Resource"))?;
        if resource["resourceType"] == "MedicationRequest" {
            requests.push(resource);
        }
    }
    Ok(requests)
}

#[test]
fn what_a_group_says_of_one_medicine_in_words_stands_with_that_order() -> Result<(), Box<dyn Error>>
{
    for name in ["title", "description", "textEquivalent"] {
        let words = "Only if the first medicine does not help, days 1 to 4.";
        let sent = changed(GROUP, |group| group["action"][1][name] = json!(words))?;
        assert_eq!(
            vec![None, Some(words.to_owned()), None],
            stored_comments(&sent)?,
            "{name}"
        );
        let requests = requests_back(&received(&sent)?)?;
        let notes: Vec<&Value> = (requests.iter())
            .map(|request| &request["note"][0]["text"])
            .collect();
        assert_eq!(
            vec![&Value::Null, &json!(words), &Value::Null],
            notes,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn what_a_group_says_of_all_its_medicines_in_words_stands_with_each_order()
-> Result<(), Box<dyn Error>> {
    let note = "Synthetic: take the three together.";
    let alone = "Synthetic: stop the earlier painkiller.";
    let mut sent = changed(GROUP, |group| {
        group["note"] = json!([{"text": note}]);
        if let Some(actions) = group["action"].as_array_mut() {
            actions.push(json!({"title": alone}));
        }
    })?;
    let own = "Synthetic: a note of the line itself.";
    sent["entry"][FIRST]["resource"]["note"] = json!([{"text": own}]);
    let of_all = format!("{note}\n{alone}");
    assert_eq!(
        vec![
            Some(format!("{own}\n{of_all}")),
            Some(of_all.clone()),
            Some(of_all)
        ],
        stored_comments(&sent)?
    );
    Ok(())
}

#[test]
fn what_a_group_says_that_no_order_can_hold_is_refused_by_its_path() -> Result<(), Box<dyn Error>> {
    let extension = json!([{"url": "https://example.org/synthetic", "valueString": "x"}]);
    for (path, name, value) in [
        ("extension", "extension", extension.clone()),
        ("action[0].extension", "", json!({"extension": extension})),
        (
            "action[0].code",
            "",
            json!({"code": [{"text": "Synthetic"}]}),
        ),
        ("action[0].priority", "", json!({"priority": "stat"})),
        (
            "action[0].documentation",
            "",
            json!({"documentation": [{"type": "documentation", "label": "Synthetic"}]}),
        ),
    ] {
        let sent = changed(GROUP, |group| {
            if name.is_empty() {
                for (member, value) in value.as_object().into_iter().flatten() {
                    group["action"][0][member] = value.clone();
                }
            } else {
                group[name] = value;
            }
        })?;
        let said = refused(&sent)?;
        assert!(said.contains(&format!("`RequestGroup.{path}`")), "{said}");
    }
    let sent = changed(GROUP, |group| {
        if let Some(actions) = group["action"].as_array_mut() {
            actions.push(json!({"prefix": "4"}));
        }
    })?;
    let said = refused(&sent)?;
    assert!(said.contains("`RequestGroup.action[3].resource`"), "{said}");
    Ok(())
}

#[test]
fn a_prescription_that_a_group_replaces_is_said_to_stand_still() -> Result<(), Box<dyn Error>> {
    let sent = changed(GROUP, |group| {
        group["replaces"] = json!([{"display": "Synthetic earlier prescription"}]);
    })?;
    let received = received(&sent)?;
    let outcome = received.outcome().ok_or("the answer tells")?;
    let told = format!("{:?}", outcome.issue);
    assert!(told.contains("RequestGroup.replaces[0]"), "{told}");
    assert!(told.contains("it still stands there as an order"), "{told}");
    Ok(())
}

#[test]
fn a_cancelled_line_says_that_a_stored_version_still_shows_the_order() -> Result<(), Box<dyn Error>>
{
    for (place, code) in [
        (FIRST, "cancelled"),
        (FIRST, "stopped"),
        (FIRST, "on-hold"),
        (FIRST, "completed"),
        (GROUP, "revoked"),
    ] {
        let said = refused(&changed(place, |one| one["status"] = json!(code))?)?;
        assert!(
            said.contains("still shows this medicine as an order"),
            "{code}: {said}"
        );
        assert!(
            said.contains("store a version without it"),
            "{code}: {said}"
        );
    }
    Ok(())
}

#[test]
fn the_number_that_the_group_alone_has_is_stored() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    for line in FIRST..FIRST + 3 {
        let line = sent["entry"][line]["resource"].as_object_mut();
        line.ok_or("the line")?.remove("groupIdentifier");
    }
    let requests = requests_back(&received(&sent)?)?;
    assert_eq!(3, requests.len(), "{requests:?}");
    for request in requests {
        assert_eq!("100", request["groupIdentifier"]["value"], "{request}");
    }
    Ok(())
}

#[test]
fn a_group_with_another_number_than_its_requests_is_refused() -> Result<(), Box<dyn Error>> {
    let sent = changed(GROUP, |group| {
        group["groupIdentifier"] = json!({"value": "101"});
    })?;
    let said = refused(&sent)?;
    assert!(said.contains("RequestGroup.groupIdentifier"), "{said}");
    Ok(())
}

/// What each request of `requests` says of its dose, its duration and its amount.
fn directions(requests: &[Value]) -> Vec<[Value; 3]> {
    (requests.iter())
        .map(|request| {
            let dosage = &request["dosageInstruction"][0];
            [
                dosage["doseAndRate"][0]["doseQuantity"]["value"].clone(),
                dosage["timing"]["repeat"]["boundsDuration"]["value"].clone(),
                request["dispenseRequest"]["quantity"]["value"].clone(),
            ]
        })
        .collect()
}

#[test]
fn each_medicine_keeps_its_own_dose_and_amount() -> Result<(), Box<dyn Error>> {
    let sent = published()?;
    let lines: Vec<Value> = (FIRST..FIRST + 3)
        .map(|line| sent["entry"][line]["resource"].clone())
        .collect();
    let stated = directions(&lines);
    assert!(
        stated.iter().any(|one| one != &stated[0]),
        "the lines differ: {stated:?}"
    );
    let requests = requests_back(&received(&sent)?)?;
    assert_eq!(stated, directions(&requests));
    // "Once a day, late in the evening" has no field in the record, so it stands in words.
    let timing = &requests[0]["dosageInstruction"][0]["timing"];
    assert!(timing["code"]["text"].is_string(), "{timing}");
    for request in &requests[1..] {
        let timing = &request["dosageInstruction"][0]["timing"];
        assert_eq!(1, timing["repeat"]["frequency"], "{timing}");
    }
    Ok(())
}

#[test]
fn two_lines_of_one_medicine_stay_two_orders() -> Result<(), Box<dyn Error>> {
    let mut sent = published()?;
    let medicine = sent["entry"][FIRST]["resource"]["medicationCodeableConcept"].clone();
    assert!(medicine.is_object(), "{medicine}");
    sent["entry"][FIRST + 1]["resource"]["medicationCodeableConcept"] = medicine;
    let requests = requests_back(&received(&sent)?)?;
    assert_eq!(3, requests.len(), "{requests:?}");
    assert_eq!(
        requests[0]["medicationCodeableConcept"],
        requests[1]["medicationCodeableConcept"]
    );
    let directions = directions(&requests);
    assert_ne!(directions[0], directions[1], "{directions:?}");
    Ok(())
}
