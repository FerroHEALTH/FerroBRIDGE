// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What another application recorded in a slot that a shipped template keeps open, such as the
//! structured directions of an order: the template has no node for it, so no read shows it, and an
//! update keeps it while it is true and names it when it goes (#3676).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;
use serde_json::json;

use super::Group;
use super::annex_x_stored;
use super::group_named;
use super::medicines::order_at;
use super::parts::as_read;
use super::parts::diagnosis;
use super::parts::element;
use super::parts::list;
use super::parts::sent;
use super::parts::tells_what_went;
use super::parts::told;
use super::shared::Holds;
use super::shared::stored;
use crate::facade::Harness;

/// CKM `therapeutic_direction.v1`, for the slot `at0177` of `medication_order.v3`.
const DIRECTIONS: &str = "openEHR-EHR-CLUSTER.therapeutic_direction.v1";

/// Words that stand in the slot and that no answer holds.
const WORDS: &str = "Invented structured directions";

/// A change of a medicine, with the element that names what went.
type Change<'a> = (&'a dyn Fn(&mut Value), &'a str);

/// Returns the cluster `archetype` with one text.
fn cluster(archetype: &str) -> Value {
    json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "A name a person typed" },
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        },
        "items": [element("at0067", &json!({ "_type": "DV_TEXT", "value": WORDS }))]
    })
}

/// Returns a stored medicine with structured directions in the slot of its order.
async fn directed() -> Result<(Harness, Value, Group), Box<dyn Error>> {
    let harness = annex_x_stored().await?;
    let group = group_named("EHDSMedicationUse")?;
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    let at = order_at(&stood).ok_or("the order")?;
    let items = format!("{at}/activities/0/description/items");
    list(&mut stood, &items)?.push(cluster(DIRECTIONS));
    Ok((harness, stood, group))
}

#[tokio::test]
async fn structured_directions_stay_beside_another_change_and_are_told()
-> Result<(), Box<dyn Error>> {
    let answered = sent(directed().await?, |statement| {
        statement["note"] = json!([{ "text": "Taken with breakfast" }]);
    })
    .await?;
    let committed = answered.committed().await?.to_string();
    assert!(committed.contains("Taken with breakfast"), "{committed}");
    assert_eq!(1, committed.matches(WORDS).count(), "{committed}");
    tells_what_went(&answered, &[], "");
    let held = told(&answered, "still holds therapeutic direction");
    assert_eq!(1, held.len(), "{}", answered.body());
    let answer = answered.body().to_string();
    for typed in [WORDS, "A name a person typed"] {
        assert!(!answer.contains(typed), "no value is told: {answer}");
    }
    Ok(())
}

#[tokio::test]
async fn structured_directions_go_with_an_old_dosage_and_with_another_medicine()
-> Result<(), Box<dyn Error>> {
    let changes: [Change<'_>; 2] = [
        (
            &|statement| statement["dosage"][0]["text"] = json!("Half a tablet twice a day"),
            "MedicationStatement.dosage",
        ),
        (
            &|statement| {
                statement["contained"][0]["code"] = json!({ "coding": [{
                    "system": "http://snomed.info/sct", "code": "387207008"
                }] });
            },
            "MedicationStatement",
        ),
    ];
    for (change, at) in changes {
        let answered = sent(directed().await?, change).await?;
        let committed = answered.committed().await?.to_string();
        assert!(!committed.contains(WORDS), "{at}: {committed}");
        tells_what_went(&answered, &["therapeutic direction"], at);
    }
    Ok(())
}

#[tokio::test]
async fn what_says_the_old_dosage_in_a_specialised_archetype_or_as_a_timing_goes_with_it()
-> Result<(), Box<dyn Error>> {
    const DAILY: &str = "R/2026-10-01T08:00:00Z/P1D";
    for is_new in [true, false] {
        let harness = annex_x_stored().await?;
        let group = group_named("EHDSMedicationUse")?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        let at = order_at(&stood).ok_or("the order")?;
        let special = cluster("openEHR-EHR-CLUSTER.therapeutic_direction-synthetic.v1");
        list(&mut stood, &format!("{at}/activities/0/description/items"))?.push(special);
        let activity = stood.pointer_mut(&format!("{at}/activities/0"));
        activity.ok_or("the activity")?["timing"] = json!({
            "_type": "DV_PARSABLE", "value": DAILY, "formalism": "ISO8601"
        });
        let answered = sent((harness, stood, group), |statement| {
            if is_new {
                statement["dosage"][0]["text"] = json!("Half a tablet twice a day");
            } else {
                statement["note"] = json!([{ "text": "Taken with breakfast" }]);
            }
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        for held in [WORDS, DAILY] {
            assert_eq!(!is_new, committed.contains(held), "{held}: {committed}");
        }
        let names: &[&str] = if is_new {
            &["therapeutic direction-synthetic", "timing"]
        } else {
            &[]
        };
        tells_what_went(&answered, names, "MedicationStatement.dosage");
    }
    Ok(())
}

#[tokio::test]
async fn a_medicine_that_comes_back_as_it_was_read_keeps_them_and_says_nothing()
-> Result<(), Box<dyn Error>> {
    let (stood, read) = as_read(directed().await?).await?;
    let answered = sent(stood, |statement| *statement = read).await?;
    let committed = answered.committed().await?.to_string();
    assert_eq!(1, committed.matches(WORDS).count(), "{committed}");
    for words in ["still holds", "no longer in the record"] {
        let told = told(&answered, words);
        assert!(told.is_empty(), "{words}: {told:?}");
    }
    Ok(())
}

#[tokio::test]
async fn any_other_slot_of_an_entry_is_kept_alike() -> Result<(), Box<dyn Error>> {
    // CKM problem_diagnosis.v1 at0043 is "Specific details", a slot for any archetype.
    let details = cluster("openEHR-EHR-CLUSTER.synthetic_details.v1");
    for (code, stays) in [("73211009", false), ("", true)] {
        let stood = diagnosis(std::slice::from_ref(&details), false).await?;
        let answered = sent(stood, |condition| {
            condition["onsetDateTime"] = json!("2026-01-12");
            if !code.is_empty() {
                condition["code"] = json!({ "coding": [{
                    "system": "http://snomed.info/sct", "code": code
                }] });
            }
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        assert_eq!(stays, committed.contains(WORDS), "{code}: {committed}");
        let words = if stays {
            "still holds synthetic details"
        } else {
            "the record held synthetic details"
        };
        assert_eq!(1, told(&answered, words).len(), "{}", answered.body());
    }
    Ok(())
}
