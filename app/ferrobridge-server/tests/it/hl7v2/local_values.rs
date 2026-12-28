// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A coded value (OBX-5) and a specimen type (SPM-4) whose code names no coding system are
//! stored as their sender said them, under the sender, and refuse nothing (#3659).
//!
//! HL7 v2.5.1 §2.A.1.13 (`CWE`) reads a code without a coding system as one of HL7, which a
//! laboratory that leaves it out for its own codes does not mean: our own design. Every
//! person, code and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::local_codes::answered_to;
use super::reports::{answered, nodes, order};
use super::{face_settings, segments};
use crate::operations::hl7v2_laboratory_out::observations_of;

mod specimen_source;

/// The coding system of the sender `LAB` at `NORTHLAB` that names none.
const OF_THE_SENDER: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/LAB/NORTHLAB";

/// What the sender is told of a value without a coding system.
const WITHOUT_SYSTEM: &str = "this code names no coding system";

/// The text, the code and the code's system of each `ELEMENT` `id` of `node`.
fn coded(node: &Value, id: &str) -> Vec<[Value; 3]> {
    let mut found = Vec::new();
    nodes(node, id, &mut found);
    let of = |element: &Value| {
        let code = &element["value"]["defining_code"];
        [
            element["value"]["value"].clone(),
            code["code_string"].clone(),
            code["terminology_id"]["value"].clone(),
        ]
    };
    // Another node, such as the history of the report, has a code of the same name.
    let elements = found.into_iter().filter(|node| node["_type"] == "ELEMENT");
    elements.map(of).collect()
}

/// The `text` with its `code` of the sender.
fn own(text: &str, code: &str) -> [Value; 3] {
    [json!(text), json!(code), json!(OF_THE_SENDER)]
}

/// The one warning of `ack` that says `why`.
fn warned<'a>(ack: &'a str, why: &str) -> Result<&'a str, Box<dyn Error>> {
    let told: Vec<&str> = segments(ack, "ERR")
        .into_iter()
        .filter(|one| one.contains(why))
        .collect();
    let [one] = told.as_slice() else {
        return Err(format!("{why} is told {} times: {ack}", told.len()).into());
    };
    assert!(one.contains("|W|"), "a warning and no error: {one}");
    Ok(one)
}

#[tokio::test]
async fn a_coded_value_without_a_coding_system_is_stored_as_it_was_sent()
-> Result<(), Box<dyn Error>> {
    // An organism, a finding by its code alone, a susceptibility, a blood group, and a code
    // that says that it is local.
    let (ack, reports) = answered(&[
        order("FILLED-1"),
        String::from("OBX|1|CWE|600-7^Organism^LN||SA^S. aureus||||||F"),
        String::from("OBX|2|CE|664-3^Gram stain^LN||POS||||||F"),
        String::from("OBX|3|CWE|6932-8^Oxacillin^LN||S^Gevoelig||||||F"),
        String::from("OBX|4|CWE|882-1^Blood group^LN||AP^A positief||||||F"),
        String::from("OBX|5|CWE|600-7^Organism^LN|2|EC^E. coli^L||||||F"),
        String::from("OBX|6|CWE|630-4^Culture^LN||^Geen groei||||||F"),
    ])
    .await?;
    let report = reports.first().ok_or("a report")?;
    assert_eq!(
        vec![
            own("S. aureus", "SA"),
            own("POS", "POS"),
            own("Gevoelig", "S"),
            own("A positief", "AP"),
            own("E. coli", "EC"),
            [json!("Geen groei"), Value::Null, Value::Null],
        ],
        coded(report, "at0001")
    );
    let one = warned(&ack, WITHOUT_SYSTEM)?;
    for place in ["OBX^1^5", "OBX^2^5", "OBX^3^5", "OBX^4^5"] {
        assert!(one.contains(place), "{place}: {one}");
    }
    for place in ["OBX^5^", "OBX^6^"] {
        assert!(!one.contains(place), "{place}: {one}");
    }
    assert!(!ack.contains("aureus"), "no word of the message: {ack}");

    // Nothing is read into a word that decides something.
    let read = observations_of(report)?;
    let susceptibility = read.get(2).ok_or("the oxacillin")?;
    assert_eq!("Gevoelig", susceptibility["valueCodeableConcept"]["text"]);
    assert_eq!(Value::Null, susceptibility["interpretation"]);
    Ok(())
}

#[tokio::test]
async fn each_of_several_coded_values_is_stored_under_its_sender() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        order("FILLED-1"),
        String::from("OBX|1|CWE|600-7^Organism^LN||SA^S. aureus~EC^E. coli||||||F"),
    ])
    .await?;
    let report = reports.first().ok_or("a report")?;
    assert_eq!(
        vec![own("S. aureus", "SA"), own("E. coli", "EC")],
        coded(report, "at0001")
    );
    assert!(warned(&ack, WITHOUT_SYSTEM)?.contains("OBX^1^5"), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_specimen_type_without_a_coding_system_keeps_its_code_and_its_name()
-> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        order("FILLED-1"),
        String::from("OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F"),
        String::from("SPM|1|SPC-1||WANG^Wangslijmvlies|||||||P"),
    ])
    .await?;
    let report = reports.first().ok_or("a report")?;
    assert_eq!(vec![own("Wangslijmvlies", "WANG")], coded(report, "at0029"));
    let one = warned(&ack, WITHOUT_SYSTEM)?;
    assert!(one.contains("SPM^1^4"), "{one}");
    Ok(())
}

/// The site knows then that the codes are the sender's own, and a warning on every message
/// would hide the others.
#[tokio::test]
async fn a_source_that_names_the_system_of_its_tests_is_not_warned_of_values()
-> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!("https://example.org/fhir/CodeSystem/lab-tests");
    let report = [
        order("FILLED-1"),
        String::from("OBX|1|CWE|600-7^Organism^LN||SA^S. aureus||||||F"),
        String::from("SPM|1|SPC-1||WANG^Wangslijmvlies|||||||P"),
    ];
    let (ack, composition) = answered_to(lane, &report).await?;
    assert!(!ack.contains(WITHOUT_SYSTEM), "{ack}");
    // The system is the one of the tests, so no value is said to be of it.
    assert_eq!(vec![own("S. aureus", "SA")], coded(&composition, "at0001"));
    assert_eq!(
        vec![own("Wangslijmvlies", "WANG")],
        coded(&composition, "at0029")
    );
    Ok(())
}

/// The names HL7 table 0487 has for the code `LIQ` and its system.
const LIQUID: [&str; 2] = [
    "Liquid, Unspecified",
    "http://terminology.hl7.org/CodeSystem/v2-0487",
];

/// `LIQ^Liquor` is cerebrospinal fluid to its laboratory, and another specimen in the table.
#[tokio::test]
async fn a_specimen_type_is_read_as_a_code_of_the_table_only_when_it_names_the_table()
-> Result<(), Box<dyn Error>> {
    let potassium = "OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F";
    for (sent, expected, is_warned) in [
        ("LIQ^Liquor", own("Liquor", "LIQ"), true),
        ("LIQ^Liquor^L", own("Liquor", "LIQ"), false),
        ("LIQ", own("LIQ", "LIQ"), true),
        (
            "LIQ^Liquid^HL70487",
            [json!(LIQUID[0]), json!("LIQ"), json!(LIQUID[1])],
            false,
        ),
    ] {
        let report = [
            order("FILLED-1"),
            String::from(potassium),
            format!("SPM|1|SPC-1||{sent}|||||||P"),
        ];
        let (ack, composition) = answered_to(face_settings(true), &report).await?;
        assert_eq!(vec![expected], coded(&composition, "at0029"), "{sent}");
        assert_eq!(is_warned, ack.contains("SPM^1^4"), "{sent}: {ack}");
        assert!(!ack.contains("Liquor"), "no word of the message: {ack}");
    }
    Ok(())
}

/// The table is named by its name of HL7 table 0396, by its address, or by an OID the
/// terminology server knows, and any other system is another list.
#[tokio::test]
async fn a_specimen_code_of_another_system_keeps_its_name_and_its_system()
-> Result<(), Box<dyn Error>> {
    let table = || [json!(LIQUID[0]), json!("LIQ"), json!(LIQUID[1])];
    let named = |text: &str, code: &str, system: &str| [json!(text), json!(code), json!(system)];
    for (sent, expected) in [
        ("LIQ^Liquor^99LAB", named("Liquor", "LIQ", "99LAB")),
        (
            "LIQ^Liquor^SCT",
            named("Liquor", "LIQ", "http://snomed.info/sct"),
        ),
        ("LIQ^Liquid^HL70487", table()),
        (
            "LIQ^Liquid^http://terminology.hl7.org/CodeSystem/v2-0487",
            table(),
        ),
        ("LIQ^Liquid^2.16.840.1.113883.18.311", table()),
        (
            "WANG^Wangslijmvlies^99LAB^LIQ^Liquid^HL70487",
            named("Wangslijmvlies", "WANG", "99LAB"),
        ),
        ("LIQ^Liquor^^LIQ^Liquid^HL70487", own("Liquor", "LIQ")),
    ] {
        let report = [
            order("FILLED-1"),
            String::from("OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F"),
            format!("SPM|1|SPC-1||{sent}|||||||P"),
        ];
        let (_, composition) = answered_to(face_settings(true), &report).await?;
        assert_eq!(vec![expected], coded(&composition, "at0029"), "{sent}");
    }
    Ok(())
}

/// A system of fixed width fills a code up with spaces, which no code of FHIR may have.
#[tokio::test]
async fn a_specimen_code_with_spaces_refuses_no_report() -> Result<(), Box<dyn Error>> {
    for (code, system) in [
        ("WANG ", ""),
        ("WA  NG", ""),
        ("WANG ", "^L"),
        ("WANG ", "^99LAB"),
    ] {
        let (ack, reports) = answered(&[
            order("FILLED-1"),
            String::from("OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F"),
            format!("SPM|1|SPC-1||{code}^Wangslijmvlies{system}|||||||P"),
        ])
        .await?;
        let report = reports.first().ok_or("a report")?;
        assert_eq!(
            vec![[json!("Wangslijmvlies"), Value::Null, Value::Null]],
            coded(report, "at0029"),
            "{code:?}"
        );
        let read = observations_of(report)?;
        let potassium = read.first().ok_or("the potassium")?;
        assert_eq!(json!(5.4), potassium["valueQuantity"]["value"], "{code:?}");
        let one = warned(&ack, "the code is not stored")?;
        assert!(one.contains("SPM^1^4"), "{one}");
        assert!(!ack.contains(WITHOUT_SYSTEM), "it is not stored: {ack}");
    }
    Ok(())
}

/// HL7 v2.5.1 chapter 2A (`CWE`): the two codes of a value "should be exact synonyms".
#[tokio::test]
async fn a_value_without_a_name_has_the_name_of_its_second_code() -> Result<(), Box<dyn Error>> {
    let (_, reports) = answered(&[
        order("FILLED-1"),
        String::from("OBX|1|CWE|5196-1^HBsAg^LN||1^^^260385009^Negative^SCT||||||F"),
        String::from("OBX|2|CWE|5195-3^HBsAg^LN||1^^^N^Negatief||||||F"),
        String::from("OBX|3|NM|K^^^2823-3^Potassium^LN||5.4|mmol/L|||||F"),
    ])
    .await?;
    let report = reports.first().ok_or("a report")?;
    let read = observations_of(report)?;
    let text = |place: usize, element: &str| read.get(place).map(|one| &one[element]["text"]);
    assert_eq!(Some(&json!("Negative")), text(0, "valueCodeableConcept"));
    assert_eq!(Some(&json!("Negatief")), text(1, "valueCodeableConcept"));
    assert_eq!(Some(&json!("Potassium")), text(2, "code"));
    let values = coded(report, "at0001");
    assert_eq!(Some(&own("Negative", "1")), values.first(), "{values:?}");
    assert_eq!(Some(&own("Negatief", "1")), values.get(1), "{values:?}");
    Ok(())
}

/// The words of a test that gives no result are a comment, and their code is not stored.
#[tokio::test]
async fn the_code_of_a_test_that_gives_no_result_is_never_called_stored()
-> Result<(), Box<dyn Error>> {
    let (ack, _) = answered(&[
        order("FILLED-1"),
        String::from("OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F"),
        String::from("OBX|2|CWE|2951-2^Sodium^LN||HEM^Haemolysed||||||X"),
    ])
    .await?;
    let errors = segments(&ack, "ERR");
    let of_it = errors.iter().filter(|error| error.contains("OBX^2^5"));
    assert_eq!(1, of_it.count(), "one thing is said of it: {ack}");
    assert!(ack.contains("a code beside them is not stored"), "{ack}");
    assert!(!ack.contains(WITHOUT_SYSTEM), "{ack}");
    Ok(())
}

/// A site can name a coding system, and only the laboratory can send a name.
#[tokio::test]
async fn a_value_without_a_name_is_told_when_the_system_is_known() -> Result<(), Box<dyn Error>> {
    let why = "without a name, so a reader sees the code alone";
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!("https://example.org/fhir/CodeSystem/lab-tests");
    let results = [
        order("FILLED-1"),
        String::from("OBX|1|CWE|5196-1^HBsAg^LN||ND||||||F"),
        String::from("OBX|2|CWE|600-7^Organism^LN||SA^S. aureus||||||F"),
        String::from("OBX|3|CWE|664-3^Gram stain^LN||POS^^L||||||F"),
    ];
    let (ack, _) = answered_to(lane, &results).await?;
    let one = warned(&ack, why)?;
    assert!(one.contains("OBX^1^5") && one.contains("OBX^3^5"), "{one}");
    assert!(!one.contains("OBX^2^"), "{one}");
    assert!(!ack.contains(WITHOUT_SYSTEM), "{ack}");
    Ok(())
}
