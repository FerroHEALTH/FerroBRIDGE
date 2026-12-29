// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The number of the order of a medicine, which a read shows in `basedOn`: what an update that
//! leaves it out says, and that the name of a record is never stored as one.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;
use serde_json::json;

use super::annex_x_stored;
use super::caller::Caller;
use super::group_named;
use super::medicines::order_at;
use super::parts::as_read;
use super::parts::medicine;
use super::parts::sent;
use super::parts::tells_what_went;
use super::parts::told;
use super::shared::Holds;
use super::shared::sent_preferring;
use super::shared::stored;

#[tokio::test]
async fn an_update_that_leaves_the_order_out_names_its_number() -> Result<(), Box<dyn Error>> {
    let answered = sent(medicine().await?, |_| ()).await?;
    let committed = answered.committed().await?.to_string();
    assert!(!committed.contains("SYN-ORDER"), "{committed}");
    assert!(committed.contains("Invented guidance"), "{committed}");
    let names = ["number of the order"];
    tells_what_went(&answered, &names, "MedicationStatement.basedOn");
    let advice = told(&answered, "send the element to keep it");
    assert_eq!(1, advice.len(), "{}", answered.body());
    Ok(())
}

#[tokio::test]
async fn the_number_of_an_order_is_not_asked_for_another_medicine() -> Result<(), Box<dyn Error>> {
    let answered = sent(medicine().await?, |statement| {
        statement["contained"][0]["code"] = json!({ "coding": [{
            "system": "http://snomed.info/sct", "code": "387207008"
        }] });
    })
    .await?;
    let committed = answered.committed().await?.to_string();
    assert!(!committed.contains("SYN-ORDER"), "{committed}");
    let number = told(&answered, "number of the order");
    assert_eq!(1, number.len(), "{}", answered.body());
    let advice = told(&answered, "send the element");
    assert!(advice.is_empty(), "{advice:?}");
    Ok(())
}

#[tokio::test]
async fn the_number_of_the_order_before_that_comes_with_another_medicine_is_told()
-> Result<(), Box<dyn Error>> {
    let another = |statement: &mut Value, order: &Value| {
        statement["contained"][0]["code"] = json!({ "coding": [{
            "system": "http://snomed.info/sct", "code": "387207008"
        }] });
        statement["basedOn"] = order.clone();
    };
    for (is_old, words) in [(true, "SYN-ORDER"), (false, "SYN-OTHER")] {
        let (stood, read) = as_read(medicine().await?).await?;
        let mut order = read["basedOn"].clone();
        if !is_old {
            order[0]["identifier"]["value"] = json!(words);
        }
        let answered = sent(stood, |statement| another(statement, &order)).await?;
        let committed = answered.committed().await?.to_string();
        assert!(
            committed.contains(words),
            "it is stored as sent: {committed}"
        );
        let check = told(&answered, "check that it belongs to what is named now");
        assert_eq!(usize::from(is_old), check.len(), "{}", answered.body());
    }
    Ok(())
}

#[tokio::test]
async fn the_links_and_the_source_of_a_medicine_go_with_it() -> Result<(), Box<dyn Error>> {
    for is_another in [true, false] {
        let (harness, mut stood, group) = medicine().await?;
        let at = order_at(&stood).ok_or("the order")?;
        let order = stood.pointer_mut(&at).ok_or("the order")?;
        order["links"] = json!([{
            "_type": "LINK",
            "meaning": { "_type": "DV_TEXT", "value": "indication" },
            "type": { "_type": "DV_TEXT", "value": "problem" },
            "target": { "_type": "DV_EHR_URI", "value": "ehr:/compositions/SYN-DIAGNOSIS" }
        }]);
        order["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS", "system_id": "SYN-PHARMACY"
            },
            "originating_system_item_ids": [{
                "_type": "DV_IDENTIFIER", "id": "SYN-PRESCRIPTION"
            }]
        });
        let answered = sent((harness, stood, group), |statement| {
            if is_another {
                statement["contained"][0]["code"] = json!({ "coding": [{
                    "system": "http://snomed.info/sct", "code": "387207008"
                }] });
            } else {
                statement["note"] = json!([{ "text": "Taken with breakfast" }]);
            }
        })
        .await?;
        let committed = answered.committed().await?.to_string();
        for held in ["SYN-DIAGNOSIS", "SYN-PRESCRIPTION"] {
            assert_eq!(!is_another, committed.contains(held), "{held}: {committed}");
        }
        for name in [
            "links to other entries",
            "source and number in another system",
        ] {
            let gone = told(&answered, name);
            assert_eq!(usize::from(is_another), gone.len(), "{}", answered.body());
        }
    }
    Ok(())
}

/// Returns the texts of the notes of `resource`.
fn notes(resource: &Value) -> Vec<&str> {
    let notes = resource["note"].as_array().into_iter().flatten();
    notes.filter_map(|note| note["text"].as_str()).collect()
}

#[tokio::test]
async fn a_client_that_asks_for_nothing_reads_what_its_update_took_out()
-> Result<(), Box<dyn Error>> {
    const GONE: &str = "FerroBRIDGE: this update took out of the record: number of the order. The version before it still holds what went.";
    const HELD: &str = "FerroBRIDGE: the record still holds beside this update: clinician guidance";
    let (harness, stood, group) = medicine().await?;
    let over = (Caller::Open, harness, stood, group);
    let answered = sent_preferring("return=representation", over, |statement| {
        statement["note"] = json!([{ "text": "Taken with breakfast" }]);
    })
    .await?;
    let shown = answered.body();
    assert_eq!("MedicationStatement", shown["resourceType"], "{shown}");
    let texts = notes(shown);
    assert!(texts.contains(&GONE), "{texts:?}");
    assert!(texts.iter().any(|text| text.starts_with(HELD)), "{texts:?}");
    let text = shown["note"].to_string();
    for value in ["SYN-ORDER", "Invented guidance"] {
        assert!(!text.contains(value), "no value is told: {text}");
    }

    // No read has the note, and one that comes back is stored as no comment.
    let committed = answered.committed().await?;
    let (harness, _, group) = medicine().await?;
    let (stood, read) = as_read((harness, committed, group)).await?;
    let is_told = |text: &&str| text.contains("this update");
    assert!(!notes(&read).iter().any(is_told), "{read}");
    let again = sent(stood, |statement| {
        *statement = read;
        statement["note"] = shown["note"].clone();
    })
    .await?;
    let committed = again.committed().await?.to_string();
    assert!(committed.contains("Taken with breakfast"), "{committed}");
    assert!(!committed.contains("this update took out"), "{committed}");
    Ok(())
}

#[tokio::test]
async fn an_order_without_a_number_gets_none_when_it_is_sent_back() -> Result<(), Box<dyn Error>> {
    const ENTRY: &str = "0b7d5c3e-0000-4000-8000-000000000002";
    for is_back in [true, false] {
        let harness = annex_x_stored().await?;
        let group = group_named("EHDSMedicationUse")?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        let at = order_at(&stood).ok_or("the order")?;
        let order = stood.pointer_mut(&at).ok_or("the order")?;
        order["uid"] = json!({ "_type": "HIER_OBJECT_ID", "value": ENTRY });
        let (stood, read) = as_read((harness, stood, group)).await?;
        let named = read["basedOn"].to_string();
        assert!(named.contains(ENTRY), "the entry names the order: {read}");
        let answered = sent(stood, |statement| {
            if is_back {
                *statement = read;
            }
        })
        .await?;
        let committed = answered.committed().await?;
        let order = committed.pointer(&at).ok_or("the order")?;
        assert_eq!(order["uid"]["value"], ENTRY, "{order}");
        assert!(
            !order["protocol"].to_string().contains("at0004"),
            "no number: {order}"
        );
        tells_what_went(&answered, &[], "");
    }
    Ok(())
}
