// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A code the terminology server has no translation for is kept as the sender
//! wrote it, or named where the content needs it, and is never dropped (#3167).
//!
//! Every message, person and code here is invented.

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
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
        &MediaTypes::default(),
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

/// The guide leaves the table of SPM-8 open, so nothing translates it at all.
#[tokio::test]
async fn a_specimen_and_a_body_site_keep_the_code_the_text_and_the_system_as_sent() {
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("M"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("H", "F"),
            "SPM|1|SPC-1||ZZT^Scrapings^L||||ZZS^Left shoulder blade^L",
        ],
    )
    .await
    .expect("the message maps");
    for (element, code, text) in [
        ("type", "ZZT", "Scrapings"),
        ("collection", "ZZS", "Left shoulder blade"),
    ] {
        // OBR-15 and the SPM each make a Specimen.
        let kept: String = resources(mapped.bundle(), "Specimen")
            .into_iter()
            .filter_map(|specimen| specimen.get(element))
            .map(|value| serde_json::to_string(value).expect("JSON"))
            .collect();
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
async fn a_code_kept_as_sent_has_the_uri_of_the_system_it_names() {
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[
            &patient("M"),
            "OBR|1|PLC-1|FIL-1|1^First^L",
            &result("H", "F"),
            "SPM|1|SPC-1||ZZT^Scrapings^L||||ZZS^Left shoulder blade^LN",
        ],
    )
    .await
    .expect("the message maps");
    let kept: String = resources(mapped.bundle(), "Specimen")
        .into_iter()
        .filter_map(|specimen| specimen.get("collection"))
        .map(|value| serde_json::to_string(value).expect("JSON"))
        .collect();
    assert!(
        kept.contains(r#""code":"ZZS""#) && kept.contains(r#""system":"http://loinc.org""#),
        "{kept}"
    );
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
async fn the_status_of_a_report_without_a_translation_is_named_and_never_dropped() {
    let report = format!("OBR|1|PLC-1|FIL-1|1^First^L{}ZZ", "|".repeat(21));
    let mapped = mapped(
        "ORU^R01^ORU_R01",
        &[&patient("M"), &report, &result("H", "F")],
    )
    .await
    .expect("the message maps");
    let needed: Vec<String> = mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::CodeNeeded { at, .. } => Some(at.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(1, needed.len(), "{:?}", mapped.outcomes());
    assert!(
        needed
            .iter()
            .all(|at| at.contains("OBR") && at.contains("25")),
        "{needed:?}"
    );
}

/// An order and an appointment have no FHIR status then, so neither is in the Bundle,
/// and the run names the field. The guide names no table for ORC-5 at all.
#[tokio::test]
async fn an_order_and_an_appointment_without_a_translated_status_are_named() {
    let order = |control: &str| format!("ORC|{control}|PLC-1|FIL-1");
    let of_status = format!("{}||ZZ", order(""));
    let appointment = format!("SCH|APT-1{}ZZ^Synthetic^L", "|".repeat(24));
    let patient = patient("M");
    let request = "OBR|1|PLC-1|FIL-1|1^First^L";
    for (event, segments, resource, place) in [
        (
            "ORM^O01^ORM_O01",
            vec![&*patient, &*order("ZZ"), request],
            "ServiceRequest",
            ("ORC", 1),
        ),
        (
            "ORM^O01^ORM_O01",
            vec![&*patient, &*of_status, request],
            "ServiceRequest",
            ("ORC", 5),
        ),
        (
            "SIU^S12^SIU_S12",
            vec![&*appointment, &*patient],
            "Appointment",
            ("SCH", 25),
        ),
    ] {
        let mapped = mapped(event, &segments).await.expect("the message maps");
        assert_eq!(0, resources(mapped.bundle(), resource).len(), "{event}");
        let named = mapped.outcomes().iter().any(|outcome| {
            matches!(outcome, Outcome::ResourceUncoded { at, resource: of, .. }
                if of == resource && (&*at.segment, at.field) == (place.0, Some(place.1)))
        });
        assert!(named, "{event} {place:?}: {:?}", mapped.outcomes());
    }
}

/// `LIQ` and `VENIP` are codes of HL7 tables 0487 and 0488, and of a laboratory that has its
/// own meaning for them.
#[tokio::test]
async fn a_code_of_a_specimen_is_one_of_the_table_only_when_it_names_no_other_system() {
    for (system, is_of_the_table) in [
        ("HL7", true),
        ("http://terminology.hl7.org/CodeSystem/v2-", true),
        ("", true),
        ("99LAB", false),
        ("L", false),
        ("LN", false),
    ] {
        let named = |table: &str| match system {
            "" => String::new(),
            "HL7" | "http://terminology.hl7.org/CodeSystem/v2-" => format!("^{system}{table}"),
            _ => format!("^{system}"),
        };
        let specimen = format!(
            "SPM|1|SPC-1||LIQ^Liquor{}|||VENIP^Eigen naam{}",
            named("0487"),
            named("0488")
        );
        let mapped = mapped(
            "ORU^R01^ORU_R01",
            &[
                &patient("M"),
                "OBR|1|PLC-1|FIL-1|1^First^L",
                &result("H", "F"),
                &specimen,
            ],
        )
        .await
        .expect("the message maps");
        let kept: String = resources(mapped.bundle(), "Specimen")
            .into_iter()
            .flat_map(|specimen| [specimen.get("type"), specimen.get("collection")])
            .flatten()
            .map(|value| serde_json::to_string(value).expect("JSON"))
            .collect();
        for (table, name) in [("v2-0487", "Liquor"), ("v2-0488", "Eigen naam")] {
            assert_eq!(is_of_the_table, kept.contains(table), "{system}: {kept}");
            assert_eq!(!is_of_the_table, kept.contains(name), "{system}: {kept}");
        }
    }
}
