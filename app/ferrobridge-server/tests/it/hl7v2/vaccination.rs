// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A vaccination message that changes or deletes one sent before (RXA-21, HL7
//! v2.5.1 §4.14.7.21): refused, and never stored beside what it corrects.

use std::error::Error;
use std::time::Duration;

use super::{CONTROL_ID, Running, segments};

/// A VXU^V04 of two vaccinations, the second with `action` in RXA-21.
fn vxu_v04(action: &str) -> Vec<u8> {
    [
        format!("MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||VXU^V04^VXU_V04|{CONTROL_ID}|P|2.5.1").as_str(),
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        "ORC|RE||VAX-1^VAX",
        "RXA|0|1|20260925090000+0200||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM|||||||||||||CP|A",
        "ORC|RE||VAX-2^VAX",
        format!("RXA|0|1|20260925090500+0200||133^Pneumococcal conjugate^CVX|0.5|mL^mL^UCUM|||||||||||||CP|{action}").as_str(),
        "",
    ]
    .join("\r")
    .into_bytes()
}

#[tokio::test]
async fn a_changed_or_deleted_vaccination_is_refused_where_the_message_says_so()
-> Result<(), Box<dyn Error>> {
    for (action, does) in [("U", "changes"), ("D", "deletes")] {
        let running = Running::start(true, Duration::ZERO).await?;
        let ack = running.send(&vxu_v04(action)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{action}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("RXA^2^21") && error.contains(does)),
            "{action}: {ack}"
        );
        assert_eq!(0, running.contributions().await, "{action} commits nothing");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_vaccination_that_is_added_is_not_refused_as_a_changed_one() -> Result<(), Box<dyn Error>>
{
    for action in ["A", ""] {
        let running = Running::start(true, Duration::ZERO).await?;
        let ack = running.send(&vxu_v04(action)).await?;
        assert!(
            segments(&ack, "ERR")
                .iter()
                .all(|error| !error.contains("RXA^")
                    || (error.contains("^10|")
                        && error.contains("|W|")
                        && error.contains("no clinician is named"))),
            "{action}: {ack}"
        );
        running.stop().await?;
    }
    Ok(())
}
