// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The body site a `CLUSTER.anatomical_location.v1` records in parts, told as
//! one concept that keeps its side (#3226).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::{Datum, MappingFunctions, Ports};
use serde_json::{Value, json};

/// The function.
const BODY_SITE: &str = "anatomicalLocationToBodySite";

/// A plain text.
fn text(value: &str) -> Datum {
    Datum::new("DV_TEXT", json!({ "_type": "DV_TEXT", "value": value }))
}

/// A coded text.
fn coded(system: &str, code: &str, value: &str) -> Datum {
    Datum::new(
        "DV_CODED_TEXT",
        json!({
            "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": system },
                "code_string": code
            }
        }),
    )
}

/// The concept told of `ports`.
fn told(ports: &Ports) -> Result<Value, Box<dyn Error>> {
    let concept = Library.to_fhir(BODY_SITE, ports)?.ok_or("a concept")?;
    Ok(serde_json::to_value(concept)?)
}

#[test]
fn each_side_is_told_beside_the_site() -> Result<(), Box<dyn Error>> {
    for (code, side) in [
        ("at0003", "Left"),
        ("at0004", "Right"),
        ("at0083", "Right and left"),
    ] {
        let ports = Ports::new()
            .with(
                "items[at0001]",
                coded("http://snomed.info/sct", "8205005", "Wrist"),
            )
            .with("items[at0002]", coded("local", code, side));
        let concept = told(&ports)?;
        assert_eq!(format!("Wrist, {side}"), concept["text"], "{concept}");
        assert_eq!("8205005", concept["coding"][0]["code"], "{concept}");
        assert!(concept["coding"][1].is_null(), "the site's own code alone");
    }
    Ok(())
}

#[test]
fn every_part_is_told_the_side_first() -> Result<(), Box<dyn Error>> {
    let ports = Ports::new()
        .with("items[at0001]", text("Forearm"))
        .with("items[at0002]", coded("local", "at0004", "Right"))
        .with_each("items[at0065]", vec![text("Radius")])
        .with_each(
            "items[at0064]",
            vec![coded("local", "at0074", "Distal"), text("Dorsal")],
        )
        .with("items[at0023]", text("two fingers above the joint"));
    assert_eq!(
        "Forearm, Right, Radius, Distal, Dorsal, two fingers above the joint",
        told(&ports)?["text"]
    );
    Ok(())
}

#[test]
fn a_side_without_a_site_is_told_and_nothing_gives_nothing() -> Result<(), Box<dyn Error>> {
    let ports = Ports::new().with("items[at0002]", coded("local", "at0003", "Left"));
    assert_eq!("Left", told(&ports)?["text"]);
    let empty = Library.to_fhir(BODY_SITE, &Ports::new());
    assert!(matches!(empty, Ok(None)), "{empty:?}");
    Ok(())
}
