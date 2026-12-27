// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a `BodyStructure` says of a structured body site (#3311): its side,
//! both ways, and the parts that narrow it down. The profile is
//! `bodyStructure-eu-core` 2.0.1, which holds them in the R5
//! `includedStructure` extension.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use fhirconnect::engine::traverse::error::EngineError;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::{Value, json};

use super::super::super::BASE_URL;
use super::super::super::VERSION_ONE;
use super::super::super::call;
use super::super::super::settings;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::annex_x;
use super::annex_x_stored;
use super::composition_of;
use super::entry_row;
use super::groups::group_body_structure;
use super::node_of;
use super::sides::element;

/// The archetype of a structured body site.
const SITE: &str = "openEHR-EHR-CLUSTER.anatomical_location.v1";

/// The cluster of the structured body site in `value`, at any depth.
fn site_in(value: &mut Value) -> Option<&mut Value> {
    if value["archetype_node_id"]
        .as_str()
        .is_some_and(|id| id.starts_with(SITE))
    {
        return Some(value);
    }
    match value {
        Value::Array(members) => members.iter_mut().find_map(site_in),
        Value::Object(members) => members.values_mut().find_map(site_in),
        _ => None,
    }
}

/// A coded text of the archetype's own code.
fn local(code: &str, words: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT", "value": words,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        }
    })
}

/// The parts of the included structure of the one `BodyStructure` a search
/// answers over a site that a client sent with `laterality`, and that the
/// record holds `parts` of beside it.
async fn told(
    laterality: Option<&Value>,
    parts: Vec<Value>,
) -> Result<(Value, Vec<Value>), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut group = group_body_structure();
    group.resource["extension"][0]["extension"]
        .as_array_mut()
        .ok_or("the parts")?
        .extend(
            laterality
                .map(|side| json!({ "url": "laterality", "valueCodeableConcept": side.clone() })),
        );
    let mut composition = composition_of(&harness, &group);
    site_in(&mut composition).ok_or("the site")?["items"]
        .as_array_mut()
        .ok_or("the items")?
        .extend(parts);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, &format!("BodyStructure?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [held] = found.as_slice() else {
        return Err(format!("{} structures: {body}", found.len()).into());
    };
    let included = held["resource"]["extension"]
        .as_array()
        .ok_or("the included structure")?;
    assert_eq!(1, included.len(), "one structure: {body}");
    let told = included[0]["extension"]
        .as_array()
        .ok_or("the parts")?
        .clone();
    let stored = node_of(&composition, SITE).ok_or("the site")?.clone();
    Ok((stored, told))
}

/// The values of the parts of `told` that `url` names.
fn named<'told>(told: &'told [Value], url: &str) -> Vec<&'told Value> {
    told.iter().filter(|part| part["url"] == url).collect()
}

#[tokio::test]
async fn each_side_goes_in_and_comes_back() -> Result<(), Box<dyn Error>> {
    for (code, node, words) in [
        ("7771000", "at0003", "Left"),
        ("24028007", "at0004", "Right"),
        ("51440002", "at0083", "Right and left"),
    ] {
        let coding = json!([{ "system": "http://snomed.info/sct", "code": code }]);
        let (stored, told) = told(Some(&json!({ "coding": coding })), Vec::new()).await?;
        let side = stored["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["archetype_node_id"] == "at0002")
            .ok_or_else(|| format!("the record holds the side: {stored}"))?;
        assert_eq!(node, side["value"]["defining_code"]["code_string"]);
        assert_eq!(words, side["value"]["value"]);
        assert_eq!(
            vec![&json!({
                "url": "laterality",
                "valueCodeableConcept": { "coding": coding, "text": words }
            })],
            named(&told, "laterality")
        );
        assert_eq!(1, named(&told, "structure").len(), "{told:?}");
    }
    Ok(())
}

#[tokio::test]
async fn several_included_structures_are_refused_with_the_reason() -> Result<(), Box<dyn Error>> {
    // The wrist on the right and the ankle with no side were stored as "Ankle, Right".
    let structure = |name: &str, side: Option<&str>| {
        let mut parts =
            vec![json!({ "url": "structure", "valueCodeableConcept": { "text": name } })];
        parts.extend(side.map(|code| {
            json!({ "url": "laterality", "valueCodeableConcept": { "coding": [{
                "system": "http://snomed.info/sct", "code": code
            }] } })
        }));
        json!({
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-BodyStructure.includedStructure",
            "extension": parts
        })
    };
    let harness = annex_x().await?;
    let group = group_body_structure();
    let mut resource = group.resource.clone();
    resource["extension"] = json!([
        structure("Wrist", Some("24028007")),
        structure("Ankle", None)
    ]);
    let loaded = harness
        .facade
        .programs()
        .by_context(group.context)
        .cloned()
        .ok_or("the context")?;
    let Err(error) = ferrobridge_server::facade::engine::inbound(
        loaded.program(),
        loaded.index(),
        &serde_json::from_value(resource)?,
        "2026-09-15T09:00:00Z",
        &settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(BASE_URL)?,
    ) else {
        return Err("two included structures were stored as one".into());
    };
    assert!(
        matches!(error, EngineError::MappingCode { ref code, .. } if code == "oneIncludedStructure"),
        "{error:?}"
    );
    let reason = error.source().ok_or("a reason")?.to_string();
    assert!(reason.contains("holds 2 included structures"), "{reason}");
    Ok(())
}

#[tokio::test]
async fn a_side_is_told_in_the_words_of_the_record() -> Result<(), Box<dyn Error>> {
    let (_, told) = told(
        None,
        vec![element("at0002", "Laterality", &local("at0003", "Links"))],
    )
    .await?;
    let [side] = named(&told, "laterality")[..] else {
        return Err(format!("one side: {told:?}").into());
    };
    assert_eq!("7771000", side["valueCodeableConcept"]["coding"][0]["code"]);
    assert_eq!("Links", side["valueCodeableConcept"]["text"]);
    Ok(())
}

#[tokio::test]
async fn a_site_without_a_side_tells_none() -> Result<(), Box<dyn Error>> {
    let (_, told) = told(None, Vec::new()).await?;
    assert_eq!(1, told.len(), "the structure alone: {told:?}");
    assert_eq!("structure", told[0]["url"]);
    Ok(())
}

#[tokio::test]
async fn each_other_part_of_the_site_has_a_place() -> Result<(), Box<dyn Error>> {
    let words = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    let (_, told) = told(
        None,
        vec![
            element("at0065", "Specific site", &words("Second rib")),
            element("at0065", "Specific site", &words("Third rib")),
            element("at0064", "Aspect", &local("at0068", "Lateral")),
            element("at0064", "Aspect", &words("Towards the front")),
            element(
                "at0055",
                "Anatomical Line",
                &local("at0059", "Mid-clavicular line"),
            ),
        ],
    )
    .await?;
    let qualifiers: Vec<&str> = named(&told, "qualifier")
        .iter()
        .filter_map(|part| part["valueCodeableConcept"]["text"].as_str())
        .collect();
    assert_eq!(
        vec!["Second rib", "Third rib", "Lateral", "Towards the front"],
        qualifiers,
        "{told:?}"
    );
    let [landmark] = named(&told, "bodyLandmarkOrientation")[..] else {
        return Err(format!("one landmark: {told:?}").into());
    };
    assert_eq!("landmarkDescription", landmark["extension"][0]["url"]);
    assert_eq!(
        "Mid-clavicular line",
        landmark["extension"][0]["valueCodeableConcept"]["text"]
    );
    Ok(())
}

/// The interactions the statement offers for the type `named`.
fn offered(statement: &Value, named: &str) -> Vec<String> {
    statement["rest"][0]["resource"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|resource| resource["type"] == named)
        .flat_map(|resource| resource["interaction"].as_array().into_iter().flatten())
        .filter_map(|interaction| interaction["code"].as_str().map(str::to_owned))
        .collect()
}

/// A diagnosis holds the site, and a `BodyStructure` does not state its name
/// (#3163).
#[tokio::test]
async fn a_body_structure_on_its_own_is_refused_before_the_cdr_is_asked()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x_stored().await?;
    let group = group_body_structure();
    let mut resource = group.resource.clone();
    resource["meta"] = json!({ "profile": [group.profile] });
    let entry = json!({
        "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000003163",
        "resource": resource,
        "request": { "method": "POST", "url": "BodyStructure" }
    });
    let transaction = json!({ "resourceType": "Bundle", "type": "transaction", "entry": [entry] });
    for (path, sent) in [("/fhir/BodyStructure", &resource), ("/fhir", &transaction)] {
        let (status, body) = call(
            harness.app(),
            Request::post(path)
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(sent.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{path}: {body}");
        let told = body.to_string();
        for named in ["not created on its own", "items[at0002]"] {
            assert!(told.contains(named), "{path}, {named}: {body}");
        }
    }
    // The dry run says what the create says.
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/BodyStructure/$validate")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("error", body["issue"][0]["severity"], "{body}");
    assert!(body.to_string().contains("items[at0002]"), "{body}");
    // A specimen stands in its report, whose name it does not state either.
    let specimen = json!({
        "resourceType": "Specimen",
        "meta": { "profile": ["http://hl7.eu/fhir/laboratory/StructureDefinition/Specimen-eu-lab"] },
        "type": { "text": "Synthetic specimen" }
    });
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Specimen")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(specimen.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        body.to_string().contains("not created on its own"),
        "{body}"
    );
    for (method, path) in [("GET", "/ehr"), ("POST", "/ehr"), ("POST", "/query")] {
        assert_eq!(0, harness.received(method, path).await, "{method} {path}");
    }
    let (_, statement) = get(&harness, "metadata").await?;
    assert_eq!(
        vec!["read", "vread", "update", "search-type"],
        offered(&statement, "BodyStructure"),
        "{statement}"
    );
    assert!(
        offered(&statement, "Condition").contains(&String::from("create")),
        "a diagnosis is created: {statement}"
    );
    Ok(())
}
