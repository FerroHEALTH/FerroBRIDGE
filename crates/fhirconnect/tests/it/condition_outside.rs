// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An `openehrCondition` on a mapping below a repeating event whose target
//! lies outside that event, coming out of openEHR.
//!
//! `basics/Conditions.adoc` (§targetRoot) evaluates the condition at the
//! node its `targetRoot` names, and `basics/Variables.adoc` makes
//! `$archetype` the archetype root, so the target here is the lots of the
//! observation's protocol, which repeat with no event. The synthetic
//! template is `tests/fixtures/opt/observation_protocol.opt`; the mapping is
//! `ferrobridge_condition_outside`, which makes each event its own
//! Observation and maps an event's amount while the protocol names a lot.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::model::semantic::StaticMappingCodes;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::NodeValue;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::AqlPath;

use crate::laws;
use crate::leave_anchor::protocol_template;
use crate::support::compiled_models;

/// The synthetic observation.
const OBSERVATION: &str = "/content[openEHR-EHR-OBSERVATION.ferrobridge_reading.v1]";

/// The context under test.
const CONTEXT: &str = "ferrobridge_condition_outside";

/// The context whose condition asks for one lot of several.
const EVERY: &str = "ferrobridge_condition_every";

/// Builds a composition of `events` events, two at most, each with an amount,
/// and one protocol batch that names `lots`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn reading(
    index: &WebTemplateIndex,
    events: usize,
    lots: &[&str],
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let event = |instance: u32| RmPosition::new(instance).map(|position| vec![position]);
    let mut values = vec![
        NodeValue::new(
            index.node(&AqlPath::new("/composer"))?,
            "FerroBRIDGE".into(),
        )
        .with_datum("name"),
        NodeValue::new(index.node(&AqlPath::new("/language"))?, "en".into()).with_datum("code"),
        NodeValue::new(index.node(&AqlPath::new("/territory"))?, "NL".into()).with_datum("code"),
    ];
    for (place, lot) in (1_u32..).zip(lots) {
        values.push(
            NodeValue::new(
                index.node(&AqlPath::new(format!(
                    "{OBSERVATION}/protocol[at0005]/items[at0009]/items[at0010]/value"
                )))?,
                serde_json::json!({"_type": "DV_TEXT", "value": lot}),
            )
            .with_occurrences(vec![RmPosition::new(1)?, RmPosition::new(place)?])
            .with_datum("raw"),
        );
    }
    for (instance, (time, amount)) in [
        (1, ("2026-09-12T06:00:00+02:00", 12)),
        (2, ("2026-09-12T07:00:00+02:00", 13)),
    ]
    .into_iter()
    .take(events)
    {
        values.push(
            NodeValue::new(
                index.node(&AqlPath::new(format!(
                    "{OBSERVATION}/data[at0001]/events[at0002]/time"
                )))?,
                time.into(),
            )
            .with_occurrences(event(instance)?),
        );
        values.push(
            NodeValue::new(
                index.node(&AqlPath::new(format!(
                    "{OBSERVATION}/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value"
                )))?,
                serde_json::json!({
                    "_type": "DV_QUANTITY",
                    "magnitude": f64::from(amount),
                    "units": "kg",
                    "precision": 0
                }),
            )
            .with_occurrences(event(instance)?)
            .with_datum("raw"),
        );
    }
    Ok(index.build_composition(&values, laws::NOW)?)
}

/// Takes the value of the first lot of `composition` away and says instead that
/// it is not known.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn first_lot_unknown(composition: CanonicalComposition) -> Option<CanonicalComposition> {
    fn first<'v>(
        value: &'v mut serde_json::Value,
        node: &str,
    ) -> Option<&'v mut serde_json::Value> {
        if value.get("archetype_node_id").is_some_and(|id| id == node) {
            return Some(value);
        }
        match value {
            serde_json::Value::Object(members) => {
                members.values_mut().find_map(|held| first(held, node))
            }
            serde_json::Value::Array(items) => items.iter_mut().find_map(|held| first(held, node)),
            _ => None,
        }
    }
    let (template, generation) = (
        composition.template_id().to_owned(),
        composition.generation(),
    );
    let mut value = composition.into_value();
    let lot = first(&mut value, "at0010")?.as_object_mut()?;
    lot.remove("value")?;
    lot.insert(
        String::from("null_flavour"),
        serde_json::json!({"_type": "DV_CODED_TEXT", "value": "unknown", "defining_code": {
            "_type": "CODE_PHRASE", "code_string": "253",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}}),
    );
    Some(CanonicalComposition::new(value, template, generation))
}

/// Returns the amount an Observation carries.
fn amount_of(resource: &Value) -> Option<String> {
    let quantity = resource.get("valueQuantity")?;
    quantity.get("value").map(|value| format!("{value:?}"))
}

#[test]
fn a_condition_outside_a_repeating_anchor_holds_for_every_event() -> Result<(), Box<dyn Error>> {
    // Conditions.adoc §targetRoot: the condition reads the lots of the
    // protocol, which no event repeats, so the second event reads the one
    // batch the composition holds and its amount is mapped too.
    let index = protocol_template()?;
    let program = compiled_models(CONTEXT, &[CONTEXT], &index, &StaticMappingCodes::default())?;
    let built = reading(&index, 2, &["Synthetic lot A"])?;
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &built,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let second = outbound
        .created()
        .first()
        .ok_or("the second event is an Observation of its own")?;
    assert!(
        amount_of(outbound.value()).is_some(),
        "the first event's amount is mapped: {:?}",
        outbound.value()
    );
    assert!(
        amount_of(second).is_some(),
        "the second event's amount is mapped: {second:?}"
    );
    Ok(())
}

#[test]
fn a_condition_asks_every_occurrence_it_points_at() -> Result<(), Box<dyn Error>> {
    // Conditions.adoc §targetRoot: a target that is not the `with` path answers
    // true or false for the mapping, over all the path finds.
    let index = protocol_template()?;
    let program = compiled_models(EVERY, &[EVERY], &index, &StaticMappingCodes::default())?;
    let lots = |lots: &[&str]| reading(&index, 1, lots);
    let second = &["Synthetic lot A", "Synthetic lot B"];
    for (case, built, mapped, unread) in [
        ("the one lot", lots(&["Synthetic lot B"])?, true, 0),
        ("the second lot", lots(second)?, true, 1),
        (
            "the second lot behind one that is not known",
            first_lot_unknown(lots(second)?).ok_or("a first lot")?,
            true,
            1,
        ),
        (
            "no such lot",
            lots(&["Synthetic lot A", "Synthetic lot C"])?,
            false,
            2,
        ),
    ] {
        let outbound = to_fhir(
            &program,
            &SCHEMAS,
            &index,
            &built,
            &Seams::default(),
            &CallContext::new(),
        )?;
        assert_eq!(
            mapped,
            amount_of(outbound.value()).is_some(),
            "{case}: {:?}",
            outbound.value()
        );
        // The fixed text stands for the lot the condition matched, and for no other.
        // A lot that is not known is content the record holds too.
        let named = outbound
            .warnings()
            .iter()
            .filter(|warning| matches!(warning.loss(), Loss::Unread { node } if node == "at0010"))
            .count();
        assert_eq!(unread, named, "{case}: {:?}", outbound.warnings());
    }
    Ok(())
}
