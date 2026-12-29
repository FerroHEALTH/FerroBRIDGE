// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The hospital, the ward and the doctors of the stay a received discharge report is about, in the
//! context of its composition (openEHR RM 1.1.0, EHR IM, `EVENT_CONTEXT`; #3634).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use serde_json::{Value, json};

use super::{composition, diagnosis, mapping, sent, settings};

/// The address of a made-up entry.
fn url(place: usize) -> String {
    format!("urn:uuid:5b0c3f7e-0000-4000-8000-00000000e00{place}")
}

/// The composition of a report about a stay in one hospital, on each of `wards`, with a doctor
/// who admitted the patient.
fn stay(wards: &[&str]) -> Result<(Value, ReceivedComposition), Box<dyn Error>> {
    stay_with(wards, &|_| {})
}

/// The composition of [`stay`], with `change` made to the stay and the entries of the document.
fn stay_with(
    wards: &[&str],
    change: &dyn Fn(&mut Vec<Value>),
) -> Result<(Value, ReceivedComposition), Box<dyn Error>> {
    let mapping = mapping()?;
    let text = sent(
        &mapping,
        &composition(&[diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d1e0",
    )?;
    let mut document: Value = serde_json::from_str(&text)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let encounter = (entries.iter_mut())
        .find(|entry| entry["resource"]["resourceType"] == "Encounter")
        .ok_or("the stay")?;
    encounter["resource"]["serviceProvider"] = json!({"reference": url(0)});
    encounter["resource"]["participant"] = json!([{
        "type": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            "code": "ADM"
        }]}],
        "individual": {"reference": url(1)}
    }]);
    encounter["resource"]["location"] = (2..)
        .zip(wards)
        .map(|(place, _)| json!({"location": {"reference": url(place)}}))
        .collect();
    entries.push(json!({"fullUrl": url(0), "resource": {
        "resourceType": "Organization",
        "id": "synthetic-hospital",
        "identifier": [{"system": "http://example.org/hospitals", "value": "H-1"}],
        "name": "Synthetic Hospital",
        "telecom": [{"system": "phone", "value": "000"}]
    }}));
    entries.push(json!({"fullUrl": url(1), "resource": {
        "resourceType": "Practitioner",
        "id": "synthetic-admitter",
        "identifier": [{"system": "http://example.org/doctors", "value": "D-1"}],
        "name": [{"text": "Dr Synthetic Admitter"}]
    }}));
    for (place, ward) in (2..).zip(wards) {
        entries.push(json!({"fullUrl": url(place), "resource": {
            "resourceType": "Location",
            "id": format!("synthetic-ward-{place}"),
            "name": ward
        }}));
    }
    change(entries);
    let received = ReceivedDocument::read(&document.to_string())?;
    let composition = mapping.to_openehr(&received, &settings())?;
    Ok((
        serde_json::from_str(composition.composition())?,
        composition,
    ))
}

/// Every path an issue of the answer names.
fn told(received: &ReceivedComposition) -> Result<Vec<String>, Box<dyn Error>> {
    let issues = &received.outcome().ok_or("the outcome")?.issue;
    Ok((issues.iter())
        .flat_map(|issue| &issue.expression)
        .filter_map(|path| path.value.clone())
        .collect())
}

#[test]
fn the_hospital_and_the_ward_of_the_stay_are_in_the_context() -> Result<(), Box<dyn Error>> {
    let (canonical, received) = stay(&["Synthetic Ward A3"])?;
    let context = &canonical["context"];
    assert_eq!(
        context["health_care_facility"]["name"], "Synthetic Hospital",
        "{context}"
    );
    assert_eq!(
        context["health_care_facility"]["identifiers"][0]["id"], "H-1",
        "{context}"
    );
    assert_eq!(context["location"], "Synthetic Ward A3", "{context}");
    let told = told(&received)?;
    assert!(
        told.contains(&String::from("Organization.telecom[0]")),
        "{told:?}"
    );
    assert!(
        !(told.iter()).any(|path| path == "Organization.name" || path == "Location.name"),
        "{told:?}"
    );
    Ok(())
}

#[test]
fn the_doctor_who_admitted_the_patient_takes_part_in_the_stay() -> Result<(), Box<dyn Error>> {
    let (canonical, received) = stay(&["Synthetic Ward A3"])?;
    let parts = canonical["context"]["participations"]
        .as_array()
        .ok_or("the participations")?;
    let [part] = parts.as_slice() else {
        return Err(format!("{parts:?}").into());
    };
    assert_eq!(part["function"]["value"], "admitter");
    assert_eq!(part["performer"]["name"], "Dr Synthetic Admitter");
    assert_eq!(part["performer"]["identifiers"][0]["id"], "D-1");
    let comment = canonical["context"]["other_context"].to_string();
    assert!(
        !comment.contains("Synthetic Admitter"),
        "a doctor who is stored is not named as missing: {comment}"
    );
    let told = told(&received)?;
    assert!(
        !(told.iter()).any(|path| path.starts_with("Encounter.participant")),
        "{told:?}"
    );
    Ok(())
}

#[test]
fn no_ward_is_picked_of_a_patient_who_moved_and_each_is_told() -> Result<(), Box<dyn Error>> {
    let (canonical, received) = stay(&["Synthetic Ward A3", "Synthetic Intensive Care"])?;
    assert!(
        canonical["context"].get("location").is_none(),
        "{}",
        canonical["context"]
    );
    let told = told(&received)?;
    let wards = (told.iter())
        .filter(|path| path.starts_with("Bundle.entry["))
        .count();
    assert!(wards >= 2, "each ward is named: {told:?}");
    let comment = canonical["context"]["other_context"].to_string();
    for ward in ["Synthetic Ward A3", "Synthetic Intensive Care"] {
        assert!(
            comment.contains(&format!("a ward or place: {ward} [Bundle.entry[")),
            "{ward}: {comment}"
        );
    }
    Ok(())
}

// openEHR RM 1.1.0, Common IM, PARTICIPATION.function: "The function of the Party in this
// participation"; each doctor stands under the own part.
#[test]
fn two_doctors_of_one_stay_each_keep_their_own_part() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    let (canonical, _) = stay(&["Synthetic Ward A3"])?;
    let original = canonical["feeder_audit"]["original_content"]["value"]
        .as_str()
        .ok_or("the original content")?;
    let mut document: Value = serde_json::from_str(original)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let stay = (entries.iter_mut())
        .find(|entry| entry["resource"]["resourceType"] == "Encounter")
        .ok_or("the stay")?;
    let parts = stay["resource"]["participant"]
        .as_array_mut()
        .ok_or("the doctors")?;
    parts.push(json!({
        "type": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            "code": "DIS"
        }]}],
        "individual": {"reference": url(9)}
    }));
    entries.push(json!({"fullUrl": url(9), "resource": {
        "resourceType": "Practitioner",
        "id": "synthetic-discharger",
        "name": [{"text": "Dr Synthetic Discharger"}]
    }}));
    let received =
        mapping.to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
    let canonical: Value = serde_json::from_str(received.composition())?;
    let mut held: Vec<(Option<&str>, Option<&str>)> = (canonical["context"]["participations"]
        .as_array()
        .ok_or("the participations")?
        .iter())
    .map(|part| {
        (
            part["function"]["value"].as_str(),
            part["performer"]["name"].as_str(),
        )
    })
    .collect();
    held.sort_unstable();
    assert_eq!(
        held,
        [
            (Some("admitter"), Some("Dr Synthetic Admitter")),
            (Some("discharger"), Some("Dr Synthetic Discharger")),
        ]
    );
    Ok(())
}

/// The stay among `entries`.
fn stay_of(entries: &mut [Value]) -> Option<&mut Value> {
    (entries.iter_mut())
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "Encounter")
}

// NOTE: R4 encounter-location-status: the patient has not been on a `planned` or a `reserved` ward (#3747).
#[test]
fn a_ward_the_patient_was_not_on_is_told_and_never_stored() -> Result<(), Box<dyn Error>> {
    for (statuses, stored) in [
        (&["planned"][..], None),
        (&["reserved"], None),
        (&["active"], Some("Synthetic Ward 0")),
        (&["completed", "planned"], Some("Synthetic Ward 0")),
        (&["planned", "completed"], Some("Synthetic Ward 1")),
        (&["completed", "active"], None),
    ] {
        let wards: Vec<String> = (0..statuses.len())
            .map(|place| format!("Synthetic Ward {place}"))
            .collect();
        let wards: Vec<&str> = wards.iter().map(String::as_str).collect();
        let (canonical, received) = stay_with(&wards, &|entries| {
            if let Some(stay) = stay_of(entries) {
                for (place, status) in statuses.iter().enumerate() {
                    stay["location"][place]["status"] = json!(status);
                }
            }
        })?;
        assert_eq!(
            canonical["context"]["location"].as_str(),
            stored,
            "{statuses:?}"
        );
        let comment = canonical["context"]["other_context"].to_string();
        for ward in wards.iter().filter(|ward| Some(**ward) != stored) {
            assert!(comment.contains(*ward), "{statuses:?}, {ward}: {comment}");
        }
        assert!(!told(&received)?.is_empty(), "{statuses:?}");
    }
    Ok(())
}

// NOTE: encounter-eu-hdr binds the part of a doctor to the HL7 v3 ParticipationType (#3749).
#[test]
fn a_part_of_another_code_system_or_in_words_is_told_and_never_read_as_one()
-> Result<(), Box<dyn Error>> {
    let part = |of: Value| {
        stay_with(&["Synthetic Ward A3"], &move |entries| {
            if let Some(stay) = stay_of(entries) {
                stay["participant"][0]["type"] = json!([of]);
            }
        })
    };
    let (canonical, _) = part(json!({"coding": [{
        "system": "http://example.org/parts",
        "code": "ADM"
    }]}))?;
    let context = &canonical["context"];
    assert!(context.get("participations").is_none(), "{context}");
    assert!(
        context["other_context"]
            .to_string()
            .contains("Dr Synthetic Admitter"),
        "{context}"
    );
    let (canonical, received) = part(json!({
        "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            "code": "ADM"
        }],
        "text": "Synthetic other words"
    }))?;
    assert_eq!(
        canonical["context"]["participations"][0]["function"]["value"],
        "admitter"
    );
    let told = told(&received)?;
    assert!(
        (told.iter()).any(|path| path.starts_with("Encounter.participant[0].type")),
        "{told:?}"
    );
    Ok(())
}

// NOTE: R4 Reference.display is the words the record takes for the name (#3748).
#[test]
fn a_name_that_is_another_than_the_one_in_the_record_is_told() -> Result<(), Box<dyn Error>> {
    for (display, is_told) in [
        ("Dr Synthetic Admitter", false),
        ("Dr Synthetic Other", true),
    ] {
        let (canonical, received) = stay_with(&["Synthetic Ward A3"], &|entries| {
            if let Some(stay) = stay_of(entries) {
                stay["participant"][0]["individual"]["display"] = json!(display);
            }
        })?;
        assert_eq!(
            canonical["context"]["participations"][0]["performer"]["name"],
            display
        );
        let told = told(&received)?;
        assert_eq!(
            told.iter().any(|path| path == "Practitioner.name[0]"),
            is_told,
            "{display}: {told:?}"
        );
    }
    Ok(())
}

// NOTE: R4 Reference.display: "Plain text narrative that identifies the resource".
#[test]
fn a_ward_that_was_not_sent_with_its_name_has_the_words_of_its_reference()
-> Result<(), Box<dyn Error>> {
    for (own, stored) in [
        (None, "Synthetic words"),
        (Some(json!({})), "Synthetic words"),
        (
            Some(json!({"name": "Synthetic Ward A3"})),
            "Synthetic Ward A3",
        ),
    ] {
        let (canonical, received) = stay_with(&["Synthetic"], &|entries| {
            for entry in entries.iter_mut() {
                let resource = &mut entry["resource"];
                if resource["resourceType"] == "Encounter" {
                    let ward = &mut resource["location"][0]["location"];
                    ward["display"] = json!("Synthetic words");
                    if own.is_none() {
                        ward["reference"] = json!("Location/elsewhere");
                    }
                }
            }
            entries
                .retain(|entry| own.is_some() || entry["resource"]["resourceType"] != "Location");
            let ward =
                (entries.iter_mut()).find(|entry| entry["resource"]["resourceType"] == "Location");
            if let (Some(ward), Some(own)) = (ward, &own) {
                ward["resource"]["name"] = own["name"].clone();
                if own.get("name").is_none() {
                    ward["resource"] =
                        json!({"resourceType": "Location", "id": "w", "mode": "instance"});
                }
            }
        })?;
        assert_eq!(
            canonical["context"]["location"],
            stored,
            "{own:?}: {:?}",
            received.outcome()
        );
        let shown = "Other words of the sender for the ward \\\"Synthetic Ward A3\\\": \\\"Synthetic words\\\"";
        assert_eq!(
            received.composition().contains(shown),
            stored == "Synthetic Ward A3",
            "{own:?}: {}",
            received.composition()
        );
        assert_eq!(
            (received.not_carried().iter())
                .any(|path| path.starts_with("Encounter.location") && path.ends_with(".display")),
            stored == "Synthetic Ward A3",
            "{own:?}: {:?}",
            received.not_carried()
        );
    }
    Ok(())
}
