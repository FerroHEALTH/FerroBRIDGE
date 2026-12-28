// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An INR of a sender's own code, without a unit and with remarks, that comes into dispute, is
//! named by its source meanwhile and is settled by the laboratory (#3055, #3564, #3642). What
//! the report says of the dispute stands beside the remarks and goes alone. No specification
//! governs this: our own design.

use std::error::Error;
use std::sync::Arc;

use serde_json::{Value, json};

use super::disputed::open;
use super::pending::listing;
use crate::hl7v2::remarks::{comments, report_notes};
use crate::operations::hl7v2_laboratory_out::answered;

/// The remark on the order, in two lines.
const OF_THE_ORDER: &str = "Drawn at home.\nThe tube arrived late.";

/// The remark on the INR, in two lines.
const OF_THE_RESULT: &str = "Slightly haemolysed.\nMeasured twice.";

/// What the report says of the dispute.
const DISPUTE: &str = "FerroBRIDGE: the laboratory sent something else about INR, and it was not stored. What this report says of it may not hold. Ask the laboratory.";

/// What the report says when nobody stated its time.
const NO_TIME: &str = "The sender did not state when the specimen was taken. The time in this record is the latest it can be.";

/// Returns the NTE segments of a remark of `lines`.
fn remark(lines: &str) -> String {
    let lines = (1_usize..).zip(lines.split('\n'));
    let lines = lines.map(|(place, line)| format!("NTE|{place}|L|{line}\r"));
    lines.collect()
}

/// Returns the message `control` of `minute` with an INR of `value` and `status` and a sodium,
/// `taken` at a time (OBR-7) or at none.
fn inr(control: &str, minute: u8, taken: &str, (value, status): (&str, &str)) -> String {
    let (order, result) = (remark(OF_THE_ORDER), remark(OF_THE_RESULT));
    format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|2026092514{minute:02}00+0200||ORU^R01^ORU_R01|{control}|P|2.5.1\r\
         PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M\r\
         OBR|1|PLACED-1|FILLED-1|COAG^Coagulation^L|||{taken}|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F\r{order}\
         OBX|1|NM|INR^INR||{value}||||||{status}\r{result}\
         OBX|2|NM|NA^Sodium||140|mmol/L|||||F\r"
    )
}

/// Returns `texts` in one order, whichever the record holds them in.
fn sorted(mut texts: Vec<Value>) -> Vec<Value> {
    texts.sort_by_key(ToString::to_string);
    texts
}

#[tokio::test]
async fn a_dispute_of_an_inr_comes_and_goes_beside_its_remarks() -> Result<(), Box<dyn Error>> {
    for (taken, of_the_bridge) in [("202609251200+0200", None), ("", Some(NO_TIME))] {
        let Some((mut laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        for (control, minute, result, value, is_disputed) in [
            ("ORU-1", 10, ("2.4", "F"), "2.4 (no unit given)", false),
            ("ORU-2", 20, ("3.1", "F"), "2.4 (no unit given)", true),
            // The source names the INR before this one: its unit completes the number that
            // stands, and settles nothing.
            ("ORU-3", 30, ("2.4", "F"), "2.4 \"1\"", true),
            ("ORU-4", 40, ("3.1", "C"), "3.1 \"1\"", false),
        ] {
            let what = format!("{control}, taken at {taken:?}");
            if control == "ORU-3" {
                let named = |source: &mut Value| {
                    source["tests_without_unit"] = json!([{ "code": "INR", "system": "" }]);
                };
                let failures = Some(Arc::clone(&queue));
                laboratory.serving = laboratory.beside(named, failures).await?;
            }
            let message = inr(control, minute, taken, result);
            let ack = laboratory.serving.send(message.as_bytes()).await?;
            assert!(ack.contains("MSA|AA|"), "{what}: {ack}");

            let held = laboratory.held_values().await?;
            assert!(held.iter().any(|one| one == value), "{what}: {held:?}");
            let rows = laboratory
                .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
                .await?;
            let [row] = rows.as_slice() else {
                return Err(format!("{what}: {} reports, not one", rows.len()).into());
            };
            let report = &row[0];
            assert_eq!(
                vec![json!(OF_THE_RESULT)],
                comments(report, "at0003"),
                "{what}"
            );
            let dispute = is_disputed.then_some(DISPUTE);
            let told: Vec<Value> = [Some(OF_THE_ORDER), dispute]
                .into_iter()
                .flatten()
                .map(Value::from)
                .collect();
            let mut said = told.clone();
            said.extend(of_the_bridge.map(Value::from));
            assert_eq!(sorted(said), sorted(comments(report, "at0101")), "{what}");
            assert_eq!(
                sorted(told),
                sorted(report_notes(&answered(report)?)),
                "{what}: a client reads each once, and the time tells the rest"
            );
            let waiting = open(&queue).await?;
            let wanted = usize::from(is_disputed);
            assert_eq!(wanted, waiting.len(), "{what}: {waiting:?}");
        }
    }
    Ok(())
}
