// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A resource sent without its date: the record fills the time openEHR
//! requires and names it as filled, and no answer states it (#3346).

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_mapping_core::composition::filled::Stated;

use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::ensure;
use super::entry_row;
use super::get;
use super::groups::diagnostic_report;
use super::groups::group_encounter;
use super::groups::group_laboratory_observation;
use super::groups::group_procedure;
use super::groups::group_service_request;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::serve;
use super::told::told;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::call;
use crate::facade::named;

/// Returns the names of the times `composition` says were filled, in the audit
/// of the node that holds each.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn filled(composition: &serde_json::Value) -> Vec<&str> {
    let mut found: Vec<&str> = composition["feeder_audit"]["feeder_system_item_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "defaulted")
        .filter_map(|item| item["id"].as_str())
        .collect();
    match composition {
        serde_json::Value::Object(members) => found.extend(members.values().flat_map(filled)),
        serde_json::Value::Array(items) => found.extend(items.iter().flat_map(filled)),
        _ => {}
    }
    found
}

/// Returns the value the audit of `composition` says `name` was filled with.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn filled_with(composition: &serde_json::Value, name: &str) -> serde_json::Value {
    composition["feeder_audit"]["feeder_system_audit"]["other_details"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["name"]["value"] == name)
        .map_or_default(|item| item["value"]["value"].clone())
}

/// Returns `group` without the member `name` of its resource.
fn without(mut group: Group, name: &str) -> Result<Group, Box<dyn Error>> {
    group
        .resource
        .as_object_mut()
        .ok_or("an object")?
        .remove(name);
    Ok(group)
}

#[tokio::test]
async fn an_order_without_its_date_reads_back_without_one() -> Result<(), Box<dyn Error>> {
    let group = without(group_service_request(), "authoredOn")?;
    let composition = composition_of(&annex_x().await?, &group);
    assert!(filled(&composition).contains(&"/context/start_time"));
    assert_eq!(
        composition["context"]["start_time"]["value"],
        filled_with(&composition, "/context/start_time"),
        "the audit holds the time that was filled in"
    );
    let read = serve(&group).await?;
    assert!(read.get("authoredOn").is_none(), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_stay_with_an_end_and_no_start_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    let mut group = group_encounter();
    group.resource["period"]
        .as_object_mut()
        .ok_or("the period")?
        .remove("start");
    let told = told(&group).await?;
    ensure(
        told.iter().any(|issue| {
            issue["severity"] == "error" && issue.to_string().contains("Encounter.period.start")
        }),
        || format!("the refusal names the element: {told:?}"),
    )
}

#[tokio::test]
async fn a_refusal_for_a_missing_date_says_how_to_say_why_it_is_missing()
-> Result<(), Box<dyn Error>> {
    // A report without its time takes that of its results (#3402); a procedure has none to take
    // (`Procedure-uv-ips` 2.0.1, `performed[x]` 1..1).
    let told = told(&without(group_procedure(), "performedDateTime")?).await?;
    ensure(
        told.iter().any(|issue| {
            issue["severity"] == "error"
                && issue
                    .to_string()
                    .contains("http://hl7.org/fhir/StructureDefinition/data-absent-reason")
        }),
        || format!("the refusal names the extension: {told:?}"),
    )
}

#[tokio::test]
async fn a_stay_without_a_period_reads_back_without_a_start() -> Result<(), Box<dyn Error>> {
    let read = serve(&without(group_encounter(), "period")?).await?;
    assert!(read["period"].get("start").is_none(), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_later_version_with_a_stated_start_names_none_as_filled() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group_encounter());
    assert!(!filled(&composition).contains(&"/context/start_time"));
    let read = serve(&group_encounter()).await?;
    assert!(read["period"].get("start").is_some(), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_procedure_without_its_time_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    let group = without(group_procedure(), "performedDateTime")?;
    let told = told(&group).await?;
    ensure(
        told.iter().any(|issue| {
            issue["severity"] == "error" && issue.to_string().contains("Procedure.performed[x]")
        }),
        || format!("the refusal names the element: {told:?}"),
    )
}

#[tokio::test]
async fn a_report_with_no_time_anywhere_names_its_times_as_filled() -> Result<(), Box<dyn Error>> {
    let mut group = without(diagnostic_report(), "effectiveDateTime")?;
    for resource in group.resource["contained"]
        .as_array_mut()
        .ok_or("the contained")?
    {
        if let Some(members) = resource.as_object_mut() {
            members.remove("effectiveDateTime");
        }
    }
    let composition = composition_of(&annex_x().await?, &group);
    let filled = filled(&composition);
    for attribute in ["/origin", "/time"] {
        assert!(
            filled.iter().any(|path| path.ends_with(attribute)),
            "{attribute} is filled: {filled:?}"
        );
    }
    let read = serve(&group).await?;
    assert!(!read.to_string().contains("effectiveDateTime"), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_time_says_that_it_is_unknown() -> Result<(), Box<dyn Error>> {
    let mut group = group_laboratory_observation();
    let sent = group.resource.as_object_mut().ok_or("an object")?;
    sent.remove("effectiveDateTime");
    for resource in sent["contained"].as_array_mut().ok_or("the contained")? {
        if let Some(members) = resource.as_object_mut() {
            members.remove("effectiveDateTime");
        }
    }
    let read = serve(&group).await?;
    assert!(read.get("effectiveDateTime").is_none(), "{read}");
    assert_eq!(
        "unknown", read["_effectiveDateTime"]["extension"][0]["valueCode"],
        "{read}"
    );
    Ok(())
}

/// Returns a procedure coded `code`, without its time, and with the reason why,
/// unless `timed`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn procedure(code: &str, timed: bool) -> Result<Group, Box<dyn Error>> {
    let mut group = group_procedure();
    group.resource["code"]["coding"][0]["code"] = code.into();
    if !timed {
        group = without(group, "performedDateTime")?;
        group.resource["_performedDateTime"] = serde_json::json!({"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]});
    }
    Ok(group)
}

/// The SNOMED CT codes of the two procedures of one record.
const PROCEDURES: [&str; 2] = ["80146002", "38102005"];

/// Returns a harness whose CDR holds one record with both procedures, each with
/// a time where `timed` says so, and what a search answers for them.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn both(timed: [bool; 2]) -> Result<(Harness, Vec<serde_json::Value>), Box<dyn Error>> {
    let harness = annex_x().await?;
    let first = procedure(PROCEDURES[0], timed[0])?;
    let mut composition = composition_of(&harness, &first);
    let second = composition_of(&harness, &procedure(PROCEDURES[1], timed[1])?);
    composition["content"][0]["items"]
        .as_array_mut()
        .ok_or("the section holds its entries")?
        .push(second["content"][0]["items"][0].clone());
    mount_rows(&harness.cdr, &[entry_row(&composition, first.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Procedure?patient=Patient/p-1").await?;
    ensure(status == StatusCode::OK, || format!("{status}: {body}"))?;
    let found = matches(&body)
        .into_iter()
        .map(|entry| entry["resource"].clone())
        .collect();
    Ok((harness, found))
}

/// Returns the one of `resources` coded `code`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn coded<'a>(
    resources: &'a [serde_json::Value],
    code: &str,
) -> Result<&'a serde_json::Value, Box<dyn Error>> {
    resources
        .iter()
        .find(|resource| resource["code"]["coding"][0]["code"] == code)
        .ok_or_else(|| format!("no {code} in {resources:?}").into())
}

#[tokio::test]
async fn of_two_procedures_only_the_one_without_a_time_reads_back_without_one()
-> Result<(), Box<dyn Error>> {
    for timed in [[true, false], [false, true]] {
        let (harness, found) = both(timed).await?;
        for (code, timed) in PROCEDURES.into_iter().zip(timed) {
            let resource = coded(&found, code)?;
            assert_eq!(
                timed,
                resource.get("performedDateTime").is_some(),
                "{resource}"
            );
            let id = resource["id"].as_str().ok_or("an id")?;
            let (status, read) = get(&harness, &format!("Procedure/{id}")).await?;
            assert_eq!(StatusCode::OK, status, "{read}");
            assert_eq!(timed, read.get("performedDateTime").is_some(), "{read}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_update_that_leaves_the_time_of_one_procedure_out_names_it_as_filled()
-> Result<(), Box<dyn Error>> {
    for (place, code) in PROCEDURES.into_iter().enumerate() {
        let (harness, found) = both([true, true]).await?;
        let id = coded(&found, code)?["id"].as_str().ok_or("an id")?;
        wiremock::Mock::given(wiremock::matchers::method("PUT"))
            .and(wiremock::matchers::path(format!(
                "/ehr/{EHR_ID}/composition/{CONTAINER}"
            )))
            .respond_with(EchoUpdate)
            .mount(&harness.cdr)
            .await;
        let group = procedure(code, false)?;
        let mut sent = group.resource;
        sent["meta"] = serde_json::json!({ "profile": [group.profile] });
        let request = Request::put(format!("/fhir/Procedure/{id}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header(header::IF_MATCH, "W/\"1\"")
            .body(Body::from(named(sent, id).to_string()))?;
        let (status, body) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::OK, status, "{code}: {body}");
        assert!(body.get("performedDateTime").is_none(), "{body}");
        let stored = updated(&harness).await?;
        let items = stored["content"][0]["items"]
            .as_array()
            .ok_or("the section holds its entries")?;
        assert_eq!(2, items.len(), "{stored}");
        for (at, item) in items.iter().enumerate() {
            let expected: &[&str] = if at == place { &["/time"] } else { &[] };
            assert_eq!(expected, filled(item), "{item}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_update_that_states_the_filled_time_itself_makes_it_a_stated_one()
-> Result<(), Box<dyn Error>> {
    let time = "/content/0/items/0/time";
    let harness = annex_x().await?;
    let stood = composition_of(&harness, &procedure(PROCEDURES[0], false)?);
    let filled = stood.pointer(time).ok_or("the time")?["value"].clone();
    assert_eq!(filled, stood["context"]["start_time"]["value"]);
    assert_eq!(None, Stated::of(&stood).value().pointer(time));
    let group = procedure(PROCEDURES[0], true)?;
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, "Procedure?patient=Patient/p-1").await?;
    ensure(status == StatusCode::OK, || format!("{status}: {body}"))?;
    let found = matches(&body);
    let id = found.first().ok_or("the procedure")?["resource"]["id"]
        .as_str()
        .ok_or("an id")?;
    let mut sent = group.resource;
    sent["meta"] = serde_json::json!({ "profile": [group.profile] });
    sent["performedDateTime"] = filled.clone();
    let request = Request::put(format!("/fhir/Procedure/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header(header::IF_MATCH, "W/\"1\"")
        .body(Body::from(named(sent, id).to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(filled, body["performedDateTime"], "{body}");
    let stored = updated(&harness).await?;
    let stated = Stated::of(&stored);
    let held = stated.value().pointer(time).ok_or("a stated time")?;
    assert_eq!(filled, held["value"], "{stored}");
    assert_eq!(None, stated.start(), "nobody stated the start: {stored}");
    Ok(())
}
