// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Patient/[id]/$summary` over a record kept in other templates than
//! FerroBRIDGE's patient summary: what is listed, what is named, and what
//! the record itself states (no specification governs which compositions a
//! summary reads: our own design).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::crosswalk::patient_summary::EPS_COMPOSITION;
use http::StatusCode;
use wiremock::MockServer;

use super::UID;
use super::composition;
use super::get;
use super::harness;
use super::mount_record;
use super::mount_terminology;
use super::of_kind;
use super::section;
use super::summary_app;
use crate::facade::call;
use crate::facade::stub::COMPLETE;
use crate::facade::stub::INCOMPLETE;
use crate::facade::stub::mount_drafts;
use crate::facade::stub::mount_latest;
use crate::facade::stub::mount_version_read;
use crate::facade::stub::mount_versions;

/// The entry of the archetype `archetype` the synthetic patient summary
/// holds.
fn entry(archetype: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    composition()?["content"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|section| section["items"].as_array().into_iter().flatten())
        .find(|entry| entry["archetype_node_id"] == archetype)
        .cloned()
        .ok_or_else(|| format!("no {archetype}").into())
}

/// The archetype of a problem or diagnosis.
const PROBLEM: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// The archetype of a risk of an adverse reaction.
const ALLERGY: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// A composition of another template, named "Consultation", holding
/// `entries` under no section.
fn consultation(entries: &[serde_json::Value]) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut whole = composition()?;
    whole["name"]["value"] = "Consultation".into();
    whole["archetype_node_id"] = "openEHR-EHR-COMPOSITION.encounter.v1".into();
    whole["archetype_details"]["archetype_id"]["value"] =
        "openEHR-EHR-COMPOSITION.encounter.v1".into();
    whole["archetype_details"]["template_id"]["value"] = "synthetic_consultation.v1".into();
    whole["uid"]["value"] = "5a1c3e20-0000-4000-8000-000000003106::ferrobridge.example::1".into();
    whole["content"] = entries.into();
    Ok(whole)
}

/// The summary of a record of `compositions`, asked with `query`; `None`
/// when the profile packages are not fetched.
async fn summary_of(
    compositions: &[serde_json::Value],
    query: &str,
) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(None);
    };
    mount_terminology(&term).await;
    mount_record(&harness.cdr, compositions).await;
    let (status, body) = call(
        summary_app(&harness.facade),
        get(&format!("/fhir/Patient/{UID}/$summary{query}"))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(Some(body))
}

/// The narrative of the section of `body` coded `code`.
fn narrative<'a>(body: &'a serde_json::Value, code: &str) -> Result<&'a str, Box<dyn Error>> {
    Ok(section(body, code).ok_or("the section")?["text"]["div"]
        .as_str()
        .ok_or("a narrative")?)
}

#[tokio::test]
async fn a_diagnosis_recorded_outside_the_summary_template_is_in_the_summary()
-> Result<(), Box<dyn Error>> {
    let record = [consultation(&[entry(PROBLEM)?])?];
    let Some(body) = summary_of(&record, "").await? else {
        return Ok(());
    };
    let conditions = of_kind(&body, "Condition");
    let [condition] = conditions.as_slice() else {
        return Err(format!("{} conditions", conditions.len()).into());
    };
    assert_eq!(condition["code"]["coding"][0]["code"], "38341003");
    let narrative = narrative(&body, "11450-4")?;
    assert!(
        narrative.contains("1 entry from: Consultation, 2026-10-01."),
        "{narrative}"
    );
    // Where the entry comes from stands in no entry (#3442).
    for (code, status) in [("11450-4", "additional"), ("48765-2", "generated")] {
        assert_eq!(
            status,
            section(&body, code).ok_or(code)?["text"]["status"],
            "{code}: {body}"
        );
    }
    super::emit("server-summary-ips-elsewhere", &body)?;
    Ok(())
}

/// A diagnosis sent without a date stands in a record whose start is the moment
/// of receipt, and the summary shows no such date (#3346).
#[tokio::test]
async fn a_diagnosis_sent_without_a_date_shows_none() -> Result<(), Box<dyn Error>> {
    const RECEIVED: &str = "2026-12-26T09:15:42.318204517Z";
    let mut held = consultation(&[entry(PROBLEM)?])?;
    held["context"]["start_time"]["value"] = RECEIVED.into();
    held["feeder_audit"] = serde_json::json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"},
        "feeder_system_item_ids": [{
            "_type": "DV_IDENTIFIER", "issuer": "bridge", "id": "/context/start_time",
            "type": "defaulted"
        }],
        "feeder_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge",
            "time": {"_type": "DV_DATE_TIME", "value": RECEIVED}
        }
    });
    let Some(body) = summary_of(&[held], "").await? else {
        return Ok(());
    };
    assert_eq!(1, of_kind(&body, "Condition").len());
    let narrative = narrative(&body, "11450-4")?;
    assert!(
        narrative.contains("1 entry from: Consultation, with no date."),
        "{narrative}"
    );
    assert!(!narrative.contains("2026-12-26"), "{narrative}");
    Ok(())
}

/// A draft says nothing for its author yet: the summary lists the finished
/// version below it, and names what only a draft holds (#3248).
#[tokio::test]
async fn a_draft_is_named_and_the_finished_version_below_one_is_listed()
-> Result<(), Box<dyn Error>> {
    let below = "5a1c3e20-0000-4000-8000-000000003248::ferrobridge.example::1";
    let over = "5a1c3e20-0000-4000-8000-000000003248::ferrobridge.example::2";
    let alone = "5a1c3e20-0000-4000-8000-000000003249::ferrobridge.example::1";
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_terminology(&term).await;
    mount_record(&harness.cdr, &[]).await;
    mount_drafts(&harness.cdr, &[over, alone], 1).await;
    mount_versions(&harness.cdr, &[(below, COMPLETE), (over, INCOMPLETE)]).await;
    let mut finished = consultation(&[entry(PROBLEM)?])?;
    finished["uid"]["value"] = below.into();
    mount_version_read(&harness.cdr, below, &finished).await;
    let mut correction = consultation(&[entry(ALLERGY)?])?;
    correction["uid"]["value"] = over.into();
    mount_version_read(&harness.cdr, over, &correction).await;
    let mut draft = consultation(&[entry(ALLERGY)?])?;
    draft["uid"]["value"] = alone.into();
    mount_version_read(&harness.cdr, alone, &draft).await;
    let (status, body) = call(
        summary_app(&harness.facade),
        get(&format!("/fhir/Patient/{UID}/$summary"))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, of_kind(&body, "Condition").len(), "{body}");
    assert!(of_kind(&body, "AllergyIntolerance").is_empty(), "{body}");
    let allergies = narrative(&body, "48765-2")?;
    assert!(
        allergies.contains("1 entry is in a draft its author has not finished"),
        "{allergies}"
    );
    // The correction of the finished one is told of where the two hold an entry.
    for held in [allergies, narrative(&body, "11450-4")?] {
        assert!(
            held.contains("1 document of the record has a newer version that is not finished"),
            "{held}"
        );
    }
    Ok(())
}

/// Neither an inactive document nor the complete version below it is listed (#3867).
#[tokio::test]
async fn an_inactive_document_is_named_and_not_listed() -> Result<(), Box<dyn Error>> {
    let below = "5a1c3e20-0000-4000-8000-000000003867::ferrobridge.example::1";
    let inactive = "5a1c3e20-0000-4000-8000-000000003867::ferrobridge.example::2";
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(());
    };
    mount_terminology(&term).await;
    mount_record(&harness.cdr, &[]).await;
    mount_latest(&harness.cdr, &[(inactive, "800")], 1).await;
    mount_versions(&harness.cdr, &[(below, COMPLETE), (inactive, "800")]).await;
    for uid in [below, inactive] {
        let mut allergy = consultation(&[entry(ALLERGY)?])?;
        allergy["uid"]["value"] = uid.into();
        mount_version_read(&harness.cdr, uid, &allergy).await;
    }
    let (status, body) = call(
        summary_app(&harness.facade),
        get(&format!("/fhir/Patient/{UID}/$summary"))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(of_kind(&body, "AllergyIntolerance").is_empty(), "{body}");
    let allergies = narrative(&body, "48765-2")?;
    for said in [
        "1 entry is in a document marked as no longer valid for use",
        "look in the record itself",
    ] {
        assert!(allergies.contains(said), "{said}: {allergies}");
    }
    assert!(!allergies.contains("draft"), "{allergies}");
    assert!(!body.to_string().contains("nilknown"), "{body}");
    Ok(())
}

/// A status in words breaks the required binding of R4, and an allergy without a
/// clinical status breaks `ait-1`: neither keeps the summary from being served,
/// in FerroBRIDGE's own template and in another one.
#[tokio::test]
async fn a_status_in_words_never_keeps_the_summary_from_its_reader() -> Result<(), Box<dyn Error>> {
    for (archetype, kind, code, node) in [
        (ALLERGY, "AllergyIntolerance", "48765-2", "at0063"),
        (ALLERGY, "AllergyIntolerance", "48765-2", "at0130"),
        (PROBLEM, "Condition", "11450-4", "at0073"),
    ] {
        let words = serde_json::json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
            "archetype_node_id": node,
            "value": { "_type": "DV_TEXT", "value": "Refuted" }
        });
        let put = |held: &mut serde_json::Value| -> Result<(), Box<dyn Error>> {
            let items = held["data"]["items"].as_array_mut().ok_or("the items")?;
            items.retain(|item| item["archetype_node_id"] != node);
            items.push(words.clone());
            Ok(())
        };
        let mut elsewhere = entry(archetype)?;
        put(&mut elsewhere)?;
        let mut own = composition()?;
        for held in own["content"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter_map(|section| section["items"].as_array_mut())
            .flatten()
            .filter(|held| held["archetype_node_id"] == archetype)
        {
            put(held)?;
        }
        for record in [consultation(&[elsewhere])?, own] {
            let Some(body) = summary_of(&[record], "").await? else {
                return Ok(());
            };
            let listed = of_kind(&body, kind);
            let quoted = if node == "at0130" {
                assert!(listed.is_empty(), "{node}: {body}");
                narrative(&body, code)?.to_owned()
            } else {
                let resource = listed.first().ok_or("the entry is listed")?;
                assert!(resource["verificationStatus"].is_null(), "{resource}");
                resource["note"].to_string()
            };
            assert!(quoted.contains("Refuted"), "{node}: {quoted}");
        }
    }
    Ok(())
}

/// "No known allergy" recorded as the substance of an adverse reaction risk,
/// SNOMED CT 716186003, is an entry of the allergies: the IPS guide 2.0.1
/// "Empty Sections and Missing Data" asks for the coded entry.
#[tokio::test]
async fn no_known_allergy_recorded_as_a_coded_entry_is_that_entry() -> Result<(), Box<dyn Error>> {
    let mut none = entry(ALLERGY)?;
    let substance = &mut none["data"]["items"][0]["value"];
    substance["value"] = "No known allergy".into();
    substance["defining_code"]["code_string"] = "716186003".into();
    let Some(body) = summary_of(&[consultation(&[none])?], "").await? else {
        return Ok(());
    };
    let allergies = of_kind(&body, "AllergyIntolerance");
    let [allergy] = allergies.as_slice() else {
        return Err(format!("{} allergies", allergies.len()).into());
    };
    assert_eq!(
        allergy["code"]["coding"][0]["system"],
        "http://snomed.info/sct"
    );
    assert_eq!(allergy["code"]["coding"][0]["code"], "716186003");
    let held = section(&body, "48765-2").ok_or("the allergies")?;
    assert_eq!(1, held["entry"].as_array().map_or(0, Vec::len), "{held}");
    assert!(held.get("emptyReason").is_none(), "{held}");
    Ok(())
}

/// A composition whose global exclusion states that no adverse reaction is
/// known.
fn excluding() -> Result<serde_json::Value, Box<dyn Error>> {
    let mut stated = entry(ALLERGY)?;
    let archetype = "openEHR-EHR-EVALUATION.exclusion_global.v1";
    stated["archetype_node_id"] = archetype.into();
    stated["archetype_details"]["archetype_id"]["value"] = archetype.into();
    stated["data"]["items"] = serde_json::json!([{
        "_type": "ELEMENT",
        "name": { "_type": "DV_CODED_TEXT", "value": "Global exclusion of adverse reactions",
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": "at0007" } },
        "archetype_node_id": "at0002",
        "value": { "_type": "DV_TEXT", "value": "No known history of adverse reactions" }
    }]);
    consultation(&[stated])
}

// NOTE: FHIR R4 `list-empty-reason`: `nilknown` is "a positive statement by a clinical user"; draft EEHRxF Annex IV
// asks `as-text` where the information is available only as unstructured text.
#[tokio::test]
async fn a_stated_exclusion_is_quoted_and_is_the_reason_of_its_section()
-> Result<(), Box<dyn Error>> {
    for (query, reason) in [
        (String::new(), "nilknown"),
        (format!("?profile={EPS_COMPOSITION}"), "as-text"),
    ] {
        let Some(body) = summary_of(&[excluding()?], &query).await? else {
            return Ok(());
        };
        let held = section(&body, "48765-2").ok_or("the allergies")?;
        assert_eq!(held["emptyReason"]["coding"][0]["code"], reason, "{held}");
        let narrative = narrative(&body, "48765-2")?;
        assert!(
            narrative.contains("No known history of adverse reactions")
                && narrative.contains("Consultation, 2026-10-01"),
            "{narrative}"
        );
        let problems = section(&body, "11450-4").ok_or("the problems")?;
        assert_ne!(
            problems["emptyReason"]["coding"][0]["code"], reason,
            "the statement is about allergies alone: {problems}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_entry_the_summary_cannot_list_is_named_and_never_nothing_recorded()
-> Result<(), Box<dyn Error>> {
    let mut older = entry(ALLERGY)?;
    let archetype = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v1";
    older["archetype_node_id"] = archetype.into();
    older["archetype_details"]["archetype_id"]["value"] = archetype.into();
    let Some(body) = summary_of(&[consultation(&[older])?], "").await? else {
        return Ok(());
    };
    let held = section(&body, "48765-2").ok_or("the allergies")?;
    assert_eq!(held["emptyReason"]["coding"][0]["code"], "unavailable");
    let narrative = narrative(&body, "48765-2")?;
    assert!(
        narrative.contains("1 more entry is in the record and not in this summary")
            && narrative.contains(archetype),
        "{narrative}"
    );
    assert!(!narrative.contains("Nothing is recorded"), "{narrative}");
    assert!(
        !narrative.contains("Penicillin"),
        "it is named by archetype, never by value: {narrative}"
    );
    Ok(())
}

#[tokio::test]
async fn a_medication_action_no_section_places_is_named_in_both_sections()
-> Result<(), Box<dyn Error>> {
    let action = entry("openEHR-EHR-ACTION.medication.v1")?;
    let Some(body) = summary_of(&[consultation(&[action])?], "").await? else {
        return Ok(());
    };
    assert_eq!(0, of_kind(&body, "MedicationStatement").len());
    assert_eq!(0, of_kind(&body, "Immunization").len());
    for code in ["10160-0", "11369-6"] {
        let narrative = narrative(&body, code)?;
        assert!(
            narrative.contains("without saying whether it is a medicine or a vaccine"),
            "{code}: {narrative}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_problem_held_twice_with_no_proof_shows_both_sources() -> Result<(), Box<dyn Error>> {
    let record = [composition()?, consultation(&[entry(PROBLEM)?])?];
    let Some(body) = summary_of(&record, "").await? else {
        return Ok(());
    };
    assert_eq!(2, of_kind(&body, "Condition").len());
    let narrative = narrative(&body, "11450-4")?;
    for source in ["Patient summary, 2026-10-01", "Consultation, 2026-10-01"] {
        assert!(narrative.contains(source), "{source}: {narrative}");
    }
    Ok(())
}

#[tokio::test]
async fn a_device_type_never_had_is_quoted_and_is_no_statement_of_no_devices()
-> Result<(), Box<dyn Error>> {
    const DEVICE: &str = "openEHR-EHR-EVALUATION.device_summary.v0";
    let mut never = entry(ALLERGY)?;
    never["archetype_node_id"] = DEVICE.into();
    never["archetype_details"]["archetype_id"]["value"] = DEVICE.into();
    never["data"]["items"] = serde_json::json!([
        {
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "Device type" },
            "archetype_node_id": "at0020",
            "value": { "_type": "DV_TEXT", "value": "Cardiac pacemaker" }
        },
        {
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "Status" },
            "archetype_node_id": "at0002",
            "value": { "_type": "DV_CODED_TEXT", "value": "Never",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                    "code_string": "at0003" } }
        }
    ]);
    let Some(body) = summary_of(&[consultation(&[never])?], "").await? else {
        return Ok(());
    };
    let held = section(&body, "46264-8").ok_or("the devices")?;
    assert_eq!(
        held["emptyReason"]["coding"][0]["code"], "unavailable",
        "no pacemaker is not no device: {held}"
    );
    let narrative = narrative(&body, "46264-8")?;
    assert!(
        narrative.contains("Cardiac pacemaker: Never"),
        "{narrative}"
    );
    Ok(())
}
