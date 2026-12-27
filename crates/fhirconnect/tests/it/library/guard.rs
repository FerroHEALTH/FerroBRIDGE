// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The guards, which say whether a row runs over what the record holds.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::library::guard::AGE_IN_ONE_UNIT;
use fhirconnect::engine::library::guard::PERIOD_WITH_ITS_BOUNDS;
use fhirconnect::engine::library::guard::STAGE_IN_CODES;
use fhirconnect::engine::traverse::functions::MappingFunctions as _;
use fhirconnect::engine::traverse::functions::Ports;
use serde_json::json;

use super::holding;

#[test]
fn a_period_states_an_interval_that_includes_the_bounds_it_has() -> Result<(), Box<dyn Error>> {
    let bound = |day: &str| json!({ "_type": "DV_DATE_TIME", "value": day });
    let interval = |with_its_end: bool| {
        json!({
            "_type": "DV_INTERVAL",
            "lower": bound("2019-03-01"), "upper": bound("2019-04-01"),
            "lower_included": true, "upper_included": with_its_end,
            "lower_unbounded": false, "upper_unbounded": false
        })
    };
    let open = json!({
        "_type": "DV_INTERVAL",
        "lower": bound("2019-03-01"),
        "lower_included": true, "upper_included": false,
        "lower_unbounded": false, "upper_unbounded": true
    });
    for (held, runs) in [
        (interval(true), true),
        (interval(false), false),
        (open, true),
    ] {
        let ports = holding("", "DV_INTERVAL<DV_DATE_TIME>", held.clone());
        assert_eq!(
            Some(runs),
            Library.admits(PERIOD_WITH_ITS_BOUNDS, &ports)?,
            "{held}"
        );
    }
    Ok(())
}

#[test]
fn an_age_states_a_duration_of_one_unit() -> Result<(), Box<dyn Error>> {
    for (age, runs) in [
        ("P5Y", true),
        ("P18M", true),
        ("P1Y10D", false),
        ("P0D", false),
    ] {
        let held = json!({ "_type": "DV_DURATION", "value": age });
        let ports = holding("", "DV_DURATION", held);
        assert_eq!(
            Some(runs),
            Library.admits(AGE_IN_ONE_UNIT, &ports)?,
            "{age}"
        );
    }
    Ok(())
}

#[test]
fn a_stage_in_words_or_in_another_terminology_closes_the_row() -> Result<(), Box<dyn Error>> {
    let coded = |terminology: &str| {
        json!({
            "_type": "DV_CODED_TEXT", "value": "Synthetic",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": "at0084"
            }
        })
    };
    let words = json!({ "_type": "DV_TEXT", "value": "Relapsed" });
    for node in ["at0083", "at0089", "at0001"] {
        let port =
            format!("data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[{node}]");
        for (class, held, runs) in [
            ("DV_CODED_TEXT", coded("local"), true),
            ("DV_CODED_TEXT", coded("synthetic"), false),
            ("DV_TEXT", words.clone(), false),
        ] {
            let ports = holding(&port, class, held.clone());
            assert_eq!(
                Some(runs),
                Library.admits(STAGE_IN_CODES, &ports)?,
                "{node}: {held}"
            );
        }
    }
    assert_eq!(Some(true), Library.admits(STAGE_IN_CODES, &Ports::new())?);
    assert_eq!(None, Library.admits("quotedOccurrence", &Ports::new())?);
    Ok(())
}
