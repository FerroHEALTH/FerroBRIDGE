// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What v0.0.43 kept in the setting of care alone: the class of a visit and the category of an
//! administration, as a read, an update and the outbound feed give them.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use http::StatusCode;
use serde_json::Value;

use super::super::written::{about, shipped_facade};
use super::super::{
    Group, SUBJECT, annex_x, beside, composition_of, entry_row, get, group_named, matches,
    mount_rows, node_of,
};
use super::{
    SETTING, TEMPLATES, got, names_both, names_the_setting, not_carried, of_an_earlier_release,
    under,
};
use crate::facade::outbound::{put, sent};
use crate::facade::stub::{mount_read, mount_version_read};
use crate::facade::{Harness, VERSION_ONE};

/// The composition of `group` as v0.0.43 stored it: under the earlier version, without the entry
/// that only the present one has, and with the `setting` that somebody stated or nobody did.
fn with_setting(
    harness: &Harness,
    group: &Group,
    (code, is_stated): (&str, bool),
) -> Result<Value, Box<dyn Error>> {
    let composition = composition_of(harness, group).to_string();
    let mut held: Value = serde_json::from_str(&under(&composition, "v1.0.0"))?;
    let content = held["content"].as_array_mut().ok_or("the content")?;
    content.retain(|one| node_of(one, "openEHR-EHR-EVALUATION.reason_for_encounter.v1").is_none());
    if content.is_empty() {
        held.as_object_mut().ok_or("an object")?.remove("content");
    }
    let setting = &mut held["context"]["setting"]["defining_code"]["code_string"];
    assert!(setting.is_string(), "the setting is filled in");
    *setting = serde_json::json!(code);
    if is_stated {
        let filled = held["feeder_audit"]["feeder_system_item_ids"].as_array_mut();
        let filled = filled.ok_or("what was filled in")?;
        let before = filled.len();
        filled.retain(|one| one["id"] != SETTING);
        assert_eq!(before, filled.len() + 1, "the setting is among them");
    }
    Ok(held)
}

/// v0.0.43 kept the class of a visit and the category of an administration in the setting of
/// care. The present set reads neither from there, so each read names where the record says it. A
/// setting that nobody stated says nothing, and neither does it of a diagnosis.
#[tokio::test]
async fn a_stated_setting_of_an_earlier_release_is_named_and_a_filled_one_is_not()
-> Result<(), Box<dyn Error>> {
    for (name, setting, is_named) in [
        ("EHDSEncounter", ("232", true), true),
        ("EHDSEncounter", ("232", false), false),
        ("EHDSEncounter", ("225", true), false),
        ("EHDSMedicationAdministration", ("232", true), true),
        ("EHDSMedicationAdministration", ("238", true), true),
        ("EHDSMedicationAdministration", ("238", false), false),
        ("EHDSCondition", ("232", true), false),
    ] {
        let group = group_named(name)?;
        let harness = annex_x().await?;
        let held = with_setting(&harness, &group, setting)?;
        mount_rows(&harness.cdr, &[entry_row(&held, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &held).await;
        mount_version_read(&harness.cdr, VERSION_ONE, &held).await;
        let search = format!("{}?patient={SUBJECT}", group.resource_type);
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        let found = matches(&body);
        let found = &found.first().ok_or("one is found")?["resource"];
        let path = format!(
            "{}/{}",
            group.resource_type,
            found["id"].as_str().ok_or("an id")?
        );
        let mut answers = vec![(*found).clone()];
        for path in [path.clone(), format!("{path}/_history/1")] {
            let (status, body) = get(&harness, &path).await?;
            assert_eq!(StatusCode::OK, status, "{path}: {body}");
            answers.push(body);
        }
        for read in answers {
            assert_eq!(
                is_named,
                names_the_setting(&read),
                "{name} {setting:?}: {read}"
            );
            assert!(
                read["category"].is_null() || name == "EHDSCondition",
                "{read}"
            );
            let class = (setting.0 == "225").then_some("HH");
            assert_eq!(
                class,
                read["class"]["code"].as_str(),
                "{name} {setting:?}: {read}"
            );
        }
    }
    Ok(())
}

/// A visit of the earlier release that stands as an emergency or as care at home reads as that
/// from the setting of care, which an update has no place to correct in. So an update to another
/// class is refused and changes nothing, and one that says the same class is stored.
#[tokio::test]
async fn a_visit_never_reads_as_another_class_than_its_update_said() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    for code in ["EMER", "HH"] {
        let group = group_named("EHDSEncounter")?;
        let mut visit = about(group.resource, &format!("SYN-CLASS-{code}"));
        visit["meta"] = serde_json::json!({ "profile": [group.profile] });
        visit["class"]["code"] = serde_json::json!(code);
        let (status, stored) = beside::send(&old, "POST", "/Encounter", &visit).await?;
        assert_eq!(StatusCode::CREATED, status, "{stored}");
        let id = stored["id"].as_str().ok_or("an id")?.to_owned();
        visit["id"] = serde_json::json!(id);
        let path = format!("Encounter/{id}");
        let updated = format!("/{path}");

        let mut other = visit.clone();
        other["class"]["code"] = serde_json::json!("IMP");
        let (status, body) = beside::send(&now, "PUT", &updated, &other).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{code}: {body}");
        let said = body["issue"][0]["diagnostics"].as_str().ok_or("a text")?;
        assert!(said.contains("Encounter.class"), "{said}");
        assert!(names_both(&body, TEMPLATES[1]), "{body}");
        let (status, read) = got(&now, &path).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!("1", read["meta"]["versionId"], "nothing is changed: {read}");
        assert_eq!(code, read["class"]["code"], "{read}");

        visit["period"]["end"] = serde_json::json!("2026-09-04T12:00:00Z");
        let (status, body) = beside::send(&now, "PUT", &updated, &visit).await?;
        assert_eq!(StatusCode::OK, status, "{code}: {body}");
        assert!(!not_carried(&body).contains(&"Encounter.class"), "{body}");
        let (_, read) = got(&now, &path).await?;
        assert_eq!("2", read["meta"]["versionId"], "{read}");
        assert_eq!(code, read["class"]["code"], "{read}");
        assert_eq!(visit["period"], read["period"], "{read}");
    }
    Ok(())
}

/// Stores `visit` through `old` and returns it with the id it got, and its path.
async fn stored(old: &Arc<Facade>, mut visit: Value) -> Result<(Value, String), Box<dyn Error>> {
    let (status, body) = beside::send(old, "POST", "/Encounter", &visit).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let id = body["id"].as_str().ok_or("an id")?.to_owned();
    visit["id"] = serde_json::json!(id);
    Ok((visit, format!("Encounter/{id}")))
}

/// Asserts that a transaction which updates the visit at `path` to `visit` is refused at its
/// `fullUrl` for `element`, and that the record stays at its first version.
async fn refused_in_a_transaction(
    now: &Arc<Facade>,
    (path, visit): (&str, &Value),
    element: &str,
) -> Result<(), Box<dyn Error>> {
    let entry = "urn:uuid:7e4c2a52-0c2b-4b5e-9d5f-0a4d6c3b1e03";
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": entry,
            "resource": visit,
            "request": { "method": "PUT", "url": path }
        }]
    });
    let (status, body) = beside::send(now, "POST", "", &bundle).await?;
    assert_eq!(
        StatusCode::UNPROCESSABLE_ENTITY,
        status,
        "{element}: {body}"
    );
    let issue = &body["issue"][0];
    let said = issue["diagnostics"].as_str().ok_or("a text")?;
    assert!(said.contains(element), "{said}");
    let places = issue["location"].as_array().ok_or("a place")?;
    let named = places.iter().filter(|one| **one == entry).count();
    assert_eq!(1, named, "{body}");
    let (status, read) = got(now, path).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert_eq!("1", read["meta"]["versionId"], "nothing is changed: {read}");
    Ok(())
}

/// The record of a visit of the earlier release has no place that says it is still open, so an
/// update that says so is refused, by itself and in a transaction. Once the visit has an end, the
/// update is stored.
#[tokio::test]
async fn an_open_visit_of_an_earlier_release_is_refused_until_it_has_an_end()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    let group = group_named("EHDSEncounter")?;
    let mut visit = about(group.resource, "SYN-OPEN-VISIT");
    visit["meta"] = serde_json::json!({ "profile": [group.profile] });
    // The earlier release read every visit as finished, so it took one without an end as that.
    visit["period"] = serde_json::json!({ "start": "2026-09-01T08:00:00Z" });
    let (mut visit, path) = stored(&old, visit).await?;

    visit["status"] = serde_json::json!("in-progress");
    visit["period"]["start"] = serde_json::json!("2026-09-01T09:00:00Z");
    let updated = format!("/{path}");
    let (status, body) = beside::send(&now, "PUT", &updated, &visit).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(body.to_string().contains("Encounter.status"), "{body}");
    refused_in_a_transaction(&now, (&path, &visit), "Encounter.status").await?;

    visit["status"] = serde_json::json!("finished");
    visit["period"]["end"] = serde_json::json!("2026-09-03T12:00:00Z");
    let (status, body) = beside::send(&now, "PUT", &updated, &visit).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let (_, read) = got(&now, &path).await?;
    assert_eq!("2", read["meta"]["versionId"], "{read}");
    assert_eq!("finished", read["status"], "{read}");
    assert_eq!(visit["period"], read["period"], "{read}");
    Ok(())
}

/// A transaction that updates an emergency of the earlier release to an admission is refused as
/// the update by itself is, and says which entry it is about.
#[tokio::test]
async fn a_transaction_that_gives_a_visit_another_class_is_refused_at_its_entry()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, now) = shipped_facade(&cdr).await?;
    let old = of_an_earlier_release(&cdr, &now).await?;
    let group = group_named("EHDSEncounter")?;
    let mut visit = about(group.resource, "SYN-CLASS-IN-A-TRANSACTION");
    visit["meta"] = serde_json::json!({ "profile": [group.profile] });
    visit["class"]["code"] = serde_json::json!("EMER");
    let (mut visit, path) = stored(&old, visit).await?;
    visit["class"]["code"] = serde_json::json!("IMP");
    refused_in_a_transaction(&now, (&path, &visit), "Encounter.class").await
}

/// The outbound feed sends no tag, so an administration whose category stands in the setting of
/// care says so in a note.
#[tokio::test]
async fn an_administration_that_goes_out_says_where_its_category_stands()
-> Result<(), Box<dyn Error>> {
    for (is_stated, notes) in [(true, 1), (false, 0)] {
        let group = group_named("EHDSMedicationAdministration")?;
        let harness = annex_x().await?;
        let held = with_setting(&harness, &group, ("238", is_stated))?;
        let Some(bundle) = sent(harness, &serde_json::from_value(held)?).await? else {
            return Ok(());
        };
        let sent = put(&bundle, group.resource_type);
        let [administration] = sent.as_slice() else {
            return Err(format!("one administration: {bundle}").into());
        };
        let told = administration.to_string().matches(SETTING).count();
        assert_eq!(notes, told, "{administration}");
    }
    Ok(())
}
