// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A test named by a sender's own code and no coding system (`K^Kalium`) is found by its
//! correction and its withdrawal, also once the site has a map, and is never the test of
//! another sender (#3056); and a corrected result has every line of its new remark
//! (#3642). No specification governs this: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use serde_json::{Value, json};

use super::pending::{listed_as, listing};
use super::{
    CORRECTED, Laboratory, MAPPED, Oru, PANEL, POTASSIUM, PROFILE, SODIUM, Serving, analyte,
    face_settings, segments,
};
use crate::hl7v2::MAP_NOT_HELD;
use crate::operations::hl7v2_laboratory_out::observations_of;

/// The base of the coding systems of senders that name none.
const LOCAL: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/LAB/";

/// The potassium of [`PANEL`] taken back alone.
const TAKEN: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "5.4", "W")],
    ..PANEL
};

/// Returns the message of `oru` with its potassium named by the code of the sender alone.
fn local(oru: Oru<'_>) -> String {
    let named = format!("|{POTASSIUM}^Synthetic {POTASSIUM}^LN|");
    let message = oru.message();
    assert!(message.contains(&named), "{message}");
    message.replace(&named, "|K^Kalium|")
}

impl Laboratory {
    /// Starts another face over the same record, for the source `edit` changes, with
    /// `failures` as the queue.
    pub(super) async fn beside(
        &self,
        edit: impl FnOnce(&mut Value),
        failures: Option<Arc<Queue>>,
    ) -> Result<Serving, Box<dyn Error>> {
        let mut lane = face_settings(false);
        lane.source()["profiles"] = json!({ "DiagnosticReport": PROFILE });
        edit(lane.source());
        let routes = lane.routes()?;
        let wiring = (lane.listeners, routes, lane.inbox, failures);
        Serving::start_routed(Arc::clone(&self.facade), wiring, None).await
    }

    /// Returns the text, the code and the value of each result AQL finds with the code
    /// `code` of `system`.
    async fn by_code(&self, system: &str, code: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let name = "a/items[at0024]/value";
        self.rows(&format!(
            "SELECT {name}/value, {name}/defining_code/code_string, a/items[at0001]/value/magnitude FROM EHR e CONTAINS COMPOSITION c CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] WHERE {name}/defining_code/code_string = '{code}' AND {name}/defining_code/terminology_id/value = '{system}'"
        ))
        .await
    }
}

/// Sends `message` to `serving`, which accepts it.
async fn taken(serving: &Serving, message: &str) -> Result<String, Box<dyn Error>> {
    let ack = serving.send(message.as_bytes()).await?;
    let answer = segments(&ack, "MSA");
    assert!(answer.iter().all(|one| one.starts_with("MSA|AA|")), "{ack}");
    Ok(ack)
}

#[tokio::test]
async fn a_local_code_is_found_by_its_correction_and_its_withdrawal() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let system = format!("{LOCAL}NORTHLAB");
    taken(&laboratory.serving, &local(PANEL)).await?;
    assert_eq!(
        vec![json!(["Kalium", "K", 5.4])],
        laboratory.by_code(&system, "K").await?
    );

    // HL7 names a local code `L` (table 0396), and it is the same test of the same sender.
    let named = local(CORRECTED).replace("|K^Kalium|", "|K^Kalium^L|");
    taken(&laboratory.serving, &named).await?;
    assert_eq!(
        vec![json!(["Kalium", "K", 4.5])],
        laboratory.by_code(&system, "K").await?
    );
    let corrected = vec![
        analyte("K", 4.5, "Corrected"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!((String::from("2"), corrected), laboratory.report().await?);

    let withdrawn = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(POTASSIUM, "4.5", "W")],
        ..TAKEN
    };
    taken(&laboratory.serving, &local(withdrawn)).await?;
    let (_, left) = laboratory.report().await?;
    assert_eq!(vec![analyte(SODIUM, 140.0, "Final")], left);
    Ok(())
}

#[tokio::test]
async fn a_correction_finds_the_result_of_before_the_map() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    taken(&laboratory.serving, &local(PANEL)).await?;
    let system = "https://example.org/fhir/CodeSystem/lab-tests";
    let mapped = laboratory
        .beside(
            |source| {
                source["test_code_system"] = json!(system);
                source["test_concept_map"] = json!(MAPPED);
            },
            None,
        )
        .await?;
    taken(&mapped, &local(CORRECTED)).await?;
    let (version, results) = laboratory.report().await?;
    assert_eq!("2", version, "the report that stood is corrected");
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final")
        ],
        results
    );
    assert_eq!(
        vec![json!(["Kalium", POTASSIUM, 4.5])],
        laboratory.by_code("http://loinc.org", POTASSIUM).await?
    );
    Ok(())
}

#[tokio::test]
async fn the_same_code_of_two_senders_is_two_tests() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let south = laboratory
        .beside(
            |source| source["routes"][0]["sending_facility"] = json!("SOUTHLAB"),
            None,
        )
        .await?;
    taken(&laboratory.serving, &local(PANEL)).await?;
    let other = Oru {
        filler: "FILLED-2",
        results: &[(POTASSIUM, "3.9", "F")],
        ..PANEL
    };
    let other = local(other).replacen("|LAB|NORTHLAB|", "|LAB|SOUTHLAB|", 1);
    taken(&south, &other).await?;
    for (facility, value) in [("NORTHLAB", 5.4), ("SOUTHLAB", 3.9)] {
        assert_eq!(
            vec![json!(["Kalium", "K", value])],
            laboratory
                .by_code(&format!("{LOCAL}{facility}"), "K")
                .await?,
            "{facility}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_result_has_every_line_of_its_remark_once() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let remark = "Haemolysed.\rNTE|2||\rNTE|3||Please repeat.";
    let only = Oru {
        results: &[(POTASSIUM, "5.4", "F")],
        comment: remark,
        ..PANEL
    };
    laboratory.accepted(only).await?;
    let again = Oru {
        control: "ORU-2",
        minute: 20,
        ..only
    };
    laboratory.accepted(again).await?;
    let read = "SELECT a/items[at0003 and name/value='Comment']/value/value, c FROM EHR e CONTAINS COMPOSITION c CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]";
    for (oru, text) in [
        (None, "Haemolysed.\n\nPlease repeat."),
        (
            Some(Oru {
                control: "ORU-3",
                minute: 30,
                comment: "Repeated.\rNTE|2||The first tube was haemolysed.",
                ..CORRECTED
            }),
            "Repeated.\nThe first tube was haemolysed.",
        ),
    ] {
        if let Some(oru) = oru {
            laboratory.accepted(oru).await?;
        }
        let rows = laboratory.rows(read).await?;
        let [row] = rows.as_slice() else {
            return Err(format!("one comment: {rows:?}").into());
        };
        assert_eq!(json!(text), row[0]);
        let read = observations_of(&row[1])?;
        let note = &read.first().ok_or("a result")?["note"];
        assert_eq!(&json!([{ "text": text }]), note);
    }
    Ok(())
}

#[tokio::test]
async fn a_map_the_server_does_not_hold_is_one_entry_of_the_queue() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let edit = |source: &mut Value| {
        source["test_code_system"] = json!("https://example.org/fhir/CodeSystem/lab-tests");
        source["test_concept_map"] = json!(MAP_NOT_HELD);
    };
    let unmapped = laboratory.beside(edit, Some(Arc::clone(&queue))).await?;
    let second = Oru {
        control: "ORU-2",
        filler: "FILLED-2",
        ..PANEL
    };
    for oru in [PANEL, second] {
        taken(&unmapped, &local(oru)).await?;
        let open = listed_as(&queue, "test-map-unanswered").await?;
        let [(_, State::NeedsDecision, reason)] = open.as_slice() else {
            return Err(format!("one entry for the source: {open:?}").into());
        };
        assert!(reason.contains("test_concept_map"), "{reason}");
        assert!(
            !reason.contains("Kalium"),
            "no word of the message: {reason}"
        );
    }
    Ok(())
}
