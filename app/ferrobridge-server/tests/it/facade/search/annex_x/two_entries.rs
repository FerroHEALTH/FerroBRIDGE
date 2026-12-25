// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two problems of the patient in one composition under an ADL 2 template: each
//! is a resource of its own on a search, a read and an update (#657).
//!
//! The template names the archetype `problem_diagnosis.v1` and the data
//! `problem_diagnosis.v1.0.0`, so an entry looked up by the template's name is
//! not found and the first one answers for the others.

use std::collections::BTreeMap;
use std::error::Error;

use http::StatusCode;

use super::super::entry_update::EchoUpdate;
use super::super::entry_update::put;
use super::super::entry_update::updated;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_read;
use super::mount_rows;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::call;

/// The two problems, by their SNOMED CT codes.
const PROBLEMS: [&str; 2] = ["38341003", "195967001"];

/// The code an update gives a problem.
const REVISED: &str = "44054006";

/// Returns the Condition of the set with the code `code`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn problem(code: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let group = group_named("EHDSCondition")?;
    let mut resource = group.resource;
    resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    resource["code"]["coding"][0]["code"] = code.into();
    Ok(resource)
}

/// Returns a harness whose CDR holds one composition with both problems, and
/// the id each has by its code, as a search gives them.
async fn both() -> Result<(Harness, BTreeMap<String, String>), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut group = group_named("EHDSCondition")?;
    group.resource = problem(PROBLEMS[1])?;
    let second = composition_of(&harness, &group)["content"][0]["items"][0].clone();
    group.resource = problem(PROBLEMS[0])?;
    let mut composition = composition_of(&harness, &group);
    composition["content"][0]["items"]
        .as_array_mut()
        .ok_or("the problem list holds its entries")?
        .push(second);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Condition?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let mut ids = BTreeMap::new();
    for entry in matches(&body) {
        let resource = &entry["resource"];
        let text = |found: &str| Some(found.to_owned());
        let code = resource["code"]["coding"][0]["code"]
            .as_str()
            .and_then(text);
        let id = resource["id"].as_str().and_then(text);
        ids.insert(code.ok_or("a code")?, id.ok_or("an id")?);
    }
    Ok((harness, ids))
}

#[tokio::test]
async fn each_of_two_problems_answers_a_search_and_a_read_with_its_own_code()
-> Result<(), Box<dyn Error>> {
    let (harness, ids) = both().await?;
    assert_eq!(2, ids.len(), "the search gives each problem once: {ids:?}");
    for code in PROBLEMS {
        let id = ids.get(code).ok_or(format!("{code} is given: {ids:?}"))?;
        let (status, read) = get(&harness, &format!("Condition/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(code, read["code"]["coding"][0]["code"], "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn an_update_of_either_problem_replaces_that_one_alone() -> Result<(), Box<dyn Error>> {
    for (place, code) in PROBLEMS.into_iter().enumerate() {
        let (harness, ids) = both().await?;
        let id = ids.get(code).ok_or(format!("{code} is given: {ids:?}"))?;
        wiremock::Mock::given(wiremock::matchers::method("PUT"))
            .and(wiremock::matchers::path(format!(
                "/ehr/{EHR_ID}/composition/{CONTAINER}"
            )))
            .respond_with(EchoUpdate)
            .mount(&harness.cdr)
            .await;
        let (status, body) =
            call(harness.app(), put(id, &problem(REVISED)?, Some("W/\"1\""))?).await?;
        assert_eq!(StatusCode::OK, status, "{code}: {body}");
        let sent = updated(&harness).await?;
        let mut expected = PROBLEMS;
        expected[place] = REVISED;
        let items = sent["content"][0]["items"]
            .as_array()
            .ok_or("the problem list holds its entries")?;
        assert_eq!(expected.len(), items.len(), "{sent}");
        for (item, code) in items.iter().zip(expected) {
            assert!(item.to_string().contains(code), "{code} in {item}");
        }
    }
    Ok(())
}
