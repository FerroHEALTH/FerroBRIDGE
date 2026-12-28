// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Only what happened to the person of the record becomes a row: "Clinical
//! Events that happened to the Person" (OMOP CDM v5.4, `OBSERVATION_PERIOD`).
//!
//! An entry about someone else, a value that summarises an interval and an
//! action that was not performed say something the CDM has no column for.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_testkit::fixtures::{KDS_PROZEDUR_OPT, KDS_PROZEDUR_TEMPLATE_ID};
use omocl::engine::concept::VocabularyAliases;
use omocl::engine::run;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use serde_json::Value;
use serde_json::json;

use crate::lab::StubSource;
use crate::lab::compiled;
use crate::lab::composition;
use crate::lab::edited;
use crate::lab::flat;
use crate::lab::seams;
use crate::lab::set;
use crate::lab::source;
use crate::lab::template;

use crate::engine::outcome;
use crate::engine::rows;

/// A term of the openEHR terminology.
fn openehr(code: &str, text: &str) -> Value {
    json!({"_type": "DV_CODED_TEXT", "value": text, "defining_code": {
        "_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}})
}

/// The rows the laboratory result writes once `edit` changed its composition,
/// in `MEASUREMENT` and `SPECIMEN`.
async fn laboratory_rows(edit: impl FnOnce(&mut Value)) -> Result<usize, Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let stub = StubSource::laboratory()?;
    let (graph, _) = outcome(&[], &index, &edited(&built, edit), &stub).await?;
    Ok(rows(&graph, "measurement").len() + rows(&graph, "specimen").len())
}

#[tokio::test]
async fn an_entry_about_someone_else_writes_no_row() -> Result<(), Box<dyn Error>> {
    let reference = json!({"_type": "PARTY_REF", "namespace": "synthetic", "type": "PERSON",
        "id": {"_type": "GENERIC_ID", "value": "synthetic-1", "scheme": "synthetic"}});
    // RM 1.1.0: the class of `ENTRY.subject` says whose entry it is, never its `external_ref`.
    let subject = |subject: Value| {
        laboratory_rows(move |composition: &mut Value| {
            composition["content"][0]["subject"] = subject;
        })
    };
    let own = subject(json!({"_type": "PARTY_SELF"})).await?;
    assert!(own > 0, "the patient's own result writes rows");
    assert_eq!(
        own,
        subject(json!({"_type": "PARTY_SELF", "external_ref": reference})).await?,
        "a reference does not make it another's"
    );
    let own_relation = json!({"_type": "PARTY_RELATED", "relationship": openehr("0", "self")});
    assert_eq!(
        own,
        subject(own_relation).await?,
        "a relation of self is the patient"
    );
    for other in [
        json!({"_type": "PARTY_IDENTIFIED", "external_ref": reference}),
        json!({"_type": "PARTY_RELATED", "relationship": openehr("3", "foetus")}),
    ] {
        assert_eq!(0, subject(other.clone()).await?, "{other}");
    }
    Ok(())
}

#[tokio::test]
async fn a_value_that_summarises_an_interval_writes_no_row() -> Result<(), Box<dyn Error>> {
    let interval = |code: &'static str, text: &'static str| {
        laboratory_rows(move |composition: &mut Value| {
            let event = &mut composition["content"][0]["data"]["events"][0];
            event["_type"] = json!("INTERVAL_EVENT");
            event["width"] = json!({"_type": "DV_DURATION", "value": "PT24H"});
            event["math_function"] = openehr(code, text);
        })
    };
    assert!(
        interval("640", "actual").await? > 0,
        "an actual value of an interval is a measured one"
    );
    for (code, text) in [
        ("144", "maximum"),
        ("145", "minimum"),
        ("146", "mean"),
        ("147", "change"),
        ("148", "total"),
        ("267", "mode"),
        ("268", "median"),
    ] {
        assert_eq!(0, interval(code, text).await?, "{text}");
    }
    Ok(())
}

/// The status `code` of `terminology`.
fn coded(terminology: &str, code: &str) -> Value {
    json!({"_type": "DV_CODED_TEXT", "value": "Synthetic status", "defining_code": {
        "_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology}}})
}

/// The status of an analyte with `value`.
fn status(value: &Value) -> Value {
    json!({"_type": "ELEMENT", "archetype_node_id": "at0005", "value": value,
           "name": {"_type": "DV_TEXT", "value": "Result status"}})
}

/// Gives the first laboratory result below `node` the statuses `values` alone, and says whether there is such a result.
fn restate<'v>(node: &mut Value, values: impl IntoIterator<Item = &'v Value> + Clone) -> bool {
    let is_analyte = node["archetype_node_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"));
    if is_analyte && let Some(items) = node["items"].as_array_mut() {
        items.retain(|item| item["archetype_node_id"] != "at0005");
        items.extend(values.into_iter().map(status));
        return true;
    }
    match node {
        Value::Array(items) => items.iter_mut().any(|item| restate(item, values.clone())),
        Value::Object(members) => members
            .values_mut()
            .any(|member| restate(member, values.clone())),
        _ => false,
    }
}

#[tokio::test]
async fn a_result_that_is_not_final_writes_no_row_and_leaves_the_others()
-> Result<(), Box<dyn Error>> {
    let rows_with = |code: &'static str| {
        laboratory_rows(move |composition: &mut Value| {
            let value = coded("local", code);
            assert!(restate(composition, Some(&value)), "a result to restate");
        })
    };
    let all = laboratory_rows(|_composition| {}).await?;
    for last in ["at0018", "at0019", "at0020", "at0021"] {
        assert_eq!(all, rows_with(last).await?, "{last}");
    }
    for open in ["at0015", "at0016", "at0017", "at0022", "at0023"] {
        assert_eq!(all - 1, rows_with(open).await?, "{open}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_status_is_as_final_as_its_test() -> Result<(), Box<dyn Error>> {
    let all = laboratory_rows(|_composition| {}).await?;
    let rows_of = |code: &'static str| {
        laboratory_rows(move |composition: &mut Value| {
            assert!(restate(composition, None), "a result to restate");
            let event = &mut composition["content"][0]["data"]["events"][0];
            let items = event["data"]["items"].as_array_mut().expect("the items");
            items.push(json!({"_type": "ELEMENT", "archetype_node_id": "at0073",
                "name": {"_type": "DV_TEXT", "value": "Overall test status"},
                "value": coded("local", code)}));
        })
    };
    for last in ["at0038", "at0040", "at0115", "at0119"] {
        assert_eq!(all, rows_of(last).await?, "{last}");
    }
    for open in ["at0107", "at0037", "at0120"] {
        assert_eq!(all - 1, rows_of(open).await?, "{open}");
    }
    assert_eq!(0, rows_of("at0074").await?, "the test was cancelled");
    Ok(())
}

#[tokio::test]
async fn a_final_result_of_a_cancelled_test_writes_no_row_and_is_counted()
-> Result<(), Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let stub = StubSource::laboratory()?;
    let cancelled = edited(&built, |composition| {
        let event = &mut composition["content"][0]["data"]["events"][0];
        let items = event["data"]["items"].as_array_mut().expect("the items");
        items.push(json!({"_type": "ELEMENT", "archetype_node_id": "at0073",
            "name": {"_type": "DV_TEXT", "value": "Overall test status"},
            "value": coded("local", "at0074")}));
    });
    let (graph, refusals) = outcome(&[], &index, &cancelled, &stub).await?;
    assert!(refusals.is_empty(), "left out is no refusal: {refusals:?}");
    assert_eq!(0, rows(&graph, "measurement").len());
    let left_out = graph.report().left_out();
    let reasons: BTreeSet<&str> = (left_out.keys())
        .map(|(_mapping, reason)| reason.as_str())
        .collect();
    let reason = "the laboratory test was cancelled";
    assert_eq!(BTreeSet::from([reason]), reasons);
    Ok(())
}

#[tokio::test]
async fn words_beside_a_final_status_decide_nothing() -> Result<(), Box<dyn Error>> {
    let all = laboratory_rows(|_composition| {}).await?;
    let words = json!([coded("local", "at0018"), {"_type": "DV_TEXT", "value": "Authorised"}]);
    let both = laboratory_rows(move |composition: &mut Value| {
        assert!(restate(composition, words.as_array().into_iter().flatten()));
    });
    assert_eq!(all, both.await?);
    Ok(())
}

#[tokio::test]
async fn a_result_that_does_not_say_it_is_final_writes_no_row_and_is_counted()
-> Result<(), Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let stub = StubSource::laboratory()?;
    let own = json!({"_type": "DV_TEXT", "value": "Authorised"});
    let unknown = "the status of the laboratory result is not known";
    for (value, reason) in [
        (None, "the laboratory result states no status"),
        (Some(own), unknown),
        (Some(coded("synthetic", "at0018")), unknown),
    ] {
        let restated = edited(&built, |composition| {
            assert!(restate(composition, value.as_ref()), "a result to restate");
        });
        let (graph, refusals) = outcome(&[], &index, &restated, &stub).await?;
        assert!(refusals.is_empty(), "left out is no refusal: {refusals:?}");
        assert_eq!(1, rows(&graph, "measurement").len(), "{reason}");
        let reasons: BTreeSet<&str> = graph
            .report()
            .left_out()
            .keys()
            .map(|(_mapping, reason)| reason.as_str())
            .collect();
        assert_eq!(BTreeSet::from([reason]), reasons, "{value:?}");
    }
    Ok(())
}

#[tokio::test]
async fn an_extreme_of_one_day_has_a_day_and_no_clock() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let stub = StubSource::laboratory()?;
    let maximum = edited(&built, |composition| {
        let event = &mut composition["content"][0]["data"]["events"][0];
        event["_type"] = json!("INTERVAL_EVENT");
        event["width"] = json!({"_type": "DV_DURATION", "value": "PT1H"});
        event["math_function"] = openehr("144", "maximum");
    });
    let mut read = Vec::new();
    for composition in [&built, &maximum] {
        let (graph, refusals) = outcome(&[], &index, composition, &stub).await?;
        assert!(refusals.is_empty(), "{refusals:?}");
        let measured = rows(&graph, "measurement");
        let told = graph.report().unmapped_fields().iter();
        read.push((
            measured
                .iter()
                .filter(|row| row.cell("measurement_date").is_some())
                .count(),
            measured
                .iter()
                .filter(|row| row.cell("measurement_datetime").is_some())
                .count(),
            told.filter(|field| field.element().ends_with("/math_function"))
                .count(),
        ));
    }
    // The first analyte carries a time of its own; the second takes the time of the event.
    assert_eq!(vec![(2, 2, 0), (2, 1, 1)], read);
    Ok(())
}

#[tokio::test]
async fn what_is_left_out_is_counted_by_reason() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let stub = StubSource::laboratory()?;
    let other = edited(&built, |composition| {
        composition["content"][0]["subject"] =
            json!({"_type": "PARTY_RELATED", "relationship": openehr("6", "donor")});
    });
    let (graph, refusals) = outcome(&[], &index, &other, &stub).await?;
    assert!(refusals.is_empty(), "left out is no refusal: {refusals:?}");
    let reasons: BTreeSet<&str> = graph
        .report()
        .left_out()
        .keys()
        .map(|(_mapping, reason)| reason.as_str())
        .collect();
    assert_eq!(
        BTreeSet::from(["the entry is about someone other than the patient"]),
        reasons
    );
    assert_eq!(3, graph.report().left_out().values().sum::<u64>());
    Ok(())
}

/// A synthetic procedure whose careflow state is `state`.
fn procedure(state: &Value) -> Value {
    let text = |value: &str| json!({"_type": "DV_TEXT", "value": value});
    json!({
        "_type": "COMPOSITION",
        "name": text("Synthetic procedure report"),
        "archetype_node_id": "openEHR-EHR-COMPOSITION.report.v1",
        "content": [{
            "_type": "ACTION",
            "name": text("Synthetic procedure"),
            "archetype_node_id": "openEHR-EHR-ACTION.procedure.v1",
            "subject": {"_type": "PARTY_SELF"},
            "time": {"_type": "DV_DATE_TIME", "value": "2026-10-02T10:30:00Z"},
            "ism_transition": {"_type": "ISM_TRANSITION", "current_state": state},
            "description": {
                "_type": "ITEM_TREE", "name": text("Tree"), "archetype_node_id": "at0001",
                "items": [{
                    "_type": "ELEMENT", "name": text("Procedure name"),
                    "archetype_node_id": "at0002",
                    "value": {"_type": "DV_CODED_TEXT", "value": "Synthetic procedure",
                        "defining_code": {"_type": "CODE_PHRASE", "code_string": "SYN-PROC-1",
                            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "SNOMED"}}}
                }]
            }
        }]
    })
}

#[tokio::test]
async fn an_action_that_was_not_performed_writes_no_row() -> Result<(), Box<dyn Error>> {
    let index = WebTemplateIndex::build(&TemplateSource::opt14(KDS_PROZEDUR_OPT)?)?;
    let program = compiled(
        &set(&["medical_data/action/Procedure_v1.yml"], &[])?,
        &index,
    )?;
    let generation = composition(&template()?, &flat(&[], &[])?)?.generation();
    let stub = StubSource::laboratory()?;
    let aliases = VocabularyAliases::default();
    for (code, text, written) in [
        ("245", "active", 1),
        ("532", "completed", 1),
        ("524", "initial", 0),
        ("526", "planned", 0),
        ("527", "postponed", 0),
        ("528", "cancelled", 0),
        ("529", "scheduled", 0),
        ("530", "suspended", 0),
        ("531", "aborted", 0),
        ("533", "expired", 0),
    ] {
        let action = CanonicalComposition::new(
            procedure(&openehr(code, text)),
            KDS_PROZEDUR_TEMPLATE_ID,
            generation,
        );
        let (graph, refusals) = run(
            &program,
            &action,
            &index,
            &source()?,
            None,
            &seams(&stub, &aliases),
        )
        .await?
        .into_parts();
        assert_eq!(
            written,
            rows(&graph, "procedure_occurrence").len(),
            "{text}: {refusals:?}"
        );
    }
    Ok(())
}
