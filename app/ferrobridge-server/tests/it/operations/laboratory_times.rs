// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of the results of a report that states none (#3402): no result is
//! given the time of another, for the report alone and for a document that
//! holds it, with the sets `laboratory` and `annex-x`.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;

use super::laboratory::{each_way, events_of, example};

/// Another time than every result of the examples.
const ANOTHER: &str = "2026-03-01T08:00:00+01:00";

/// Returns the resource `bundle` holds under the `fullUrl` `named`.
fn held<'a>(bundle: &'a mut Value, named: &Value) -> Result<&'a mut Value, Box<dyn Error>> {
    let entry = bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|entry| entry["fullUrl"] == *named)
        .ok_or("the entry")?;
    Ok(&mut entry["resource"])
}

/// Gives `result` the time `time`, or none.
fn at(result: &mut Value, time: Option<&str>) -> Result<(), Box<dyn Error>> {
    let members = result.as_object_mut().ok_or("the result")?;
    match time {
        Some(time) => members.insert("effectiveDateTime".to_owned(), time.into()),
        None => members.remove("effectiveDateTime"),
    };
    Ok(())
}

/// The example `name` with a report that states no time, and the references to
/// its results.
fn untimed(name: &str) -> Result<(Value, Vec<Value>), Box<dyn Error>> {
    let mut bundle = example(name)?;
    let report = bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "DiagnosticReport")
        .ok_or("the report")?;
    at(report, None)?;
    let results = named(&report["result"]);
    Ok((bundle, results))
}

/// The literal of each reference in `list`.
fn named(list: &Value) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|one| one["reference"].clone())
        .collect()
}

/// Checks that `bundle` is refused every way, `told` in the refusal.
fn refused(bundle: &Value, told: &[&str]) -> Result<(), Box<dyn Error>> {
    for (lane, mapped) in each_way(bundle)? {
        let error = mapped
            .err()
            .ok_or(format!("{lane}: refused, naming {told:?}"))?;
        let text = ferrohealth_server::run::chain(&error);
        for one in told {
            assert!(text.contains(one), "{lane}: {one} in {text}");
        }
    }
    Ok(())
}

#[test]
fn a_result_without_a_time_is_never_given_the_time_of_another() -> Result<(), Box<dyn Error>> {
    for place in 0..2 {
        let (mut bundle, results) = untimed("Bundle-SimpleChemistryResultReport.json")?;
        let result = results.get(place).ok_or("two results")?;
        at(held(&mut bundle, result)?, None)?;
        refused(
            &bundle,
            &[
                &format!("DiagnosticReport.result[{place}]"),
                "states no time",
            ],
        )?;
    }
    Ok(())
}

#[test]
fn two_results_of_different_times_are_never_given_one() -> Result<(), Box<dyn Error>> {
    for place in 0..2 {
        let (mut bundle, results) = untimed("Bundle-SimpleChemistryResultReport.json")?;
        let result = results.get(place).ok_or("two results")?;
        at(held(&mut bundle, result)?, Some(ANOTHER))?;
        refused(
            &bundle,
            &[
                "DiagnosticReport.result[1] names a result at another time",
                "DiagnosticReport.result[0]",
            ],
        )?;
    }
    Ok(())
}

#[test]
fn a_result_of_a_panel_is_never_given_the_time_of_the_panel() -> Result<(), Box<dyn Error>> {
    const PANEL: &str = "Bundle-BundleHepatitisPanel.json";
    let (mut bundle, results) = untimed(PANEL)?;
    let panel = results.first().ok_or("the panel")?;
    let members = named(&held(&mut bundle, panel)?["hasMember"]);
    for (lane, mapped) in each_way(&bundle)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        assert_eq!(
            vec![0, 5],
            events_of(&mapped.composition)
                .iter()
                .map(|event| event.1)
                .collect::<Vec<_>>(),
            "{lane}: a panel and results of one time are stored"
        );
    }
    for (time, told) in [
        (None, "states no time"),
        (Some(ANOTHER), "names a result at another time"),
    ] {
        let (mut bundle, _) = untimed(PANEL)?;
        at(held(&mut bundle, members.get(2).ok_or("a member")?)?, time)?;
        refused(
            &bundle,
            &["DiagnosticReport.result[0].resolve().hasMember[2]", told],
        )?;
    }
    Ok(())
}
