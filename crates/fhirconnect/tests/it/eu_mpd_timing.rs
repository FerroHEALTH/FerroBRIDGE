// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How a prescribed medicine is to be taken, into FerroBRIDGE's medication
//! template and back.
//!
//! R4 lets a reader take `Timing.code` or `Timing.repeat` alone
//! (<https://hl7.org/fhir/R4/datatypes-definitions.html#Timing.code>), so a
//! rhythm goes out whole in the one or whole in the other. Every composition
//! the cases build is checked against the operational template.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;
use std::sync::Arc;

use fhir_types::codec::Path;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::Value;
use serde_json::json;

use crate::eu_mpd::REQUEST;
use crate::eu_mpd::medication_source;
use crate::eu_mpd::program;
use crate::eu_mpd::request;
use crate::laws;

/// UCUM.
const UCUM: &str = "http://unitsofmeasure.org";

/// The extension that carries R5 `MedicationRequest.renderedDosageInstruction`
/// in R4 (<https://hl7.org/fhir/R4/versions.html#extensions>).
const RENDERED: &str = "http://hl7.org/fhir/5.0/StructureDefinition/extension-MedicationRequest.renderedDosageInstruction";

/// `value` of the UCUM unit `code`.
fn quantity(value: u32, code: &str) -> Value {
    json!({ "value": value, "unit": code, "system": UCUM, "code": code })
}

/// `dosage` with a dose of 500 mg.
pub(crate) fn dosed(mut dosage: Value) -> Result<Value, Box<dyn Error>> {
    dosage
        .as_object_mut()
        .ok_or("the dosage is no object")?
        .insert(
            "doseAndRate".to_owned(),
            json!([{ "doseQuantity": quantity(500, "mg") }]),
        );
    Ok(dosage)
}

/// The prescription's way into the record and back.
pub(crate) struct Way {
    program: Arc<Program>,
    index: WebTemplateIndex,
    template: WebTemplate,
}

impl Way {
    /// Compiles the program and the template.
    pub(crate) fn new() -> Result<Self, Box<dyn Error>> {
        let (program, index) = program(REQUEST)?;
        let TemplateSource::Opt2 {
            template,
            prohibited_attributes,
            ..
        } = medication_source()?
        else {
            return Err("the medication template is ADL 2".into());
        };
        let template = build_web_template_v2_4(&template, &prohibited_attributes)?;
        Ok(Self {
            program,
            index,
            template,
        })
    }

    /// Stores `request` and returns the composition, which fits its template.
    pub(crate) fn stored(&self, request: Value) -> Result<Value, Box<dyn Error>> {
        let built = to_openehr(
            &self.program,
            &SCHEMAS,
            &self.index,
            &fhir_types::codec::Value::from_serde_json(request),
            &Seams::default().with_functions(&Library),
            &laws::defaults(),
            &CallContext::new(),
        )?
        .into_value();
        let record = built.value().clone();
        self.fits(&record)?;
        Ok(record)
    }

    /// Refuses a composition that does not conform to its template.
    fn fits(&self, record: &Value) -> Result<(), Box<dyn Error>> {
        let broken = validate_archetype_conformance(record, &self.template);
        if broken.is_empty() {
            return Ok(());
        }
        Err(format!("the composition does not fit its template: {broken:?}").into())
    }

    /// Reads `record` back as the prescription.
    pub(crate) fn read(&self, record: Value) -> Result<Value, Box<dyn Error>> {
        self.fits(&record)?;
        let out = to_fhir(
            &self.program,
            &SCHEMAS,
            &self.index,
            &self.index.accept(record)?,
            &Seams::default().with_functions(&Library),
            &CallContext::new(),
        )?;
        Ok(out
            .value()
            .to_serde_json(&mut Path::root("MedicationRequest"))?)
    }

    /// Stores the prescription with `dosages` and returns the dosages that
    /// come back.
    fn back(&self, dosages: Value) -> Result<Vec<Value>, Box<dyn Error>> {
        let read = self.read(self.stored(prescription(dosages)?)?)?;
        Ok(dosages_of(&read))
    }

    /// Stores the prescription with the one dosage `dosage` and returns the
    /// one that comes back.
    fn one(&self, dosage: &Value) -> Result<Value, Box<dyn Error>> {
        let held = self
            .back(json!([dosage]))
            .map_err(|error| format!("{dosage}: {error}"))?;
        match held.as_slice() {
            [one] => Ok(one.clone()),
            other => Err(format!("one dosage went in and {other:?} came back").into()),
        }
    }
}

/// The synthetic prescription of a named medicine with `dosages`.
pub(crate) fn prescription(dosages: Value) -> Result<Value, Box<dyn Error>> {
    let mut input = request();
    let members = input.as_object_mut().ok_or("the request is no object")?;
    members.remove("medicationReference");
    members.insert(
        "medicationCodeableConcept".to_owned(),
        json!({ "text": "Synthetic medication" }),
    );
    members.insert("dosageInstruction".to_owned(), dosages);
    Ok(input)
}

/// The dosages of a prescription.
pub(crate) fn dosages_of(read: &Value) -> Vec<Value> {
    read.get("dosageInstruction")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// One node of the class `class` that holds `held` as its `member`.
fn locatable(class: &str, node: &str, name: &str, (member, held): (&str, Value)) -> Value {
    Value::Object(serde_json::Map::from_iter([
        ("_type".to_owned(), json!(class)),
        (
            "name".to_owned(),
            json!({ "_type": "DV_TEXT", "value": name }),
        ),
        ("archetype_node_id".to_owned(), json!(node)),
        (member.to_owned(), held),
    ]))
}

/// One `ELEMENT` of a cluster.
pub(crate) fn element(node: &str, name: &str, value: Value) -> Value {
    locatable("ELEMENT", node, name, ("value", value))
}

/// One `CLUSTER` of the archetype or the node `node`.
fn cluster(node: &str, name: &str, items: Vec<Value>) -> Value {
    let mut held = locatable("CLUSTER", node, name, ("items", Value::Array(items)));
    if node.starts_with("openEHR-")
        && let Some(members) = held.as_object_mut()
    {
        members.insert(
            "archetype_details".to_owned(),
            json!({
                "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID", "value": node },
                "rm_version": "1.1.0"
            }),
        );
    }
    held
}

/// A `DV_DURATION`.
fn duration(value: &str) -> Value {
    json!({ "_type": "DV_DURATION", "value": value })
}

/// Whether `item` is a node of `archetype`.
///
/// The data of an ADL 2 template states the archetype by its complete
/// identifier, `dosage.v2.0.3` for `dosage.v2` (BASE Architecture Overview,
/// Reconstitutability).
pub(crate) fn is_of(item: &Value, archetype: &str) -> bool {
    item.get("archetype_node_id")
        .and_then(Value::as_str)
        .and_then(|held| held.strip_prefix(archetype))
        .is_some_and(|version| version.is_empty() || version.starts_with('.'))
}

/// The items of the first cluster of `items` whose archetype is `archetype`.
fn inside<'record>(items: &'record mut Value, archetype: &str) -> Option<&'record mut Value> {
    items
        .as_array_mut()?
        .iter_mut()
        .find(|item| is_of(item, archetype))?
        .get_mut("items")
}

/// Adds `more` to the items of the order of `record`, below the clusters
/// `below` names, outermost first.
fn add(record: &mut Value, below: &[&str], more: Value) -> Result<(), Box<dyn Error>> {
    let mut items = record
        .pointer_mut("/content/0/activities/0/description/items")
        .ok_or("the order has items")?;
    for archetype in below {
        items = inside(items, archetype).ok_or_else(|| format!("no {archetype}"))?;
    }
    items.as_array_mut().ok_or("items are a list")?.push(more);
    Ok(())
}

/// The therapeutic direction.
pub(crate) const DIRECTION: &str = "openEHR-EHR-CLUSTER.therapeutic_direction.v1";

/// The dosage.
pub(crate) const DOSAGE: &str = "openEHR-EHR-CLUSTER.dosage.v2";

/// The repetition timing.
const NONDAILY: &str = "openEHR-EHR-CLUSTER.timing_nondaily.v1";

#[test]
fn a_dose_when_needed_keeps_how_often_and_how_much_at_most() -> Result<(), Box<dyn Error>> {
    let dosage = dosed(json!({
        "text": "500 mg when needed, at most four times a day",
        "timing": { "repeat": {
            "frequency": 1, "frequencyMax": 4, "period": 1, "periodUnit": "d"
        }},
        "asNeededBoolean": true,
        "maxDosePerPeriod": {
            "numerator": quantity(2, "g"), "denominator": quantity(1, "d")
        }
    }))?;
    assert_eq!(dosage, Way::new()?.one(&dosage)?);
    Ok(())
}

#[test]
fn each_rhythm_with_a_place_comes_back_as_sent() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    for repeat in [
        json!({ "frequency": 3, "period": 1, "periodUnit": "d" }),
        json!({ "frequency": 1, "period": 6, "periodUnit": "h" }),
        json!({ "frequency": 1, "period": 1, "periodUnit": "wk" }),
        json!({ "frequency": 1, "period": 3, "periodUnit": "mo" }),
        json!({ "frequency": 1, "period": 2, "periodUnit": "d" }),
        json!({ "frequency": 3, "period": 1, "periodUnit": "wk" }),
        json!({ "frequency": 1, "frequencyMax": 2, "period": 1, "periodUnit": "mo" }),
        json!({ "timeOfDay": ["08:00:00", "20:00:00"] }),
        json!({ "frequency": 1, "period": 2, "periodUnit": "d", "timeOfDay": ["08:00:00"] }),
        json!({ "frequency": 1, "period": 1, "periodUnit": "d", "dayOfWeek": ["mon"] }),
        json!({ "dayOfWeek": ["mon", "thu"], "timeOfDay": ["08:00:00"] }),
        json!({ "duration": 30, "durationUnit": "min", "frequency": 2, "period": 1, "periodUnit": "d" }),
        json!({ "duration": 2, "durationUnit": "h" }),
        json!({ "count": 10, "frequency": 1, "period": 1, "periodUnit": "d" }),
        json!({
            "boundsDuration": quantity(7, "d"),
            "frequency": 2, "period": 1, "periodUnit": "d"
        }),
        json!({
            "boundsPeriod": { "start": "2026-03-02T00:00:00Z", "end": "2026-03-09T00:00:00Z" },
            "frequency": 2, "period": 1, "periodUnit": "d"
        }),
    ] {
        let held = way.one(&dosed(json!({ "timing": { "repeat": repeat } }))?)?;
        assert_eq!(json!({ "repeat": repeat }), held["timing"], "{held}");
    }
    Ok(())
}

/// One part with no place puts the whole rhythm in words: a structure beside
/// them would be read as all there is.
#[test]
fn a_rhythm_with_a_part_that_has_no_place_is_whole_in_words() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    for (repeat, words) in [
        (
            json!({ "frequency": 3, "period": 2, "periodUnit": "d" }),
            "3 times per 2 d",
        ),
        (
            json!({ "frequency": 1, "period": 4, "periodMax": 6, "periodUnit": "h" }),
            "every 4 to 6 h",
        ),
        (
            json!({ "frequency": 1, "period": 36, "periodUnit": "h" }),
            "every 36 h",
        ),
        (
            json!({ "frequency": 1, "period": 1, "periodUnit": "d", "when": ["HS"] }),
            "once a day; before going to sleep",
        ),
        (
            json!({ "when": ["ACM"], "offset": 30, "dayOfWeek": ["mon"] }),
            "on Monday; 30 min before breakfast",
        ),
        (
            json!({
                "frequency": 1, "period": 1, "periodUnit": "d", "count": 3, "countMax": 5
            }),
            "once a day; 3 to 5 times in all",
        ),
        (
            json!({
                "boundsRange": { "low": quantity(5, "d"), "high": quantity(7, "d") },
                "frequency": 1, "period": 1, "periodUnit": "d"
            }),
            "once a day; for 5 d to 7 d",
        ),
        (
            json!({
                "boundsDuration": { "comparator": "<", "value": 7, "unit": "d" },
                "frequency": 1, "period": 1, "periodUnit": "d"
            }),
            "once a day; for < 7 d",
        ),
    ] {
        let held = way.one(&dosed(json!({ "timing": { "repeat": repeat } }))?)?;
        assert_eq!(
            json!({ "code": { "text": words } }),
            held["timing"],
            "{repeat}: {held}"
        );
    }
    Ok(())
}

/// R4 `Timing.code`: "`.repeat.bounds` still applies over the code", so the
/// bounds keep their place beside the words.
#[test]
fn the_bounds_stay_beside_a_rhythm_in_words() -> Result<(), Box<dyn Error>> {
    let held = Way::new()?.one(&dosed(json!({ "timing": { "repeat": {
        "boundsDuration": quantity(7, "d"),
        "frequency": 3, "period": 2, "periodUnit": "d"
    }}}))?)?;
    assert_eq!(
        json!({
            "repeat": { "boundsDuration": quantity(7, "d") },
            "code": { "text": "3 times per 2 d" }
        }),
        held["timing"],
        "{held}"
    );
    Ok(())
}

#[test]
fn a_timing_in_words_comes_back_in_its_words() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let timing = json!({ "code": { "text": "Morning and evening" } });
    let held = way.one(&dosed(json!({ "timing": timing }))?)?;
    assert_eq!(timing, held["timing"], "{held}");
    // A code beside a rhythm that has its place reaches the reader in the text of the dosage.
    let repeat = json!({ "frequency": 2, "period": 1, "periodUnit": "d" });
    let held = way.one(&dosed(json!({
        "timing": { "repeat": repeat, "code": { "text": "Twice daily with food" } }
    }))?)?;
    assert_eq!(json!({ "repeat": repeat }), held["timing"], "{held}");
    assert_eq!("timing: Twice daily with food", held["text"], "{held}");
    Ok(())
}

#[test]
fn a_dose_range_and_a_rate_keep_their_values() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    for rate in [
        json!({ "doseRange": { "low": quantity(1, "mg"), "high": quantity(2, "mg") } }),
        json!({ "rateQuantity": quantity(200, "ml/h") }),
    ] {
        let held = way.one(&json!({ "doseAndRate": [rate] }))?;
        assert_eq!(rate, held["doseAndRate"][0], "{held}");
    }
    Ok(())
}

#[test]
fn what_a_medicine_is_needed_for_comes_back() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let pain = json!({ "text": "Synthetic pain" });
    let record = way.stored(prescription(json!([dosed(
        json!({ "asNeededCodeableConcept": pain })
    )?]))?)?;
    let stored = record.to_string();
    assert!(stored.contains("at0024"), "as required is set: {stored}");
    assert!(stored.contains("at0025"), "and what for: {stored}");
    let read = way.read(record)?;
    let held = &read["dosageInstruction"][0];
    assert_eq!(pain, held["asNeededCodeableConcept"], "{held}");
    assert!(held["asNeededBoolean"].is_null(), "one of the two: {held}");
    // A medicine taken regularly says so by leaving it out: the archetype holds True alone.
    let regular = way.one(&dosed(json!({ "asNeededBoolean": false }))?)?;
    assert!(regular["asNeededBoolean"].is_null(), "{regular}");
    Ok(())
}

/// What a record says of a rhythm and a `Timing.repeat` cannot is never left
/// out beside one that reads as all there is.
#[test]
fn a_node_a_timing_has_no_place_for_is_said_with_the_whole_rhythm() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let daily = json!({ "timing": { "repeat": {
        "frequency": 1, "period": 1, "periodUnit": "d"
    }}});
    let cycle = cluster(
        "at0010",
        "On / off cycle",
        vec![
            element("at0011", "On", duration("P1W")),
            element("at0012", "Off", duration("P2W")),
        ],
    );
    let month = element(
        "at0004",
        "Specific day of month",
        json!({ "_type": "DV_COUNT", "magnitude": 1 }),
    );
    let date = element(
        "at0001",
        "Specific date",
        json!({ "_type": "DV_DATE", "value": "2026-03-02" }),
    );
    let days = element(
        "at0014",
        "Days per time period",
        json!({ "_type": "DV_QUANTITY", "magnitude": 3.0, "units": "1/wk", "precision": 0 }),
    );
    let described = element(
        "at0021",
        "Timing description",
        json!({ "_type": "DV_TEXT", "value": "Not on public holidays" }),
    );
    for (node, words) in [
        (cycle, "once a day; On / off cycle (On: 1 wk, Off: 2 wk)"),
        (month, "once a day; Specific day of month: 1"),
        (date, "once a day; Specific date: 2026-03-02"),
        (days, "once a day; Days per time period: 3 1/wk"),
        (described, "Not on public holidays; once a day"),
    ] {
        let mut record = way.stored(prescription(json!([dosed(daily.clone())?]))?)?;
        add(
            &mut record,
            &[DIRECTION],
            cluster(NONDAILY, "Repetition timing", vec![node]),
        )?;
        let read = way.read(record)?;
        assert_eq!(
            json!({ "code": { "text": words } }),
            read["dosageInstruction"][0]["timing"],
            "{read}"
        );
    }
    Ok(())
}

/// Two statements of how often that no one `Timing.repeat` holds are both
/// said, and one dose on the day adds nothing to every so many days.
#[test]
fn two_statements_of_how_often_are_told_together() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    for (times, timing) in [
        (
            3,
            json!({ "code": { "text": "3 times per 1 d, every 2 d" } }),
        ),
        (
            1,
            json!({ "repeat": { "frequency": 1, "period": 2, "periodUnit": "d" } }),
        ),
    ] {
        let mut record = way.stored(prescription(json!([dosed(json!({
            "timing": { "repeat": { "frequency": times, "period": 1, "periodUnit": "d" } }
        }))?]))?)?;
        add(
            &mut record,
            &[DIRECTION],
            cluster(
                NONDAILY,
                "Repetition timing",
                vec![element("at0002", "Repetition interval", duration("P2D"))],
            ),
        )?;
        let read = way.read(record)?;
        assert_eq!(timing, read["dosageInstruction"][0]["timing"], "{read}");
    }
    Ok(())
}

/// The order holds any number of maximum doses and R4 one to a dosage.
#[test]
fn two_maximum_doses_on_one_order_are_both_told() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let maximum = |magnitude: f64, period: Option<&str>| {
        let mut items = vec![element(
            "at0130",
            "Maximum amount",
            json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "g" }),
        )];
        items.extend(period.map(|period| element("at0053", "Allowed period", duration(period))));
        cluster("at0051", "Maximum dose", items)
    };
    for (limits, text) in [
        (
            vec![maximum(1.0, Some("PT4H")), maximum(4.0, Some("PT24H"))],
            "at most 1 g per 4 h; at most 4 g per 24 h",
        ),
        (
            vec![maximum(4.0, None)],
            "at most 4 g, over a period the order does not state",
        ),
    ] {
        let mut record = way.stored(prescription(json!([dosed(json!({}))?]))?)?;
        add(
            &mut record,
            &[],
            cluster("at0062", "Medication safety", limits),
        )?;
        let read = way.read(record)?;
        let held = &read["dosageInstruction"][0];
        assert_eq!(text, held["text"], "{held}");
        assert!(held["maxDosePerPeriod"].is_null(), "{held}");
    }
    Ok(())
}

/// The code says the unit, and its label is for a reader.
#[test]
fn a_maximum_whose_period_is_labelled_in_a_word_is_kept() -> Result<(), Box<dyn Error>> {
    let mut period = quantity(1, "d");
    period["unit"] = json!("day");
    let held = Way::new()?.one(&dosed(json!({
        "maxDosePerPeriod": { "numerator": quantity(4, "g"), "denominator": period }
    }))?)?;
    assert_eq!(
        json!({ "numerator": quantity(4, "g"), "denominator": quantity(1, "d") }),
        held["maxDosePerPeriod"],
        "{held}"
    );
    Ok(())
}

/// Each dosage of a prescription is stored, and comes back with what is its
/// own.
#[test]
fn each_of_two_dosages_keeps_its_own_directions() -> Result<(), Box<dyn Error>> {
    let limit = json!({ "numerator": quantity(4, "g"), "denominator": quantity(24, "h") });
    let route = json!({ "text": "Synthetic oral route" });
    let dosages = json!([
        dosed(json!({
            "sequence": 1,
            "text": "First week",
            "timing": { "repeat": {
                "boundsDuration": quantity(7, "d"), "frequency": 1, "period": 2, "periodUnit": "d"
            }},
            "route": route,
            "maxDosePerPeriod": limit
        }))?,
        dosed(json!({
            "sequence": 2,
            "text": "After that",
            "timing": { "repeat": { "frequency": 1, "period": 1, "periodUnit": "wk" }},
            "route": route,
            "maxDosePerPeriod": limit
        }))?
    ]);
    let way = Way::new()?;
    let record = way.stored(prescription(dosages.clone())?)?;
    let stored = record.to_string();
    assert_eq!(
        1,
        stored.matches("\"at0091\"").count(),
        "one route: {stored}"
    );
    assert_eq!(
        1,
        stored.matches("\"at0051\"").count(),
        "one limit: {stored}"
    );
    assert_eq!(dosages, way.read(record)?["dosageInstruction"]);
    Ok(())
}

/// The order holds the routes, and nothing in it says which dosage one belongs
/// to.
#[test]
fn dosages_that_differ_in_what_the_order_holds_are_refused() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    for (first, second) in [
        (
            json!({ "route": { "text": "Synthetic intravenous route" } }),
            json!({ "route": { "text": "Synthetic oral route" } }),
        ),
        (
            json!({ "route": { "text": "Synthetic intravenous route" } }),
            json!({}),
        ),
        (
            json!({}),
            json!({ "route": { "text": "Synthetic oral route" } }),
        ),
    ] {
        let dosages = json!([dosed(first)?, dosed(second)?]);
        let refused = way.stored(prescription(dosages.clone())?);
        assert!(refused.is_err(), "{dosages}: {refused:?}");
    }
    Ok(())
}

/// The order holds its maximum dose for all its dosages, so one that is not
/// theirs together stays with its own dosage, in words.
#[test]
fn a_maximum_that_is_not_of_every_dosage_stays_with_its_own() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let limit = |milligrams: u32| json!({ "numerator": quantity(milligrams, "mg"), "denominator": quantity(1, "d") });
    let needed = |milligrams: u32| {
        json!({
            "sequence": 1, "text": "Extra", "asNeededBoolean": true,
            "maxDosePerPeriod": limit(milligrams)
        })
    };
    let fixed = json!({ "sequence": 1, "text": "Fixed" });
    let own = "Extra; at most 30 mg per 1 d";
    for (first, second, texts) in [
        (fixed.clone(), needed(30), ["Fixed", own]),
        (needed(30), fixed, [own, "Fixed"]),
        (
            needed(30),
            needed(40),
            [own, "Extra; at most 40 mg per 1 d"],
        ),
    ] {
        let record = way.stored(prescription(json!([dosed(first)?, dosed(second)?]))?)?;
        let stored = record.to_string();
        assert!(!stored.contains("\"at0051\""), "{stored}");
        let read = way.read(record)?;
        for (dosage, text) in dosages_of(&read).iter().zip(texts) {
            assert_eq!(text, dosage["text"], "{read}");
            assert!(dosage["maxDosePerPeriod"].is_null(), "{read}");
        }
        assert_eq!(2, dosages_of(&read).len(), "{read}");
        let again = way.read(way.stored(read.clone())?)?;
        assert_eq!(read, again);
    }
    Ok(())
}

/// A maximum with no period is a limit nobody can keep, so it refuses the order. The
/// refusal names the dosage that holds it, whichever one that is.
#[test]
fn a_faulty_maximum_is_refused_by_the_place_of_its_own_dosage() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let whole = json!({ "sequence": 1, "text": "First week" });
    let faulty = json!({
        "sequence": 2, "text": "After that",
        "maxDosePerPeriod": { "numerator": quantity(4, "g") }
    });
    for (dosages, place) in [
        (json!([dosed(whole.clone())?, dosed(faulty.clone())?]), 1),
        (json!([dosed(faulty)?, dosed(whole)?]), 0),
    ] {
        let refused = way.stored(prescription(dosages)?);
        let said = format!("{refused:?}");
        assert!(refused.is_err(), "{said}");
        let named = format!("dosageInstruction[{place}]");
        assert!(said.contains(&named), "{named}: {said}");
    }
    Ok(())
}

/// A record another application wrote may name several routes.
#[test]
fn several_routes_of_an_order_are_named_and_none_is_picked() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let mut record = way.stored(prescription(json!([dosed(json!({
        "route": { "text": "Synthetic oral route" }
    }))?]))?)?;
    add(
        &mut record,
        &[],
        element(
            "at0091",
            "Route",
            json!({ "_type": "DV_TEXT", "value": "Synthetic intravenous route" }),
        ),
    )?;
    let read = way.read(record)?;
    let held = &read["dosageInstruction"][0];
    assert!(held["route"].is_null(), "{held}");
    assert_eq!(
        "the order names more than one route, and not which is for this dosage: \
         Synthetic oral route, Synthetic intravenous route",
        held["text"],
        "{held}"
    );
    Ok(())
}

/// What openEHR keeps in no node of its own stands in the text of the dosage.
#[test]
fn limits_and_instructions_with_no_node_are_said_in_the_text() -> Result<(), Box<dyn Error>> {
    let held = Way::new()?.one(&dosed(json!({
        "text": "One tablet",
        "additionalInstruction": [{ "text": "With food" }],
        "patientInstruction": "Drink enough water",
        "site": { "text": "Left arm" },
        "method": { "text": "Swallow" },
        "maxDosePerAdministration": quantity(1, "g"),
        "maxDosePerLifetime": quantity(50, "g")
    }))?)?;
    assert_eq!(
        "One tablet; at most 1 g per administration; at most 50 g in a lifetime; \
         site: Left arm; method: Swallow; With food; Drink enough water",
        held["text"],
        "{held}"
    );
    Ok(())
}

/// A limit that reads as a piece of a longer sentence is another limit.
#[test]
fn a_limit_is_said_beside_a_text_that_only_resembles_it() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let mut record = way.stored(prescription(json!([dosed(json!({
        "text": "at most 1 g per 1 dose"
    }))?]))?)?;
    let maximum = |magnitude: f64| {
        cluster(
            "at0051",
            "Maximum dose",
            vec![
                element(
                    "at0130",
                    "Maximum amount",
                    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "g" }),
                ),
                element("at0053", "Allowed period", duration("P1D")),
            ],
        )
    };
    let limits = vec![maximum(1.0), maximum(2.0)];
    add(
        &mut record,
        &[],
        cluster("at0062", "Medication safety", limits),
    )?;
    let read = way.read(record)?;
    assert_eq!(
        "at most 1 g per 1 dose; at most 1 g per 1 d; at most 2 g per 1 d",
        read["dosageInstruction"][0]["text"],
        "{read}"
    );
    Ok(())
}

/// What the text says already is not said again, so an order that goes back
/// and forth does not grow.
#[test]
fn a_text_that_comes_back_with_what_was_said_stays_the_same() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let said = "One tablet; at most 1 g per administration; With food";
    for text in ["One tablet", said] {
        let held = way.one(&dosed(json!({
            "text": text,
            "additionalInstruction": [{ "text": "With food" }],
            "maxDosePerAdministration": quantity(1, "g")
        }))?)?;
        assert_eq!(said, held["text"], "{held}");
    }
    Ok(())
}

/// A dose that is no quantity is still a dose.
#[test]
fn a_dose_or_a_rate_in_words_is_said_in_the_text() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let text = |value: &str| json!({ "_type": "DV_TEXT", "value": value });
    for (node, name, value, said) in [
        (
            "at0135",
            "Dose formula",
            text("10 mg per kg"),
            "dose formula: 10 mg per kg",
        ),
        (
            "at0176",
            "Alternate dose",
            json!({ "_type": "DV_QUANTITY", "magnitude": 2.0, "units": "ml" }),
            "alternate dose: 2 ml",
        ),
        (
            "at0134",
            "Administration rate",
            text("as slowly as possible"),
            "rate: as slowly as possible",
        ),
    ] {
        // A sequence alone is the number of the direction, which then holds no dosage yet.
        let mut record = way.stored(prescription(json!([{ "sequence": 1 }]))?)?;
        let dosage = cluster(DOSAGE, "Dosage", vec![element(node, name, value)]);
        add(&mut record, &[DIRECTION], dosage)?;
        let read = way.read(record)?;
        assert_eq!(said, read["dosageInstruction"][0]["text"], "{read}");
    }
    Ok(())
}

/// The narrative of the whole order has an element of its own, so a client
/// that sends the order back unchanged changes nothing in the record.
#[test]
fn an_order_with_a_comment_and_directions_survives_being_sent_back() -> Result<(), Box<dyn Error>> {
    const NARRATIVE: &str = "Synthetic directions for the whole order";
    let way = Way::new()?;
    let mut record = way.stored(prescription(json!([dosed(
        json!({ "text": "One tablet" })
    )?]))?)?;
    add(
        &mut record,
        &[],
        element(
            "at0009",
            "Overall directions description",
            json!({ "_type": "DV_TEXT", "value": NARRATIVE }),
        ),
    )?;
    let read = way.read(record)?;
    assert_eq!(
        json!([{ "url": RENDERED, "valueMarkdown": NARRATIVE }]),
        read["extension"],
        "{read}"
    );
    assert_eq!("A synthetic note.", read["note"][0]["text"], "{read}");
    let again = way.read(way.stored(read.clone())?)?;
    assert_eq!(read, again);
    Ok(())
}

/// An order with no structured direction has its narrative as the text of the
/// dosage too, where every reader of R4 looks.
#[test]
fn directions_in_words_alone_are_the_text_of_the_dosage() -> Result<(), Box<dyn Error>> {
    const NARRATIVE: &str = "Synthetic directions for the whole order";
    let way = Way::new()?;
    let mut input = prescription(json!([]))?;
    input
        .as_object_mut()
        .ok_or("the request is no object")?
        .remove("dosageInstruction");
    let mut record = way.stored(input)?;
    add(
        &mut record,
        &[],
        element(
            "at0009",
            "Overall directions description",
            json!({ "_type": "DV_TEXT", "value": NARRATIVE }),
        ),
    )?;
    let read = way.read(record)?;
    assert_eq!(
        json!([{ "text": NARRATIVE }]),
        read["dosageInstruction"],
        "{read}"
    );
    Ok(())
}

/// "Indefinite" is no bound R4 has, and it changes no rhythm.
#[test]
fn a_direction_that_holds_without_end_says_so_in_the_text() -> Result<(), Box<dyn Error>> {
    let way = Way::new()?;
    let repeat = json!({ "frequency": 1, "period": 1, "periodUnit": "d" });
    let mut record = way.stored(prescription(json!([dosed(
        json!({ "timing": { "repeat": repeat } })
    )?]))?)?;
    add(
        &mut record,
        &[DIRECTION],
        element(
            "at0066",
            "Direction duration",
            json!({
                "_type": "DV_CODED_TEXT",
                "value": "Indefinite",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                    "code_string": "at0067"
                }
            }),
        ),
    )?;
    let read = way.read(record)?;
    let held = &read["dosageInstruction"][0];
    assert_eq!(json!({ "repeat": repeat }), held["timing"], "{held}");
    assert_eq!("duration: Indefinite", held["text"], "{held}");
    Ok(())
}
