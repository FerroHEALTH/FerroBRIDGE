// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The decimal places of a received measurement: the archetypes ask three of a volume in
//! litres and none of a heart rate, and a sender writes the ones it has.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use serde_json::Value;

use super::blown::{fev1, spirometry_of};
use super::judged::{committed, electrocardiogram_of, quantity};
use super::measured::result;
use super::taken::named;
use super::{ECG_CONTEXT, SPIROMETRY_CONTEXT, document_of, mapping, receive_settings};

/// A number no other member of a fixture has, in whose place a decimal is written.
const PLACEHOLDER: i64 = 987_654;

/// Returns each quantity of `held` in `units`.
fn quantities<'a>(held: &'a Value, units: &str) -> Vec<&'a Value> {
    match held {
        Value::Object(members) if members.get("units").is_some_and(|unit| unit == units) => {
            vec![held]
        }
        Value::Object(members) => members
            .values()
            .flat_map(|member| quantities(member, units))
            .collect(),
        Value::Array(items) => items
            .iter()
            .flat_map(|item| quantities(item, units))
            .collect(),
        _ => Vec::new(),
    }
}

// NOTE: openEHR RM Release 1.1.0, data types, DV_QUANTITY: `precision` is 0..1, "the number of decimal
// places". Where the archetype does not admit the ones that were sent, the record holds the number alone.
#[test]
fn a_measurement_is_stored_with_the_places_it_was_sent_with() -> Result<(), Box<dyn Error>> {
    let volume = spirometry_of(&[fev1()], None)?;
    let rate = electrocardiogram_of(&[quantity("at0013", "Ventricular heart rate", "72", "/min")]);
    for (context, held, name, units, sent, places) in [
        (SPIROMETRY_CONTEXT, &volume, "FEV1", "L", "2.7", None),
        (SPIROMETRY_CONTEXT, &volume, "FEV1", "L", "2.70", None),
        (SPIROMETRY_CONTEXT, &volume, "FEV1", "L", "2.7134", None),
        (SPIROMETRY_CONTEXT, &volume, "FEV1", "L", "2.713", Some(3)),
        (
            ECG_CONTEXT,
            &rate,
            "Ventricular heart rate",
            "/min",
            "72.5",
            None,
        ),
        (
            ECG_CONTEXT,
            &rate,
            "Ventricular heart rate",
            "/min",
            "73",
            Some(0),
        ),
    ] {
        let mut bundle = document_of(
            context,
            held,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e240",
        )?;
        named(&mut bundle, name)?["valueQuantity"]["value"] = Value::from(PLACEHOLDER);
        let written = bundle.to_string().replace(&PLACEHOLDER.to_string(), sent);
        let document = ReceivedDocument::read(&written)?;
        let kept = mapping(context)?.to_openehr(&document, &receive_settings())?;
        // Nobody concluded either report, and the record has no place for its status `unknown`.
        let mut expected = vec![
            "DiagnosticReport.code",
            "DiagnosticReport.status",
            "Observation.category[0]",
            "Observation.status",
        ];
        if context == ECG_CONTEXT {
            expected.insert(3, "Observation.code");
        }
        assert_eq!(super::left(&kept)?, expected, "{sent}");

        let magnitude = sent.parse::<f64>()?;
        let canonical: Value = serde_json::from_str(kept.composition())?;
        let stored = quantities(&canonical["content"], units);
        let stored = stored
            .iter()
            .find(|one| one["magnitude"].as_f64() == Some(magnitude))
            .ok_or_else(|| format!("{sent} {units} is stored: {canonical}"))?;
        assert_eq!(
            stored.get("precision").and_then(Value::as_i64),
            places,
            "{sent}: {stored}"
        );
        let again = document_of(
            context,
            &committed(kept.composition())?,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e241",
        )?;
        let measured = result(&again, name)?;
        assert_eq!(
            measured["valueQuantity"]["value"].as_f64(),
            Some(magnitude),
            "{sent}: {measured}"
        );
    }
    Ok(())
}
