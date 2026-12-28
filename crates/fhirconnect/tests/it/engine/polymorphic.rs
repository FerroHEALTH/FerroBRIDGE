// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An untyped FHIR choice element against an `ELEMENT` whose value admits
//! several data types.
//!
//! The data-type chapter pairs each class with FHIR types
//! (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/data-type/`),
//! so the alternative a document carries selects the value node going in, and
//! the value node a composition holds selects the alternative coming out. The
//! template is the synthetic diagnosis template with its problem name turned
//! into an `ELEMENT` whose value admits `DV_TEXT` and `DV_DATE_TIME`.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::engine::defaults;
use crate::support::compiled_against;

/// The archetype path of the problem name the test makes polymorphic.
const PROBLEM: &str =
    "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0002]";

/// Returns the diagnosis template with the problem name an `ELEMENT` whose
/// value admits `DV_TEXT` and `DV_DATE_TIME`: the operational template gains
/// a second alternative under the `ELEMENT`'s `value`.
fn polymorphic_template() -> Result<WebTemplateIndex, Box<dyn Error>> {
    template_with(false)
}

/// Returns the diagnosis template with the problem name polymorphic as
/// [`polymorphic_template`] does, the `DV_DATE_TIME` alternative first in
/// template order when `date_time_first` holds.
fn template_with(date_time_first: bool) -> Result<WebTemplateIndex, Box<dyn Error>> {
    let source = ferrobridge_testkit::fixtures::DIAGNOSE_OPT;
    let (head, rest) = source
        .split_once("<node_id>at0002</node_id>")
        .ok_or("the template carries the problem name")?;
    let text = "<rm_type_name>DV_TEXT</rm_type_name>";
    let (before, after) = rest
        .split_once(text)
        .ok_or("the problem name admits a text")?;
    let (constraint, tail) = after
        .split_once("</children>")
        .ok_or("the text constraint closes")?;
    let date_time = "<children xsi:type=\"C_COMPLEX_OBJECT\"><rm_type_name>DV_DATE_TIME</rm_type_name>\
        <occurrences><lower_included>true</lower_included><upper_included>true</upper_included>\
        <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
        <lower>1</lower><upper>1</upper></occurrences><node_id></node_id></children>";
    let xml = if date_time_first {
        let (prefix, opener) = before
            .rsplit_once("<children")
            .ok_or("the text constraint opens")?;
        format!(
            "{head}<node_id>at0002</node_id>{prefix}{date_time}<children{opener}{text}{constraint}</children>{tail}"
        )
    } else {
        format!(
            "{head}<node_id>at0002</node_id>{before}{text}{constraint}</children>{date_time}{tail}"
        )
    };
    let opt = openehr_its::opt14::from_xml(&xml)?;
    Ok(WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(
        opt,
    )))?)
}

/// Returns a synthetic `Condition` carrying `value` under its onset key.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition(key: &str, value: &str) -> Result<Value, Box<dyn Error>> {
    let mut parsed: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    let object = parsed.as_object_mut().ok_or("the Condition is an object")?;
    object.remove("onsetDateTime");
    object.insert(
        String::from(key),
        serde_json::Value::String(String::from(value)),
    );
    Ok(Value::from_serde_json(parsed))
}

/// Returns the problem name value of `class` the composition holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn problem_value(
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    class: &str,
) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    let node = index
        .nodes()
        .find(|node| {
            node.rm_type() == class && node.aql_path().as_str() == format!("{PROBLEM}/value")
        })
        .ok_or("the template holds the value alternative")?;
    Ok(index.read(composition, node, &[])?)
}

/// Runs `document` into openEHR and back out.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn round_trip(
    document: &Value,
) -> Result<(WebTemplateIndex, CanonicalComposition, serde_json::Value), Box<dyn Error>> {
    let index = polymorphic_template()?;
    let program = compiled_against("ferrobridge_onset_choice", &index)?;
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        document,
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    )?;
    let composition = inbound.into_value();
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let resource = outbound
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    Ok((index, composition, resource))
}

#[test]
fn the_choice_derives_a_pair_per_value_alternative() -> Result<(), Box<dyn Error>> {
    let program = compiled_against("ferrobridge_onset_choice", &polymorphic_template()?)?;
    let rendered = program.to_string();
    assert!(
        rendered.contains("string into DV_TEXT") && rendered.contains("dateTime into DV_DATE_TIME"),
        "each alternative pairs with its class: {rendered}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_date_time_goes_into_the_date_time_alternative_and_back() -> Result<(), Box<dyn Error>> {
    // DV_DATE_TIME.adoc pairs dateTime with DV_DATE_TIME.
    let (index, composition, resource) =
        round_trip(&condition("onsetDateTime", "2026-09-01T08:00:00+02:00")?)?;
    let written = problem_value(&index, &composition, "DV_DATE_TIME")?
        .ok_or("the date and time alternative holds the value")?;
    assert_eq!(
        written.get("value").and_then(serde_json::Value::as_str),
        Some("2026-09-01T08:00:00+02:00")
    );
    assert_eq!(
        written.get("_type").and_then(serde_json::Value::as_str),
        Some("DV_DATE_TIME")
    );
    assert_eq!(
        resource.get("onsetDateTime"),
        Some(&serde_json::json!("2026-09-01T08:00:00+02:00")),
        "the alternative the composition holds is the one written: {resource}"
    );
    assert_eq!(resource.get("onsetString"), None);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_string_goes_into_the_text_alternative_and_back() -> Result<(), Box<dyn Error>> {
    // DV_TEXT.adoc §String pairs string with DV_TEXT.
    let (index, composition, resource) =
        round_trip(&condition("onsetString", "a synthetic onset")?)?;
    let written = problem_value(&index, &composition, "DV_TEXT")?
        .ok_or("the text alternative holds the value")?;
    assert_eq!(
        written.get("value").and_then(serde_json::Value::as_str),
        Some("a synthetic onset")
    );
    assert_eq!(
        written.get("_type").and_then(serde_json::Value::as_str),
        Some("DV_TEXT")
    );
    assert_eq!(
        resource.get("onsetString"),
        Some(&serde_json::json!("a synthetic onset"))
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_alternative_no_value_node_pairs_with_refuses() -> Result<(), Box<dyn Error>> {
    let index = polymorphic_template()?;
    let program = compiled_against("ferrobridge_onset_choice", &index)?;
    let mut parsed: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    let object = parsed.as_object_mut().ok_or("the Condition is an object")?;
    object.remove("onsetDateTime");
    object.insert(
        String::from("onsetAge"),
        serde_json::json!({"value": 42, "unit": "a", "system": "http://unitsofmeasure.org", "code": "a"}),
    );
    let refused = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(parsed),
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    );
    assert!(refused.is_err(), "no value node pairs with an Age");
    Ok(())
}

#[test]
fn a_date_time_reads_at_no_other_value_node() -> Result<(), Box<dyn Error>> {
    // RM data structures §ELEMENT: the element holds one value, of one class.
    let (index, composition, _) =
        round_trip(&condition("onsetDateTime", "2026-09-01T08:00:00+02:00")?)?;
    assert_eq!(problem_value(&index, &composition, "DV_TEXT")?, None);
    Ok(())
}

#[test]
fn a_text_reads_at_no_other_value_node() -> Result<(), Box<dyn Error>> {
    let (index, composition, _) = round_trip(&condition("onsetString", "a synthetic onset")?)?;
    assert_eq!(problem_value(&index, &composition, "DV_DATE_TIME")?, None);
    Ok(())
}

#[test]
fn a_typed_mapping_converts_its_own_alternative_and_back() -> Result<(), Box<dyn Error>> {
    let index = polymorphic_template()?;
    let program = compiled_against("ferrobridge_onset_value", &index)?;
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition("onsetString", "a synthetic onset")?,
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    )?;
    let composition = inbound.into_value();
    assert_eq!(problem_value(&index, &composition, "DV_DATE_TIME")?, None);
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let resource = outbound
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    assert_eq!(
        resource.get("onsetString"),
        Some(&serde_json::json!("a synthetic onset"))
    );
    Ok(())
}

/// Runs `fixture`, which reads a text alone, over a composition that holds a date and time.
fn over_another_alternative(fixture: &str) -> Result<Outcome<Value>, Box<dyn Error>> {
    let (index, composition, _) =
        round_trip(&condition("onsetDateTime", "2026-09-01T08:00:00+02:00")?)?;
    let program = compiled_against(fixture, &index)?;
    Ok(to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?)
}

#[test]
fn a_value_the_resource_would_say_something_else_without_refuses_it() -> Result<(), Box<dyn Error>>
{
    // A diagnosis without its end reads as one that goes on.
    let refused = over_another_alternative("ferrobridge_abatement_value")
        .err()
        .ok_or("the resource is refused")?;
    let words = refused.to_string();
    assert!(words.contains("Condition.abatement"), "{words}");
    assert!(words.contains("items[at0002]"), "{words}");
    assert!(!words.contains("2026"), "no value in an error: {words}");
    assert!(
        matches!(
            refused.downcast_ref::<EngineError>(),
            Some(EngineError::NoForm { .. })
        ),
        "{words}"
    );
    Ok(())
}

#[test]
fn a_value_of_another_alternative_goes_alone_and_is_named() -> Result<(), Box<dyn Error>> {
    // The date and time is no string, so the mapping cannot carry it. A diagnosis without its
    // onset says less and nothing else.
    let outcome = over_another_alternative("ferrobridge_onset_value")?;
    let named: Vec<_> = outcome
        .warnings()
        .iter()
        .filter(|warning| warning.location().fhir() == Some("Condition.onset"))
        .collect();
    let [left] = named.as_slice() else {
        return Err(format!("one value is left out: {:?}", outcome.warnings()).into());
    };
    assert_eq!(
        &Loss::Unread {
            node: String::from("at0002")
        },
        left.loss()
    );
    let path = left.location().openehr().unwrap_or_default();
    assert!(path.contains("items[at0002"), "{path}");
    assert!(!format!("{left} {path}").contains("2026"), "{left} {path}");
    let resource = outcome
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    assert!(!resource.to_string().contains("onset"), "{resource}");
    Ok(())
}

/// Runs `document` into openEHR through the mapping `fixture` against `index`.
fn inbound(
    fixture: &str,
    index: &WebTemplateIndex,
    document: &Value,
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let program = compiled_against(fixture, index)?;
    Ok(to_openehr(
        &program,
        &SCHEMAS,
        index,
        document,
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    )?
    .into_value())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_untyped_date_time_goes_into_the_date_time_alternative_in_either_template_order()
-> Result<(), Box<dyn Error>> {
    // DV_DATE_TIME.adoc §DateTime pairs dateTime with DV_DATE_TIME directly,
    // while DV_TEXT.adoc §String pairs only string: the direct pair outranks
    // the text fallback whichever alternative the template lists first.
    let document = condition("onsetDateTime", "2026-09-01T08:00:00+02:00")?;
    for date_time_first in [false, true] {
        let index = template_with(date_time_first)?;
        let composition = inbound("ferrobridge_onset_date_time", &index, &document)?;
        let written = problem_value(&index, &composition, "DV_DATE_TIME")?
            .ok_or("the date and time alternative holds the value")?;
        assert_eq!(
            written.get("value").and_then(serde_json::Value::as_str),
            Some("2026-09-01T08:00:00+02:00"),
            "date and time first: {date_time_first}"
        );
        assert_eq!(
            problem_value(&index, &composition, "DV_TEXT")?,
            None,
            "date and time first: {date_time_first}"
        );
    }
    Ok(())
}

/// Returns the diagnosis template with the problem name an `ELEMENT` whose
/// value admits `DV_TEXT` and each of `classes`.
fn admitting(classes: &[&str]) -> Result<WebTemplateIndex, Box<dyn Error>> {
    let source = ferrobridge_testkit::fixtures::DIAGNOSE_OPT;
    let (head, rest) = source
        .split_once("<node_id>at0002</node_id>")
        .ok_or("the template carries the problem name")?;
    let (constraint, tail) = rest
        .split_once("</children>")
        .ok_or("the text constraint closes")?;
    let added = classes.iter().fold(String::new(), |added, class| {
        added
            + &format!(
                "<children xsi:type=\"C_COMPLEX_OBJECT\"><rm_type_name>{class}</rm_type_name>\
                 <occurrences><lower_included>true</lower_included>\
                 <upper_included>true</upper_included><lower_unbounded>false</lower_unbounded>\
                 <upper_unbounded>false</upper_unbounded><lower>1</lower><upper>1</upper>\
                 </occurrences><node_id></node_id></children>"
            )
    });
    let opt = openehr_its::opt14::from_xml(&format!(
        "{head}<node_id>at0002</node_id>{constraint}</children>{added}{tail}"
    ))?;
    Ok(WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(
        opt,
    )))?)
}

/// Returns the synthetic `Condition` with `more` beside its own elements.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition_with(more: serde_json::Value) -> Result<Value, Box<dyn Error>> {
    let mut parsed: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    let object = parsed.as_object_mut().ok_or("the Condition is an object")?;
    object.remove("onsetDateTime");
    if let serde_json::Value::Object(more) = more {
        object.extend(more);
    }
    Ok(Value::from_serde_json(parsed))
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_path_below_a_value_means_the_class_its_parent_converts() -> Result<(), Box<dyn Error>> {
    // RM data_types §DV_ORDERED: both the date and time and the count have a normal range.
    let index = admitting(&["DV_DATE_TIME", "DV_COUNT"])?;
    let composition = inbound(
        "ferrobridge_alternative_tail",
        &index,
        &condition_with(serde_json::json!({
            "recordedDate": "2026-09-02T08:00:00+02:00",
            "onsetPeriod": {"start": "2026-09-01T08:00:00+02:00",
                "end": "2026-09-03T08:00:00+02:00"}}))?,
    )?;
    let written = problem_value(&index, &composition, "DV_DATE_TIME")?
        .ok_or("the date and time alternative holds the value")?;
    assert_eq!(
        written["value"].as_str(),
        Some("2026-09-02T08:00:00+02:00"),
        "{written}"
    );
    assert_eq!(
        written["normal_range"]["lower"]["value"].as_str(),
        Some("2026-09-01T08:00:00+02:00"),
        "{written}"
    );
    assert_eq!(problem_value(&index, &composition, "DV_COUNT")?, None);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_ratio_is_written_part_by_part_with_its_kind() -> Result<(), Box<dyn Error>> {
    // DV_PROPORTION.adoc: numerator and denominator, and "manual mapping should cover" the type.
    let index = admitting(&["DV_PROPORTION", "DV_COUNT"])?;
    let composition = inbound(
        "ferrobridge_ratio",
        &index,
        &condition_with(serde_json::json!({"extension": [{
            "url": "http://example.org/ferrobridge/titre",
            "valueRatio": {"numerator": {"value": 1, "comparator": "<"},
                "denominator": {"value": 80}}}]}))?,
    )?;
    let written = problem_value(&index, &composition, "DV_PROPORTION")?
        .ok_or("the proportion alternative holds the value")?;
    assert_eq!(written["numerator"].as_f64(), Some(1.0), "{written}");
    assert_eq!(written["denominator"].as_f64(), Some(80.0), "{written}");
    assert_eq!(written["type"].as_i64(), Some(0), "{written}");
    assert_eq!(written["magnitude_status"].as_str(), Some("<"), "{written}");
    Ok(())
}

#[test]
fn a_kind_that_spells_no_integer_is_refused_at_load() -> Result<(), Box<dyn Error>> {
    let index = admitting(&["DV_PROPORTION"])?;
    let refused = compiled_against("ferrobridge_ratio_worded", &index)
        .err()
        .ok_or("the word is no integer")?;
    assert!(
        refused.to_string().contains("fc-uncarried-tail"),
        "{refused}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_missing_value_of_several_types_is_a_null_flavour_and_back() -> Result<(), Box<dyn Error>> {
    // NULL_FLAVOUR.adoc: `asked-declined` is "unknown", 253, kept in `null_reason`.
    let index = admitting(&["DV_COUNT"])?;
    let composition = inbound(
        "ferrobridge_alternative_null_flavour",
        &index,
        &condition_with(serde_json::json!({"code": {"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "asked-declined"}]}}))?,
    )?;
    assert_eq!(problem_value(&index, &composition, "DV_TEXT")?, None);
    let program = compiled_against("ferrobridge_alternative_null_flavour", &index)?;
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let resource = outbound
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    assert_eq!(
        resource["code"]["extension"][0]["valueCode"].as_str(),
        Some("asked-declined"),
        "{resource}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_concept_is_a_coded_text_and_without_a_code_a_text() -> Result<(), Box<dyn Error>> {
    // RM data_types §DV_CODED_TEXT: `defining_code` is mandatory. Beside a count the two texts are
    // alternatives of their own; alone the Web Template joins them into one open coded node.
    let coded = serde_json::json!({"coding": [{"system": "http://example.org/codes",
        "code": "SYN-1", "display": "Synthetic"}]});
    let named = serde_json::json!({"text": "Synthetic"});
    for classes in [&["DV_CODED_TEXT"][..], &["DV_CODED_TEXT", "DV_COUNT"][..]] {
        let index = admitting(classes)?;
        for (code, class) in [(&coded, "DV_CODED_TEXT"), (&named, "DV_TEXT")] {
            let composition = inbound(
                "ferrobridge_open_code",
                &index,
                &condition_with(serde_json::json!({"code": code}))?,
            )?;
            let held: Vec<serde_json::Value> = index
                .nodes()
                .filter(|node| node.aql_path().as_str() == format!("{PROBLEM}/value"))
                .filter_map(|node| index.read(&composition, node, &[]).transpose())
                .collect::<Result<_, _>>()?;
            let [value] = held.as_slice() else {
                return Err(format!("{} values, not one", held.len()).into());
            };
            assert_eq!(value["_type"].as_str(), Some(class), "{classes:?}: {value}");
            assert_eq!(value["value"].as_str(), Some("Synthetic"), "{value}");
        }
    }
    Ok(())
}
