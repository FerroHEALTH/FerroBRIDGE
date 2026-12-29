// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who is responsible for each result (OBX-16) once another person corrects a part of them
//! (#3722).
//!
//! HL7 v2.5.1 §7.4.2.16 makes the observer responsible for one observation, and a version has one
//! composer. So each result names its own (openEHR RM Common IM, `FEEDER_AUDIT_DETAILS.provider`);
//! that it stands there is our own design.

use std::collections::BTreeMap;
use std::error::Error;

use serde_json::Value;

use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM};

/// [`PANEL`] with its observer.
const OBSERVED: Oru<'static> = Oru {
    observer: "OBS-1^Observer^Olga^^^^^^NORTHLAB",
    ..PANEL
};

/// The observer of the correction.
const OMAR: &str = "OBS-7^Observer^Omar^^^^^^NORTHLAB";

/// Adds to `found` who each result below `value` names, by the code of its test.
fn gather(value: &Value, found: &mut BTreeMap<String, Option<String>>) {
    match value {
        Value::Object(members) => {
            let items = value["items"].as_array();
            let mut items = items.into_iter().flatten();
            let name = items.find(|item| item["archetype_node_id"] == "at0024");
            let code = name.and_then(|name| name["value"]["defining_code"]["code_string"].as_str());
            if let Some(code) = code {
                let observer = &value["feeder_audit"]["originating_system_audit"]["provider"];
                let observer = observer["name"].as_str().map(str::to_owned);
                found.insert(code.to_owned(), observer);
            }
            members.values().for_each(|member| gather(member, found));
        }
        Value::Array(items) => items.iter().for_each(|item| gather(item, found)),
        _ => {}
    }
}

impl Laboratory {
    /// Returns the composer of the one report, and who each of its results names.
    async fn observers(&self) -> Result<(String, Vec<Option<String>>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        let mut found = BTreeMap::new();
        gather(&row[0], &mut found);
        let composer = row[0]["composer"]["name"].as_str().ok_or("a name")?;
        let observer = |code: &str| found.get(code).cloned().flatten();
        Ok((
            composer.to_owned(),
            vec![observer(POTASSIUM), observer(SODIUM)],
        ))
    }
}

/// The names of who stands with the potassium and with the sodium.
fn names(potassium: &str, sodium: &str) -> Vec<Option<String>> {
    vec![Some(potassium.to_owned()), Some(sodium.to_owned())]
}

#[tokio::test]
async fn a_correction_by_another_observer_stands_with_that_observer() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let (code, ack) = laboratory
        .send(Oru {
            observer: OMAR,
            ..CORRECTED
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(
        !ack.contains("composer"),
        "who reported it is in the record: {ack}"
    );
    assert_eq!(
        (
            String::from("Olga Observer"),
            names("Omar Observer", "Olga Observer")
        ),
        laboratory.observers().await?,
        "the sodium is still of who reported it"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_sent_again_without_its_observer_keeps_the_one_it_has()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            ..CORRECTED
        })
        .await?;
    let (_, observers) = laboratory.observers().await?;
    assert_eq!(
        vec![None, Some(String::from("Olga Observer"))],
        observers,
        "nobody is said to have reported the new potassium"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_every_result_takes_the_observer_it_names() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            observer: OMAR,
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        (
            String::from("Omar Observer"),
            names("Omar Observer", "Omar Observer")
        ),
        laboratory.observers().await?,
        "the message names Omar for both"
    );
    Ok(())
}

#[tokio::test]
async fn an_observer_who_comes_later_stands_with_the_value_that_nobody_was_named_for()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            observer: OMAR,
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("not stored"), "{ack}");
    assert_eq!(
        names("Omar Observer", "Omar Observer"),
        laboratory.observers().await?.1
    );
    Ok(())
}
