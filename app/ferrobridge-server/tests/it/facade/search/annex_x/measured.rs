// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report that states no time, whose results state one or none: a
//! result is never given the time of the one beside it (#3336).

use std::error::Error;

use super::Group;
use super::annex_x;
use super::composition_of;
use super::groups::diagnostic_report;
use super::told::told;

/// When the results that state a time were measured.
const MEASURED: &str = "2026-03-02T07:00:00+01:00";

/// Returns a report that states no time, with one result for each of `times`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn report(times: &[Option<&str>]) -> Result<Group, Box<dyn Error>> {
    let mut group = diagnostic_report();
    let resource = group.resource.as_object_mut().ok_or("an object")?;
    resource.remove("effectiveDateTime");
    let contained = resource["contained"]
        .as_array_mut()
        .ok_or("the contained")?;
    let mut result = contained.pop().ok_or("the result")?;
    let mut references = Vec::new();
    for (place, time) in times.iter().enumerate() {
        let id = format!("result-{place}");
        result["id"] = id.clone().into();
        let members = result.as_object_mut().ok_or("an object")?;
        members.remove("effectiveDateTime");
        if let Some(time) = time {
            members.insert("effectiveDateTime".to_owned(), (*time).into());
        }
        contained.push(result.clone());
        references.push(serde_json::json!({ "reference": format!("#{id}") }));
    }
    resource.insert("result".to_owned(), references.into());
    Ok(group)
}

#[tokio::test]
async fn a_result_without_a_time_is_never_given_that_of_the_result_beside_it()
-> Result<(), Box<dyn Error>> {
    for (times, untimed) in [
        ([Some(MEASURED), None], "DiagnosticReport.result[1]"),
        ([None, Some(MEASURED)], "DiagnosticReport.result[0]"),
    ] {
        let told = told(&report(&times)?).await?;
        assert!(
            told.iter()
                .any(|issue| issue["severity"] == "error" && issue.to_string().contains(untimed)),
            "the refusal names the result: {told:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn results_that_all_state_one_time_give_it_to_their_report() -> Result<(), Box<dyn Error>> {
    let group = report(&[Some(MEASURED), Some(MEASURED)])?;
    let told = told(&group).await?;
    assert!(
        told.iter().all(|issue| issue["severity"] != "error"),
        "{told:?}"
    );
    let composition = composition_of(&annex_x().await?, &group);
    assert!(composition.to_string().contains(MEASURED), "{composition}");
    Ok(())
}
