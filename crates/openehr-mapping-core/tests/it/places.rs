// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A number with other decimal places than the template admits.
//!
//! The fixture is the testkit's minimal operational template with its one
//! element's `DV_TEXT` value turned into a `DV_QUANTITY` of two synthetic units,
//! each with its own `precision` (the openEHR OPT 1.4 XML schema,
//! `C_QUANTITY_ITEM`). `DV_QUANTITY.precision` is 0..1 (openEHR RM Release 1.1.0,
//! data types), so a number may be stored without it.

#![expect(
    clippy::disallowed_types,
    reason = "the test's values are canonical JSON"
)]

use std::error::Error;

use ferrobridge_testkit::fixtures::MINIMAL_EVALUATION_OPT;
use openehr_mapping_core::composition::NodeValue;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use serde_json::Value;
use serde_json::json;

/// The value constraint of the fixture's one element, as it spells it.
const TEXT_VALUE: &str = "<children xsi:type=\"C_COMPLEX_OBJECT\">
                    <rm_type_name>DV_TEXT</rm_type_name>";

/// The instant a build is stamped with, so nothing reads a clock.
const NOW: &str = "2026-12-01T09:00:00Z";

/// Returns one `C_DV_QUANTITY` list entry of `units` with exactly `places`
/// decimal places.
fn entry(units: &str, places: u8) -> String {
    format!(
        "<list><precision><lower_included>true</lower_included>\
         <upper_included>true</upper_included><lower_unbounded>false</lower_unbounded>\
         <upper_unbounded>false</upper_unbounded><lower>{places}</lower><upper>{places}</upper>\
         </precision><units>{units}</units></list>"
    )
}

/// Returns one object constraint of the class `of`, a `kind` that holds `inner`.
fn child(kind: &str, of: &str, inner: &str) -> String {
    format!(
        "<children xsi:type=\"{kind}\"><rm_type_name>{of}</rm_type_name>\
         <occurrences><lower_included>true</lower_included><upper_included>true</upper_included>\
         <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
         <lower>1</lower><upper>1</upper></occurrences><node_id></node_id>{inner}</children>"
    )
}

/// Returns the constraint of a quantity in the units `entries` list.
fn quantity(entries: &str) -> String {
    child("C_DV_QUANTITY", "DV_QUANTITY", entries)
}

/// Returns the index of the fixture whose element holds the value `constraint`.
fn index_of(constraint: &str) -> Result<WebTemplateIndex, Box<dyn Error>> {
    let (head, rest) = MINIMAL_EVALUATION_OPT
        .split_once(TEXT_VALUE)
        .ok_or("the fixture no longer spells its text value as expected")?;
    let (_, tail) = rest
        .split_once("</children>")
        .ok_or("the text value closes")?;
    let source = TemplateSource::opt14(&format!("{head}{constraint}{tail}"))?;
    Ok(WebTemplateIndex::build(&source)?)
}

/// Returns what the composition of `index` holds of `sent`, a value of the `class`.
fn stored(index: &WebTemplateIndex, class: &str, sent: Value) -> Result<Value, Box<dyn Error>> {
    let node = index
        .nodes()
        .find(|node| node.rm_type() == class)
        .ok_or("the template holds the node")?;
    let values = [
        NodeValue::context("language", "en".into()),
        NodeValue::context("territory", "NL".into()),
        NodeValue::context("composer_name", "FerroBRIDGE".into()),
        NodeValue::new(node, sent).with_datum("raw"),
    ];
    let built = index.build_composition(&values, NOW)?;
    Ok(index
        .read(&built, node, &[])?
        .ok_or("the value is stored")?)
}

/// A quantity of `magnitude` in `units`, sent with `places` decimal places.
fn sent(magnitude: f64, units: &str, places: Option<i32>) -> Value {
    places.map_or_else(
        || json!({"_type": "DV_QUANTITY", "magnitude": magnitude, "units": units}),
        |places| {
            json!({
                "_type": "DV_QUANTITY", "magnitude": magnitude, "units": units, "precision": places
            })
        },
    )
}

#[test]
fn a_number_of_other_places_is_stored_as_sent_without_a_precision() -> Result<(), Box<dyn Error>> {
    let index = index_of(&quantity(&format!("{}{}", entry("L", 3), entry("mL", 1))))?;
    for (magnitude, units, places, held) in [
        (2.1, "L", Some(1), None),
        (2.1234, "L", Some(4), None),
        (2.0, "L", Some(0), None),
        (2.123, "L", Some(3), Some(3)),
        (2.1, "mL", Some(1), Some(1)),
        (2.123, "mL", Some(3), None),
        (2.1, "L", None, None),
    ] {
        let found = stored(&index, "DV_QUANTITY", sent(magnitude, units, places))?;
        let why = format!("{magnitude} {units} of {places:?} places: {found}");
        assert_eq!(found["magnitude"].as_f64(), Some(magnitude), "{why}");
        assert_eq!(found["units"], units, "{why}");
        assert_eq!(
            found.get("precision").and_then(Value::as_i64),
            held,
            "{why}"
        );
    }
    Ok(())
}

#[test]
fn a_constraint_of_the_only_unit_is_kept_the_same_way() -> Result<(), Box<dyn Error>> {
    let index = index_of(&quantity(&entry("ms", 0)))?;
    let half = stored(&index, "DV_QUANTITY", sent(72.5, "ms", Some(1)))?;
    assert_eq!(half["magnitude"].as_f64(), Some(72.5), "{half}");
    assert!(half.get("precision").is_none(), "{half}");
    let whole = stored(&index, "DV_QUANTITY", sent(72.0, "ms", Some(0)))?;
    assert_eq!(whole["precision"], 0, "{whole}");
    Ok(())
}

// NOTE: openEHR RM Release 1.1.0, data types, DV_INTERVAL: each bound is a value of its own.
#[test]
fn each_bound_of_an_interval_is_held_to_its_own_constraint() -> Result<(), Box<dyn Error>> {
    let existence = "<existence><lower_included>true</lower_included>\
                     <upper_included>true</upper_included><lower_unbounded>false</lower_unbounded>\
                     <upper_unbounded>false</upper_unbounded><lower>0</lower><upper>1</upper>\
                     </existence><match_negated>false</match_negated>";
    let bound = |side: &str, places: u8| {
        format!(
            "<attributes xsi:type=\"C_SINGLE_ATTRIBUTE\"><rm_attribute_name>{side}\
                 </rm_attribute_name>{existence}{}</attributes>",
            quantity(&entry("L", places))
        )
    };
    let bounds = [bound("lower", 0), bound("upper", 1)].concat();
    let class = "DV_INTERVAL<DV_QUANTITY>";
    let index = index_of(&child(
        "C_COMPLEX_OBJECT",
        "DV_INTERVAL&lt;DV_QUANTITY&gt;",
        &bounds,
    ))?;
    let held = stored(
        &index,
        class,
        json!({
            "_type": "DV_INTERVAL",
            "lower": sent(2.5, "L", Some(1)),
            "upper": sent(3.5, "L", Some(1)),
            "lower_unbounded": false,
            "upper_unbounded": false,
            "lower_included": true,
            "upper_included": true
        }),
    )?;
    assert_eq!(held["lower"]["magnitude"].as_f64(), Some(2.5), "{held}");
    assert!(held["lower"].get("precision").is_none(), "{held}");
    assert_eq!(held["upper"]["precision"], 1, "{held}");
    Ok(())
}
