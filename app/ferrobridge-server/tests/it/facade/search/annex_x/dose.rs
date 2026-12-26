// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A dose given, one begun and stopped, and one never given.
//!
//! `ACTION.medication.v1` has a careflow step for each, and a reader has to
//! tell them apart: what a patient got in part is in the body.

use std::error::Error;

use http::StatusCode;

use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::groups::doses;
use super::groups::vaccinated_abroad;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::node_of;
use super::serve;
use super::told::told;

#[tokio::test]
async fn each_dose_is_stored_at_its_own_step() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for (group, step, name) in doses() {
        let composition = composition_of(&harness, &group);
        let action = node_of(&composition, group.archetype).ok_or("the action")?;
        let careflow = &action["ism_transition"]["careflow_step"];
        assert_eq!(
            Some(step),
            careflow["defining_code"]["code_string"].as_str(),
            "{}",
            group.name
        );
        assert_eq!(Some(name), careflow["value"].as_str(), "{}", group.name);
    }
    Ok(())
}

#[tokio::test]
async fn each_dose_is_read_back_as_it_was_sent() -> Result<(), Box<dyn Error>> {
    for (group, _, _) in doses() {
        let read = serve(&group).await?;
        for member in [
            "status",
            "statusReason",
            "isSubpotent",
            "subpotentReason",
            "lotNumber",
            "protocolApplied",
            "location",
        ] {
            assert_eq!(
                group.resource.get(member),
                read.get(member),
                "{}: {member}",
                group.name
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_vaccination_given_abroad_is_read_back_with_its_place() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = vaccinated_abroad();
    let composition = composition_of(&harness, &group);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let search = group.searches.first().ok_or("a search")?;
    let (status, body) = get(&harness, &format!("Immunization?{search}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    assert_eq!(1, found.len(), "{body}");
    let place = found[0]["resource"]["location"]["reference"]
        .as_str()
        .ok_or_else(|| format!("a place: {body}"))?;
    let (status, place) = get(&harness, place).await?;
    assert_eq!(StatusCode::OK, status, "{place}");
    assert_eq!("Synthetic clinic abroad", place["name"], "{place}");
    assert_eq!("MA", place["address"]["country"], "{place}");
    Ok(())
}

/// The record has one sequence number for a dose, so a dose that counts in two series is refused
/// and never stored with one of the two.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_dose_of_two_series_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for (applied, refused) in [(vec![2], false), (vec![2, 3], true)] {
        let mut group = vaccinated_abroad();
        let series: Vec<serde_json::Value> = applied
            .iter()
            .map(|number| serde_json::json!({ "doseNumberPositiveInt": number }))
            .collect();
        group.resource["protocolApplied"] = series.into();
        let told = told(&group).await?;
        let errors: Vec<String> = told
            .iter()
            .filter(|issue| issue["severity"] == "error")
            .map(ToString::to_string)
            .collect();
        assert_eq!(refused, !errors.is_empty(), "{applied:?}: {told:?}");
        assert!(
            errors
                .iter()
                .all(|error| error.contains("Immunization.protocolApplied[")),
            "{applied:?}: {errors:?}"
        );
    }
    Ok(())
}
