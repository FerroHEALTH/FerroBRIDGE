// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A medicine given that another message than a vaccination one changes or
//! deletes (RXA-21, HL7 v2.5.1 §4.14.7.21): refused, and never stored beside
//! what it corrects, since the bridge keeps the place of vaccinations alone.

use std::error::Error;
use std::time::Duration;

use super::{CONTROL_ID, Running, segments};

/// A RAS^O17 of two administrations, the second with `action` in RXA-21.
fn ras_o17(action: &str) -> Vec<u8> {
    [
        format!("MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||RAS^O17^RAS_O17|{CONTROL_ID}|P|2.5.1").as_str(),
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        "ORC|RE||MED-1^PHARM",
        "RXA|0|1|20260925090000+0200||SYN-1^Synthetic medicine^L|1|tab^tablet^L||||||||||||||A",
        "RXR|PO",
        "ORC|RE||MED-2^PHARM",
        format!("RXA|0|1|20260925090500+0200||SYN-2^Synthetic medicine^L|1|tab^tablet^L||||||||||||||{action}").as_str(),
        "RXR|PO",
        "",
    ]
    .join("\r")
    .into_bytes()
}

#[tokio::test]
async fn a_medicine_given_that_is_changed_or_deleted_is_refused_where_the_message_says_so()
-> Result<(), Box<dyn Error>> {
    for action in ["U", "D"] {
        let running = Running::start(true, Duration::ZERO).await?;
        let ack = running.send(&ras_o17(action)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{action}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("RXA^2^21")),
            "{action}: {ack}"
        );
        assert_eq!(0, running.contributions().await, "{action} commits nothing");
        running.stop().await?;
    }
    Ok(())
}
