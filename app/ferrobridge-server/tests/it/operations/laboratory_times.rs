// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of the results of a report that states none (#3402) or another one
//! (#3694): no result is given the time of another, for the report alone and for a
//! document that holds it, with the sets `laboratory` and `annex-x`.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhirconnect::engine::outcome::Loss;
use serde_json::Value;

use super::laboratory::{Mapped, each_way, events_of, example};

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
    let report = report_of(&mut bundle)?;
    at(report, None)?;
    let results = named(&report["result"]);
    Ok((bundle, results))
}

/// The report of `bundle`.
fn report_of(bundle: &mut Value) -> Result<&mut Value, Box<dyn Error>> {
    Ok(bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "DiagnosticReport")
        .ok_or("the report")?)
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

/// The example `name` with a report at [`ANOTHER`] time, and its results.
fn at_another_time(name: &str) -> Result<(Value, Vec<Value>), Box<dyn Error>> {
    let (mut bundle, results) = untimed(name)?;
    at(report_of(&mut bundle)?, Some(ANOTHER))?;
    Ok((bundle, results))
}

/// The element of each time `mapped` tells as not stored.
fn times_told(mapped: &Mapped) -> Vec<&str> {
    mapped
        .warnings
        .iter()
        .filter(|warning| matches!(warning.loss(), Loss::NotStored))
        .filter_map(|warning| warning.location().fhir())
        .filter(|path| path.ends_with(".effective"))
        .collect()
}

/// The time of each event of `mapped` that holds results.
fn times_of(mapped: &Mapped) -> Vec<&str> {
    mapped
        .composition
        .pointer("/content/0/data/events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|event| event.to_string().contains("laboratory_test_analyte"))
        .filter_map(|event| event.pointer("/time/value")?.as_str())
        .collect()
}

#[test]
fn a_report_of_another_time_is_stored_at_the_time_of_its_results() -> Result<(), Box<dyn Error>> {
    let (bundle, _) = at_another_time("Bundle-SimpleChemistryResultReport.json")?;
    for (lane, mapped) in each_way(&bundle)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        assert_eq!(
            vec!["2023-03-27T11:24:26+01:00"],
            times_of(&mapped),
            "{lane}"
        );
        assert_eq!(
            vec!["DiagnosticReport.effective"],
            times_told(&mapped),
            "{lane}"
        );
    }
    Ok(())
}

#[test]
fn a_result_of_another_time_than_the_others_is_refused_beside_the_time_of_the_report()
-> Result<(), Box<dyn Error>> {
    let (mut bundle, results) = at_another_time("Bundle-SimpleChemistryResultReport.json")?;
    let second = results.get(1).ok_or("two results")?;
    at(
        held(&mut bundle, second)?,
        Some("2023-03-28T07:00:00+01:00"),
    )?;
    refused(
        &bundle,
        &["DiagnosticReport.result[1] names a result at another time"],
    )
}

#[test]
fn a_panel_without_a_value_has_the_time_of_its_results() -> Result<(), Box<dyn Error>> {
    let (mut bundle, results) = at_another_time("Bundle-BundleHepatitisPanel.json")?;
    for (stated, told) in [
        (Some(ANOTHER), vec!["Observation.effective"]),
        (None, vec![]),
    ] {
        at(
            held(&mut bundle, results.first().ok_or("the panel")?)?,
            stated,
        )?;
        for (lane, mapped) in each_way(&bundle)? {
            let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
            assert_eq!(
                vec!["2022-10-25T13:35:00+01:00"],
                times_of(&mapped),
                "{lane}"
            );
            assert_eq!(told, times_told(&mapped), "{lane}");
        }
    }
    Ok(())
}

#[test]
fn a_member_of_a_panel_of_another_time_is_refused_when_the_report_states_one()
-> Result<(), Box<dyn Error>> {
    const PANEL: &str = "Bundle-BundleHepatitisPanel.json";
    let (mut bundle, results) = at_another_time(PANEL)?;
    let panel = results.first().ok_or("the panel")?;
    let members = named(&held(&mut bundle, panel)?["hasMember"]);
    let member = members.get(2).ok_or("a member")?;
    at(held(&mut bundle, member)?, Some(ANOTHER))?;
    let name = member.as_str().ok_or("a reference")?.to_owned();
    refused(&bundle, &[&name, "names a result at another time"])?;
    // An organism has a value and a time of its own, so its antibiotics are of that one.
    let (mut bundle, _) = at_another_time(PANEL)?;
    let organism = held(&mut bundle, panel)?;
    organism["valueString"] = "Synthetic organism".into();
    at(organism, Some(ANOTHER))?;
    refused(&bundle, &["names a result at another time"])
}

/// A collection of a day, such as urine: the report states a moment, and the event of
/// these sets holds one time.
#[test]
fn a_result_of_a_period_is_told_when_it_has_the_time_of_its_report() -> Result<(), Box<dyn Error>> {
    let (mut bundle, results) = at_another_time("Bundle-SimpleChemistryResultReport.json")?;
    for result in &results {
        let result = held(&mut bundle, result)?;
        at(result, None)?;
        result["effectivePeriod"] = serde_json::json!({
            "start": "2023-03-26T08:00:00+01:00", "end": "2023-03-27T08:00:00+01:00"});
    }
    for (lane, mapped) in each_way(&bundle)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        assert_eq!(
            vec!["Observation.effective"; 2],
            times_told(&mapped),
            "{lane}"
        );
    }
    Ok(())
}

/// One moment written with two offsets, as two devices of one laboratory can.
#[test]
fn one_moment_with_two_offsets_is_one_time() -> Result<(), Box<dyn Error>> {
    const IN_UTC: &str = "2023-03-27T10:24:26Z";
    for stated in [None, Some(ANOTHER), Some(IN_UTC)] {
        for place in 0..2 {
            let (mut bundle, results) = untimed("Bundle-SimpleChemistryResultReport.json")?;
            at(report_of(&mut bundle)?, stated)?;
            let result = results.get(place).ok_or("two results")?;
            at(held(&mut bundle, result)?, Some(IN_UTC))?;
            for (lane, mapped) in each_way(&bundle)? {
                let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
                let times: Vec<jiff::Timestamp> = (times_of(&mapped).into_iter())
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
                assert_eq!(
                    vec![IN_UTC.parse::<jiff::Timestamp>()?],
                    times,
                    "{lane}: {stated:?}"
                );
                let told: &[&str] = if stated == Some(ANOTHER) {
                    &["DiagnosticReport.effective"]
                } else {
                    &[]
                };
                assert_eq!(told, times_told(&mapped), "{lane}: {stated:?}");
            }
        }
    }
    Ok(())
}
