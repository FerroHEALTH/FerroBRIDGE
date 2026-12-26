// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A resource sent without its date: the record fills the time openEHR
//! requires and names it as filled, and no answer states it (#3346).

use std::error::Error;

use super::Group;
use super::annex_x;
use super::composition_of;
use super::ensure;
use super::groups::diagnostic_report;
use super::groups::group_encounter;
use super::groups::group_procedure;
use super::groups::group_service_request;
use super::serve;
use super::told::told;

/// Returns the paths `composition` names as filled.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn filled(composition: &serde_json::Value) -> Vec<&str> {
    composition["feeder_audit"]["feeder_system_item_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "defaulted")
        .filter_map(|item| item["id"].as_str())
        .collect()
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
        composition["feeder_audit"]["feeder_system_audit"]["time"]["value"],
        "the audit holds the time that was filled in"
    );
    let read = serve(&group).await?;
    assert!(read.get("authoredOn").is_none(), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_stay_without_a_start_reads_back_without_one() -> Result<(), Box<dyn Error>> {
    let mut group = group_encounter();
    group.resource["period"]
        .as_object_mut()
        .ok_or("the period")?
        .remove("start");
    let read = serve(&group).await?;
    assert!(read["period"].get("start").is_none(), "{read}");
    assert!(read["period"].get("end").is_some(), "{read}");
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
