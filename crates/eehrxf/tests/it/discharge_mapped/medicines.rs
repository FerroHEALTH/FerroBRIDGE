// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The medicines of a discharge report: what a received one says that turns
//! the order around, and the directions both ways; and a diagnosis that is not
//! established.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use fhirconnect::engine::context::CallContext;
use serde_json::Value;
use serde_json::json;

use super::{BASE, element, full_report, mapping, only, order, reference, sent, settings};

/// The document of the full report with `change` made to its order, and the
/// place of that order in the Bundle.
fn changed(
    identifier: &str,
    change: impl Fn(&mut Value),
) -> Result<(String, usize), Box<dyn Error>> {
    changed_of("MedicationRequest", identifier, change)
}

/// The document of the full report with `change` made to its resource of the
/// type `kind`, and the place of that resource in the Bundle.
fn changed_of(
    kind: &str,
    identifier: &str,
    change: impl Fn(&mut Value),
) -> Result<(String, usize), Box<dyn Error>> {
    let mut document: Value =
        serde_json::from_str(&sent(&mapping()?, &full_report(), identifier)?)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let at = entries
        .iter()
        .position(|entry| entry["resource"]["resourceType"] == kind)
        .ok_or("the resource")?;
    change(&mut entries.get_mut(at).ok_or("the order")?["resource"]);
    Ok((document.to_string(), at))
}

/// The composition a received document maps to.
fn received(text: &str) -> Result<ReceivedComposition, Box<dyn Error>> {
    Ok(mapping()?.to_openehr(&ReceivedDocument::read(text)?, &settings())?)
}

/// The text the first element at `node` of the composition holds.
fn held(composition: &Value, node: &str) -> Option<String> {
    match composition {
        Value::Object(members) => {
            if members.get("archetype_node_id").and_then(Value::as_str) == Some(node)
                && let Some(text) = composition.pointer("/value/value").and_then(Value::as_str)
            {
                return Some(text.to_owned());
            }
            members.values().find_map(|member| held(member, node))
        }
        Value::Array(items) => items.iter().find_map(|item| held(item, node)),
        _ => None,
    }
}

#[test]
fn a_medicine_not_to_be_given_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d201", |order| {
        order["doNotPerform"] = json!(true);
        order["medicationCodeableConcept"] = json!({"text": "Synthetic penicillin"});
        order["reasonCode"] = json!([{"text": "A synthetic allergy"}]);
    })?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("medication_order"), "{content}");
    assert!(content.contains("problem_diagnosis"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(
        received.not_carried().contains(&place),
        "{:?}",
        received.not_carried()
    );
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains(&format!(
            "{place} (left out whole for its MedicationRequest.doNotPerform)"
        )),
        "{comment}"
    );
    assert!(
        comment.contains(
            "Not in the list: Synthetic penicillin, not to be given, reason: A synthetic allergy"
        ),
        "{comment}"
    );
    let outcome = format!("{:?} {:?}", received.outcome(), received.not_carried());
    assert!(
        !outcome.contains("penicillin"),
        "a value is told: {outcome}"
    );
    Ok(())
}

#[test]
fn a_refuted_diagnosis_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed_of(
        "Condition",
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d207",
        |condition| {
            condition["code"] = json!({"text": "Synthetic asthma"});
            condition["verificationStatus"] = json!({"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
                "code": "refuted"
            }]});
        },
    )?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("Synthetic asthma"), "{content}");
    assert!(content.contains("medication_order"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(received.not_carried().contains(&place));
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains("Not in the list: Synthetic asthma, refuted"),
        "{comment}"
    );
    Ok(())
}

/// A diagnosis with the `verificationStatus` `code`.
fn diagnosed(name: &str, code: &str) -> impl Fn(&mut Value) {
    let name = json!({ "text": name });
    let status = json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": code
    }]});
    move |condition| {
        condition["code"] = name.clone();
        condition["verificationStatus"] = status.clone();
    }
}

/// The diagnosis of `composition`, as a reader gets it once it is committed.
fn read_again(mut composition: Value) -> Result<Value, Box<dyn Error>> {
    composition["uid"] = json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "5b0c3f7e-0000-4000-8000-00000000d211::ferrobridge.example::1"
    });
    let run = mapping()?.to_fhir_with(
        &composition.to_string(),
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    only(run.bundle(), "Condition")
}

#[test]
fn a_diagnosis_that_is_not_established_keeps_its_status_both_ways() -> Result<(), Box<dyn Error>> {
    for (code, node, words, identifier) in [
        (
            "unconfirmed",
            "at0016",
            "Preliminary",
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d211",
        ),
        (
            "provisional",
            "at0017",
            "Working",
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d212",
        ),
    ] {
        let (text, at) = changed_of(
            "Condition",
            identifier,
            diagnosed("Synthetic embolism", code),
        )?;
        let received = received(&text)?;
        let place = format!("Bundle.entry[{at}]");
        assert!(!received.not_carried().contains(&place), "{code} is stored");
        let composition: Value = serde_json::from_str(received.composition())?;
        assert_eq!(
            held(&composition["content"], "at0004").as_deref(),
            Some(words),
            "{code}"
        );
        let content = composition["content"].to_string();
        assert!(
            content.contains("Synthetic embolism") && content.contains(&format!("\"{node}\"")),
            "{code}: {content}"
        );
        let condition = read_again(composition)?;
        assert_eq!(
            condition["verificationStatus"]["coding"][0]["code"], code,
            "{condition}"
        );
    }
    Ok(())
}

/// The `clinicalStatus` `code`.
fn clinical(code: &str) -> Value {
    json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
        "code": code
    }]})
}

#[test]
fn how_a_received_diagnosis_stands_is_stored_and_comes_back() -> Result<(), Box<dyn Error>> {
    for (number, (code, node, words, ended)) in [
        ("active", "at0026", "Active", None),
        (
            "inactive",
            "at0027",
            "Inactive",
            Some("2026-10-01T00:00:00Z"),
        ),
        ("recurrence", "at0096", "Recurrence", None),
        ("relapse", "at0097", "Relapsed", None),
        (
            "remission",
            "at0090",
            "In remission",
            Some("2026-10-01T00:00:00Z"),
        ),
        ("resolved", "at0084", "Resolved", None),
    ]
    .into_iter()
    .enumerate()
    {
        let (text, at) = changed_of(
            "Condition",
            &format!("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d22{number}"),
            |condition| {
                condition["code"] = json!({"text": "Synthetic pneumonia"});
                condition["clinicalStatus"] = clinical(code);
                if let Some(ended) = ended {
                    condition["abatementDateTime"] = json!(ended);
                }
            },
        )?;
        let received = received(&text)?;
        let named = received.not_carried();
        let is_named = (named.iter()).any(|path| {
            path == "Condition.clinicalStatus" || *path == format!("Bundle.entry[{at}]")
        });
        assert!(!is_named, "{code} is stored: {named:?}");
        let composition: Value = serde_json::from_str(received.composition())?;
        let content = composition["content"].to_string();
        assert!(
            content.contains(&format!("\"{node}\"")) && content.contains(&format!("\"{words}\"")),
            "{code}: {content}"
        );
        let condition = read_again(composition)?;
        assert_eq!(condition["clinicalStatus"], clinical(code), "{condition}");
        assert_eq!(
            condition["abatementDateTime"].as_str(),
            ended,
            "{condition}"
        );
    }
    Ok(())
}

#[test]
fn a_diagnosis_whose_status_is_in_words_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed_of(
        "Condition",
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d229",
        |condition| {
            condition["code"] = json!({"text": "Synthetic pneumonia"});
            condition["clinicalStatus"] = json!({"text": "Over since May"});
        },
    )?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("Synthetic pneumonia"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(received.not_carried().contains(&place));
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains("Not in the list: Synthetic pneumonia, Over since May"),
        "{comment}"
    );
    Ok(())
}

#[test]
fn a_diagnosis_with_a_foreign_status_code_beside_words_is_left_out() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed_of(
        "Condition",
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d230",
        |condition| {
            condition["code"] = json!({"text": "Synthetic pneumonia"});
            condition["clinicalStatus"] = json!({
                "coding": [{"system": "http://example.org/fhir/status", "code": "R"}],
                "text": "Resolved"
            });
        },
    )?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("Synthetic pneumonia"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(received.not_carried().contains(&place));
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains("Not in the list: Synthetic pneumonia, Resolved"),
        "{comment}"
    );
    Ok(())
}

#[test]
fn a_diagnosis_that_is_only_considered_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed_of(
        "Condition",
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d213",
        diagnosed("Synthetic embolism", "differential"),
    )?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("Synthetic embolism"), "{content}");
    assert!(content.contains("medication_order"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(received.not_carried().contains(&place));
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains("Not in the list: Synthetic embolism, differential"),
        "{comment}"
    );
    Ok(())
}

#[test]
fn a_dosage_with_a_modifier_extension_leaves_its_medicine_out() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d208", |order| {
        order["dosageInstruction"] = json!([{
            "text": "One tablet",
            "modifierExtension": [{"url": "https://example.org/unless", "valueString": "x"}]
        }]);
    })?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("medication_order"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(received.not_carried().contains(&place));
    Ok(())
}

/// One medicine whose steps the record holds in words alone keeps none of the
/// report out of it.
#[test]
fn steps_by_two_routes_from_two_days_are_stored_in_words() -> Result<(), Box<dyn Error>> {
    let step = |number: u32, text: &str, route: &str, start: &str| {
        json!({
            "sequence": number,
            "text": text,
            "route": {"text": route},
            "timing": {"repeat": {"boundsPeriod": {"start": start}}}
        })
    };
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d209", |order| {
        order["dosageInstruction"] = json!([
            step(1, "1 g", "intravenous", "2026-10-20"),
            step(2, "500 mg", "oral", "2026-10-23")
        ]);
    })?;
    let composition: Value = serde_json::from_str(received(&text)?.composition())?;
    assert_eq!(
        held(&composition["content"], "at0009").as_deref(),
        Some(
            "step 1: 1 g; from 2026-10-20, route: intravenous\n\
             step 2: 500 mg; from 2026-10-23, route: oral"
        )
    );
    assert_eq!(
        held(&composition["content"], "at0091"),
        None,
        "no route is picked"
    );
    Ok(())
}

#[test]
fn a_cancelled_medicine_is_left_out() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d202", |order| {
        order["status"] = json!("cancelled");
    })?;
    let received = received(&text)?;
    assert!(
        received
            .not_carried()
            .contains(&format!("Bundle.entry[{at}]")),
        "{:?}",
        received.not_carried()
    );
    Ok(())
}

#[test]
fn an_active_medicine_stays() -> Result<(), Box<dyn Error>> {
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d203", |order| {
        order["status"] = json!("active");
    })?;
    let received = received(&text)?;
    assert!(received.composition().contains("medication_order"));
    Ok(())
}

#[test]
fn a_dosage_with_no_text_is_stored_in_words() -> Result<(), Box<dyn Error>> {
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d204", |order| {
        order["dosageInstruction"] = json!([{
            "asNeededBoolean": true,
            "timing": {"repeat": {"frequency": 4, "period": 1, "periodUnit": "d"}},
            "doseAndRate": [{"doseQuantity": {"value": 500, "unit": "mg"}}]
        }]);
    })?;
    let composition: Value = serde_json::from_str(received(&text)?.composition())?;
    assert_eq!(
        held(&composition["content"], "at0009").as_deref(),
        Some("500 mg; 4 times per 1 d; when needed")
    );
    Ok(())
}

#[test]
fn a_dosage_whose_text_says_less_keeps_its_structure_in_words() -> Result<(), Box<dyn Error>> {
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d210", |order| {
        order["dosageInstruction"] = json!([{
            "text": "Use as agreed",
            "timing": {"repeat": {"frequency": 1, "period": 1, "periodUnit": "wk"}},
            "doseAndRate": [{"doseQuantity": {"value": 15, "unit": "mg"}}]
        }]);
    })?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    assert_eq!(
        held(&composition["content"], "at0009").as_deref(),
        Some("Use as agreed; 15 mg; once a week")
    );
    assert!(
        !received
            .not_carried()
            .iter()
            .any(|path| path.starts_with("MedicationRequest.dosageInstruction")),
        "{:?}",
        received.not_carried()
    );
    Ok(())
}

/// The dosage of the order that goes out with each of `routes`.
fn dosage_by(identifier: &str, routes: &[&str]) -> Result<Value, Box<dyn Error>> {
    let mut held: Value = serde_json::from_str(&order())?;
    let items = held["activities"][0]["description"]["items"]
        .as_array_mut()
        .ok_or("the items")?;
    for route in routes {
        let value = format!(r#"{{ "_type": "DV_TEXT", "value": "{route}" }}"#);
        items.push(serde_json::from_str(&element("at0091", "Route", &value))?);
    }
    let report = super::composition_of(&[("Discharge medications", &[held.to_string()])]);
    let document: Value = serde_json::from_str(&sent(&mapping()?, &report, identifier)?)?;
    let sent = document["entry"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["resource"]["resourceType"] == "MedicationRequest")
        })
        .ok_or("the order")?;
    Ok(sent["resource"]["dosageInstruction"].clone())
}

#[test]
fn one_route_is_the_route_of_the_dosage() -> Result<(), Box<dyn Error>> {
    let dosage = dosage_by("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d205", &["oral"])?;
    assert_eq!(dosage[0]["route"]["text"], "oral", "{dosage}");
    assert_eq!(dosage[0]["text"], "One synthetic tablet each morning");
    Ok(())
}

#[test]
fn several_routes_are_named_and_none_is_picked() -> Result<(), Box<dyn Error>> {
    let dosage = dosage_by(
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d206",
        &["intravenous", "oral"],
    )?;
    assert!(dosage[0].get("route").is_none(), "{dosage}");
    let text = dosage[0]["text"].as_str().ok_or("the text")?;
    assert!(
        text.starts_with("One synthetic tablet each morning") && text.contains("intravenous, oral"),
        "{text}"
    );
    Ok(())
}

// NOTE: R4 medication[x] in words does not say whether it is a medicine or that there is none (#3641).
#[test]
fn a_received_medicine_in_words_is_stored_and_told() -> Result<(), Box<dyn Error>> {
    let words = json!({"text": "No known synthetic medicine"});
    let coded = json!({
        "coding": [{"system": "http://www.whocc.no/atc", "code": "N02BE01"}],
        "text": "Synthetic medicine"
    });
    for (code, count) in [(words, 1), (coded, 0)] {
        let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d211", |order| {
            if let Some(members) = order.as_object_mut() {
                members.remove("medicationReference");
                members.insert(String::from("medicationCodeableConcept"), code.clone());
            }
        })?;
        let received = received(&text)?;
        assert!(
            received.composition().contains("ynthetic medicine"),
            "{code}: it is stored"
        );
        let told = received
            .outcome()
            .into_iter()
            .flat_map(|outcome| &outcome.issue)
            .filter(|issue| {
                let said = issue
                    .details
                    .as_ref()
                    .and_then(|details| details.text.as_ref());
                said.and_then(|said| said.value.as_deref())
                    .is_some_and(|said| said.contains("stored in words alone"))
            })
            .count();
        assert_eq!(count, told, "{code}: {:?}", received.outcome());
    }
    Ok(())
}

/// The comment and the start time of `received`.
fn read(received: &ReceivedComposition) -> Result<(String, Value), Box<dyn Error>> {
    let canonical: Value = serde_json::from_str(received.composition())?;
    let context = &canonical["context"];
    Ok((
        held(&context["other_context"], "at0.1").unwrap_or_default(),
        context["start_time"]["value"].clone(),
    ))
}

// NOTE: R4 encounter-status: a `cancelled` one "has ended before it has begun" (#3599).
#[test]
fn a_letter_of_a_cancelled_stay_is_stored_without_it() -> Result<(), Box<dyn Error>> {
    let urn = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d213";
    let (text, at) = changed_of(
        "Encounter",
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d212",
        |stay| stay["status"] = json!("cancelled"),
    )?;
    let document: Value = serde_json::from_str(&text)?;
    let url = document["entry"][at]["fullUrl"]
        .as_str()
        .ok_or("the address of the stay")?;
    // A relative reference has no base in an entry that a urn names.
    let patient = format!("\"{BASE}/Patient/");
    let relative = url.strip_prefix(&format!("{BASE}/")).ok_or("a base")?;
    let by_urn = text
        .replace(url, urn)
        .replace(&format!("\"{relative}\""), &format!("\"{urn}\""))
        .replace("\"Patient/", &patient);
    for (text, why) in [(text.clone(), "relative"), (by_urn, "urn:uuid")] {
        let received = received(&text)?;
        let place = format!("Bundle.entry[{at}]");
        assert!(
            received.not_carried().contains(&place),
            "{why}: {:?}",
            received.not_carried()
        );
        let (comment, start) = read(&received)?;
        assert!(
            comment.contains("a visit or stay, status cancelled"),
            "{comment}"
        );
        assert_eq!(settings().now(), start, "it does not start with the stay");
    }
    Ok(())
}

// NOTE: R4 Composition.status is a modifier element, and the template has no place for it.
#[test]
fn a_letter_that_is_not_finished_says_so_and_a_withdrawn_one_is_refused()
-> Result<(), Box<dyn Error>> {
    let with = |status: &'static str| {
        changed_of(
            "Composition",
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d214",
            move |letter| letter["status"] = json!(status),
        )
    };
    for (status, is_named) in [("final", false), ("preliminary", true), ("amended", true)] {
        let received = received(&with(status)?.0)?;
        let named = received
            .not_carried()
            .contains(&String::from("Composition.status"));
        assert_eq!(is_named, named, "{status}: {:?}", received.not_carried());
        let (comment, _) = read(&received)?;
        assert_eq!(
            is_named,
            comment.contains(&format!(
                "The sender gave this document the status {status}"
            )),
            "{comment}"
        );
    }
    let refused = mapping()?
        .to_openehr(
            &ReceivedDocument::read(&with("entered-in-error")?.0)?,
            &settings(),
        )
        .err()
        .ok_or("a withdrawn letter is refused")?;
    let mut told = refused.to_string();
    let mut cause = Error::source(&refused);
    while let Some(error) = cause {
        told = format!("{told}: {error}");
        cause = error.source();
    }
    assert!(told.contains("`Composition.status`"), "{told}");
    assert!(told.contains("still stands"), "{told}");
    Ok(())
}
