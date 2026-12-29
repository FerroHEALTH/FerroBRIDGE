// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two medicines that share a code, such as two strengths with the one code of their class
//! (#3728), and what an update keeps of the first.
//!
//! No specification says when two sets of codes name one thing: our own design. Every value here
//! is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;
use serde_json::json;

use super::medicines::order_at;
use super::parts::medicine;
use super::parts::sent;
use super::parts::told;

/// The system of the codes a medicine has of its own.
const OWN: &str = "http://snomed.info/sct";

/// The system of the codes of a class of medicines.
const CLASS: &str = "http://www.whocc.no/atc";

/// Names the medicine `words` with `codes`, each a system and a code.
fn named(words: &str, codes: &[(&str, &str)]) -> Value {
    let codings: Vec<Value> = codes
        .iter()
        .map(|(system, code)| json!({"system": system, "code": code}))
        .collect();
    json!({"coding": codings, "text": words})
}

/// Gives the medicine of the order `node` its words and its codes. CKM `medication_order.v3` at0070
/// is "Medication item".
fn rename(node: &mut Value, words: &str, codes: &[(&str, &str)]) -> bool {
    let phrase = |(system, code): &(&str, &str)| {
        json!({"_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": system}})
    };
    if node["archetype_node_id"] == "at0070" {
        let mappings: Vec<Value> = (codes.iter().skip(1))
            .map(|code| json!({"_type": "TERM_MAPPING", "match": "=", "target": phrase(code)}))
            .collect();
        node["value"] = json!({"_type": "DV_CODED_TEXT", "value": words,
            "defining_code": codes.first().map(phrase)});
        if !mappings.is_empty() {
            node["value"]["mappings"] = Value::Array(mappings);
        }
        return true;
    }
    match node {
        Value::Object(members) => members.values_mut().any(|one| rename(one, words, codes)),
        Value::Array(items) => items.iter_mut().any(|one| rename(one, words, codes)),
        _ => false,
    }
}

/// Updates the medicine that `stood`, its words and its codes, with one that `now` names, and
/// holds that what no read shows of the first stands as `stays` says.
async fn changed(
    stood: (&str, &[(&str, &str)]),
    now: (&str, &[(&str, &str)]),
    stays: bool,
) -> Result<(), Box<dyn Error>> {
    let (harness, mut composition, group) = medicine().await?;
    let at = order_at(&composition).ok_or("the order")?;
    let items = composition.pointer_mut(&format!("{at}/activities/0/description/items"));
    let items = items.ok_or("the items of the order")?;
    assert!(rename(items, stood.0, stood.1), "a medicine with a code");
    let answered = sent((harness, composition, group), |statement| {
        statement["contained"][0]["code"] = named(now.0, now.1);
    })
    .await?;
    let committed = answered.committed().await?.to_string();
    for held in ["at0150", "at0047", "Invented guidance"] {
        assert_eq!(
            stays,
            committed.contains(held),
            "{held}, {stood:?} and {now:?}: {committed}"
        );
    }
    let gone = told(&answered, "total daily amount");
    let is_gone_told = gone
        .iter()
        .any(|(text, _)| text.contains("no longer in the record"));
    assert_eq!(!stays, is_gone_told, "{}", answered.body());
    Ok(())
}

#[tokio::test]
async fn another_strength_with_the_code_of_the_same_class_keeps_no_amount()
-> Result<(), Box<dyn Error>> {
    changed(
        ("Synthetol 50 mg", &[(OWN, "111000001"), (CLASS, "X01XX01")]),
        (
            "Synthetol 100 mg",
            &[(OWN, "111000002"), (CLASS, "X01XX01")],
        ),
        false,
    )
    .await
}

#[tokio::test]
async fn another_strength_in_words_under_the_one_code_keeps_no_amount() -> Result<(), Box<dyn Error>>
{
    changed(
        ("Synthetol 50 mg", &[(CLASS, "X01XX01")]),
        ("Synthetol 100 mg", &[(CLASS, "X01XX01")]),
        false,
    )
    .await
}

#[tokio::test]
async fn a_medicine_that_gets_one_more_code_keeps_everything() -> Result<(), Box<dyn Error>> {
    changed(
        ("Synthetol 50 mg", &[(OWN, "111000001")]),
        ("Synthetol 50 mg", &[(OWN, "111000001"), (CLASS, "X01XX01")]),
        true,
    )
    .await
}

/// `500 mg` and `500 microgram` differ in the unit alone, and `1.000` can be one and a thousand: what
/// cannot be judged is another medicine, and the client is told.
#[tokio::test]
async fn a_strength_with_another_unit_or_an_unclear_number_keeps_no_amount()
-> Result<(), Box<dyn Error>> {
    for (stood, now) in [
        ("Synthetol 500 mg", "Synthetol 500 microgram"),
        ("Synthetol 1000 mg", "Synthetol tablet 1.000 mg"),
    ] {
        let code: &[(&str, &str)] = &[(OWN, "111000001")];
        changed((stood, code), (now, code), false).await?;
    }
    Ok(())
}

/// A strength is compared by what it says, so another way to write it, or a name that leaves it out,
/// makes no other medicine.
#[tokio::test]
async fn a_strength_that_is_written_otherwise_keeps_everything() -> Result<(), Box<dyn Error>> {
    for (stood, now) in [
        ("Synthetol 0,5 mg", "Synthetol tablet 0.50 mg"),
        ("Synthetol 1000 mg", "Synthetol tablet 1 g"),
        ("Synthetol", "Synthetol 500 mg"),
    ] {
        let code: &[(&str, &str)] = &[(OWN, "111000001")];
        changed((stood, code), (now, code), true).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_medicine_whose_name_is_written_otherwise_keeps_everything() -> Result<(), Box<dyn Error>>
{
    changed(
        ("Synthetol 50 mg", &[(OWN, "111000001")]),
        ("SYNTHETOL tablet 50mg", &[(OWN, "111000001")]),
        true,
    )
    .await
}
