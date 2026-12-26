// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a VXU^V04 says became of a vaccination, and who says so: given, given
//! in part, refused, not given, taken back, new, or told from history.
//!
//! Every message, person and lot here is invented.

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::map;
use ferrobridge_hl7v2::map::maps::Maps;
use fhir_types::codec::Value;

use crate::map::resources;
use crate::{fixtures, support};

/// The RXA of an influenza vaccination with `fields` at their positions.
fn rxa(fields: &[(usize, &str)]) -> String {
    let mut segment = vec![String::new(); 23];
    let given = [
        (0, "RXA"),
        (1, "0"),
        (2, "1"),
        (3, "20261204090000+0100"),
        (5, "141^Influenza, seasonal, injectable^CVX"),
        (6, "0.5"),
        (7, "mL^mL^UCUM"),
        (15, "LOT-1"),
    ];
    for &(position, text) in given.iter().chain(fields) {
        segment
            .get_mut(position)
            .expect("an RXA field")
            .replace_range(.., text);
    }
    segment.join("|")
}

/// The `Immunization` `corpus` makes of an RXA with `fields`.
async fn immunization(fields: &[(usize, &str)], corpus: &Maps) -> Value {
    let rxa = rxa(fields);
    let parsed = support::parsed(&fixtures::message(&[
        b"MSH|^~\\&|VAX|EAST|EHR|NORTH|20261204090000+0100||VXU^V04^VXU_V04|V-1|P|2.5.1",
        b"PID|1||PAT-1^^^EAST^MR||Doe^Ann^^^^^L||19800229|F",
        b"ORC|RE||VAX-1^VAX",
        rxa.as_bytes(),
    ]));
    let (_server, client) = support::terminology().await;
    let mapped = map(&parsed, corpus, Some(&client), &MediaTypes::default())
        .await
        .expect("the message maps");
    let found = resources(mapped.bundle(), "Immunization");
    assert_eq!(1, found.len(), "one Immunization: {:?}", mapped.outcomes());
    (*found.first().expect("one Immunization")).clone()
}

/// The string at `path` of `value`, each step a key or an index.
fn text<'v>(value: &'v Value, path: &[&str]) -> Option<&'v str> {
    path.iter()
        .try_fold(value, |value, step| match step.parse::<usize>() {
            Ok(index) => value.as_array()?.get(index),
            Err(_) => value.get(step),
        })?
        .as_str()
}

/// Whether the dose of `immunization` was given in part.
fn in_part(immunization: &Value) -> bool {
    immunization.get("isSubpotent") == Some(&Value::Bool(true))
}

// HL7 table 0322.
#[tokio::test]
async fn each_completion_status_is_a_fact_of_its_own() {
    for (completion, status, partial) in [
        ("CP", "completed", false),
        ("", "completed", false),
        ("PA", "completed", true),
        ("RE", "not-done", false),
        ("NA", "not-done", false),
    ] {
        let built = immunization(&[(20, completion)], support::shipped()).await;
        assert_eq!(
            Some(status),
            text(&built, &["status"]),
            "{completion}: {built:?}"
        );
        assert_eq!(partial, in_part(&built), "{completion}: {built:?}");
    }
}

#[tokio::test]
async fn a_dose_given_in_part_says_why_it_is_no_whole_dose() {
    let fields = [(20, "PA")];
    let guide = immunization(&fields, support::corpus()).await;
    assert!(!in_part(&guide), "the guide makes it a whole dose");
    let shipped = immunization(&fields, support::shipped()).await;
    assert_eq!(
        (
            Some("partial"),
            Some("http://terminology.hl7.org/CodeSystem/immunization-subpotent-reason")
        ),
        (
            text(&shipped, &["subpotentReason", "0", "coding", "0", "code"]),
            text(&shipped, &["subpotentReason", "0", "coding", "0", "system"]),
        ),
        "{shipped:?}"
    );
}

// HL7 v2.5.1 §4.14.7.18: "Any entry in the field indicates that the patient did not take the
// substance", so the reason counts whatever RXA-20 says.
#[tokio::test]
async fn a_refusal_reason_is_never_a_vaccination_given() {
    let reason = (18, "00^Parental decision^NIP002");
    for completion in ["", "RE", "CP", "PA"] {
        let built = immunization(&[reason, (20, completion)], support::shipped()).await;
        assert_eq!(
            Some("not-done"),
            text(&built, &["status"]),
            "{completion}: {built:?}"
        );
        assert!(!in_part(&built), "{completion}: {built:?}");
        assert_eq!(
            Some("Parental decision"),
            text(&built, &["statusReason", "coding", "0", "display"]),
            "{completion}: {built:?}"
        );
    }
    let guide = immunization(&[reason], support::corpus()).await;
    assert_eq!(Some("completed"), text(&guide, &["status"]), "{guide:?}");
}

#[tokio::test]
async fn a_deleted_vaccination_is_entered_in_error_whatever_else_it_says() {
    for more in [(20, "CP"), (20, "PA"), (18, "00^Parental decision^NIP002")] {
        let built = immunization(&[more, (21, "D")], support::shipped()).await;
        assert_eq!(
            Some("entered-in-error"),
            text(&built, &["status"]),
            "{more:?}: {built:?}"
        );
        assert!(!in_part(&built), "{more:?}: {built:?}");
    }
}

#[tokio::test]
async fn a_vaccination_told_from_history_says_so() {
    for code in ["01", "02", "08"] {
        let source = format!("{code}^Historical information^NIP001");
        let built = immunization(&[(9, &source), (20, "CP")], support::shipped()).await;
        assert_eq!(
            Some(&Value::Bool(false)),
            built.get("primarySource"),
            "{code}: {built:?}"
        );
        assert_eq!(
            Some(code),
            text(&built, &["reportOrigin", "coding", "0", "code"]),
            "{built:?}"
        );
        assert_eq!(None, built.get("note"), "{code}: {built:?}");
    }
}

#[tokio::test]
async fn a_new_record_is_told_apart_from_one_told_from_history() {
    let source = (9, "00^New immunization record^NIP001");
    let built = immunization(&[source, (20, "CP")], support::shipped()).await;
    assert_eq!(
        Some(&Value::Bool(true)),
        built.get("primarySource"),
        "{built:?}"
    );
    assert_eq!(None, built.get("reportOrigin"), "{built:?}");
    let guide = immunization(&[source, (20, "CP")], support::corpus()).await;
    assert_eq!(None, guide.get("primarySource"), "the guide maps no RXA-9");
}

// HL7 v2.5.1 §4.14.7.9 leaves the codes of RXA-9 to a user-defined table and lets it hold free
// text in its second component, so neither says where the vaccination was given.
#[tokio::test]
async fn any_other_note_is_kept_as_a_note() {
    for (note, kept) in [
        ("^Given at school", "Given at school"),
        ("01^Left arm sore^L", "Left arm sore"),
        ("X7", "X7"),
    ] {
        let built = immunization(&[(9, note), (20, "CP")], support::shipped()).await;
        assert_eq!(
            Some(kept),
            text(&built, &["note", "0", "text"]),
            "{note}: {built:?}"
        );
        for element in ["primarySource", "reportOrigin"] {
            assert_eq!(None, built.get(element), "{note}: {built:?}");
        }
    }
}

// R4 Immunization.patient is 1..1 and the guide writes none, so without the reference no
// vaccination would enter the Bundle.
#[tokio::test]
async fn a_vaccination_is_of_the_patient_the_message_names() {
    let parsed = support::parsed(&fixtures::message(&[
        b"MSH|^~\\&|VAX|EAST|EHR|NORTH|20261204090000+0100||VXU^V04^VXU_V04|V-1|P|2.5.1",
        b"PID|1||PAT-1^^^EAST^MR||Doe^Ann^^^^^L||19800229|F",
        b"ORC|RE||VAX-1^VAX",
        rxa(&[(20, "CP")]).as_bytes(),
        b"ORC|RE||VAX-2^VAX",
        rxa(&[(20, "RE")]).as_bytes(),
    ]));
    let (_server, client) = support::terminology().await;
    let mapped = map(
        &parsed,
        support::shipped(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    let patient = crate::map::entries(mapped.bundle())
        .iter()
        .find(|entry| text(entry, &["resource", "resourceType"]) == Some("Patient"))
        .and_then(|entry| text(entry, &["fullUrl"]))
        .expect("a Patient");
    let vaccinations = resources(mapped.bundle(), "Immunization");
    assert_eq!(2, vaccinations.len(), "{:?}", mapped.outcomes());
    for vaccination in vaccinations {
        assert_eq!(
            Some(patient),
            text(vaccination, &["patient", "reference"]),
            "{vaccination:?}"
        );
    }
}

/// RXA-6 is required, so it holds a number when nothing was given and when
/// the sender does not know the amount.
#[tokio::test]
async fn a_dose_is_a_quantity_only_with_its_unit_and_never_of_what_was_not_given() {
    let not_given = immunization(&[(6, "999"), (7, ""), (20, "RE")], support::shipped()).await;
    assert_eq!(Some("not-done"), text(&not_given, &["status"]));
    assert_eq!(None, not_given.get("doseQuantity"));

    let unknown = immunization(&[(6, "999"), (7, ""), (20, "CP")], support::shipped()).await;
    assert_eq!(None, unknown.get("doseQuantity"), "999 is no amount");

    let with_unit = immunization(&[(6, "999"), (20, "CP")], support::shipped()).await;
    assert_eq!(None, with_unit.get("doseQuantity"), "nor with a unit");

    let bare = immunization(&[(6, "0.5"), (7, ""), (20, "CP")], support::shipped()).await;
    let dose = bare.get("doseQuantity").expect("the number is kept");
    assert_eq!(None, dose.get("value"), "{dose:?}");
    assert_eq!(
        Some("0.5"),
        text(dose, &["extension", "0", "valueString"]),
        "{dose:?}"
    );

    let given = immunization(&[(20, "CP")], support::shipped()).await;
    let dose = given.get("doseQuantity").expect("a dose");
    assert!(dose.get("value").is_some(), "{dose:?}");
    assert_eq!(None, dose.get("extension"), "{dose:?}");
}

/// Table 0292 has a code for a message that gives no vaccine.
#[tokio::test]
async fn the_code_for_no_vaccine_is_never_a_vaccination_given() {
    for status in ["", "CP"] {
        let none = immunization(
            &[
                (5, "998^No vaccine administered^CVX"),
                (6, "999"),
                (7, ""),
                (20, status),
            ],
            support::shipped(),
        )
        .await;
        assert_eq!(Some("not-done"), text(&none, &["status"]), "{none:?}");
        assert_eq!(None, none.get("doseQuantity"));
    }
}

/// The guide sends RXR-1 and RXR-2 through tables 0162 and 0550, and a site's own codes are in
/// neither (#3167).
#[tokio::test]
async fn a_route_and_a_body_site_of_the_sender_s_own_are_kept_as_sent() {
    let parsed = support::parsed(&fixtures::message(&[
        b"MSH|^~\\&|VAX|EAST|EHR|NORTH|20261204090000+0100||VXU^V04^VXU_V04|V-1|P|2.5.1",
        b"PID|1||PAT-1^^^EAST^MR||Doe^Ann^^^^^L||19800229|F",
        b"ORC|RE||VAX-1^VAX",
        rxa(&[(20, "CP")]).as_bytes(),
        b"RXR|ZZR^By patch^L|ZZS^Left shoulder blade^L",
    ]));
    let (_server, client) = support::terminology().await;
    let mapped = map(
        &parsed,
        support::shipped(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    let vaccinations = resources(mapped.bundle(), "Immunization");
    let vaccination = vaccinations.first().expect("a vaccination");
    for (element, code, words) in [
        ("route", "ZZR", "By patch"),
        ("site", "ZZS", "Left shoulder blade"),
    ] {
        let of = |path: &[&str]| {
            let path: Vec<&str> = [element].iter().chain(path).copied().collect();
            text(vaccination, &path)
        };
        assert_eq!(Some(words), of(&["text"]), "{element}");
        assert_eq!(Some(code), of(&["coding", "0", "code"]), "{element}");
        assert_eq!(Some("L"), of(&["coding", "0", "system"]), "{element}");
        assert_eq!(Some(words), of(&["coding", "0", "display"]), "{element}");
    }
}
