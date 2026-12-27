// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a FHIR client knows a result by stays when the laboratory sends the
//! whole report again (#3449). No specification governs this: our own design.

use std::collections::BTreeMap;
use std::error::Error;

use super::{Laboratory, Oru, PANEL, SODIUM};
use crate::operations::hl7v2_laboratory_out::observations_of;

/// Glucose, which a report has two values of.
const GLUCOSE: &str = "2345-7";

impl Laboratory {
    /// Returns the version of the one report, and the id of each of its results by
    /// the test and the value.
    async fn ids(&self) -> Result<(String, BTreeMap<String, String>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        let version = row[0].as_str().ok_or("a uid")?.to_owned();
        let ids = observations_of(&row[1])?
            .iter()
            .map(|one| {
                let code = one["code"]["coding"][0]["code"].as_str().ok_or("a code")?;
                let value = one["valueQuantity"]["value"].as_f64().ok_or("a value")?;
                let id = one["id"].as_str().ok_or("an id")?;
                Ok((format!("{code} {value}"), id.to_owned()))
            })
            .collect::<Result<_, Box<dyn Error>>>()?;
        Ok((version, ids))
    }
}

#[tokio::test]
async fn a_whole_corrected_report_in_another_order_changes_no_id() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            results: &[
                (GLUCOSE, "5.1", "F"),
                (GLUCOSE, "9.9", "F"),
                (SODIUM, "140", "F"),
            ],
            ..PANEL
        })
        .await?;
    let (first, before) = laboratory.ids().await?;
    assert_eq!(3, before.len(), "{before:?}");
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[
                (SODIUM, "139", "C"),
                (GLUCOSE, "5.1", "F"),
                (GLUCOSE, "9.9", "F"),
            ],
            ..PANEL
        })
        .await?;
    let (second, after) = laboratory.ids().await?;
    assert_ne!(first, second, "the report has a new version");
    for value in ["5.1", "9.9"] {
        let name = format!("{GLUCOSE} {value}");
        assert!(before.contains_key(&name), "{before:?}");
        assert_eq!(before.get(&name), after.get(&name), "{name}");
    }
    assert_eq!(
        before.get(&format!("{SODIUM} 140")),
        after.get(&format!("{SODIUM} 139")),
        "a corrected result that stands alone keeps its id"
    );
    Ok(())
}
