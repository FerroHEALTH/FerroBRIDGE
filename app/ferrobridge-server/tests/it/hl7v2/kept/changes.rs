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

#[tokio::test]
async fn a_cancelled_document_is_never_stored_afterwards() -> Result<(), Box<dyn Error>> {
    for (event, code, told, left) in [
        ("T11^MDM_T01", "AA", "took it out", 0),
        ("T10^MDM_T02", "AE", "a person decides", 1),
    ] {
        let Some(keeping) = shipped(("document", "DocumentReference"), "DOC").await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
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
        keeping.sent(&first, "AE", "not in the record").await?;
        let head = format!("20260925110000+0200||MDM^{event}|DOC-2");
        let second = message(
            "DOC",
            &head,
            &["EVN||20260925110000+0200", "PV1|1|O", &document("CA"), text],
        );
        keeping.sent(&second, code, told).await?;
        assert_eq!(left, keeping.kept().await?, "{event}");
        registered.store(true, Ordering::SeqCst);
        assert!(!keeping.look().await?);
        assert_eq!(0, keeping.running.contributions().await, "{event}");
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_deleted_vaccination_is_never_stored_afterwards() -> Result<(), Box<dyn Error>> {
    for (action, code, told, left) in [
        ("D", "AA", "took it out", 0),
        ("U", "AE", "a person decides", 1),
    ] {
        let Some(keeping) = shipped(("vaccination", "Immunization"), "VAX").await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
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
        keeping.sent(&first, "AE", "not in the record").await?;
        let second = message(
            "VAX",
            "20261204110000+0100||VXU^V04^VXU_V04|VAX-2",
            &["ORC|RE||V-1", &given(action)],
        );
        keeping.sent(&second, code, told).await?;
        assert_eq!(left, keeping.kept().await?, "{action}");
        registered.store(true, Ordering::SeqCst);
        assert!(!keeping.look().await?);
        assert_eq!(0, keeping.running.contributions().await, "{action}");
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_withdrawn_result_is_never_stored_afterwards() -> Result<(), Box<dyn Error>> {
    for status in ["W", "D"] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let first = oru_r01(CONTROL_ID);
        keeping.sent(&first, "AE", "not in the record").await?;
        let withdrawn = again(&first, "MSG-WITHDRAWN", status);
        keeping.sent(&withdrawn, "AA", "took it out").await?;
        assert_eq!(0, keeping.kept().await?);
        assert_eq!(State::Dismissed, keeping.entry(CONTROL_ID).await?.state);
        keeping.sent(&first, "AE", "").await?;
        assert_eq!(0, keeping.kept().await?, "it is not kept again");
        registered.store(true, Ordering::SeqCst);
        assert!(!keeping.look().await?);
        assert_eq!(0, keeping.running.contributions().await, "{status}");
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_withdrawn_in_part_is_for_a_person() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let mut both = oru_r01(CONTROL_ID);
    both.extend_from_slice(b"OBX|2|NM|2951-2^Sodium^LN||140|mmol/L|||||F\r");
    keeping.sent(&both, "AE", "not in the record").await?;
    let withdrawn = again(&oru_r01(CONTROL_ID), "MSG-WITHDRAWN", "W");
    keeping.sent(&withdrawn, "AE", "a person decides").await?;
    registered.store(true, Ordering::SeqCst);
    assert!(!keeping.look().await?, "it is not stored by itself");
    assert_eq!(1, keeping.kept().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.sent(&both, "AA", "").await?;
    assert_eq!(0, keeping.kept().await?, "its sender sent it after all");
    keeping.running.stop().await
}

#[tokio::test]
async fn a_withdrawal_without_an_order_number_leaves_the_kept_one_to_a_person()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    let first = oru_r01(CONTROL_ID);
    keeping.sent(&first, "AE", "not in the record").await?;
    let unnumbered = String::from_utf8(again(&first, "MSG-WITHDRAWN", "W"))?.replace("FIL-1", "");
    keeping
        .sent(unnumbered.as_bytes(), "AE", "a person decides")
        .await?;
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    let training = String::from_utf8(again(&first, "MSG-T", "W"))?.replace("|P|2.5.1", "|T|2.5.1");
    keeping.sent(training.as_bytes(), "AR", "").await?;
    assert_eq!(1, keeping.kept().await?, "a training message says nothing");
    keeping.running.stop().await
}

#[tokio::test]
async fn a_correction_takes_the_place_of_the_kept_result() -> Result<(), Box<dyn Error>> {
    for is_known in [false, true] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let first = oru_r01(CONTROL_ID);
        keeping.sent(&first, "AE", "not in the record").await?;
        registered.store(is_known, Ordering::SeqCst);
        let correction = String::from_utf8(again(&first, "MSG-CORRECTED", "C"))?
            .replace("||5.4|", "||6.1|")
            .into_bytes();
        let code = if is_known { "AA" } else { "AE" };
        keeping.sent(&correction, code, "takes its place").await?;
        assert_eq!(State::Dismissed, keeping.entry(CONTROL_ID).await?.state);
        registered.store(true, Ordering::SeqCst);
        assert_eq!(!is_known, keeping.look().await?);
        let committed = keeping.committed().await;
        assert_eq!(1, committed.len());
        assert!(committed.iter().all(|body| body.contains("6.1")));
        assert_eq!(0, keeping.kept().await?);
        keeping.running.stop().await?;
    }
    Ok(())
}
