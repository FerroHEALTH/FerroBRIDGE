// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The class of a visit and the category of an administration.
//!
//! No published map pairs either with a concept of the openEHR `setting`
//! group, so the record keeps what the sender coded and the setting says
//! nothing about it.

use std::error::Error;

use http::StatusCode;

use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::groups::group_encounter;
use super::groups::group_medication_administration;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::serve;

/// The code system of the R4 encounter classes.
const ACT_CODE: &str = "http://terminology.hl7.org/CodeSystem/v3-ActCode";

/// Asserts that the record of `group` has the setting the openEHR
/// terminology names "other care".
async fn assert_other_care(group: &Group, of: &str) -> Result<(), Box<dyn Error>> {
    let composition = composition_of(&annex_x().await?, group);
    let setting = &composition["context"]["setting"];
    assert_eq!(
        Some("238"),
        setting["defining_code"]["code_string"].as_str(),
        "{of}"
    );
    assert_eq!(Some("other care"), setting["value"].as_str(), "{of}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_class_comes_back_as_its_sender_coded_it() -> Result<(), Box<dyn Error>> {
    for (system, code) in [
        (ACT_CODE, "AMB"),
        (ACT_CODE, "IMP"),
        (ACT_CODE, "EMER"),
        (ACT_CODE, "HH"),
        (ACT_CODE, "VR"),
        ("http://example.org/fhir/CodeSystem/site-class", "day-care"),
    ] {
        let mut group = group_encounter();
        group.resource["class"] = serde_json::json!({ "system": system, "code": code });
        assert_other_care(&group, code).await?;
        let read = serve(&group).await?;
        assert_eq!(Some(system), read["class"]["system"].as_str(), "{read}");
        assert_eq!(Some(code), read["class"]["code"].as_str(), "{read}");
        assert!(read["class"]["extension"].is_null(), "{read}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_category_comes_back_as_its_sender_coded_it() -> Result<(), Box<dyn Error>> {
    const CATEGORY: &str = "http://terminology.hl7.org/CodeSystem/medication-admin-category";
    for code in ["inpatient", "outpatient", "community"] {
        let mut group = group_medication_administration();
        group.resource["category"] =
            serde_json::json!({ "coding": [{ "system": CATEGORY, "code": code }] });
        assert_other_care(&group, code).await?;
        let read = serve(&group).await?;
        let coding = &read["category"]["coding"][0];
        assert_eq!(Some(CATEGORY), coding["system"].as_str(), "{read}");
        assert_eq!(Some(code), coding["code"].as_str(), "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn a_setting_says_a_class_only_where_the_two_mean_the_same() -> Result<(), Box<dyn Error>> {
    // openEHR terminology, group `setting`, the codes a record without a class may hold.
    for (setting, class) in [
        ("225", Some("HH")),
        ("227", Some("EMER")),
        ("228", None),
        ("229", None),
        ("230", None),
        ("231", None),
        ("232", None),
        ("233", None),
        ("234", None),
        ("235", None),
        ("236", None),
        ("237", None),
        ("802", None),
        ("238", None),
    ] {
        let group = group_named("EHDSEncounter")?;
        let harness = annex_x().await?;
        let mut composition = composition_of(&harness, &group);
        // NOTE: openEHR RM EHR IM, COMPOSITION.content is absent or not empty.
        composition
            .as_object_mut()
            .ok_or("the composition is an object")?
            .remove("content");
        composition["context"]["setting"]["defining_code"]["code_string"] = setting.into();
        mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &composition).await;
        let (status, body) = get(&harness, "Encounter?patient=Patient/p-1").await?;
        assert_eq!(StatusCode::OK, status, "{setting}: {body}");
        let found = matches(&body);
        let read = &found.first().ok_or("the visit")?["resource"]["class"];
        assert_eq!(class, read["code"].as_str(), "{setting}: {read}");
        assert_eq!(
            class.map(|_| ACT_CODE),
            read["system"].as_str(),
            "{setting}: {read}"
        );
        assert_eq!(
            class.is_none().then_some("unknown"),
            read["extension"][0]["valueCode"].as_str(),
            "{setting}: {read}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_class_in_words_takes_no_code_of_the_setting() -> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSEncounter")?;
    for (setting, value) in [("225", "home"), ("238", "other care")] {
        let harness = annex_x().await?;
        let mut composition = composition_of(&harness, &group);
        composition["context"]["setting"]["value"] = value.into();
        composition["context"]["setting"]["defining_code"]["code_string"] = setting.into();
        let class = composition
            .pointer_mut("/content/0/data/items/0/value")
            .and_then(|value| value.as_object_mut())
            .ok_or("the class of the visit")?;
        class.remove("mappings");
        class.insert(String::from("value"), "Day care".into());
        mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &composition).await;
        let (status, body) = get(&harness, "Encounter?patient=Patient/p-1").await?;
        assert_eq!(StatusCode::OK, status, "{setting}: {body}");
        let found = matches(&body);
        let read = &found.first().ok_or("the visit")?["resource"]["class"];
        assert_eq!(Some("Day care"), read["display"].as_str(), "{read}");
        assert!(read["code"].is_null(), "{setting}: {read}");
        assert!(read["extension"].is_null(), "{setting}: {read}");
    }
    Ok(())
}
