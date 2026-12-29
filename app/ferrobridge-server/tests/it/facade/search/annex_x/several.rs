// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Several texts of one list that end in one text of the record: each stands
//! in it, in the order sent, and reads back (#3215).

use std::error::Error;

use super::Group;
use super::ensure;
use super::group_named;
use super::serve;

/// The groups whose resource takes a note the archetype has one text for.
const NOTED: [&str; 9] = [
    "EHDSAllergyIntolerance",
    "EHDSCarePlan",
    "EHDSCondition",
    "EHDSDeviceUse",
    "EHDSImmunisation",
    "EHDSMedicationAdministration",
    "EHDSMedicationUse",
    "EHDSProcedure",
    "EHDSServiceRequest",
];

/// Returns the group `name` whose resource holds `elements` beside its own.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn with(name: &str, elements: &[(&str, serde_json::Value)]) -> Result<Group, Box<dyn Error>> {
    let mut group = group_named(name)?;
    for (element, value) in elements {
        group.resource[*element] = value.clone();
    }
    Ok(group)
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_course_that_is_reduced_keeps_every_step() -> Result<(), Box<dyn Error>> {
    // R4 dosage-definitions.html, Dosage.sequence: "the order in which the dosage
    // instructions should be applied", whatever place each has in the list.
    let group = with(
        "EHDSMedicationUse",
        &[(
            "dosage",
            serde_json::json!([
                { "sequence": 2, "text": "then 20 mg once a day" },
                { "sequence": 1, "text": "40 mg once a day for 5 days" }
            ]),
        )],
    )?;
    let read = serve(&group).await?;
    assert_eq!(
        serde_json::json!([{
            "text": "step 1: 40 mg once a day for 5 days\nstep 2: then 20 mg once a day"
        }]),
        read["dosage"],
        "{read}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_route_of_one_dosage_is_never_the_route_of_both() -> Result<(), Box<dyn Error>> {
    // The order has one text and one route for all its dosages, so each dosage
    // names its own route in the text and the order holds none.
    let oral = serde_json::json!({ "text": "1 tablet", "route": { "text": "Oral" } });
    let bare = serde_json::json!({ "text": "Apply at night" });
    let (tablet, ointment) = ("1 tablet, route: Oral", "Apply at night, route not stated");
    for (dosages, text) in [
        (
            [oral.clone(), bare.clone()],
            format!("{tablet}\n{ointment}"),
        ),
        ([bare, oral], format!("{ointment}\n{tablet}")),
    ] {
        let read = serve(&with("EHDSMedicationUse", &[("dosage", dosages.into())])?).await?;
        assert_eq!(
            serde_json::json!([{ "text": text }]),
            read["dosage"],
            "{read}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn dose_steps_by_one_route_keep_it() -> Result<(), Box<dyn Error>> {
    let step = |text: &str| serde_json::json!({ "text": text, "route": { "text": "Oral" } });
    let steps = serde_json::json!([step("40 mg once a day"), step("then 20 mg once a day")]);
    let read = serve(&with("EHDSMedicationUse", &[("dosage", steps)])?).await?;
    assert_eq!(
        "40 mg once a day\nthen 20 mg once a day", read["dosage"][0]["text"],
        "{read}"
    );
    assert_eq!("Oral", read["dosage"][0]["route"]["text"], "{read}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn every_note_of_a_resource_is_kept_in_its_order() -> Result<(), Box<dyn Error>> {
    let mut failed = Vec::new();
    for name in NOTED {
        let notes = serde_json::json!([
            { "text": "The first synthetic note" },
            { "text": "The second synthetic note" }
        ]);
        let read = match serve(&with(name, &[("note", notes)])?).await {
            Ok(read) => read,
            Err(error) => {
                failed.push(format!("{name}: {error}"));
                continue;
            }
        };
        let kept = ensure(
            read["note"][0]["text"] == "The first synthetic note\nThe second synthetic note",
            || format!("the notes read back as {}", read["note"]),
        );
        failed.extend(kept.err().map(|error| format!("{name}: {error}")));
    }
    assert!(failed.is_empty(), "{failed:#?}");
    Ok(())
}

/// Returns the laboratory group whose result holds `elements` beside its own.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn result_with(elements: &[(&str, serde_json::Value)]) -> Result<Group, Box<dyn Error>> {
    let mut group = group_named("EHDSLaboratoryObservation")?;
    let result = group.resource["contained"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|contained| contained["resourceType"] == "Observation")
        .ok_or("the report contains its result")?;
    for (element, value) in elements {
        result[*element] = value.clone();
    }
    Ok(group)
}

/// Returns the number of `value` in the unit of the synthetic result.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bound(value: u32) -> serde_json::Value {
    serde_json::json!({
        "value": value, "unit": "mg/dL", "system": "http://unitsofmeasure.org", "code": "mg/dL"
    })
}

/// Returns the quantity of the analyte in the composition of `group`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn quantity(group: &Group) -> Result<serde_json::Value, Box<dyn Error>> {
    let harness = super::annex_x().await?;
    let composition = super::composition_of(&harness, group);
    let analyte = super::node_of(&composition, group.archetype).ok_or("the analyte is written")?;
    analyte["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| &item["value"])
        .find(|value| value["_type"] == "DV_QUANTITY")
        .cloned()
        .ok_or_else(|| format!("no quantity in {analyte}").into())
}

/// A flag of HL7's interpretation codes.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn flag(code: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
            "code": code
        }],
        "text": text
    })
}

#[tokio::test]
async fn one_flag_of_a_result_is_its_code_and_its_status() -> Result<(), Box<dyn Error>> {
    // openEHR normal_statuses has HH.
    let sent = serde_json::json!([flag("HH", "Critically high")]);
    let group = result_with(&[("interpretation", sent.clone())])?;
    let read = serve(&group).await?;
    assert_eq!(sent, read["interpretation"], "{read}");
    let harness = super::annex_x().await?;
    let composition = super::composition_of(&harness, &group);
    let analyte = super::node_of(&composition, group.archetype).ok_or("the analyte is written")?;
    let held = super::node_of(analyte, "at0004").ok_or("the flag is written")?;
    assert_eq!("DV_CODED_TEXT", held["value"]["_type"], "{held}");
    let value = quantity(&group).await?;
    assert_eq!("HH", value["normal_status"]["code_string"], "{value}");
    Ok(())
}

#[tokio::test]
async fn several_flags_where_the_template_holds_one_code_refuse() -> Result<(), Box<dyn Error>> {
    // R4 Observation.interpretation is 0..*, and at0004 of KDS_Laborbericht is one code.
    let critical = flag("HH", "Critically high");
    let rising = flag("U", "Rising");
    for sent in [
        serde_json::json!([critical, rising]),
        serde_json::json!([rising, critical]),
    ] {
        let group = result_with(&[("interpretation", sent)])?;
        let refused = lost(group.context, group.resource).await;
        assert!(
            refused.as_ref().is_err_and(|error| error
                .to_string()
                .starts_with("interpretation: Observation.interpretation[0] and Observation.interpretation[1]")),
            "{refused:?}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_range_of_a_group_is_never_the_normal_range_of_this_patient() -> Result<(), Box<dyn Error>>
{
    // R4 Observation.referenceRange.appliesTo and age say for whom a range is.
    let women = serde_json::json!([{ "text": "Women" }]);
    let men = serde_json::json!([{ "text": "Men" }]);
    let ranges = serde_json::json!([
        { "low": bound(120), "high": bound(200), "appliesTo": women },
        { "low": bound(130), "high": bound(220), "appliesTo": men }
    ]);
    let value = quantity(&result_with(&[("referenceRange", ranges)])?).await?;
    assert!(value["normal_range"].is_null(), "{value}");
    let held: Vec<(&str, f64, f64)> = value["other_reference_ranges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|range| {
            Some((
                range["meaning"]["value"].as_str()?,
                range["range"]["lower"]["magnitude"].as_f64()?,
                range["range"]["upper"]["magnitude"].as_f64()?,
            ))
        })
        .collect();
    assert_eq!(
        vec![("Women", 120.0, 200.0), ("Men", 130.0, 220.0)],
        held,
        "each range whole and under its meaning: {value}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn two_ranges_that_name_nobody_are_refused_and_never_made_one() -> Result<(), Box<dyn Error>>
{
    // "from 130" and "up to 200" of two ranges are no range of anybody.
    let group = result_with(&[(
        "referenceRange",
        serde_json::json!([{ "low": bound(130) }, { "high": bound(200) }]),
    )])?;
    let harness = super::annex_x().await?;
    let loaded = harness
        .facade
        .programs()
        .by_context(group.context)
        .cloned()
        .ok_or("the context compiled")?;
    let document: fhir_types::codec::Value = serde_json::from_value(group.resource)?;
    let built = ferrobridge_server::facade::engine::inbound(
        loaded.program(),
        loaded.index(),
        &document,
        "2026-09-15T09:00:00Z",
        &super::settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(crate::facade::BASE_URL)?,
    );
    assert!(
        matches!(
            built,
            Err(fhirconnect::engine::traverse::error::EngineError::SeveralInOne { .. })
        ),
        "{built:?}"
    );
    Ok(())
}

/// What the write of `resource` under `context` says it would lose, or the
/// refusal of the engine.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn lost(context: &str, resource: serde_json::Value) -> Result<Vec<String>, Box<dyn Error>> {
    let harness = super::annex_x().await?;
    let loaded = harness
        .facade
        .programs()
        .by_context(context)
        .cloned()
        .ok_or("the context compiled")?;
    let document: fhir_types::codec::Value = serde_json::from_value(resource)?;
    let built = ferrobridge_server::facade::engine::inbound(
        loaded.program(),
        loaded.index(),
        &document,
        "2026-09-15T09:00:00Z",
        &super::settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(crate::facade::BASE_URL)?,
    )?;
    let missing = fhirconnect::engine::kept::missing(
        loaded.program(),
        (&document, &fhirconnect::engine::seam::NoReferences),
        (built.arrived(), built.displaced()),
    );
    // An element no value came from may come back all the same, as the time of a result that is the
    // time of its report does.
    let back = ferrobridge_server::facade::engine::outbound(
        loaded.program(),
        loaded.index(),
        built.value(),
        (
            &fhirconnect::engine::seam::identity::DerivedIdentity,
            &fhirconnect::engine::library::request::Standing::default(),
        ),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(crate::facade::BASE_URL)?,
    )?;
    let missing = fhirconnect::engine::kept::settled::settled(
        missing,
        (&document, &[]),
        (back.value(), back.created()),
    );
    Ok(missing
        .iter()
        .filter(|missing| missing.weight() == fhirconnect::engine::kept::Weight::Meaning)
        .map(|missing| missing.path().to_owned())
        .collect())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_range_that_loses_for_whom_it_is_refuses_the_write() -> Result<(), Box<dyn Error>> {
    let normal = serde_json::json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/referencerange-meaning", "code": "normal"
    }], "text": "Normal Range"});
    let women = serde_json::json!([{ "text": "Women" }]);
    let age = serde_json::json!({ "low": {
        "value": 18, "unit": "a", "system": "http://unitsofmeasure.org", "code": "a"
    }});
    for (range, element) in [
        (
            serde_json::json!({ "high": bound(200), "type": normal, "appliesTo": women }),
            "referenceRange[0].appliesTo",
        ),
        (
            serde_json::json!({
                "high": bound(200), "appliesTo": women, "age": age, "text": "Women from 18"
            }),
            "referenceRange[0].age",
        ),
    ] {
        let group = result_with(&[("referenceRange", serde_json::json!([range]))])?;
        let found = lost(group.context, group.resource).await?;
        assert!(
            found.iter().any(|path| path.contains(element)),
            "{element} is named: {found:?}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_words_of_a_range_without_limits_are_kept_beside_one_with_limits()
-> Result<(), Box<dyn Error>> {
    let group = result_with(&[(
        "referenceRange",
        serde_json::json!([
            { "low": bound(120), "high": bound(200), "text": "120 to 200" },
            { "text": "Lower after a meal" }
        ]),
    )])?;
    let harness = super::annex_x().await?;
    let composition = super::composition_of(&harness, &group);
    let analyte = super::node_of(&composition, group.archetype).ok_or("the analyte is written")?;
    let comments: Vec<&str> = analyte["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "at0003")
        .filter_map(|item| item["value"]["value"].as_str())
        .collect();
    // R4 Observation.referenceRange.text is a range, so the comment says that it is one (#3744).
    assert_eq!(
        vec!["Reference range: Lower after a meal"],
        comments,
        "{analyte}"
    );
    let value = quantity(&group).await?;
    assert_eq!(
        Some(200.0),
        value["normal_range"]["upper"]["magnitude"].as_f64(),
        "{value}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_range_in_words_reads_as_a_range_beside_the_limits_and_the_note()
-> Result<(), Box<dyn Error>> {
    let limits = serde_json::json!({ "low": bound(120), "high": bound(200) });
    let words = serde_json::json!({ "text": "Lower after a meal" });
    let group = result_with(&[
        ("referenceRange", serde_json::json!([limits, words])),
        ("note", serde_json::json!([{ "text": "Synthetic remark" }])),
    ])?;
    let read = serve(&group).await?;
    let ranges = read["referenceRange"].as_array().ok_or("the ranges")?;
    let [limits, words] = ranges.as_slice() else {
        return Err(format!("two ranges, not {ranges:?}").into());
    };
    assert_eq!(Some(200.0), limits["high"]["value"].as_f64(), "{read}");
    assert!(limits["text"].is_null(), "{read}");
    assert_eq!(serde_json::json!({ "text": "Lower after a meal" }), *words);
    assert_eq!(
        serde_json::json!([{ "text": "Synthetic remark" }]),
        read["note"]
    );
    assert_eq!(
        Vec::<String>::new(),
        lost(group.context, group.resource).await?
    );
    Ok(())
}

#[tokio::test]
async fn an_allergy_of_two_categories_is_stored_with_neither() -> Result<(), Box<dyn Error>> {
    // R4 AllergyIntolerance.category is 0..*, at0120 of adverse_reaction_risk.v2 one code.
    for (sent, held) in [
        (serde_json::json!(["food"]), Some("at0121")),
        (serde_json::json!(["medication"]), Some("at0122")),
        (serde_json::json!(["environment"]), Some("at0123")),
        (serde_json::json!(["food", "food"]), Some("at0121")),
        (serde_json::json!(["food", "medication"]), None),
        (serde_json::json!(["medication", "food"]), None),
        (serde_json::json!(["food", "environment"]), None),
        (serde_json::json!(["environment", "biologic"]), None),
    ] {
        let mut group = group_named("EHDSAllergyIntolerance")?;
        group.resource["category"] = sent.clone();
        let harness = super::annex_x().await?;
        let composition = super::composition_of(&harness, &group);
        let category = super::node_of(&composition, "at0120")
            .and_then(|element| element["value"]["defining_code"]["code_string"].as_str());
        assert_eq!(held, category, "{sent}: {composition}");
        let refused = lost(group.context, group.resource).await?;
        assert!(refused.is_empty(), "{sent}: {refused:?}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_report_keeps_the_first_identifier_in_use() -> Result<(), Box<dyn Error>> {
    let identifier = |value: &str, used: &str| {
        serde_json::json!({
            "use": used,
            "system": "http://example.org/fhir/sid/ferrobridge-lab-reports",
            "value": value
        })
    };
    let old = identifier("synthetic-report-old", "old");
    let report = identifier("synthetic-report-0001", "official");
    let accession = identifier("synthetic-accession-0001", "secondary");
    for sent in [
        serde_json::json!([report, accession]),
        serde_json::json!([old, report, accession]),
        serde_json::json!([report, old]),
    ] {
        let mut group = group_named("EHDSLaboratoryObservation")?;
        group.resource["identifier"] = sent.clone();
        let harness = super::annex_x().await?;
        let composition = super::composition_of(&harness, &group);
        let held = composition["context"]["other_context"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["archetype_node_id"] == "at0002")
            .ok_or("the report's identifier is written")?;
        assert_eq!("synthetic-report-0001", held["value"]["value"], "{sent}");
        let refused = lost(group.context, group.resource).await?;
        assert!(refused.is_empty(), "{sent}: {refused:?}");
    }
    // None of them is the current one, and the record would hold the last alone.
    let mut group = group_named("EHDSLaboratoryObservation")?;
    let older = identifier("synthetic-report-older", "old");
    group.resource["identifier"] = serde_json::json!([old, older]);
    let refused = lost(group.context, group.resource).await;
    assert!(
        refused.as_ref().is_err() || refused.as_ref().is_ok_and(|named| !named.is_empty()),
        "{refused:?}"
    );
    Ok(())
}
