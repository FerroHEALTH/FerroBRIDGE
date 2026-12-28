// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A cancelled transfer (A12) under each structure name the versions give it.

use std::error::Error;

use serde_json::json;

use super::{ADMITTED, Adt, Hospital, accepted};

// NOTE: HL7 v2.4 §3.3.12 names ADT_A09 for an A12, and v2.5.1 §3.3.12 names ADT_A12.
#[tokio::test]
async fn a_cancelled_transfer_brings_the_patient_back() -> Result<(), Box<dyn Error>> {
    for (structure, version) in [
        ("ADT_A12", "2.5"),
        ("ADT_A12", "2.5.1"),
        ("ADT_A09", "2.4"),
        ("ADT_A09", "2.5.1"),
    ] {
        let Some(hospital) = Hospital::open().await? else {
            return Ok(());
        };
        accepted(&hospital.send(ADMITTED).await?);
        let moved = Adt {
            event: "A02",
            control: "ADT-2",
            recorded: "1000",
            place: "WARD-2^ROOM-7",
            admitted: "",
            ..ADMITTED
        };
        accepted(&hospital.send(moved).await?);
        let cancel = Adt {
            event: "A12",
            control: "ADT-3",
            recorded: "1100",
            admitted: "",
            ..ADMITTED
        };
        let cancel = cancel
            .written()
            .replace("^ADT_A09|", &format!("^{structure}|"))
            .replace("|2.5.1", &format!("|{version}"));
        accepted(&hospital.answered(cancel.as_bytes(), "ADT-3").await?);
        let (_, composition) = hospital.visit().await?;
        assert_eq!(
            json!("WARD-1, ROOM-1, BED-1"),
            composition["context"]["location"],
            "{structure} at {version}"
        );
    }
    Ok(())
}
