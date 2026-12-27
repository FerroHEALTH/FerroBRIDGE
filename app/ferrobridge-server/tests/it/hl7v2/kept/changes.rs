// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that withdraws, cancels or corrects one that waits for its
//! patient.

use std::error::Error;
use std::path::Path;
use std::sync::atomic::Ordering;

use ferrobridge_operator_api::failures::State;

use super::{Keeping, WEEK, again};
use crate::hl7v2::{CONTROL_ID, NORTHLAB_SUBJECT, oru_r01, route};

/// Where the shipped mappings and templates are.
const SHIPPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf");

/// Starts a face for messages of the shipped set `kind`, whose resource `of` a
/// source claims, sent by `application`; `None` when the harness is not admitted.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn shipped(
    (kind, of): (&str, &str),
    application: &str,
) -> Result<Option<Keeping>, Box<dyn Error>> {
    let mappings = format!("{SHIPPED}/mappings/hl7v2-{kind}");
    let template = format!("{SHIPPED}/templates/hl7v2-{kind}/ferrobridge_{kind}.opt");
    let opt = std::fs::read_to_string(template)?;
    let profile = format!("https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-{kind}");
    let name = format!("ferrobridge_{kind}.v1.0.0");
    Keeping::start_set(
        WEEK,
        |lane, _| {
            let source = lane.source();
            source["routes"] =
                serde_json::json!([route(application, "NORTHLAB", Some(NORTHLAB_SUBJECT), &[])]);
            source["profiles"] = serde_json::json!({ of: profile });
        },
        (Path::new(&mappings), &name, &opt),
    )
    .await
}

/// A message of `application` with `head`, its MSH-7 to MSH-10, and `segments`.
fn message(application: &str, head: &str, segments: &[&str]) -> Vec<u8> {
    let head = format!("MSH|^~\\&|{application}|NORTHLAB|EHR|SOUTHCLINIC|{head}|P|2.5.1");
    let patient =
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M";
    let mut text = [&[head.as_str(), patient], segments].concat().join("\r");
    text.push('\r');
    text.into_bytes()
}

/// Sends `first`, which is kept, and `later`, which is about it, and asserts that a
/// person decides about both: nothing of either is stored once the patient is
/// registered.
async fn is_for_a_person(
    keeping: &Keeping,
    first: &[u8],
    later: &[u8],
) -> Result<(), Box<dyn Error>> {
    let registered = keeping.running.unknown_patient().await;
    keeping.sent(first, "AE", "not in the record").await?;
    keeping.sent(later, "AE", "neither is this").await?;
    assert_eq!(1, keeping.kept().await?, "the first stays kept");
    registered.store(true, Ordering::SeqCst);
    assert!(!keeping.look().await?, "it is not stored by itself");
    keeping.sent(later, "AE", "neither is this").await?;
    assert_eq!(
        0,
        keeping.running.contributions().await,
        "neither is stored"
    );
    Ok(())
}

#[tokio::test]
async fn a_changed_document_is_for_a_person() -> Result<(), Box<dyn Error>> {
    for event in ["T11^MDM_T01", "T10^MDM_T02"] {
        let Some(keeping) = shipped(("document", "DocumentReference"), "DOC").await? else {
            return Ok(());
        };
        let document = |status: &str| {
            format!(
                "TXA|1|11488-4^Consult note^LN|TX|20260925095000+0200|DR-1^Doctor^Dana||||DR-1^Doctor^Dana|||DOC-0087|||||{status}"
            )
        };
        let text = "OBX|1|TX|11488-4^Consult note^LN||Synthetic text||||||F";
        let first = message(
            "DOC",
            "20260925100000+0200||MDM^T02^MDM_T02|DOC-1",
            &["EVN||20260925100000+0200", "PV1|1|O", &document("AU"), text],
        );
        let later = message(
            "DOC",
            &format!("20260925110000+0200||MDM^{event}|DOC-2"),
            &["EVN||20260925110000+0200", "PV1|1|O", &document("CA"), text],
        );
        is_for_a_person(&keeping, &first, &later).await?;
        assert_eq!(State::Parked, keeping.entry("DOC-1").await?.state);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_changed_vaccination_is_for_a_person() -> Result<(), Box<dyn Error>> {
    for action in ["D", "U"] {
        let Some(keeping) = shipped(("vaccination", "Immunization"), "VAX").await? else {
            return Ok(());
        };
        let given = |action: &str| {
            format!(
                "RXA|0|1|20261204093000+0100||140^Influenza^CVX|0.5|mL^mL^UCUM|||||||||||||CP|{action}"
            )
        };
        let first = message(
            "VAX",
            "20261204100000+0100||VXU^V04^VXU_V04|VAX-1",
            &["ORC|RE||V-1", &given("A")],
        );
        let later = message(
            "VAX",
            "20261204110000+0100||VXU^V04^VXU_V04|VAX-2",
            &["ORC|RE||V-1", &given(action)],
        );
        is_for_a_person(&keeping, &first, &later).await?;
        assert_eq!(State::Parked, keeping.entry("VAX-1").await?.state);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_withdrawn_or_corrected_is_never_stored_as_valid()
-> Result<(), Box<dyn Error>> {
    for status in ["W", "D", "C"] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let first = oru_r01(CONTROL_ID);
        is_for_a_person(&keeping, &first, &again(&first, "MSG-LATER", status)).await?;
        let entry = keeping.entry(CONTROL_ID).await?;
        assert_eq!(
            (State::Parked, "changed-while-kept"),
            (entry.state, entry.reason_code.as_str())
        );
        let later = keeping.entry("MSG-LATER").await?;
        assert_eq!("about-a-kept-message", later.reason_code);
        keeping.sent(&first, "AE", "a person decides").await?;
        let renumbered = again(&first, "MSG-AGAIN", "F");
        keeping.sent(&renumbered, "AE", "neither is this").await?;
        keeping.settle("dismiss", CONTROL_ID).await?;
        keeping.sent(&first, "AE", "as a new message").await?;
        assert_eq!(0, keeping.kept().await?, "it is not kept again");
        assert_eq!(0, keeping.running.contributions().await, "{status}");
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_person_who_retries_the_first_lets_the_correction_follow() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let first = oru_r01(CONTROL_ID);
    let correction = String::from_utf8(again(&first, "MSG-CORRECTED", "C"))?
        .replace("||5.4|", "||6.1|")
        .into_bytes();
    is_for_a_person(&keeping, &first, &correction).await?;
    keeping.settle("retry", CONTROL_ID).await?;
    assert!(keeping.look().await?);
    let committed = keeping.committed().await;
    assert_eq!(1, committed.len());
    assert!(committed.iter().all(|body| body.contains("5.4")));
    assert_eq!(0, keeping.kept().await?, "nothing holds the correction up");
    keeping.running.stop().await
}

#[tokio::test]
async fn a_withdrawal_without_an_order_number_is_about_every_kept_result_of_the_patient()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    let first = oru_r01(CONTROL_ID);
    keeping.sent(&first, "AE", "not in the record").await?;
    let training = String::from_utf8(again(&first, "MSG-T", "W"))?.replace("|P|2.5.1", "|T|2.5.1");
    keeping.sent(training.as_bytes(), "AR", "").await?;
    let other = String::from_utf8(again(&first, "MSG-OTHER", "W"))?.replace("FIL-1", "FIL-2");
    keeping.sent(other.as_bytes(), "AE", "").await?;
    assert_eq!(
        State::WaitingToRetry,
        keeping.entry(CONTROL_ID).await?.state,
        "a training message and one about another order say nothing of it"
    );
    let unnumbered = String::from_utf8(again(&first, "MSG-WITHDRAWN", "W"))?.replace("FIL-1", "");
    keeping
        .sent(unnumbered.as_bytes(), "AE", "neither is this")
        .await?;
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.running.stop().await
}
