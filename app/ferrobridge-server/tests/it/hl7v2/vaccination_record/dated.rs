// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The day of a vaccination against the message that tells of it and the birth
//! of its patient (#3385).

use std::error::Error;

use super::{answered, given, refused};

/// Nobody gave a vaccination after the message that tells of it, or before the birth of the patient
/// (PID-7, 1 January 1980). A date to a year or a month is held to it as far as it goes.
#[tokio::test]
async fn a_vaccination_after_its_message_or_before_the_birth_is_refused()
-> Result<(), Box<dyn Error>> {
    let seen = given("00^New immunization record^NIP001");
    for time in [
        "2027",
        "202701",
        "20261205",
        "202612041001+0100",
        "20261204100001+0100",
        "29991231",
        "19000101",
        "19791231235900+0100",
        "197912",
        "1979",
    ] {
        let wrong = seen.replace("20261204080000+0100", time);
        refused(&["ORC|RE||V-1", &wrong], "RXA^1^3", "207").await?;
    }
    for time in [
        "2026",
        "202612",
        "20261204",
        "202612041000+0100",
        "20261204100000+0100",
        "19800101",
        "198001",
        "1980",
    ] {
        let right = seen.replace("20261204080000+0100", time);
        answered(&[&right]).await?;
    }
    Ok(())
}
