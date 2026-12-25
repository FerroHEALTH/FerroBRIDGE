// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A code the terminology server has no translation for is kept as the sender
//! wrote it, or refuses the message, and is never dropped (#3167).
//!
//! Every message, person and code here is invented.

use ferrobridge_hl7v2::map::{MapError, Mapped, Outcome, map};
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::resources;
use crate::support;

/// Maps the message of `event` with `segments` after its header, the guide's
/// table maps answered.
async fn mapped(event: &str, segments: &[&str]) -> Result<Mapped, MapError> {
    let header = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||{event}|MSG00060|P|2.5.1"
    );
    let bytes: Vec<&[u8]> = [header.as_str()]
        .iter()
        .chain(segments)
        .map(|segment| segment.as_bytes())
        .collect();
    let (_server, client) = support::terminology().await;
    map(
        &support::parsed(&fixtures::message(&bytes)),
        support::shipped(),
        Some(&client),
    )
    .await
}

/// `element` of the one `resource` of `mapped`, as JSON.
fn held(mapped: &Mapped, resource: &str, element: &str) -> String {
    let found = resources(mapped.bundle(), resource);
    assert_eq!(1, found.len(), "one {resource}");
    let value = found
        .first()
        .and_then(|one| one.get(element))
        .unwrap_or(&Value::Null);
    serde_json::to_string(value).expect("JSON")
}

/// A patient whose sex is `sex`.
fn patient(sex: &str) -> String {
    format!("PID|1||PAT-0060^^^NORTHLAB^MR||Doe^Sam^^^^^L||19800101|{sex}")
}

/// A result with `flag` in OBX-8 and `status` in OBX-11.
fn result(flag: &str, status: &str) -> String {
    format!("OBX|1|NM|1^First^L||5.4|mmol/L||{flag}|||{status}")
}

#[tokio::test]
async fn a_route_and_a_body_site_keep_the_code_the_text_and_the_system_as_sent() {
    let mapped = mapped(
        "VXU^V04^VXU_V04",
        &[
            &patient("M"),
            "ORC|RE||VAX-60",
            "RXA|0|1|20260925090000+0200||141^Influenza^CVX|0.5|mL^mL^UCUM",
            "RXR|ZZR^By patch^L|ZZS^Left shoulder blade^L",
        ],
    )
    .await
    .expect("the message maps");
    for (element, code, text) in [
        ("route", "ZZR", "By patch"),
        ("site", "ZZS", "Left shoulder blade"),
    ] {
        let kept = held(&mapped, "Immunization", element);
        for part in [
            format!(r#""code":"{code}""#),
            format!(r#""display":"{text}""#),
            format!(r#""text":"{text}""#),
            String::from(r#""system":"L""#),
        ] {
            assert!(kept.contains(&part), "{part}: {kept}");
        }
    }
}

#[tokio::test]
async fn a_flag_without_a_system_is_kept_as_text_alone() {
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("M"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("ZZ", "F"),
        ],
    )
    .await
    .expect("the message maps");
    assert_eq!(
        r#"[{"text":"ZZ"}]"#,
        held(&mapped, "Observation", "interpretation")
    );
    assert!(
        mapped
            .outcomes()
            .iter()
            .any(|outcome| matches!(outcome, Outcome::Untranslated { .. })),
        "the run still counts it: {:?}",
        mapped.outcomes()
    );
}

#[tokio::test]
async fn a_translated_flag_and_sex_have_nothing_beside_them() {
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("M"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("H", "F"),
        ],
    )
    .await
    .expect("the message maps");
    let flag = held(&mapped, "Observation", "interpretation");
    assert!(flag.contains(r#""code":"H""#), "{flag}");
    assert!(!flag.contains(r#""text""#), "{flag}");
    assert_eq!(r#""male""#, held(&mapped, "Patient", "gender"));
    assert_eq!("null", held(&mapped, "Patient", "_gender"));
}

#[tokio::test]
async fn a_sex_without_a_translation_is_kept_beside_the_element() {
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("ZZ"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("H", "F"),
        ],
    )
    .await
    .expect("the message maps");
    assert_eq!(
        "null",
        held(&mapped, "Patient", "gender"),
        "no code is made up"
    );
    let beside = held(&mapped, "Patient", "_gender");
    assert!(
        beside.contains("http://hl7.org/fhir/StructureDefinition/alternate-codes")
            && beside.contains(r#""text":"ZZ""#),
        "{beside}"
    );
}

#[tokio::test]
async fn a_status_without_a_translation_refuses_the_message_at_its_field() {
    let refused = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("M"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("H", "ZZ"),
        ],
    )
    .await
    .expect_err("a result without its status is no result");
    let MapError::Untranslated { at, .. } = &refused else {
        panic!("{refused}");
    };
    assert_eq!(("OBX", Some(11)), (&*at.segment, at.field));
    assert!(!refused.to_string().contains("ZZ"), "{refused}");
}
