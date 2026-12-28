// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The specimen type, the collection method and the body site of an order without an SPM
//! (OBR-15, HL7 v2.5.1 §7.4.1.15) are in the record, and what of the field is not is told
//! (#3669). Every person, code and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::{WITHOUT_SYSTEM, coded, own, warned};
use crate::hl7v2::local_codes::answered_to;
use crate::hl7v2::reports::order;
use crate::hl7v2::{face_settings, segments};

/// What the sender is told of a component that is not stored.
const NOT_STORED: &str = "these fields are not in the record as data";

/// What the sender is told of an order that contradicts its SPM.
const OTHER_SPECIMEN: &str = "names another specimen type or body site than its SPM";

/// The answer to a potassium on the specimen `source` (OBR-15), with the segments `more`, and
/// its composition.
async fn of(source: &str, more: &[&str]) -> Result<(String, Value), Box<dyn Error>> {
    let order = order("FILLED-1").replacen("|DR-1^", &format!("{source}|DR-1^"), 1);
    let potassium = "OBX|1|NM|2823-3^Potassium^LN||5.4|mmol/L|||||F";
    let mut report = vec![order, potassium.to_owned()];
    report.extend(more.iter().map(|one| (*one).to_owned()));
    answered_to(face_settings(true), &report).await
}

#[tokio::test]
async fn the_components_that_have_no_place_are_told() -> Result<(), Box<dyn Error>> {
    let (ack, _) = of("BLD&Whole blood&L^EDTA^^ARM&Arm&L^LEFT^TOURNIQUET", &[]).await?;
    let one = warned(&ack, NOT_STORED)?;
    for component in [2, 5, 6] {
        assert!(one.contains(&format!("OBR^1^15^1^{component}")), "{one}");
    }
    for component in [1, 4] {
        assert!(!one.contains(&format!("OBR^1^15^1^{component}")), "{one}");
    }
    assert!(!ack.contains("EDTA"), "no word of the message: {ack}");
    Ok(())
}

/// A sender that fills the field as one coded value puts the coding system where the
/// collection method stands.
#[tokio::test]
async fn the_name_of_a_coding_system_is_no_collection_method() -> Result<(), Box<dyn Error>> {
    let (ack, report) = of("BLD^Whole blood^HL70070", &[]).await?;
    assert_eq!(vec![own("BLD", "BLD")], coded(&report, "at0029"));
    assert!(coded(&report, "at0007").is_empty(), "{report}");
    let one = warned(&ack, NOT_STORED)?;
    assert!(
        one.contains("OBR^1^15^1^2") && one.contains("OBR^1^15^1^3"),
        "{one}"
    );
    Ok(())
}

#[tokio::test]
async fn the_type_the_method_and_the_site_are_stored_as_they_were_sent()
-> Result<(), Box<dyn Error>> {
    for (system, is_warned) in [("", true), ("&L", false)] {
        let source = format!("WANG&Wangslijmvlies{system}^^Borstel^WL&Linkerwang{system}");
        let (ack, report) = of(&source, &[]).await?;
        assert_eq!(
            vec![own("Wangslijmvlies", "WANG")],
            coded(&report, "at0029")
        );
        assert_eq!(vec![own("Linkerwang", "WL")], coded(&report, "at0087"));
        assert_eq!(
            vec![[json!("Borstel"), Value::Null, Value::Null]],
            coded(&report, "at0007")
        );
        assert!(!ack.contains(NOT_STORED), "{source}: {ack}");
        assert_eq!(is_warned, ack.contains(WITHOUT_SYSTEM), "{source}: {ack}");
    }
    Ok(())
}

/// The table has another name for the code of a laboratory: `LIQ` is no liquor there.
#[tokio::test]
async fn a_type_is_read_as_a_code_of_the_table_only_when_it_names_the_table()
-> Result<(), Box<dyn Error>> {
    let system = "http://terminology.hl7.org/CodeSystem/v2-0487";
    let table = [json!("Liquid, Unspecified"), json!("LIQ"), json!(system)];
    for (source, expected) in [
        ("LIQ&Liquor", own("Liquor", "LIQ")),
        ("LIQ&Liquid&HL70487", table),
    ] {
        let (_, report) = of(source, &[]).await?;
        assert_eq!(vec![expected], coded(&report, "at0029"), "{source}");
    }
    Ok(())
}

#[tokio::test]
async fn an_spm_is_stored_and_an_order_that_contradicts_it_is_told() -> Result<(), Box<dyn Error>> {
    let specimen = "SPM|1|SPC-1||UR^Urine^L|||||||P";
    let (ack, report) = of("BLD&Whole blood&L", &[specimen]).await?;
    assert_eq!(vec![own("Urine", "UR")], coded(&report, "at0029"));
    let one = warned(&ack, OTHER_SPECIMEN)?;
    assert!(one.contains("OBR^1^15^1^1"), "{one}");

    let (ack, report) = of("UR&Urine&L", &[specimen]).await?;
    assert_eq!(vec![own("Urine", "UR")], coded(&report, "at0029"));
    let of_the_order = segments(&ack, "ERR");
    let mut of_the_order = of_the_order.iter().filter(|one| one.contains("OBR^1^15"));
    assert_eq!(None, of_the_order.next(), "the two agree: {ack}");
    Ok(())
}
