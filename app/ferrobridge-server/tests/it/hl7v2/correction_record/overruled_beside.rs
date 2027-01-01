// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a client added beside a value that it left as it was, what the laboratory adds to its own
//! result, and results that are no number or stand twice in their report.
//!
//! HL7 table 0085 has `F` repeat a final result and `C` replace one. What stands of another
//! author after a repeated `F` is our own design (#3766).

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::ehr::Policy;
use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::{CHLORIDE, Laboratory, Oru, POTASSIUM, SODIUM};

/// What the sender is told of a result that somebody else changed.
const CHANGED: &str = "somebody else changed";

/// What a client writes beside the value.
pub(super) const NOTE: &str = "Synthetic note of a client";

/// What the laboratory writes beside its result.
const REMARK: &str = "Synthetic remark of the laboratory";

/// The potassium alone, as the laboratory first reported it.
pub(super) const ALONE: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "F")],
    ..OBSERVED
};

/// The message `ORU-2` with `results`, of the OBX-11 `status`.
const fn next<'a>(results: &'a [(&'a str, &'a str, &'a str)], status: &'a str) -> Oru<'a> {
    Oru {
        control: "ORU-2",
        minute: 20,
        status,
        results,
        ..OBSERVED
    }
}

/// Clears each time below `value`.
fn clear_times(value: &mut Value) {
    match value {
        Value::String(text) if text.parse::<jiff::Timestamp>().is_ok() => text.clear(),
        Value::Array(items) => items.iter_mut().for_each(clear_times),
        Value::Object(members) => members.values_mut().for_each(clear_times),
        _ => {}
    }
}

/// Writes the note of the client into the `result`.
pub(super) fn annotate(result: &mut Value) {
    result["note"] = json!([{ "text": NOTE }]);
}

/// Flags the `result` as the client does.
fn flag(result: &mut Value) {
    result["interpretation"] = json!([{ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
        "code": "HH",
        "display": "Critical high"
    }] }]);
}

impl Laboratory {
    /// Opens a laboratory that sent `first`, whose potassium a client changed with `edit`.
    pub(super) async fn open_edited(
        first: Oru<'_>,
        edit: fn(&mut Value),
    ) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(laboratory) = Self::open().await? else {
            return Ok(None);
        };
        laboratory.accepted(first).await?;
        laboratory.potassium_edited(edit).await?;
        Ok(Some(laboratory))
    }

    /// Returns the one report as the CDR has it, without its times: a fraction of a second can
    /// read as the value a case looks for.
    pub(super) async fn as_stored(&self) -> Result<String, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        let mut report = row[0].clone();
        clear_times(&mut report);
        Ok(report.to_string())
    }

    /// Sends `message` as it is and returns the answer.
    async fn answered(&self, message: &str) -> Result<String, Box<dyn Error>> {
        self.serving.send(message.as_bytes()).await
    }
}

#[tokio::test]
async fn a_final_result_that_comes_again_leaves_the_note_of_a_client() -> Result<(), Box<dyn Error>>
{
    let whole = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "140", "F"),
        (CHLORIDE, "101", "F"),
    ];
    let messages: [&[(&str, &str, &str)]; 2] = [&[(POTASSIUM, "5.4", "F")], &whole];
    for results in messages {
        let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
            return Ok(());
        };
        assert!(laboratory.as_stored().await?.contains(NOTE));
        let (code, ack) = laboratory.send(next(results, "F")).await?;
        assert_eq!("AA", code, "{ack}");
        assert!(
            laboratory.as_stored().await?.contains(NOTE),
            "{} results: {ack}",
            results.len()
        );
        assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    }
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_comes_again_leaves_the_flag_of_a_client() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, flag).await? else {
        return Ok(());
    };
    let before = laboratory.as_stored().await?;
    assert!(before.contains("Critical high"), "{before}");
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "F")], "F"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(before, laboratory.as_stored().await?, "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_with_the_value_that_stands_says_that_the_note_of_a_client_went()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "C")], "C"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!laboratory.as_stored().await?.contains(NOTE), "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_new_remark_of_the_laboratory_is_stored_after_a_client_changed_the_value()
-> Result<(), Box<dyn Error>> {
    let change = |result: &mut Value| result["valueQuantity"]["value"] = json!(4.5);
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, change).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            comment: REMARK,
            ..next(&[(POTASSIUM, "5.4", "F")], "F")
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(stands.contains(REMARK), "{stands}");
    assert!(
        stands.contains("5.4") && !stands.contains("4.5"),
        "the remark is about the value of the laboratory: {stands}"
    );
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_new_remark_of_the_laboratory_stands_beside_the_note_of_a_client()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            comment: REMARK,
            ..next(&[(POTASSIUM, "5.4", "F")], "F")
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(stands.contains(REMARK), "{stands}");
    assert!(stands.contains(NOTE), "{stands}");
    Ok(())
}

/// Every final message after the first leaves the note too, and only a correction takes it away.
/// One with another remark in the place of the first is refused, as in any report.
#[tokio::test]
async fn a_second_addition_leaves_the_note_of_a_client_as_well() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let results: &[(&str, &str, &str)] = &[(POTASSIUM, "5.4", "F")];
    for (control, minute, comment, flag, code) in [
        ("ORU-2", 20, REMARK, "", "AA"),
        ("ORU-3", 30, REMARK, "H", "AA"),
        ("ORU-5", 32, "Another synthetic remark", "H", "AE"),
    ] {
        let remarked = Oru {
            control,
            minute,
            comment,
            ..next(results, "F")
        };
        let flagged = format!("|mmol/L||{flag}|||F|");
        let message = remarked.message().replace("|mmol/L|||||F|", &flagged);
        assert!(message.contains(&flagged), "{message}");
        let ack = laboratory.answered(&message).await?;
        assert!(ack.contains(&format!("MSA|{code}|")), "{ack}");
        let stands = laboratory.as_stored().await?;
        assert!(
            stands.contains(REMARK) && stands.contains(NOTE),
            "{control}: {stands}"
        );
        assert_eq!(code == "AA", ack.contains(CHANGED), "{ack}");
    }
    let corrects = Oru {
        control: "ORU-4",
        minute: 40,
        ..next(&[(POTASSIUM, "5.4", "C")], "C")
    };
    let (code, ack) = laboratory.send(corrects).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!laboratory.as_stored().await?.contains(NOTE), "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

/// The result of the laboratory with its first value, analysed again under another observer
/// (OBX-16, OBX-19), is no other result.
#[tokio::test]
async fn a_final_result_of_another_observer_leaves_what_a_client_wrote()
-> Result<(), Box<dyn Error>> {
    let change = |result: &mut Value| result["valueQuantity"]["value"] = json!(4.5);
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, change).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            observer: "OBS-2^Observer^Otto^^^^^^NORTHLAB",
            ..next(&[(POTASSIUM, "5.4", "F")], "F")
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(
        stands.contains("\"magnitude\":4.5") && !stands.contains("\"magnitude\":5.4"),
        "{ack} {stands}"
    );
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_confirms_a_changed_value_leaves_the_note_beside_it()
-> Result<(), Box<dyn Error>> {
    let edit = |result: &mut Value| {
        result["valueQuantity"]["value"] = json!(4.5);
        annotate(result);
    };
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, edit).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "4.5", "F")], "F"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(stands.contains("4.5"), "{stands}");
    assert!(stands.contains(NOTE), "{ack} {stands}");
    Ok(())
}

/// HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands.
#[tokio::test]
async fn a_new_remark_leaves_the_flag_and_the_range_that_the_message_leaves_empty()
-> Result<(), Box<dyn Error>> {
    let edit = |result: &mut Value| {
        flag(result);
        let limit = |value: f64| {
            json!({"value": value, "unit": "mmol/L", "system": "http://unitsofmeasure.org",
                "code": "mmol/L"})
        };
        result["referenceRange"] = json!([{"low": limit(3.25), "high": limit(5.25)}]);
    };
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, edit).await? else {
        return Ok(());
    };
    let before = laboratory.as_stored().await?;
    for theirs in ["Critical high", "3.25", "5.25"] {
        assert!(before.contains(theirs), "{theirs}: {before}");
    }
    let (code, ack) = laboratory
        .send(Oru {
            comment: REMARK,
            ..next(&[(POTASSIUM, "5.4", "F")], "F")
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    for kept in ["Critical high", "3.25", "5.25", REMARK] {
        assert!(stands.contains(kept), "{kept}: {ack} {stands}");
    }
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_flag_of_the_laboratory_takes_the_place_of_that_of_a_client() -> Result<(), Box<dyn Error>>
{
    let edit = |result: &mut Value| {
        flag(result);
        annotate(result);
    };
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, edit).await? else {
        return Ok(());
    };
    let message = next(&[(POTASSIUM, "5.4", "F")], "F").message();
    let flagged = message.replace("|mmol/L|||||F|", "|mmol/L||H|||F|");
    assert_ne!(message, flagged, "the message has a flag");
    let ack = laboratory.answered(&flagged).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(!stands.contains("Critical high"), "{ack} {stands}");
    assert!(stands.contains(NOTE), "{stands}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_of_the_range_alone_takes_the_place_of_a_change() -> Result<(), Box<dyn Error>>
{
    let change = |result: &mut Value| result["valueQuantity"]["value"] = json!(4.5);
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, change).await? else {
        return Ok(());
    };
    let message = next(&[(POTASSIUM, "5.4", "C")], "C").message();
    let ranged = message.replace("|mmol/L|||||C|", "|mmol/L|3.25-5.25||||C|");
    assert_ne!(message, ranged, "the message has a range");
    let ack = laboratory.answered(&ranged).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(
        stands.contains("5.25") && !stands.contains("\"magnitude\":4.5"),
        "{stands}"
    );
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_of_the_only_result_of_a_report_takes_the_place_of_a_change()
-> Result<(), Box<dyn Error>> {
    let change = |result: &mut Value| result["valueQuantity"]["value"] = json!(4.5);
    let Some(laboratory) = Laboratory::open_edited(ALONE, change).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "C")], "C"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(
        stands.contains("5.4") && !stands.contains("4.5"),
        "{stands}"
    );
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_of_the_unit_alone_takes_the_place_of_a_change() -> Result<(), Box<dyn Error>>
{
    let change = |result: &mut Value| result["valueQuantity"]["value"] = json!(4.5);
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, change).await? else {
        return Ok(());
    };
    let message = next(&[(POTASSIUM, "5.4", "C")], "C").message();
    let ack = laboratory
        .answered(&message.replace("mmol/L", "meq/L"))
        .await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(
        stands.contains("meq/L") && !stands.contains("4.5"),
        "{stands}"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_test_that_stands_twice_is_never_passed_over()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = Oru {
        results: &[(POTASSIUM, "5.4", "F"), (POTASSIUM, "5.0", "F")],
        ..OBSERVED
    };
    let under = |message: String| {
        let one = message.replace("^LN||5.4|", "^LN|1|5.4|");
        one.replace("^LN||5.0|", "^LN|2|5.0|")
    };
    let ack = laboratory.answered(&under(first.message())).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    laboratory
        .potassium_edited(|result| {
            if result["valueQuantity"]["value"] == json!(5.4) {
                result["valueQuantity"]["value"] = json!(4.5);
            }
        })
        .await?;
    let correction = next(&[(POTASSIUM, "5.4", "C")], "C").message();
    let ack = laboratory.answered(&under(correction)).await?;
    let stands = laboratory.as_stored().await?;
    let is_stored = stands.contains("5.4") && !stands.contains("4.5");
    assert!(
        ack.contains("MSA|AE|") || is_stored,
        "it is stored or refused: {ack} {stands}"
    );
    Ok(())
}

/// Returns the message of `oru` with its first result as a text.
fn worded(oru: Oru<'_>) -> String {
    oru.message()
        .replacen("|NM|", "|ST|", 1)
        .replacen("|mmol/L|", "||", 1)
}

#[tokio::test]
async fn a_text_that_nobody_changed_comes_again_without_a_word() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = Oru {
        results: &[(POTASSIUM, "clear", "F"), (SODIUM, "140", "F")],
        ..OBSERVED
    };
    let ack = laboratory.answered(&worded(first)).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    // The client changes nothing of the text, and the update is a version all the same.
    laboratory
        .potassium_edited(|result| {
            assert_eq!(json!("clear"), result["valueString"], "{result}");
        })
        .await?;
    let again = next(&[(POTASSIUM, "clear", "F")], "F");
    let ack = laboratory.answered(&worded(again)).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!ack.contains(CHANGED), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_changed_text_gives_way_to_a_correction_and_to_nothing_else() -> Result<(), Box<dyn Error>>
{
    for (status, value, code, stands) in [
        ("C", "clear", "AA", "clear"),
        ("F", "clear", "AA", "cloudy"),
        ("F", "cloudy", "AE", "cloudy"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = Oru {
            results: &[(POTASSIUM, "clear", "F"), (SODIUM, "140", "F")],
            ..OBSERVED
        };
        let ack = laboratory.answered(&worded(first)).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        laboratory
            .potassium_edited(|result| result["valueString"] = json!("cloudy"))
            .await?;
        let results = [(POTASSIUM, value, status)];
        let ack = laboratory.answered(&worded(next(&results, status))).await?;
        assert!(
            ack.contains(&format!("MSA|{code}|")),
            "{status} {value}: {ack}"
        );
        assert!(ack.contains(CHANGED), "{status} {value}: {ack}");
        let report = laboratory.as_stored().await?;
        assert!(
            report.contains(&format!("\"{stands}\"")),
            "{status} {value}: {report}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_disagreement_is_listed_once_however_often_the_result_comes_again()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let policy = Policy::CreateOnFirstWrite;
    let opened = Laboratory::open_listing(policy, Some(Arc::clone(&queue))).await?;
    let Some(laboratory) = opened else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory.potassium_changed().await?;
    let whole = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "140", "F"),
        (CHLORIDE, "101", "F"),
    ];
    for (control, results) in [("ORU-2", &whole[..1]), ("ORU-3", &whole), ("ORU-4", &whole)] {
        let again = Oru {
            control,
            ..next(results, "F")
        };
        let (code, ack) = laboratory.send(again).await?;
        assert_eq!("AA", code, "{control}: {ack}");
        assert!(ack.contains(CHANGED), "{control}: {ack}");
    }
    let open = super::disputed::open(&queue).await?;
    let listed = open
        .iter()
        .filter(|key| key.contains("changed-result-stands"));
    assert_eq!(1, listed.count(), "{open:?}");
    Ok(())
}
