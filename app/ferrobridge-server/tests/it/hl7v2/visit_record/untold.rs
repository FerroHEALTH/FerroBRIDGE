// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a visit says that its composition has no place for: the sender is told,
//! and the composition keeps the segments as they were sent.

use std::error::Error;

use super::{Hospital, accepted};

/// Returns the warnings of `ack`.
fn warnings(ack: &str) -> Vec<&str> {
    ack.split('\r')
        .filter(|segment| segment.starts_with("ERR|") && segment.contains("|W|"))
        .collect()
}

#[tokio::test]
async fn an_allergy_a_diet_and_a_disposition_without_a_place_are_told() -> Result<(), Box<dyn Error>>
{
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    // PV1-19 is the number, PV1-36 the disposition and PV1-38 the diet.
    let visit = format!(
        "PV1|1|I|WARD-1{}VISIT-1{}SYNTHETIC-DISPOSITION||SYNTHETIC-DIET",
        "|".repeat(16),
        "|".repeat(17)
    );
    let message = format!(
        "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|202609250900+0200||ADT^A01^ADT_A01|900|P|2.5.1\rEVN||202609250900+0200\rPID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M\r{visit}\rAL1|1||^Synthetic substance"
    );
    let answer = hospital.answered(message.as_bytes(), "900").await?;
    accepted(&answer);
    let told = warnings(&answer.1);
    for place in ["AL1^1", "PV1^1^36", "PV1^1^38"] {
        assert_eq!(
            1,
            told.iter().filter(|error| error.contains(place)).count(),
            "{place} is told once: {}",
            answer.1
        );
    }
    assert!(
        told.iter().all(|error| !error.contains("SYNTHETIC-")
            && !error.contains("Synthetic substance")
            && !error.contains("PV1^1^19")),
        "a warning names the field and no value: {}",
        answer.1
    );
    let (_, composition) = hospital.visit().await?;
    let kept = composition["feeder_audit"]["original_content"]["value"].to_string();
    assert!(kept.contains("SYNTHETIC-DIET"), "{composition}");
    assert!(
        !kept.contains("PID|") && !kept.contains("AL1|"),
        "no other segment is kept: {kept}"
    );
    hospital.serving.stop().await
}
